//! The emulator block: the game list and the running game.

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, io};

use rex_audio::{self as audio, Audio};
use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::Stylize;
use rex_block::ratatui::text::Line;
use rex_block::ratatui::widgets::Widget;
use rex_block::serde_json::{self, Value, json};
use rex_block::{Block, Click, Cx, Error, Event, Key, Method, Mouse, Picture, Plugin, Room, Spec};
use serde::{Deserialize, Serialize};

use crate::library::{self, Game};
use crate::pads::{self, Pads};
use crate::view::{self, View};
use crate::{Console, Screen};

/// How long a key counts as held if the client does not report key releases.
const HELD: Duration = Duration::from_millis(200);
/// Consoles read their buttons once per frame, so a very short press is extended to
/// three frames.
const LEAST: u32 = 3;
/// The number of recent keys reported by the `status` method.
const KEYS: usize = 16;
/// The maximum number of frames per scripted step.
const MOST: u32 = 3600;
/// The number of header lines above the game list.
const ABOVE: u16 = 3;
/// The number of rows to move per scroll step.
const WHEEL: usize = 3;
/// How often the list polls for controller input, with and without a controller.
const PADS: Duration = Duration::from_millis(16);
const NO_PADS: Duration = Duration::from_millis(100);
/// A held D-pad starts repeating after this many polls, then on every fourth.
const REPEAT: u32 = 24;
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
    /// In percent.
    volume: u8,
    muted: bool,
    output: Option<String>,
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

struct Running<C> {
    console: C,
    name: String,
    save: PathBuf,
    saved: Vec<u8>,
    save_at: Instant,
    paused: bool,
    next: Instant,
    /// Used to measure the speed: the start of the interval and the frames since then.
    since: Instant,
    frames: u32,
    /// Frames since the game started.
    total: u64,
    fps: f64,
    loudest: f32,
}

struct Held {
    /// The number of frames in which the console has seen this button.
    frames: u32,
    /// When the button is released, if known.
    until: Option<Instant>,
}

struct Emulator<C: Console> {
    dir: PathBuf,
    mute: bool,
    state: State,
    games: Vec<Game>,
    filter: String,
    selected: usize,
    running: Option<Running<C>>,
    audio: Option<Audio>,
    held: HashMap<u32, Held>,
    /// Whether the client reports key releases.
    releases: bool,
    /// Queued scripted steps: the buttons to hold and the number of frames.
    pressed: VecDeque<(u32, u32)>,
    sound: Vec<[f32; 2]>,
    message: Option<String>,
    /// Opened when the pane first receives focus.
    pads: Option<Pads>,
    /// The controller state at the last poll, and how many polls it has lasted.
    pads_held: [u16; 2],
    pads_looks: u32,
    /// Every button pressed so far, for the `status` method.
    pads_seen: u16,
    /// Buttons held when the game started. They are ignored until released.
    pads_old: [u16; 2],
    /// The first visible game, and the number of visible rows.
    top: Cell<usize>,
    rows: Cell<usize>,
    /// The list entry that was clicked last.
    clicked: Option<usize>,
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
}

impl<C: Console> Emulator<C> {
    fn look(&mut self) {
        match library::find(&self.dir, C::INFO.extensions) {
            Ok(games) => {
                self.message = games
                    .is_empty()
                    .then(|| format!("no games in {}", self.dir.display()));
                self.games = games;
            }
            Err(e) => self.message = Some(e),
        }
    }

    /// Names that start with the search text come first.
    fn found(&self) -> Vec<&Game> {
        let words = self.filter.to_lowercase();
        let has = |g: &&Game| {
            let name = g.name.to_lowercase();
            words.split_whitespace().all(|w| name.contains(w))
        };
        let mut found: Vec<_> = self.games.iter().filter(has).collect();
        found.sort_by_key(|g| !g.name.to_lowercase().starts_with(&words));
        found
    }

    fn start(&mut self, path: &Path, cx: &mut Cx<'_>) -> Result<(), String> {
        self.leave();
        let mut console = C::load(&library::load(path, C::INFO.extensions)?)?;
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
            name,
            save,
            save_at: now + SAVE_EVERY,
            paused: false,
            next: now,
            since: now,
            frames: 0,
            total: 0,
            fps: 0.0,
            loudest: 0.0,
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
        self.audio = None;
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
        self.audio = None;
        match Audio::open(self.state.output.as_deref()) {
            Ok(audio) => self.audio = Some(audio),
            Err(e) => self.message = Some(format!("no sound: {e}")),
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
            self.audio = None;
            self.keep();
            return;
        }
        if std::mem::take(&mut self.hidden) {
            (r.paused, r.next) = (false, Instant::now());
            cx.wake_in(Duration::ZERO);
        }
        if self.audio.is_none() {
            self.sound();
        }
    }

    fn next_output(&mut self) {
        let all = audio::devices();
        let now = self.audio.as_ref().map(|a| a.device.as_str());
        let at = all.iter().position(|d| Some(d.as_str()) == now);
        let next = at.map_or(0, |i| i + 1) % all.len().max(1);
        self.state.output = all.get(next).cloned();
        self.sound();
        let volume = f32::from(self.state.volume) / 100.0;
        if let Some(audio) = &self.audio {
            self.message = Some(format!("sound: {}", audio.device));
            if !self.mute && !self.state.muted {
                audio.beep(volume);
            }
        }
    }

    fn begin_pads(&mut self, cx: &mut Cx<'_>) {
        if self.focus && self.pads.is_none() {
            self.pads = Some(Pads::open());
        }
        self.pads_in_list(cx);
    }

    /// Returns the held controller buttons and those pressed since the last poll.
    /// Controllers only affect the focused pane.
    fn look_at_pads(&mut self) -> ([u16; 2], u16) {
        let held = match &mut self.pads {
            Some(pads) if self.focus => pads.held(),
            _ => [0; 2],
        };
        let new = (held[0] & !self.pads_held[0]) | (held[1] & !self.pads_held[1]);
        self.pads_looks = if held == self.pads_held {
            self.pads_looks + 1
        } else {
            0
        };
        self.pads_held = held;
        self.pads_seen |= held[0] | held[1];
        (held, new)
    }

    fn pads_in_list(&mut self, cx: &mut Cx<'_>) {
        if !self.focus || self.unseen || self.running.is_some() {
            return;
        }
        let known = self.pads.as_ref().map(Pads::names);
        let (held, new) = self.look_at_pads();
        let names = self.pads.as_ref().map(Pads::names);
        let some = names.as_ref().is_some_and(|n| !n.is_empty());
        cx.wake_in(if some { PADS } else { NO_PADS });
        if known != names {
            cx.redraw();
        }
        let again = self.pads_looks >= REPEAT && self.pads_looks.is_multiple_of(4);
        let moves = if again { held[0] | held[1] } else { new };
        if new & (pads::SOUTH | pads::START) != 0 {
            self.pads_old = held;
            self.play(cx);
            cx.redraw();
            return;
        }
        let last = self.found().len().saturating_sub(1);
        let before = self.selected;
        for (on, by) in [
            (pads::UP, -1),
            (pads::DOWN, 1),
            (pads::LEFT | pads::L, -10),
            (pads::RIGHT | pads::R, 10),
        ] {
            if moves & on != 0 {
                self.selected = self.selected.saturating_add_signed(by).min(last);
            }
        }
        if self.selected != before {
            self.clicked = None;
            cx.redraw();
        }
    }

    fn buttons(&mut self) -> u32 {
        let now = Instant::now();
        self.held
            .retain(|_, h| h.frames < LEAST || h.until.is_none_or(|t| t > now));
        for h in self.held.values_mut() {
            h.frames += 1;
        }
        let mut all = self.held.keys().fold(0, |all, b| all | b);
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
        let (held, _) = self.look_at_pads();
        let mut players = [keys, 0];
        for (i, player) in players.iter_mut().enumerate() {
            self.pads_old[i] &= held[i];
            let held = held[i] & !self.pads_old[i];
            *player = Self::possible(*player | pads::of_console(held, C::INFO.buttons));
        }
        let volume = if self.mute || self.state.muted {
            0.0
        } else {
            f32::from(self.state.volume) / 100.0
        };
        let Some(r) = &mut self.running else { return };
        if let Some(audio) = &self.audio {
            // The game and audio clocks drift apart: speed up slightly when the queue is
            // short, slow down when it is long.
            let target = audio.cushion() as f64;
            let off = (target - audio.waiting() as f64) / target;
            r.console
                .set_rate(audio.rate * (1.0 + off.clamp(-1.0, 1.0) * 0.005));
        }
        self.seen |= players[0] | players[1];
        self.sound.clear();
        r.console.frame(players, &mut self.sound);
        r.frames += 1;
        r.total += 1;
        let samples = self.sound.iter();
        r.loudest = samples.fold(r.loudest * 0.98, |m, s| m.max(s[0].abs()).max(s[1].abs()));
        if let Some(audio) = &self.audio {
            let louder = |s: f32| (s * volume * 1.5).clamp(-1.0, 1.0);
            audio.push(self.sound.iter().map(|s| s.map(louder)));
        }
    }

    fn in_game(&mut self, key: &Key, cx: &mut Cx<'_>) {
        let name = key.name();
        let is = |b: &&crate::Button| b.keys.contains(&key.key.as_str());
        let pad = C::INFO.buttons.iter().find(is).map_or(0, |b| b.bit);

        if key.action != "press" {
            self.releases |= key.action == "release";
        }
        if pad != 0 {
            if key.is_down() {
                let now = Instant::now();
                let until = (!self.releases).then(|| now + HELD);
                let held = self.held.entry(pad).or_insert(Held { frames: 0, until });
                held.until = until;
            } else {
                if let Some(held) = self.held.get_mut(&pad) {
                    held.until = Some(Instant::now());
                }
            }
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
            "m" => self.state.muted = !self.state.muted,
            "o" => self.next_output(),
            "+" => self.state.volume = (self.state.volume + 10).min(100),
            "-" => self.state.volume = self.state.volume.saturating_sub(10),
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
                    r.next = Instant::now();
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
        self.clicked = None;
        let last = self.found().len().saturating_sub(1);
        match key.key.as_str() {
            "arrow_up" => self.selected = self.selected.saturating_sub(1),
            "arrow_down" => self.selected = (self.selected + 1).min(last),
            "page_up" => self.selected = self.selected.saturating_sub(10),
            "page_down" => self.selected = (self.selected + 10).min(last),
            "home" => self.selected = 0,
            "end" => self.selected = last,
            "enter" if key.action == "press" => self.play(cx),
            "backspace" => {
                self.filter.pop();
                self.selected = 0;
            }
            "escape" => {
                self.filter.clear();
                self.selected = 0;
                self.look();
            }
            _ => {
                let name = key.name();
                if name.chars().count() != 1 {
                    return;
                }
                self.filter.push_str(&name);
                self.selected = 0;
            }
        }
        cx.redraw();
    }

    /// Starts the selected game.
    fn play(&mut self, cx: &mut Cx<'_>) {
        let path = self.found().get(self.selected).map(|g| g.path.clone());
        if let Some(path) = path
            && let Err(e) = self.start(&path, cx)
        {
            self.message = Some(e);
        }
    }

    /// The first click selects a game and the second one starts it, because a single
    /// click may only be meant to focus the pane.
    fn mouse_in_list(&mut self, mouse: Mouse, cx: &mut Cx<'_>) {
        let (top, rows) = (self.top.get(), self.rows.get());
        let count = self.found().len();
        match mouse.what {
            Click::Left => {
                let row = usize::from(mouse.row).checked_sub(usize::from(ABOVE));
                let game = row.filter(|r| *r < rows).map(|r| top + r);
                let game = game.filter(|g| *g < count);
                let again = game.is_some() && game == self.clicked;
                self.clicked = game;
                if let Some(game) = game {
                    self.selected = game;
                }
                if again {
                    self.clicked = None;
                    self.play(cx);
                }
            }
            Click::WheelUp | Click::WheelDown => {
                let top = match mouse.what {
                    Click::WheelUp => top.saturating_sub(WHEEL),
                    _ => (top + WHEEL).min(count.saturating_sub(rows)),
                };
                self.top.set(top);
                let last = (top + rows).min(count).max(1) - 1;
                self.selected = self.selected.clamp(top.min(last), last);
                self.clicked = None;
            }
            _ => return,
        }
        cx.redraw();
    }

    fn draw_list(&self, buffer: &mut Buffer) {
        let area = buffer.area;
        let row = |y: u16| Rect::new(0, y, area.width, 1).intersection(area);
        let found = self.found();
        let mut head = format!(
            " {}  {} of {} games",
            C::INFO.name,
            found.len(),
            self.games.len()
        );
        for name in self.pads.iter().flat_map(Pads::names) {
            head.push_str(&format!("   {name}"));
        }
        Line::from(head).bold().render(row(0), buffer);
        let search = match (self.focus, self.filter.is_empty()) {
            (false, _) => Line::from(" Search: click here, then type".to_owned()).yellow(),
            (true, true) => {
                Line::from(" Search: _ type part of a name, such as mario".to_owned()).cyan()
            }
            (true, false) => Line::from(format!(" Search: {}_", self.filter))
                .cyan()
                .bold(),
        };
        search.render(row(1), buffer);
        let rows = usize::from(area.height.saturating_sub(5));
        // Scroll only as far as needed, so rows stay in place under the mouse.
        let from =
            (self.top.get().min(self.selected)).max((self.selected + 1).saturating_sub(rows));
        let from = from.min(found.len().saturating_sub(rows));
        self.top.set(from);
        self.rows.set(rows);
        for (i, game) in found.iter().enumerate().skip(from).take(rows) {
            let line = Line::from(format!(" {} ", game.name));
            let line = if i == self.selected {
                line.reversed()
            } else {
                line
            };
            line.render(row(ABOVE + (i - from) as u16), buffer);
        }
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
        let a = self.audio.as_ref();
        json!({
            "game": r.map(|r| &r.name),
            "stopped": r.is_some_and(|r| r.console.stopped()),
            "one_color": r.is_some_and(|r| one_color(&r.console.screen())),
            "paused": r.is_some_and(|r| r.paused),
            "frames": r.map_or(0, |r| r.total),
            "fps": r.map_or(0.0, |r| (r.fps * 10.0).round() / 10.0),
            "games": self.games.len(),
            "keyboard": {
                "steps": self.pressed.len(), "focus": self.focus, "last": self.keys.iter().map(|(t, k)| format!("{k}, {} ms ago", t.elapsed().as_millis())).collect::<Vec<_>>(), "releases": self.releases,
                "buttons": C::INFO.buttons.iter().filter(|b| self.seen & b.bit != 0).map(|b| b.name).collect::<Vec<_>>(),
            },
            "message": self.message,
            "controllers": {
                "names": self.pads.as_ref().map(Pads::names),
                "held": self.pads_held.map(pads::names_of),
                "seen": pads::names_of(self.pads_seen),
            },
            "sound": {
                "device": a.map(|a| &a.device),
                "devices": audio::devices(),
                "played": a.map_or(0, Audio::played),
                "loudest": r.map_or(0.0, |r| r.loudest),
                "gaps": a.map(Audio::gaps),
                "waiting": a.map(Audio::waiting),
                "to_device": a.map_or(0.0, Audio::peak),
                "volume": self.state.volume,
                "muted": self.mute || self.state.muted,
                "problem": a.and_then(Audio::problem),
            },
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
            volume: 50,
            muted: false,
            output: options.output,
        });
        // Select the previous game instead of starting it, to avoid unexpected sound.
        let last = state.game.take();
        let mut emulator = Self {
            dir: library::home(&options.roms),
            mute: options.mute,
            state,
            games: Vec::new(),
            filter: String::new(),
            selected: 0,
            running: None,
            audio: None,
            held: HashMap::new(),
            releases: false,
            pressed: VecDeque::new(),
            sound: Vec::new(),
            message: None,
            pads: None,
            pads_held: [0; 2],
            pads_looks: 0,
            pads_seen: 0,
            pads_old: [0; 2],
            top: Cell::new(0),
            rows: Cell::new(1),
            clicked: None,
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
            emulator.selected = i;
        }
        Ok(emulator)
    }

    fn state(&self) -> State {
        self.state.clone()
    }

    fn call(&mut self, method: &str, args: Value, cx: &mut Cx<'_>) -> Result<Value, Error> {
        match method {
            "play" => {
                let Play { name } = serde_json::from_value(args).map_err(Error::bad_request)?;
                self.filter = name;
                let best = self.found().into_iter().min_by_key(|g| g.name.len());
                let best = best.map(|g| (g.name.clone(), g.path.clone()));
                self.filter.clear();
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
                (r.paused, r.next) = (paused, Instant::now());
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
            self.keys.truncate(KEYS - 1);
            let what = format!("{} {}", key.action, key.key);
            self.keys.push_front((Instant::now(), what));
        }
        // A pane that is focused from the start receives no focus event.
        if matches!(event, Event::Key(_) | Event::Mouse(_)) && self.pads.is_none() {
            self.focus = true;
            self.begin_pads(cx);
        }
        match event {
            Event::Mouse(mouse) if self.running.is_none() => self.mouse_in_list(mouse, cx),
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
        let frame = Duration::from_secs_f64(1.0 / C::INFO.frames);
        if self.running.is_none() {
            return self.pads_in_list(cx);
        }
        let mut ran = 0;
        while let Some(r) = &mut self.running
            && !r.paused
            && r.next <= Instant::now()
            && ran < 3
        {
            r.next += frame;
            self.frame();
            ran += 1;
        }
        if self.pads_held.iter().any(|h| h & pads::HOME != 0) {
            self.leave();
            self.look();
            cx.redraw();
            return self.pads_in_list(cx);
        }
        let now = Instant::now();
        let Some(r) = &mut self.running else { return };
        if r.paused {
            return;
        }
        if r.next + frame * 6 < now {
            // The machine was asleep or is too slow. Skip the missed frames.
            r.next = now;
        }
        let time = now - r.since;
        if time >= Duration::from_secs(1) {
            r.fps = f64::from(r.frames) / time.as_secs_f64();
            (r.since, r.frames) = (now, 0);
        }
        let save = r.save_at <= now;
        cx.wake_in(r.next.saturating_duration_since(now));
        if save {
            self.keep();
        }
        if ran > 0 {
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
        let volume = if self.mute || self.state.muted {
            "muted".into()
        } else {
            format!("vol {}", self.state.volume)
        };
        let text = match &self.message {
            Some(m) => format!(" {m}"),
            None if r.paused => " paused   space: resume   esc: games".into(),
            None => format!(
                " {}  space pause  v view  o output  m -/+ {volume}  esc games",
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
