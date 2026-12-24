use std::cell::Cell;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use rex_block::files::{self, expand};
use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Color, Style};
use rex_block::serde_json::{self, Value, json};
use rex_block::{Block, Click, Cx, Error, Event, Key, Method, Mouse, Picture, Room, Spec};
use rex_gpu::{Answer, Frame, Language, Problem, Renderer, Scene};
use rex_widgets::{Action, List};
use serde::{Deserialize, Serialize};

/// Shown when no path is given.
const EXAMPLES: [(&str, &str); 3] = [
    ("planet.wgsl", include_str!("../shaders/planet.wgsl")),
    ("tunnel.glsl", include_str!("../shaders/tunnel.glsl")),
    ("waves.wgsl", include_str!("../shaders/waves.wgsl")),
];
/// How often to look for the finished picture, and for changes when nothing moves.
const SOON: Duration = Duration::from_millis(4);
const SELDOM: Duration = Duration::from_millis(100);
/// How often to look whether the file was saved.
const LOOK: Duration = Duration::from_millis(200);
/// The number of pixels to draw: at first, at least, and at most.
const PIXELS: f32 = 350_000.0;
const FEWEST: f32 = 10_000.0;
const MOST: f32 = 8_000_000.0;
/// The rows below the picture.
const BELOW: u16 = 1;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    path: Option<String>,
    fps: Option<f32>,
}

/// Where the shader comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    /// A file, relative to the folder. Without a folder it is one of the examples.
    File(String),
    /// Sent by a script.
    Text(String),
}

#[derive(Clone, Serialize, Deserialize)]
pub struct State {
    path: Option<String>,
    source: Option<Source>,
    /// The number of pixels to draw at most.
    pixels: f32,
    fps: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Set {
    source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pause {
    paused: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shot {
    path: String,
}

pub struct ShaderBlock {
    state: State,
    /// The folder of the files, or nothing for the examples.
    dir: Option<PathBuf>,
    list: List,
    choosing: bool,
    renderer: Renderer,
    text: String,
    /// When the file was last looked at, and its time of change then.
    looked: Instant,
    changed: Option<SystemTime>,
    problem: Option<Problem>,
    gpu: Option<String>,
    frame: Option<Frame>,
    scene: Scene,
    paused: bool,
    shown: bool,
    /// Draw even if paused, because something else has changed.
    stale: bool,
    due: Instant,
    last: Instant,
    /// When the latest pictures were finished, for counting them.
    times: VecDeque<Instant>,
    message: Option<String>,
    room: Cell<Option<Room>>,
}

fn is_shader(path: &Path) -> bool {
    Language::of(path).is_some()
}

impl ShaderBlock {
    /// Lists the shaders of the folder and opens one of them.
    fn open(&mut self, path: Option<&str>) -> Result<(), String> {
        let (dir, names, wanted) = match path {
            None => (None, EXAMPLES.map(|e| e.0.to_owned()).to_vec(), None),
            Some(path) => {
                let path = expand(path);
                let (dir, wanted) = if path.is_dir() {
                    (path, None)
                } else {
                    let name = path.file_name().ok_or("the path has no file name")?;
                    let name = name.to_string_lossy().into_owned();
                    let dir = path.parent().unwrap_or(Path::new("/"));
                    (dir.to_owned(), Some(name))
                };
                let mut names = files::find(&dir, is_shader)?;
                // A file with another extension is fine when it was asked for by name.
                if let Some(name) = &wanted
                    && !names.contains(name)
                {
                    names.insert(0, name.clone());
                }
                if names.is_empty() {
                    return Err(format!(
                        "{} contains no .wgsl, .glsl or .frag files",
                        dir.display()
                    ));
                }
                (Some(dir), names, wanted)
            }
        };
        self.state.path = path.map(Into::into);
        self.dir = dir;
        self.list = List::new(names);
        let index = wanted.and_then(|w| self.index(&w)).unwrap_or(0);
        self.choose(index);
        Ok(())
    }

    fn index(&self, name: &str) -> Option<usize> {
        (0..self.list.len()).find(|i| self.list.name(*i) == name)
    }

    fn choose(&mut self, index: usize) {
        self.list.select(index);
        let name = self.list.name(index).to_owned();
        self.state.source = Some(Source::File(name));
        self.text.clear();
        self.changed = None;
        self.frame = None;
        self.restart();
        self.read(true);
    }

    fn restart(&mut self) {
        (self.scene.time, self.scene.frame) = (0.0, 0);
        self.last = Instant::now();
        self.stale = true;
    }

    /// The file of the current shader, if it is one.
    fn file(&self) -> Option<PathBuf> {
        match (&self.dir, &self.state.source) {
            (Some(dir), Some(Source::File(name))) => Some(dir.join(name)),
            _ => None,
        }
    }

    /// Loads the shader again if it has changed.
    fn read(&mut self, now: bool) {
        if !now && self.looked.elapsed() < LOOK {
            return;
        }
        self.looked = Instant::now();
        let text = match (&self.state.source, self.file()) {
            (_, Some(path)) => {
                let changed = fs::metadata(&path).and_then(|m| m.modified()).ok();
                if changed.is_some() && changed == self.changed {
                    return;
                }
                match fs::read_to_string(&path) {
                    Ok(text) => {
                        self.changed = changed;
                        text
                    }
                    // Many editors replace the file, so it may be gone for a moment.
                    Err(_) if !now && self.changed.take().is_some() => return,
                    Err(e) => {
                        self.problem = Some(format!("{}: {e}", path.display()).into());
                        return;
                    }
                }
            }
            (Some(Source::Text(text)), _) => text.clone(),
            (Some(Source::File(name)), None) => {
                let example = EXAMPLES.iter().find(|e| e.0 == name);
                example.map_or_else(String::new, |e| e.1.into())
            }
            (None, None) => return,
        };
        if text == self.text {
            return;
        }
        let language = match &self.state.source {
            Some(Source::File(name)) => Language::of(Path::new(name)),
            _ => None,
        };
        let language = language.unwrap_or_else(|| Language::guess(&text));
        self.renderer.load(text.clone(), language);
        self.text = text;
        self.stale = true;
    }

    /// The area of the picture.
    fn area(&self, columns: u16, rows: u16) -> Rect {
        Rect::new(0, 0, columns, rows.saturating_sub(BELOW))
    }

    /// The size of the picture in pixels: that of the pane, or less.
    fn size(&self) -> Option<(u32, u32)> {
        let room = self.room.get()?;
        let area = self.area(room.columns, room.rows);
        let width = f32::from(area.width) * f32::from(room.cell_width);
        let height = f32::from(area.height) * f32::from(room.cell_height);
        if width < 1.0 || height < 1.0 {
            return None;
        }
        let scale = (self.state.pixels / (width * height)).sqrt().min(1.0);
        let pixels = |x: f32| (x * scale).round().max(1.0) as u32;
        Some((pixels(width), pixels(height)))
    }

    /// Takes finished pictures and messages. Returns whether there were any.
    fn collect(&mut self) -> bool {
        let mut any = false;
        while let Some(answer) = self.renderer.take() {
            any = true;
            match answer {
                Answer::Loaded(gpu) => {
                    self.gpu = Some(gpu);
                    self.problem = None;
                    self.stale = true;
                }
                Answer::Problem(problem) => self.problem = Some(problem),
                Answer::Frame(frame) if frame.rgb.is_empty() => {}
                Answer::Frame(frame) => {
                    self.frame = Some(frame);
                    self.times.push_back(Instant::now());
                }
            }
        }
        while self
            .times
            .front()
            .is_some_and(|t| t.elapsed() > Duration::from_secs(1))
        {
            self.times.pop_front();
        }
        any
    }

    /// Orders the next picture if it is time for it.
    fn order(&mut self) {
        let now = Instant::now();
        let moves = !self.paused && self.shown && self.gpu.is_some();
        if self.renderer.is_busy() || !(moves && now >= self.due || self.stale) {
            return;
        }
        let Some(size) = self.size() else { return };
        if self.paused {
            self.scene.delta = 0.0;
        } else {
            // After a pause, the time goes on from where it was.
            let passed = now.duration_since(self.last).as_secs_f32().min(0.25);
            self.scene.delta = passed;
            self.scene.time += passed;
        }
        self.last = now;
        self.renderer.draw(self.scene, size);
        self.scene.frame += u32::from(!self.paused);
        self.stale = false;
        let step = Duration::from_secs_f32(1.0 / self.state.fps);
        self.due = (self.due + step).max(now);
    }

    fn act(&mut self, action: Action) -> bool {
        if action == Action::Open
            && let Some(i) = self.list.selected()
        {
            self.choosing = false;
            self.choose(i);
        }
        action != Action::None
    }

    fn step(&mut self, by: isize) {
        let now = match &self.state.source {
            Some(Source::File(name)) => self.index(name).unwrap_or(0),
            _ => 0,
        };
        let count = self.list.len() as isize;
        self.choose((now as isize + by).rem_euclid(count.max(1)) as usize);
    }

    fn change_size(&mut self, by: f32) {
        self.state.pixels = (self.state.pixels * by).clamp(FEWEST, MOST);
        self.stale = true;
    }

    fn key(&mut self, key: &Key) -> bool {
        if !key.is_down() {
            return false;
        }
        self.message = None;
        let name = key.name();
        if self.choosing {
            if name == "escape" && self.list.search().is_empty() {
                self.choosing = false;
                return true;
            }
            let action = self.list.key(key);
            return self.act(action);
        }
        match name.as_str() {
            " " => {
                self.paused = !self.paused;
                self.last = Instant::now();
            }
            "r" => self.restart(),
            "n" => self.step(1),
            "b" => self.step(-1),
            "/" | "enter" => {
                self.list.set_search("");
                if let Some(Source::File(name)) = &self.state.source
                    && let Some(i) = self.index(name)
                {
                    self.list.select(i);
                }
                self.choosing = true;
            }
            "+" => self.change_size(2.0),
            "-" => self.change_size(0.5),
            _ => return false,
        }
        true
    }

    fn mouse(&mut self, mouse: Mouse) -> bool {
        if self.choosing {
            let action = self.list.mouse(mouse);
            return self.act(action);
        }
        let (Some(room), Some(size)) = (self.room.get(), self.size()) else {
            return false;
        };
        let area = self.area(room.columns, room.rows);
        let place = |cell: u16, cells: u16, pixels: u32| {
            (f32::from(cell) + 0.5) / f32::from(cells.max(1)) * pixels as f32
        };
        let at = [
            place(mouse.column, area.width, size.0),
            place(mouse.row, area.height, size.1),
        ];
        let scene = &mut self.scene;
        scene.mouse = at;
        match mouse.what {
            Click::Left => (scene.pressed, scene.click, scene.drag) = (true, at, at),
            Click::Release => scene.pressed = false,
            Click::Move if scene.pressed => scene.drag = at,
            _ => {}
        }
        // Without this, a paused shader would not follow the pointer.
        self.stale |= self.paused;
        false
    }

    fn name(&self) -> &str {
        match &self.state.source {
            Some(Source::File(name)) => name,
            Some(Source::Text(_)) => "from a script",
            None => "",
        }
    }

    fn foot(&self) -> String {
        if let Some(text) = &self.message {
            return text.clone();
        }
        let (width, height) = self.size().unwrap_or_default();
        let speed = if self.paused {
            "paused".into()
        } else {
            format!("{} fps", self.times.len())
        };
        format!(
            "{}   {width}x{height}   {speed}   space: pause   r: restart   n b: next, back   /: list   - +: pixels",
            self.name()
        )
    }

    fn status(&self) -> Value {
        let problem = self.problem.as_ref();
        json!({
            "source": self.state.source,
            "path": self.file(),
            "problem": problem.map(|p| json!({"line": p.line, "text": p.text})),
            "gpu": self.gpu,
            "size": self.frame.as_ref().map(|f| [f.width, f.height]),
            "milliseconds": self.frame.as_ref().map(|f| f.took.as_micros() as f64 / 1000.0),
            "fps": self.times.len(),
            "time": self.scene.time,
            "frames": self.scene.frame,
            "paused": self.paused,
        })
    }

    fn shot(&self, path: &str) -> Result<Value, Error> {
        let frame = self.frame.as_ref();
        let frame = frame.ok_or_else(|| Error::bad_request("there is no picture yet"))?;
        let path = expand(path);
        let file = File::create(&path).map_err(Error::bad_request)?;
        let mut png = png::Encoder::new(BufWriter::new(file), frame.width, frame.height);
        png.set_color(png::ColorType::Rgb);
        let written = png
            .write_header()
            .and_then(|mut w| w.write_image_data(&frame.rgb));
        written.map_err(Error::bad_request)?;
        Ok(json!({"path": path, "width": frame.width, "height": frame.height}))
    }
}

/// Breaks a text into lines of at most this many letters.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let last = lines.len() - 1;
        let len = lines[last].chars().count();
        if len > 0 && len + 1 + word.chars().count() > width {
            lines.push(word.into());
        } else {
            if len > 0 {
                lines[last].push(' ');
            }
            lines[last].push_str(word);
        }
    }
    lines
}

impl Block for ShaderBlock {
    type Options = Options;
    type State = State;

    fn spec() -> Spec {
        let string = |text: &str| json!({"type": "string", "description": text});
        Spec::new(
            "demo.rust.shader",
            "Shader",
            "Shows a shader, and draws it again whenever its file is saved.",
        )
        .options(json!({
            "path": string("A .wgsl or .glsl file, or a folder with several. Without it, there are some examples."),
            "fps": {"type": "number", "description": "Pictures per second, at most 60. The default is 30."},
        }))
        .mouse_movement()
        .method(Method::new("open", "Open another file or folder.").args(json!({
            "path": string("A .wgsl or .glsl file, or a folder with several."),
        })))
        .method(
            Method::new("set", "Show this shader. The problem in the status is empty if it is correct.")
                .args(json!({
                    "source": string("WGSL with fn color(at: vec2f) -> vec3f, which can use scene.size, scene.time and scene.mouse. Or GLSL with mainImage, as on Shadertoy."),
                })),
        )
        .method(Method::new("pause", "Pause or go on.").args(json!({"paused": {"type": "boolean"}})))
        .method(
            Method::new("shot", "Save the picture as a PNG file.")
                .args(json!({"path": string("Where to save it.")}))
                .returns_anything(),
        )
        .method(
            Method::new("status", "Get the problem with the shader, if any, and its speed.")
                .returns_anything(),
        )
    }

    fn new(options: Options, saved: Option<State>, cx: &mut Cx<'_>) -> Result<Self, Error> {
        let state = saved.unwrap_or_else(|| State {
            path: options.path,
            source: None,
            pixels: PIXELS,
            fps: options.fps.unwrap_or(30.0).clamp(1.0, 60.0),
        });
        let now = Instant::now();
        let mut block = Self {
            state: state.clone(),
            dir: None,
            list: List::default(),
            choosing: false,
            renderer: Renderer::new(),
            text: String::new(),
            looked: now,
            changed: None,
            problem: None,
            gpu: None,
            frame: None,
            scene: Scene::default(),
            paused: false,
            shown: true,
            stale: true,
            due: now,
            last: now,
            times: VecDeque::new(),
            message: None,
            room: Cell::new(None),
        };
        if let Err(e) = block.open(state.path.as_deref()) {
            block.problem = Some(e.into());
        }
        // The shader that was shown before a restart.
        match state.source {
            Some(Source::File(name)) => {
                if let Some(i) = block.index(&name) {
                    block.choose(i);
                }
            }
            Some(text) => {
                block.state.source = Some(text);
                block.read(true);
            }
            None => {}
        }
        cx.wake_in(SOON);
        Ok(block)
    }

    fn state(&self) -> State {
        self.state.clone()
    }

    fn call(&mut self, method: &str, args: Value, cx: &mut Cx<'_>) -> Result<Value, Error> {
        match method {
            "open" => {
                let Open { path } = serde_json::from_value(args).map_err(Error::bad_request)?;
                self.open(Some(&path)).map_err(Error::bad_request)?;
            }
            "set" => {
                let Set { source } = serde_json::from_value(args).map_err(Error::bad_request)?;
                // Tells about mistakes at once, without waiting for the GPU.
                rex_gpu::check(&source, Language::guess(&source))
                    .map_err(|p| Error::bad_request(p.to_string()))?;
                self.state.source = Some(Source::Text(source));
                self.restart();
                self.read(true);
            }
            "pause" => {
                let Pause { paused } = serde_json::from_value(args).map_err(Error::bad_request)?;
                (self.paused, self.last) = (paused, Instant::now());
            }
            "shot" => {
                let Shot { path } = serde_json::from_value(args).map_err(Error::bad_request)?;
                return self.shot(&path);
            }
            "status" => return Ok(self.status()),
            _ => return Err(Error::method_not_found(method)),
        }
        cx.redraw();
        cx.wake_in(SOON);
        Ok(json!({}))
    }

    fn event(&mut self, event: Event, cx: &mut Cx<'_>) {
        let changed = match event {
            Event::Key(key) => self.key(&key),
            Event::Mouse(mouse) => self.mouse(mouse),
            Event::Paste(text) if self.choosing => {
                self.list.paste(&text);
                true
            }
            Event::Shown(shown) => {
                (self.shown, self.last) = (shown, Instant::now());
                shown
            }
            _ => false,
        };
        if changed {
            cx.redraw();
        }
        if changed || self.stale {
            cx.wake_in(SOON);
        }
    }

    fn wake(&mut self, cx: &mut Cx<'_>) {
        let changed = self.collect();
        self.read(false);
        self.order();
        if changed && self.shown {
            cx.redraw();
        }
        let loading = self.gpu.is_none() && self.problem.is_none();
        cx.wake_in(if self.renderer.is_busy() || loading {
            SOON
        } else if self.paused || !self.shown || self.problem.is_some() {
            SELDOM
        } else {
            let wait = self.due.saturating_duration_since(Instant::now());
            wait.clamp(Duration::from_millis(1), SELDOM)
        });
    }

    fn draw(&self, buffer: &mut Buffer) {
        let screen = buffer.area;
        if screen.height < 2 || screen.width < 10 {
            return;
        }
        let width = usize::from(screen.width - 2);
        let foot = screen.height - 1;
        if self.choosing {
            let search = match self.list.search() {
                "" => "Search: _ type part of a name".to_owned(),
                text => format!("Search: {text}_"),
            };
            buffer.set_stringn(1, 0, search, width, Style::new().fg(Color::Cyan));
            let area = Rect::new(0, 1, screen.width, foot.saturating_sub(1));
            self.list.draw(buffer, area);
            let hints = "enter or second click: show   esc: back";
            buffer.set_stringn(1, foot, hints, width, Style::new().dim());
            return;
        }
        buffer.set_stringn(1, foot, self.foot(), width, Style::new().dim());
        if let Some(problem) = &self.problem {
            let style = Style::new().fg(Color::White).bg(Color::Red);
            let mut lines = wrap(&problem.to_string(), width);
            lines.truncate(usize::from(foot));
            let top = foot - lines.len() as u16;
            for (line, y) in lines.iter().zip(top..) {
                let line = format!(" {line:width$} ");
                buffer.set_stringn(0, y, line, width + 2, style);
            }
        } else if self.room.get().is_some_and(|r| r.cell_width == 0) {
            let text = "This terminal cannot show pictures.";
            buffer.set_stringn(1, 0, text, width, Style::new());
        }
    }

    fn picture(&self, room: Room) -> Option<Picture> {
        self.room.set(Some(room));
        if self.choosing {
            return None;
        }
        let frame = self.frame.as_ref()?;
        let area = self.area(room.columns, room.rows);
        let mut picture = Picture::new(area, 0, 0);
        (picture.width, picture.height) = (frame.width, frame.height);
        picture.rgb.clone_from(&frame.rgb);
        Some(picture)
    }
}
