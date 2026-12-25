//! The emulator block: the game list and the running game.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, io};

use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::Stylize;
use rex_block::ratatui::text::Line;
use rex_block::ratatui::widgets::Widget;
use rex_block::serde_json::{self, Value, json};
use rex_block::{Block, Cx, Error, Event, Key, Method, Picture, Plugin, Room, Spec};
use rex_game::pads::{self as buttons, names_of};
use rex_game::view::{self, View};
use rex_game::{Controllers, Held, Pace, Sound, Speaker};
use rex_state as states;
use rex_widgets::{Action, List};
use serde::{Deserialize, Serialize};

use crate::library::{self, Game};
use crate::pads;
use crate::rewind::{self, Rewind};
use crate::{Console, Screen};

/// The number of recent keys reported by the `status` method.
const KEYS: usize = 16;
/// The maximum number of frames per scripted step.
const MOST: u32 = 3600;
/// The number of header lines above the game list.
const ABOVE: u16 = 3;
/// The button that rewinds, next to those of the console.
const BACK: u32 = 1 << 31;
const SAVE_EVERY: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    #[serde(default = "roms")]
    roms: String,
    /// The initial output device, until the user switches to another one.
    output: Option<String>,
    /// Plays at volume 0, for tests.
    #[serde(default)]
    mute: bool,
}

fn roms() -> String {
    "~/roms".into()
}

#[derive(Clone, Serialize, Deserialize)]
struct State {
    game: Option<PathBuf>,
    view: View,
    #[serde(flatten)]
    sound: Sound,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Play {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    buttons: Vec<String>,
    #[serde(default = "ten")]
    frames: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Steps {
    #[serde(default)]
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pause {
    paused: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Back {
    seconds: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shot {
    path: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Memory {
    from: usize,
    #[serde(default = "one")]
    count: usize,
}

fn one() -> usize {
    1
}

fn ten() -> u32 {
    10
}

/// What the last save or load has replaced.
enum Undo {
    /// The file as it was, if there was one.
    Save(Option<Vec<u8>>),
    /// The game as it was.
    Load(Vec<u8>),
}

struct Running<C> {
    console: C,
    /// The game's own file, which tells the states of different games apart.
    rom: Vec<u8>,
    undo: Option<Undo>,
    rewind: Rewind,
    /// Whether the last frame went back in time.
    back: bool,
    name: String,
    save: PathBuf,
    saved: Vec<u8>,
    save_at: Instant,
    paused: bool,
    pace: Pace,
    /// Frames since the game started.
    total: u64,
}

struct Emulator<C: Console> {
    dir: PathBuf,
    state: State,
    games: Vec<Game>,
    /// The names of `games`, in the same order.
    list: List,
    running: Option<Running<C>>,
    speaker: Speaker,
    held: Held<u32>,
    /// Queued scripted steps: the buttons to hold and the number of frames.
    pressed: VecDeque<(u32, u32)>,
    sound: Vec<[f32; 2]>,
    message: Option<String>,
    /// Opened when the pane first receives focus.
    pads: Controllers,
    /// Whether the pane has focus.
    focus: bool,
    /// The game was paused because the pane is hidden, not by the user.
    hidden: bool,
    /// Whether the pane is hidden.
    unseen: bool,
    /// Recent keys, and the buttons the console has received since the game started.
    keys: VecDeque<(Instant, String)>,
    seen: u32,
}

impl<C: Console> Running<C> {
    fn keep(&mut self) -> io::Result<()> {
        self.save_at = Instant::now() + SAVE_EVERY;
        if let Some(memory) = self.console.battery()
            && memory != self.saved
        {
            library::save(&self.save, memory)?;
            self.saved = memory.to_vec();
        }
        Ok(())
    }

    fn state_file(&self) -> PathBuf {
        library::state_file(C::INFO.folder, &self.name)
    }

    /// The game as it is now.
    fn now(&mut self) -> Result<Vec<u8>, String> {
        let state = self.console.state();
        let state = state.ok_or("this emulator cannot save states")?;
        Ok(states::save(state, &self.rom))
    }

    fn go_to(&mut self, saved: &[u8]) -> Result<(), String> {
        let state = self.console.state();
        let state = state.ok_or("this emulator cannot save states")?;
        states::load(state, &self.rom, saved).map_err(|e| e.to_string())
    }

    fn save_state(&mut self) -> Result<(), String> {
        let now = self.now()?;
        let file = self.state_file();
        let before = match fs::read(&file) {
            Ok(before) => Some(before),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            // Undo could not bring this one back.
            Err(e) => return Err(format!("cannot save the state: {e}")),
        };
        library::save(&file, &now).map_err(|e| format!("cannot save the state: {e}"))?;
        self.undo = Some(Undo::Save(before));
        Ok(())
    }

    fn load_state(&mut self) -> Result<(), String> {
        let saved = fs::read(self.state_file()).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => "no saved state yet, k saves one".into(),
            _ => format!("cannot load the state: {e}"),
        })?;
        let now = self.now()?;
        self.go_to(&saved)?;
        self.undo = Some(Undo::Load(now));
        Ok(())
    }

    /// Goes back this many states and draws the picture there. Returns how many it were.
    fn go_back(&mut self, states: usize) -> usize {
        let Some(state) = self.console.state() else {
            return 0;
        };
        let done = self.rewind.back(state, states);
        if done > 0 {
            // The states have no picture.
            self.console.frame([0; 2], &mut Vec::new());
        }
        done
    }

    /// Returns what was undone.
    fn undo(&mut self) -> Result<&'static str, String> {
        match self.undo.take() {
            None => Err("nothing to undo".into()),
            Some(Undo::Load(before)) => self.go_to(&before).map(|()| "load"),
            Some(Undo::Save(before)) => {
                let file = self.state_file();
                match before {
                    Some(before) => library::save(&file, &before),
                    None => fs::remove_file(&file),
                }
                .map_err(|e| format!("cannot undo: {e}"))?;
                Ok("save")
            }
        }
    }
}

impl<C: Console> Emulator<C> {
    fn look(&mut self) {
        match library::find(&self.dir, C::INFO.extensions) {
            Ok(games) => {
                self.message = games
                    .is_empty()
                    .then(|| format!("no games in {}", self.dir.display()));
                self.list.set_names(games.iter().map(|g| g.name.clone()));
                self.games = games;
            }
            Err(e) => self.message = Some(e),
        }
    }

    fn start(&mut self, path: &Path, cx: &mut Cx<'_>) -> Result<(), String> {
        self.leave();
        let rom = library::load(path, C::INFO.extensions)?;
        let mut console = C::load(&rom)?;
        let stem = path.file_stem().unwrap_or_default();
        let name = stem.to_string_lossy().into_owned();
        let save = library::save_file(C::INFO.folder, &name);
        if let Some(memory) = console.battery()
            && let Ok(saved) = fs::read(&save)
            && saved.len() == memory.len()
        {
            console.restore(&saved);
        }
        let now = Instant::now();
        self.running = Some(Running {
            saved: console.battery().unwrap_or_default().to_vec(),
            console,
            rom,
            undo: None,
            rewind: Rewind::default(),
            back: false,
            name,
            save,
            save_at: now + SAVE_EVERY,
            paused: false,
            pace: Pace::new(C::INFO.frames),
            total: 0,
        });
        self.seen = 0;
        self.state.game = Some(path.into());
        self.message = None;
        self.sound();
        cx.wake_in(Duration::ZERO);
        Ok(())
    }

    /// Returns to the game list.
    fn leave(&mut self) {
        self.keep();
        self.running = None;
        self.speaker.close();
        self.hidden = false;
        self.held.clear();
        self.pressed.clear();
        self.state.game = None;
    }

    fn keep(&mut self) {
        if let Some(Err(e)) = self.running.as_mut().map(Running::keep) {
            self.message = Some(format!("cannot save: {e}"));
        }
    }

    fn sound(&mut self) {
        if let Err(e) = self.speaker.open() {
            self.message = Some(e);
        }
    }

    /// A closed pane stays alive for a few minutes so the user can undo the close. The
    /// game is paused and silent during that time, and continues when the pane returns.
    fn shown(&mut self, shown: bool, cx: &mut Cx<'_>) {
        self.unseen = !shown;
        if self.running.is_none() {
            return self.pads_in_list(cx);
        }
        let Some(r) = &mut self.running else { return };
        if !shown {
            self.hidden |= !r.paused;
            r.paused = true;
            self.held.clear();
            self.speaker.close();
            self.keep();
            return;
        }
        if std::mem::take(&mut self.hidden) {
            r.paused = false;
            r.pace.resume();
            cx.wake_in(Duration::ZERO);
        }
        if !self.speaker.is_open() {
            self.sound();
        }
    }

    fn next_output(&mut self) {
        self.message = Some(match self.speaker.next_output() {
            Ok(device) => format!("sound: {device}"),
            Err(e) => e,
        });
    }

    fn begin_pads(&mut self, cx: &mut Cx<'_>) {
        if self.focus {
            self.pads.open();
        }
        self.pads_in_list(cx);
    }

    fn pads_in_list(&mut self, cx: &mut Cx<'_>) {
        if !self.focus || self.unseen || self.running.is_some() {
            return;
        }
        let known = self.pads.names();
        self.pads.look(true);
        if known != self.pads.names() {
            cx.redraw();
        }
        cx.wake_in(self.pads.wait());
        if self.pads.pressed() & (buttons::SOUTH | buttons::START) != 0 {
            self.pads.ignore_held();
            self.play(cx);
            cx.redraw();
            return;
        }
        let moves = self.pads.repeated();
        for (on, by) in [
            (buttons::UP, -1),
            (buttons::DOWN, 1),
            (buttons::LEFT | buttons::L, -10),
            (buttons::RIGHT | buttons::R, 10),
        ] {
            if moves & on != 0 && self.list.step(by) == Action::Changed {
                cx.redraw();
            }
        }
    }

    fn buttons(&mut self) -> u32 {
        let mut all = self.held.frame().fold(0, |all, b| all | b);
        if let Some((buttons, frames)) = self.pressed.front_mut() {
            all |= *buttons;
            *frames -= 1;
            if *frames == 0 {
                self.pressed.pop_front();
            }
        }
        all
    }

    fn possible(mut buttons: u32) -> u32 {
        for &both in C::INFO.never_both {
            if buttons & both == both {
                buttons &= !both;
            }
        }
        buttons
    }

    /// Validates all steps before running any of them.
    fn steps(steps: &[Step]) -> Result<Vec<(u32, u32)>, Error> {
        let bits = |step: &Step| {
            let mut all = 0;
            for name in &step.buttons {
                let button = C::INFO.buttons.iter().find(|b| b.name == name);
                all |= button
                    .ok_or_else(|| Error::bad_request(format!("unknown button {name:?}")))?
                    .bit;
            }
            Ok((all, step.frames.min(MOST)))
        };
        let all: Result<Vec<_>, Error> = steps.iter().map(bits).collect();
        Ok(all?.into_iter().filter(|s| s.1 > 0).collect())
    }

    fn playing(&mut self) -> Result<&mut Running<C>, Error> {
        self.running
            .as_mut()
            .ok_or_else(|| Error::bad_request("no game is running"))
    }

    fn frame(&mut self) {
        let keys = self.buttons();
        self.pads.look(self.focus);
        let back = keys & BACK != 0 || self.pads.buttons(0) & buttons::L2 != 0;
        let mut players = [keys & !BACK, 0];
        for (i, player) in players.iter_mut().enumerate() {
            let held = pads::of_console(self.pads.buttons(i), C::INFO.buttons);
            *player = Self::possible(*player | held);
        }
        let Some(r) = &mut self.running else { return };
        if let Some(rate) = self.speaker.rate() {
            r.console.set_rate(rate);
        }
        self.sound.clear();
        r.back = back;
        if back {
            r.go_back(1);
            let silent = self.speaker.rate().unwrap_or_default() / C::INFO.frames;
            self.sound.resize(silent as usize, [0.0; 2]);
        } else {
            self.seen |= players[0] | players[1];
            r.console.frame(players, &mut self.sound);
            r.total += 1;
            if let Some(state) = r.console.state() {
                r.rewind.remember(state);
            }
        }
        self.speaker.push(&self.sound);
    }

    fn in_game(&mut self, key: &Key, cx: &mut Cx<'_>) {
        let name = key.name();
        let is = |b: &&crate::Button| b.keys.contains(&key.key.as_str());
        let pad = C::INFO.buttons.iter().find(is).map_or(0, |b| b.bit);

        if pad != 0 {
            self.held.key(key, pad);
            return;
        }
        if name == "b" || key.key == "key_b" {
            self.held.key(key, BACK);
            return;
        }
        if key.action != "press" {
            return;
        }
        self.message = None;
        match name.as_str() {
            "escape" => {
                self.leave();
                self.look();
                self.begin_pads(cx);
            }
            "v" => self.state.view = self.state.view.next(),
            "m" => self.speaker.settings.muted = !self.speaker.settings.muted,
            "o" => self.next_output(),
            "+" => self.speaker.change_volume(10),
            "-" => self.speaker.change_volume(-10),
            "k" | "l" | "u" => {
                let Some(r) = &mut self.running else { return };
                let done = match name.as_str() {
                    "k" => r.save_state().map(|()| "state saved   l: load   u: undo"),
                    "l" => r.load_state().map(|()| "state loaded   u: undo"),
                    _ => r.undo().map(|what| match what {
                        "load" => "back to before the load",
                        _ => "back to the state saved before",
                    }),
                };
                self.message = Some(done.map_or_else(|e| e, Into::into));
            }
            "r" => {
                if let Some(game) = self.state.game.clone()
                    && let Err(e) = self.start(&game, cx)
                {
                    self.message = Some(e);
                }
            }
            " " => {
                if let Some(r) = &mut self.running {
                    r.paused = !r.paused;
                    r.pace.resume();
                    cx.wake_in(Duration::ZERO);
                }
            }
            _ => return,
        }
        cx.redraw();
    }

    fn in_list(&mut self, key: &Key, cx: &mut Cx<'_>) {
        self.focus = true;
        if !key.is_down() {
            return;
        }
        let action = self.list.key(key);
        if key.key == "escape" {
            // Also finds games that were added in the meantime.
            self.look();
            cx.redraw();
        }
        self.after(action, cx);
    }

    fn after(&mut self, action: Action, cx: &mut Cx<'_>) {
        match action {
            Action::None => return,
            Action::Open => self.play(cx),
            _ => {}
        }
        cx.redraw();
    }

    /// Starts the selected game.
    fn play(&mut self, cx: &mut Cx<'_>) {
        let path = self.list.selected().map(|i| self.games[i].path.clone());
        if let Some(path) = path
            && let Err(e) = self.start(&path, cx)
        {
            self.message = Some(e);
        }
    }

    fn draw_list(&self, buffer: &mut Buffer) {
        let area = buffer.area;
        let row = |y: u16| Rect::new(0, y, area.width, 1).intersection(area);
        let mut head = format!(
            " {}  {} of {} games",
            C::INFO.name,
            self.list.found().len(),
            self.list.len()
        );
        for name in self.pads.names() {
            head.push_str(&format!("   {name}"));
        }
        Line::from(head).bold().render(row(0), buffer);
        let search = match (self.focus, self.list.search().is_empty()) {
            (false, _) => Line::from(" Search: click here, then type".to_owned()).yellow(),
            (true, true) => {
                Line::from(" Search: _ type part of a name, such as mario".to_owned()).cyan()
            }
            (true, false) => Line::from(format!(" Search: {}_", self.list.search()))
                .cyan()
                .bold(),
        };
        search.render(row(1), buffer);
        let rows = area.height.saturating_sub(5);
        let games = Rect::new(0, ABOVE, area.width, rows).intersection(area);
        self.list.draw(buffer, games);
        let foot = area.height.saturating_sub(1);
        if let Some(m) = &self.message {
            Line::from(format!(" {m}")).red().render(row(foot), buffer);
        } else {
            let hints = " type to search   up/down or click: select   enter or second click: play   esc: clear";
            Line::from(hints).dim().render(row(foot), buffer);
        }
    }

    fn status(&self) -> Value {
        let mut all = self.common_status();
        if let (Some(all), Some(r)) = (all.as_object_mut(), &self.running)
            && let Value::Object(more) = r.console.details()
        {
            all.extend(more);
        }
        all
    }

    fn common_status(&self) -> Value {
        let r = self.running.as_ref();
        let held = [0, 1].map(|i| names_of(self.pads.buttons(i)));
        json!({
            "game": r.map(|r| &r.name),
            "stopped": r.is_some_and(|r| r.console.stopped()),
            "one_color": r.is_some_and(|r| one_color(&r.console.screen())),
            "paused": r.is_some_and(|r| r.paused),
            "frames": r.map_or(0, |r| r.total),
            "rewind": r.map(|r| r.rewind.size()).map(|(states, bytes)| json!({
                "seconds": (states as f64 * f64::from(rewind::EVERY) / C::INFO.frames).round(),
                "megabytes": bytes >> 20,
            })),
            "fps": r.map_or(0.0, |r| (r.pace.fps() * 10.0).round() / 10.0),
            "games": self.games.len(),
            "keyboard": {
                "steps": self.pressed.len(), "focus": self.focus, "last": self.keys.iter().map(|(t, k)| format!("{k}, {} ms ago", t.elapsed().as_millis())).collect::<Vec<_>>(), "releases": self.held.has_releases(),
                "buttons": C::INFO.buttons.iter().filter(|b| self.seen & b.bit != 0).map(|b| b.name).collect::<Vec<_>>(),
            },
            "message": self.message,
            "controllers": {
                "names": self.pads.is_open().then(|| self.pads.names()),
                "held": held,
                "seen": names_of(self.pads.seen()),
            },
            "sound": self.speaker.status(),
        })
    }
}

fn one_color(screen: &Screen) -> bool {
    let pixels = screen.rgb.as_chunks::<3>().0;
    pixels.iter().all(|p| *p == pixels[0])
}

impl<C: Console> Drop for Emulator<C> {
    fn drop(&mut self) {
        self.keep();
    }
}

impl<C: Console> Block for Emulator<C> {
    type Options = Options;
    type State = State;

    fn spec() -> Spec {
        let string = json!({"type": "string"});
        let names: Vec<_> = C::INFO.buttons.iter().map(|b| b.name).collect();
        let step = json!({
            "buttons": {"type": "array", "items": {"type": "string", "enum": names}},
            "frames": {"type": "integer", "minimum": 1, "maximum": MOST},
        });
        let ends = C::INFO.extensions.join(", .");
        let roms = format!(
            "A folder to search for .{ends} and .zip files, including subfolders, or a single file. Defaults to ~/roms."
        );
        Spec::new(C::INFO.id, C::INFO.name, "Play the games in a folder.")
            .options(json!({
                "roms": {"type": "string", "description": roms},
                "output": {"type": "string", "description": "Name of the output device to use. The status method lists the available devices."},
                "mute": {"type": "boolean"},
            }))
            .releases()
            .mouse()
            .closing()
            .method(
                Method::new("play", "Start the game whose name contains this text. If several match, the one with the shortest name is used.")
                    .args(json!({"name": string}))
                    .returns(json!({"game": string})),
            )
            .method(
                Method::new("press", "Hold buttons for a number of frames (default 10). There are 60 frames per second.")
                    .args(step.clone()),
            )
            .method(
                Method::new("steps", "Run a frame-accurate sequence of button presses. A step without buttons waits. New steps are added to the end of the queue.")
                    .args(json!({"steps": {"type": "array", "items": {"type": "object", "properties": step}}}))
                    .returns(json!({"frames": {"type": "integer"}})),
            )
            .method(Method::new("pause", "Pause or resume the game.").args(json!({"paused": {"type": "boolean"}})))
            .method(Method::new("restart", "Reset the game and run these steps from the first frame. The same steps always produce the same result.").args(json!({"steps": {"type": ["array", "null"]}})))
            .method(Method::new("save", "Save the state of the game. There is one saved state per game."))
            .method(Method::new("load", "Load the saved state of the game."))
            .method(
                Method::new("undo", "Undo the last save or load of a state.")
                    .returns(json!({"undone": {"type": "string", "enum": ["save", "load"]}})),
            )
            .method(
                Method::new("rewind", "Go back in time, at most to the start or about five minutes.")
                    .args(json!({"seconds": {"type": "number", "minimum": 0}}))
                    .returns(json!({"seconds": {"type": "number"}})),
            )
            .method(
                Method::new("shot", "Save a screenshot as a PPM file.")
                    .args(json!({"path": string}))
                    .returns(json!({"path": string})),
            )
            .method(
                Method::new("memory", "Read the console's work RAM.")
                    .args(json!({"from": {"type": "integer", "minimum": 0}, "count": {"type": "integer", "minimum": 1}}))
                    .returns(json!({"bytes": {"type": "array", "items": {"type": "integer"}}, "frame": {"type": "integer"}})),
            )
            .method(
                Method::new("status", "Get the current game, its speed and the sound output.")
                    .returns_anything(),
            )
    }

    fn new(options: Options, saved: Option<State>, _: &mut Cx<'_>) -> Result<Self, Error> {
        let mut state = saved.unwrap_or(State {
            game: None,
            view: View::Pixels,
            sound: Sound {
                output: options.output,
                ..Sound::default()
            },
        });
        // Select the previous game instead of starting it, to avoid unexpected sound.
        let last = state.game.take();
        let mut emulator = Self {
            dir: library::home(&options.roms),
            speaker: Speaker::new(state.sound.clone(), options.mute),
            state,
            games: Vec::new(),
            list: List::default(),
            running: None,
            held: Held::default(),
            pressed: VecDeque::new(),
            sound: Vec::new(),
            message: None,
            pads: Controllers::default(),
            focus: false,
            hidden: false,
            unseen: false,
            keys: VecDeque::new(),
            seen: 0,
        };
        emulator.look();
        if let Some(i) = emulator
            .games
            .iter()
            .position(|g| Some(&g.path) == last.as_ref())
        {
            emulator.list.select(i);
        }
        Ok(emulator)
    }

    fn state(&self) -> State {
        State {
            sound: self.speaker.settings.clone(),
            ..self.state.clone()
        }
    }

    fn call(&mut self, method: &str, args: Value, cx: &mut Cx<'_>) -> Result<Value, Error> {
        match method {
            "play" => {
                let Play { name } = serde_json::from_value(args).map_err(Error::bad_request)?;
                let found = self.list.matches(&name).into_iter().map(|i| &self.games[i]);
                let best = found.min_by_key(|g| g.name.len());
                let best = best.map(|g| (g.name.clone(), g.path.clone()));
                let (name, path) =
                    best.ok_or_else(|| Error::not_found("no matching game found"))?;
                self.start(&path, cx).map_err(Error::bad_request)?;
                cx.redraw();
                Ok(json!({"game": name}))
            }
            "press" => {
                let step: Step = serde_json::from_value(args).map_err(Error::bad_request)?;
                self.pressed = Self::steps(&[step])?.into();
                Ok(json!({}))
            }
            "steps" => {
                let Steps { steps } = serde_json::from_value(args).map_err(Error::bad_request)?;
                self.playing()?;
                self.pressed.extend(Self::steps(&steps)?);
                Ok(json!({"frames": self.pressed.iter().map(|s| u64::from(s.1)).sum::<u64>()}))
            }
            "pause" => {
                let Pause { paused } = serde_json::from_value(args).map_err(Error::bad_request)?;
                let r = self.playing()?;
                r.paused = paused;
                r.pace.resume();
                self.hidden = false;
                cx.wake_in(Duration::ZERO);
                cx.redraw();
                Ok(json!({}))
            }
            "restart" => {
                let Steps { steps } = serde_json::from_value(args).map_err(Error::bad_request)?;
                let steps = Self::steps(&steps)?;
                self.playing()?;
                if let Some(game) = self.state.game.clone() {
                    self.start(&game, cx).map_err(Error::bad_request)?;
                }
                self.pressed = steps.into();
                Ok(json!({}))
            }
            "save" => {
                self.playing()?.save_state().map_err(Error::bad_request)?;
                Ok(json!({}))
            }
            "load" => {
                self.playing()?.load_state().map_err(Error::bad_request)?;
                cx.redraw();
                Ok(json!({}))
            }
            "rewind" => {
                let Back { seconds } = serde_json::from_value(args).map_err(Error::bad_request)?;
                let second = C::INFO.frames / f64::from(rewind::EVERY);
                let done = self.playing()?.go_back((seconds * second).round() as usize);
                cx.redraw();
                Ok(json!({"seconds": done as f64 / second}))
            }
            "undo" => {
                let undone = self.playing()?.undo().map_err(Error::bad_request)?;
                cx.redraw();
                Ok(json!({"undone": undone}))
            }
            "shot" => {
                let Shot { path } = serde_json::from_value(args).map_err(Error::bad_request)?;
                let screen = self.playing()?.console.screen();
                let mut ppm = format!("P6 {} {} 255\n", screen.width, screen.height).into_bytes();
                ppm.extend(screen.rgb);
                fs::write(&path, ppm).map_err(Error::bad_request)?;
                Ok(json!({"path": path}))
            }
            "memory" => {
                let Memory { from, count } =
                    serde_json::from_value(args).map_err(Error::bad_request)?;
                let r = self.playing()?;
                let bytes = r.console.memory().get(from..from.saturating_add(count));
                let bytes =
                    bytes.ok_or_else(|| Error::bad_request("memory address out of range"))?;
                Ok(json!({"bytes": bytes, "frame": r.total}))
            }
            "status" => Ok(self.status()),
            _ => Err(Error::method_not_found(method)),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<'_>) {
        if let Event::Key(key) = &event {
            self.held.notice(key);
            self.keys.truncate(KEYS - 1);
            let what = format!("{} {}", key.action, key.key);
            self.keys.push_front((Instant::now(), what));
        }
        // A pane that is focused from the start receives no focus event.
        if matches!(event, Event::Key(_) | Event::Mouse(_)) && !self.pads.is_open() {
            self.focus = true;
            self.begin_pads(cx);
        }
        match event {
            Event::Mouse(mouse) if self.running.is_none() => {
                let action = self.list.mouse(mouse);
                self.after(action, cx);
            }
            Event::Paste(text) if self.running.is_none() => {
                self.list.paste(&text);
                cx.redraw();
            }
            Event::Shown(shown) => self.shown(shown, cx),
            Event::Key(key) if self.running.is_some() => self.in_game(&key, cx),
            Event::Key(key) => self.in_list(&key, cx),
            // Otherwise a key held while the pane loses focus would stay pressed.
            Event::Focus(focus) => {
                self.focus = focus;
                self.held.clear();
                self.begin_pads(cx);
                cx.redraw();
            }
            _ => {}
        }
    }

    fn wake(&mut self, cx: &mut Cx<'_>) {
        let Some(r) = &mut self.running else {
            return self.pads_in_list(cx);
        };
        let due = if r.paused { 0 } else { r.pace.due() };
        for _ in 0..due {
            self.frame();
            // Every frame reads the controllers, so the next one would forget the press.
            if self.pads.pressed() & buttons::HOME != 0 {
                self.leave();
                self.look();
                cx.redraw();
                return self.pads_in_list(cx);
            }
        }
        let Some(r) = &mut self.running else { return };
        if r.paused {
            return;
        }
        cx.wake_in(r.pace.wait());
        if r.save_at <= Instant::now() {
            self.keep();
        }
        if due > 0 {
            cx.redraw();
        }
    }

    fn draw(&self, buffer: &mut Buffer) {
        let Some(r) = &self.running else {
            return self.draw_list(buffer);
        };
        let area = buffer.area;
        let foot = Rect::new(0, area.height.saturating_sub(1), area.width, 1).intersection(area);
        if self.state.view != View::Pixels {
            let above = Rect::new(0, 0, area.width, area.height.saturating_sub(1));
            view::cells(&r.console.screen(), above, self.state.view, buffer);
        }
        let volume = if self.speaker.is_muted() {
            "muted".into()
        } else {
            format!("vol {}", self.speaker.settings.volume)
        };
        let text = match &self.message {
            Some(m) => format!(" {m}"),
            None if r.back => " going back in time   let go of b to play on".into(),
            None if r.paused => " paused   space: resume   k: save   l: load   esc: games".into(),
            None => format!(
                " {}  k save  l load  b rewind  space pause  v view  o output  m -/+ {volume}  esc games",
                C::INFO.help
            ),
        };
        Line::from(text).dim().render(foot, buffer);
    }

    fn picture(&self, room: Room) -> Option<Picture> {
        let r = self.running.as_ref()?;
        if self.state.view != View::Pixels {
            return None;
        }
        let area = Rect::new(0, 0, room.columns, room.rows.saturating_sub(1));
        Some(view::picture(r.console.screen(), area, room))
    }
}

/// Runs the program as a Rex plugin that provides this console as a block.
pub fn serve<C: Console>() -> io::Result<()> {
    plugin::<C>().serve()
}

/// Returns the plugin without running it, for use with [`rex_block::testing::Rex`].
pub fn plugin<C: Console>() -> Plugin {
    Plugin::new().block::<Emulator<C>>()
}
