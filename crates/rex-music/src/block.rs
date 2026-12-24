use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rex_audio::{EXTENSIONS, Now, Player, Sound};
use rex_block::files::{self, expand, shorten};
use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Color, Style};
use rex_block::ratatui::text::Span;
use rex_block::serde_json::{self, Value, json};
use rex_block::{Block, Click, Cx, Error, Event, Job, Key, Method, Mouse, Picture, Room, Spec};
use rex_draw::Theme;
use rex_widgets::{Action, List};
use serde::{Deserialize, Serialize};

use crate::order::{Order, Repeat};
use crate::spectrum::Spectrum;

/// How often to draw while music plays, and how often to look otherwise.
const FRAME: Duration = Duration::from_millis(33);
const SELDOM: Duration = Duration::from_millis(250);
/// The rows above the spectrum: title, artist and time.
const ABOVE: u16 = 3;
/// Going back starts the current file again if more than this was heard, in seconds.
const AGAIN: f64 = 3.0;
/// How many of the following files the player knows.
const COMING: isize = 20;
/// The seconds that an arrow key moves by.
const JUMP: f64 = 5.0;
/// How long a message replaces the key hints.
const MESSAGE: Duration = Duration::from_secs(3);

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    path: Option<String>,
    play: bool,
    shuffle: bool,
    output: Option<String>,
    mute: bool,
    theme: Theme,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct State {
    /// The folder or file that was opened.
    root: String,
    /// The current file, and where to go on after a restart, in seconds.
    current: Option<PathBuf>,
    at: f64,
    shuffle: bool,
    repeat: Repeat,
    #[serde(flatten)]
    sound: Sound,
    theme: Theme,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Play {
    name: Option<String>,
    at: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    path: String,
    #[serde(default)]
    play: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pause {
    paused: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Seek {
    seconds: f64,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    volume: Option<u8>,
    muted: Option<bool>,
    shuffle: Option<bool>,
    repeat: Option<Repeat>,
}

pub struct Music {
    state: State,
    player: Player,
    now: Now,
    /// The folder that the names in the list are relative to.
    dir: PathBuf,
    list: List,
    order: Order,
    /// The index of the current file in the list.
    current: Option<usize>,
    finding: Option<Job<(PathBuf, Vec<String>)>>,
    /// Start playing as soon as the files are found.
    eager: bool,
    searching: bool,
    spectrum: Spectrum,
    heard: Instant,
    shown: bool,
    /// The music was playing when the pane was closed.
    interrupted: bool,
    message: Option<(String, Instant)>,
    size: Cell<Rect>,
}

fn is_music(path: &Path) -> bool {
    let extension = path.extension().and_then(|e| e.to_str());
    extension.is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Minutes and seconds, and hours if there are any.
fn time(seconds: f64) -> String {
    let all = seconds.max(0.0) as u64;
    let (hours, minutes, seconds) = (all / 3600, all / 60 % 60, all % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

impl Music {
    /// Looks for the files in the folder. A single file also brings its neighbors.
    fn find(&mut self) {
        let root = expand(&self.state.root);
        self.list = List::default();
        self.order = Order::default();
        self.current = None;
        self.finding = Some(Job::new(move || {
            let dir = if root.is_file() {
                root.parent().unwrap_or(&root).to_owned()
            } else {
                root
            };
            let names = files::find(&dir, is_music)?;
            Ok((dir, names))
        }));
    }

    fn found(&mut self) -> bool {
        let Some(result) = self.finding.as_ref().and_then(Job::poll) else {
            return false;
        };
        self.finding = None;
        match result {
            Err(e) => self.say(e),
            Ok((dir, names)) => {
                self.dir = dir;
                self.list = List::new(names);
                let root = expand(&self.state.root);
                let wanted = self.state.current.clone();
                let wanted = wanted.or_else(|| root.is_file().then_some(root));
                self.current = wanted.and_then(|w| self.index(&w));
                self.arrange();
                if let Some(i) = self.current.or_else(|| self.order.first()) {
                    self.list.select(i);
                    if self.eager || self.state.current.is_some() {
                        self.open(i, self.state.at, self.eager);
                    }
                }
            }
        }
        self.eager = false;
        true
    }

    fn index(&self, path: &Path) -> Option<usize> {
        let name = path.strip_prefix(&self.dir).ok()?.to_str()?;
        (0..self.list.len()).find(|i| self.list.name(*i) == name)
    }

    fn path(&self, index: usize) -> PathBuf {
        self.dir.join(self.list.name(index))
    }

    /// Makes a new order that goes on from the current file.
    fn arrange(&mut self) {
        self.order = Order::new(self.list.len(), self.state.shuffle, self.current);
    }

    fn open(&mut self, index: usize, at: f64, playing: bool) {
        let path = self.path(index);
        self.player.open(&path, at, playing);
        (self.state.current, self.state.at) = (Some(path), at);
        self.current = Some(index);
        self.list.select(index);
        self.plan();
    }

    /// Tells the player how to go on, so that there is no gap.
    fn plan(&self) {
        let around = self.state.repeat == Repeat::All;
        let one = self.state.repeat == Repeat::One;
        let next = self.current.into_iter().flat_map(|i| {
            (1..=COMING).map_while(move |by| {
                if one {
                    Some(i)
                } else {
                    self.order.step(i, by, around)
                }
            })
        });
        self.player.set_next(next.map(|i| self.path(i)));
    }

    /// Goes to the next or previous file.
    fn step(&mut self, by: isize) {
        let start = self.now.at > AGAIN && by < 0;
        let next = match self.current {
            Some(i) if start => Some(i),
            Some(i) => self.order.step(i, by, true),
            None => self.order.first(),
        };
        if let Some(i) = next {
            let playing = self.now.playing || self.now.ended || self.current.is_none();
            self.open(i, 0.0, playing);
        }
    }

    fn toggle(&mut self) {
        if self.current.is_some() {
            self.player.play(!self.now.playing);
        } else if let Some(i) = self.list.selected() {
            self.open(i, 0.0, true);
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), Instant::now()));
    }

    /// Takes over what the player reports. Returns whether the file changed.
    fn look(&mut self) -> bool {
        let now = self.player.now();
        let changed = now.number != self.now.number || now.path != self.now.path;
        if changed && let Some((path, why)) = &now.skipped {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            self.say(format!("Skipped {name}: {why}"));
        }
        if changed && let Some(path) = &now.path {
            // The player may have gone on by itself.
            let index = self.index(path);
            if index != self.current && index.is_some() {
                // Follow the music, unless the user is looking at something else.
                if self.list.selected() == self.current && !self.searching {
                    index.inspect(|i| self.list.select(*i));
                }
                self.current = index;
            }
            self.state.current = Some(path.clone());
            self.plan();
        }
        self.now = now;
        if self.now.path.is_some() {
            // Rounded, because the state is saved whenever it changes.
            self.state.at = (self.now.at / 10.0).floor() * 10.0;
        }
        changed
    }

    fn key(&mut self, key: &Key) -> bool {
        if !key.is_down() {
            return false;
        }
        let name = key.name();
        if self.searching {
            if name == "escape" && self.list.search().is_empty() {
                self.searching = false;
                return true;
            }
            let action = self.list.key(key);
            if action == Action::Open {
                self.searching = false;
            }
            return self.act(action);
        }
        match name.as_str() {
            " " => self.toggle(),
            "/" => self.searching = true,
            "n" => self.step(1),
            "b" => self.step(-1),
            "arrow_left" => self.player.seek((self.now.at - JUMP).max(0.0)),
            "arrow_right" => self.player.seek(self.now.at + JUMP),
            "+" => self.volume(|s| s.change_volume(5)),
            "-" => self.volume(|s| s.change_volume(-5)),
            "m" => self.volume(|s| s.muted = !s.muted),
            "s" => {
                self.state.shuffle = !self.state.shuffle;
                self.arrange();
                self.plan();
            }
            "r" => {
                self.state.repeat = self.state.repeat.next();
                self.plan();
            }
            "o" => self.next_output(),
            "f5" => self.find(),
            "arrow_up" | "arrow_down" | "page_up" | "page_down" | "home" | "end" | "enter"
            | "escape" => {
                let action = self.list.key(key);
                return self.act(action);
            }
            _ => return false,
        }
        true
    }

    fn act(&mut self, action: Action) -> bool {
        if action == Action::Open
            && let Some(i) = self.list.selected()
        {
            self.open(i, 0.0, true);
        }
        action != Action::None
    }

    fn volume(&mut self, change: impl FnOnce(&mut Sound)) {
        change(&mut self.state.sound);
        self.player.set_sound(self.state.sound.clone());
    }

    fn next_output(&mut self) {
        let all = rex_audio::devices();
        let at = all.iter().position(|d| Some(d) == self.now.device.as_ref());
        let next = at.map_or(0, |i| i + 1) % all.len().max(1);
        let name = all.get(next).cloned();
        self.say(match &name {
            Some(name) => format!("Output: {name}"),
            None => "This machine has no sound output".into(),
        });
        self.state.sound.output.clone_from(&name);
        self.player.set_output(name);
    }

    fn mouse(&mut self, mouse: Mouse) -> bool {
        let bar = self.bar();
        if mouse.row == bar.y && (bar.x..bar.right()).contains(&mouse.column) {
            if mouse.what != Click::Left {
                return false;
            }
            if let Some(length) = self.now.length {
                let part = f64::from(mouse.column - bar.x) / f64::from(bar.width.max(1));
                self.player.seek(part * length);
            }
            return true;
        }
        let list = self.areas().1;
        if mouse.what == Click::Left && mouse.row < list.y {
            if mouse.row < ABOVE && self.current.is_some() {
                self.toggle();
            }
            return true;
        }
        let action = self.list.mouse(mouse);
        self.act(action)
    }

    /// The areas of the spectrum and the list.
    fn areas(&self) -> (Rect, Rect) {
        let area = self.size.get();
        let left = area.height.saturating_sub(ABOVE + 2);
        let spectrum = if left < 8 { 0 } else { (left / 2).min(10) };
        (
            Rect::new(0, ABOVE, area.width, spectrum),
            Rect::new(
                1,
                ABOVE + spectrum + 1,
                area.width.saturating_sub(1),
                left - spectrum,
            ),
        )
    }

    /// The bar that shows the position in the file.
    fn bar(&self) -> Rect {
        let area = self.size.get();
        let label = self.times().0.len() as u16;
        let total = self.times().1.len() as u16;
        let width = area.width.saturating_sub(label + total + 4);
        Rect::new(label + 2, ABOVE - 1, width, 1)
    }

    fn times(&self) -> (String, String) {
        let length = self.now.length.map(time).unwrap_or_default();
        // Both have the same width, so that the bar does not move.
        (format!("{:>1$}", time(self.now.at), length.len()), length)
    }

    fn title(&self) -> (String, String) {
        let name = |i: usize| {
            let path = self.path(i);
            path.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let tags = &self.now.tags;
        let Some(i) = self.current else {
            let count = match (&self.finding, self.list.len()) {
                (Some(_), _) => "Looking for music ...".into(),
                (None, 0) => "No music files here".into(),
                (None, n) => format!("{n} files"),
            };
            return (count, shorten(&self.state.root));
        };
        let title = if tags.title.is_empty() {
            name(i)
        } else {
            tags.title.clone()
        };
        let from = [&tags.artist, &tags.album];
        let from: Vec<_> = from.into_iter().filter(|t| !t.is_empty()).collect();
        let from = from.iter().map(|t| t.as_str()).collect::<Vec<_>>();
        (title, from.join("  -  "))
    }

    fn modes(&self) -> String {
        let sound = &self.state.sound;
        let mut parts = Vec::new();
        if self.state.shuffle {
            parts.push("shuffle".into());
        }
        match self.state.repeat {
            Repeat::Off => {}
            Repeat::All => parts.push("repeat all".into()),
            Repeat::One => parts.push("repeat one".into()),
        }
        parts.push(if sound.muted {
            "muted".into()
        } else {
            format!("volume {}", sound.volume)
        });
        parts.join("   ")
    }

    fn status(&self) -> Value {
        let current = self.current.map(|i| self.list.name(i));
        json!({
            "folder": self.dir,
            "files": self.list.len(),
            "current": current,
            "tags": self.now.tags.to_json(),
            "at": (self.now.at * 10.0).round() / 10.0,
            "length": self.now.length,
            "playing": self.now.playing,
            "ended": self.now.ended,
            "shuffle": self.state.shuffle,
            "repeat": self.state.repeat,
            "volume": self.state.sound.volume,
            "muted": self.state.sound.muted,
            "device": self.now.device,
            "gaps": self.now.gaps,
            "level": (self.spectrum.loudest() * 100.0).round() / 100.0,
            "error": self.now.error,
        })
    }

    /// Puts two texts on one row, the second one at the right edge if there is room.
    fn sides(&self, buffer: &mut Buffer, y: u16, left: (&str, Style), right: (&str, Style)) {
        let width = self.size.get().width.saturating_sub(2);
        let end = Span::raw(right.0).width() as u16;
        let room = if end + 12 < width {
            buffer.set_string(1 + width - end, y, right.0, right.1);
            width - end - 2
        } else {
            width
        };
        buffer.set_stringn(1, y, left.0, room.into(), left.1);
    }
}

impl Block for Music {
    type Options = Options;
    type State = State;

    fn spec() -> Spec {
        let string = |text: &str| json!({"type": "string", "description": text});
        let boolean = |text: &str| json!({"type": "boolean", "description": text});
        let maybe = |kind: &str, text: &str| json!({"type": [kind, "null"], "description": text});
        Spec::new("demo.rust.music", "Music", "Plays the music files in a folder.")
            .options(json!({
                "path": string("A folder with music, or a single file. Defaults to ~/Music."),
                "play": boolean("Start playing at once."),
                "shuffle": boolean("Play in random order."),
                "output": string("The name of the output device. The default is that of the system."),
                "mute": boolean("Never make any sound, for tests."),
                "theme": {"type": "string", "enum": ["dark", "light"], "description": "The colors of the spectrum. Defaults to dark."},
            }))
            .mouse()
            .closing()
            .method(Method::new("open", "Open another folder or file.").args(json!({
                "path": string("A folder with music, or a single file."),
                "play": boolean("Start playing at once."),
            })))
            .method(Method::new("play", "Play a file, or go on after a pause.").args(json!({
                "name": maybe("string", "Words from the name of a file in the folder. The first match is played."),
                "at": maybe("number", "Where to start, in seconds."),
            })))
            .method(Method::new("pause", "Pause or go on.").args(json!({"paused": {"type": "boolean"}})))
            .method(Method::new("next", "Play the next file."))
            .method(Method::new("previous", "Play the previous file."))
            .method(
                Method::new("seek", "Go to another place in the file.")
                    .args(json!({"seconds": {"type": "number"}})),
            )
            .method(Method::new("set", "Change the settings.").args(json!({
                "volume": maybe("integer", "From 0 to 100."),
                "muted": maybe("boolean", "Turn off the sound."),
                "shuffle": maybe("boolean", "Play in random order."),
                "repeat": {"enum": ["off", "all", "one", null]},
            })))
            .method(
                Method::new("status", "Get what is playing, and the settings.").returns_anything(),
            )
    }

    fn new(options: Options, saved: Option<State>, cx: &mut Cx<'_>) -> Result<Self, Error> {
        // After a restart of Rex the music waits for the user.
        let eager = options.play && saved.is_none();
        let state = saved.unwrap_or(State {
            root: options.path.unwrap_or_else(|| "~/Music".into()),
            current: None,
            at: 0.0,
            shuffle: options.shuffle,
            repeat: Repeat::Off,
            sound: Sound {
                output: options.output,
                ..Sound::default()
            },
            theme: options.theme,
        });
        let mut music = Self {
            player: Player::new(state.sound.clone(), options.mute),
            state,
            now: Now::default(),
            dir: PathBuf::new(),
            list: List::default(),
            order: Order::default(),
            current: None,
            finding: None,
            eager,
            searching: false,
            spectrum: Spectrum::default(),
            heard: Instant::now(),
            shown: true,
            interrupted: false,
            message: None,
            size: Cell::new(Rect::ZERO),
        };
        music.find();
        cx.wake_in(FRAME);
        Ok(music)
    }

    fn state(&self) -> State {
        self.state.clone()
    }

    fn call(&mut self, method: &str, args: Value, cx: &mut Cx<'_>) -> Result<Value, Error> {
        let playing = self.now.playing;
        if self.look() || playing != self.now.playing {
            cx.redraw();
        }
        match method {
            "open" => {
                let Open { path, play } =
                    serde_json::from_value(args).map_err(Error::bad_request)?;
                (self.state.root, self.eager) = (path, play);
                (self.state.current, self.state.at) = (None, 0.0);
                self.player.play(false);
                self.find();
            }
            "play" => {
                let Play { name, at } = serde_json::from_value(args).map_err(Error::bad_request)?;
                match name {
                    Some(name) => {
                        let found = self.list.matches(&name).first().copied();
                        let found = found.ok_or_else(|| {
                            Error::not_found(format!("no file with {name:?} in its name"))
                        })?;
                        self.open(found, at.unwrap_or(0.0), true);
                    }
                    None if self.current.is_some() => {
                        at.inspect(|at| self.player.seek(*at));
                        self.player.play(true);
                    }
                    None => {
                        let first = self.order.first();
                        let first = first.ok_or_else(|| Error::not_found("no music files"))?;
                        self.open(first, at.unwrap_or(0.0), true);
                    }
                }
            }
            "pause" => {
                let Pause { paused } = serde_json::from_value(args).map_err(Error::bad_request)?;
                self.player.play(!paused);
            }
            "next" => self.step(1),
            "previous" => self.step(-1),
            "seek" => {
                let Seek { seconds } = serde_json::from_value(args).map_err(Error::bad_request)?;
                self.player.seek(seconds);
            }
            "set" => {
                let new: Settings = serde_json::from_value(args).map_err(Error::bad_request)?;
                self.volume(|sound| {
                    sound.volume = new.volume.unwrap_or(sound.volume).min(100);
                    sound.muted = new.muted.unwrap_or(sound.muted);
                });
                if let Some(shuffle) = new.shuffle {
                    self.state.shuffle = shuffle;
                    self.arrange();
                }
                self.state.repeat = new.repeat.unwrap_or(self.state.repeat);
                self.plan();
            }
            "status" => return Ok(self.status()),
            _ => return Err(Error::method_not_found(method)),
        }
        cx.redraw();
        cx.wake_in(Duration::ZERO);
        Ok(json!({}))
    }

    fn event(&mut self, event: Event, cx: &mut Cx<'_>) {
        let changed = match event {
            Event::Key(key) => self.key(&key),
            Event::Mouse(mouse) => self.mouse(mouse),
            Event::Paste(text) if self.searching => {
                self.list.paste(&text);
                true
            }
            Event::Shown(shown) => {
                self.shown = shown;
                shown
            }
            Event::Closed(closed) => {
                if closed {
                    self.interrupted = self.now.playing;
                    self.player.play(false);
                } else if std::mem::take(&mut self.interrupted) {
                    self.player.play(true);
                }
                true
            }
            _ => false,
        };
        if changed {
            cx.redraw();
            cx.wake_in(Duration::ZERO);
        }
    }

    fn wake(&mut self, cx: &mut Cx<'_>) {
        let before = (self.now.playing, self.now.at as u64, self.message.is_some());
        let found = self.found();
        let mut changed = self.look() || found;
        self.message.take_if(|m| m.1.elapsed() > MESSAGE);
        changed |= before != (self.now.playing, self.now.at as u64, self.message.is_some());
        let lively = self.now.playing || !self.spectrum.is_quiet();
        if lively && self.shown {
            let seconds = self.heard.elapsed().as_secs_f32().min(0.2);
            let (samples, rate) = if self.now.playing {
                self.player.heard()
            } else {
                (Vec::new(), 1.0)
            };
            self.spectrum.hear(&samples, rate, seconds);
            changed = true;
        }
        self.heard = Instant::now();
        if changed && self.shown {
            cx.redraw();
        }
        let soon = lively && self.shown || self.finding.is_some();
        cx.wake_in(if soon { FRAME } else { SELDOM });
    }

    fn draw(&self, buffer: &mut Buffer) {
        let area = buffer.area;
        self.size.set(area);
        if area.height < ABOVE + 3 || area.width < 20 {
            return;
        }
        let dim = Style::new().dim();
        let (title, from) = self.title();
        let place = self
            .current
            .map(|i| format!("{} of {}", i + 1, self.list.len()));
        let bold = Style::new().bold();
        self.sides(buffer, 0, (&title, bold), (&place.unwrap_or_default(), dim));
        self.sides(buffer, 1, (&from, dim), (&self.modes(), dim));
        if self.current.is_some() {
            let (at, length) = self.times();
            let bar = self.bar();
            buffer.set_string(1, bar.y, &at, dim);
            buffer.set_string(bar.right() + 1, bar.y, &length, dim);
            let part = self.now.length.map_or(0.0, |l| self.now.at / l);
            let done = (part.clamp(0.0, 1.0) * f64::from(bar.width)).round() as usize;
            let left = usize::from(bar.width) - done;
            buffer.set_string(bar.x, bar.y, "━".repeat(done), Style::new().blue());
            let x = bar.x + done as u16;
            buffer.set_string(x, bar.y, "─".repeat(left), dim);
        }
        let (spectrum, list) = self.areas();
        self.spectrum.draw(buffer, spectrum);
        let search = self.list.search();
        let line = match (self.searching, search) {
            (true, "") => "Search: _ type part of a name".to_owned(),
            (true, text) => format!("Search: {text}_   {} found", self.list.found().len()),
            (false, "") => String::new(),
            (false, text) => format!("Search: {text}   {} found", self.list.found().len()),
        };
        let cyan = Style::new().fg(Color::Cyan);
        let width = usize::from(area.width - 2);
        buffer.set_stringn(1, list.y - 1, line, width, cyan);
        self.list.draw(buffer, list);
        if let Some(i) = self.current {
            // Marks the current file in front of its name.
            let row = (list.y..list.bottom()).find(|y| self.list.at_row(*y) == Some(i));
            if let Some(row) = row {
                let mark = if self.now.playing { "▶" } else { "‖" };
                buffer.set_string(0, row, mark, Style::new().fg(Color::Cyan));
            }
        }
        let hints = if self.searching {
            "enter: play   esc: clear or stop searching"
        } else {
            "space: pause   enter: play   n b: next, back   ←→: seek   /: search   - + m: volume   s: shuffle   r: repeat   o: output"
        };
        let foot = match (&self.message, &self.now.error) {
            (Some((text, _)), _) => (text.as_str(), Style::new().fg(Color::Yellow)),
            (None, Some(e)) => (e.as_str(), Style::new().fg(Color::Red)),
            _ => (hints, dim),
        };
        buffer.set_stringn(1, area.height - 1, foot.0, width, foot.1);
    }

    fn picture(&self, room: Room) -> Option<Picture> {
        let (spectrum, _) = self.areas();
        self.spectrum.picture(spectrum, room, self.state.theme)
    }
}
