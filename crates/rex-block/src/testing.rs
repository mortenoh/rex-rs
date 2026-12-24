//! A stand-in for Rex, to test a block the way a person uses it: with keys, a
//! mouse, a screen, and a pane that is closed. It speaks the protocol of Server
//! 1.1 to the same code that a real server speaks to.
//!
//! ```
//! # use rex_block::ratatui::{buffer::Buffer, style::Style};
//! # use rex_block::serde_json::{Value, json};
//! # use rex_block::{Block, Cx, Error, Event, Plugin, Spec};
//! # struct Last(String);
//! # impl Block for Last {
//! #     type Options = Value;
//! #     type State = String;
//! #     fn spec() -> Spec { Spec::new("test.last", "Last", "Shows the last key.") }
//! #     fn new(_: Value, s: Option<String>, _: &mut Cx<'_>) -> Result<Self, Error> {
//! #         Ok(Self(s.unwrap_or_default()))
//! #     }
//! #     fn state(&self) -> String { self.0.clone() }
//! #     fn draw(&self, b: &mut Buffer) { b.set_string(0, 0, &self.0, Style::new()); }
//! #     fn event(&mut self, event: Event, cx: &mut Cx<'_>) {
//! #         if let Event::Key(key) = event { self.0 = key.name(); cx.redraw(); }
//! #     }
//! # }
//! use rex_block::testing::Rex;
//!
//! let rex = Rex::start(Plugin::new().block::<Last>());
//! let pane = rex.open("test.last", json!({}));
//! pane.key("arrow_up");
//! pane.wait_for("arrow_up");
//! ```
//!
//! What it cannot tell: how the app draws, and what another version of Rex does.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use std::{env, fs, process};

use ratatui::layout::Rect;
use ratatui::text::Span;
use serde_json::{Value, json};

use crate::picture::from_base64url;
use crate::pipes::{self, Arrived, RESIZED, TYPED};
use crate::{Picture, Plugin, Room, Store};

/// How long to wait for anything before the test fails.
const PATIENCE: Duration = Duration::from_secs(10);
const LOOK_AGAIN: Duration = Duration::from_millis(20);
/// Any 16 bytes.
const TOKEN: &str = "HKcSErUgcGYEYR-2clahxw";
const ROOM: Room = Room {
    columns: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

/// A server with one plugin.
pub struct Rex {
    all: Arc<All>,
}

/// A block, and what is on its screen.
pub struct Pane {
    all: Arc<All>,
    id: String,
}

struct All {
    plugin: Plugin,
    dir: PathBuf,
    listener: UnixListener,
    link: Mutex<Option<Link>>,
    known: Mutex<Known>,
    news: Condvar,
    count: AtomicU64,
}

/// The connection to the plugin, which runs in a thread.
struct Link {
    to: UnixStream,
    arrive: Sender<Arrived>,
    runs: JoinHandle<()>,
}

#[derive(Default)]
struct Known {
    replies: HashMap<u64, Value>,
    blocks: HashMap<String, About>,
    /// The blocks in a window.
    placed: HashSet<String>,
}

struct About {
    create: Value,
    events: Vec<(String, Value)>,
    views: Vec<View>,
    room: Room,
}

struct View {
    socket: UnixStream,
    screen: Arc<Mutex<Screen>>,
}

impl Rex {
    pub fn start(plugin: Plugin) -> Self {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("rext-{}-{number}", process::id());
        // The path of a socket has room for about 100 bytes.
        let base = Some(env::temp_dir()).filter(|d| d.as_os_str().len() < 70);
        let dir = base.unwrap_or_else(|| "/tmp".into()).join(name);
        fs::create_dir_all(&dir).unwrap();
        let all = Arc::new(All {
            plugin,
            listener: UnixListener::bind(dir.join("s")).unwrap(),
            dir,
            link: Mutex::default(),
            known: Mutex::default(),
            news: Condvar::new(),
            count: AtomicU64::new(1),
        });
        all.connect();
        Self { all }
    }

    /// A block in a window, on a screen of 80 by 24 cells.
    ///
    /// # Panics
    /// If the block cannot be made; [`Rex::create`] gives the error.
    pub fn open(&self, creator: &str, options: Value) -> Pane {
        let pane = self.create(creator, options).unwrap();
        pane.view();
        pane
    }

    /// A block that nobody looks at.
    pub fn create(&self, creator: &str, options: Value) -> Result<Pane, String> {
        let number = self.all.count.fetch_add(1, Ordering::Relaxed);
        let id = format!("block:{number}");
        let create = json!({"session_id": "session:1", "block_id": id, "creator": creator,
            "flavor": "default", "options": options});
        let about = About {
            create: create.clone(),
            events: Vec::new(),
            views: Vec::new(),
            room: ROOM,
        };
        self.all.known().blocks.insert(id.clone(), about);
        self.all.ask("block.create", create)?;
        Ok(Pane {
            all: self.all.clone(),
            id,
        })
    }

    /// Ends the plugin and starts it again, as after a change of the program.
    /// The blocks come back, and so do the panes that were seen.
    pub fn restart(&self) {
        self.all.disconnect();
        self.all.connect();
        let blocks: Vec<_> = {
            let mut known = self.all.known();
            let blocks = known.blocks.iter_mut();
            blocks
                .map(|(id, b)| (id.clone(), b.create.clone(), !b.views.is_empty()))
                .collect()
        };
        for (id, create, seen) in blocks {
            self.all.known().blocks.get_mut(&id).unwrap().views.clear();
            self.all.ask("block.restore", create).unwrap();
            if seen {
                self.all.view(&id);
            }
        }
    }
}

impl Drop for Rex {
    fn drop(&mut self) {
        self.all.disconnect();
        let _ = fs::remove_dir_all(&self.all.dir);
    }
}

impl All {
    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn connect(self: &Arc<Self>) {
        let (to, input) = UnixStream::pair().unwrap();
        let (output, from) = UnixStream::pair().unwrap();
        let (arrive, arrivals) = channel();
        let (plugin, state) = (self.plugin.clone(), self.dir.join("state"));
        let also = arrive.clone();
        let runs = thread::spawn(move || {
            let host = plugin.host(Store::new(state)).unwrap();
            pipes::run(input, output, host, false, (also, arrivals)).unwrap();
        });
        let all = Arc::downgrade(self);
        thread::spawn(move || {
            for line in BufReader::new(from).lines() {
                let (Ok(line), Some(all)) = (line, all.upgrade()) else {
                    return;
                };
                all.heard(serde_json::from_str(&line).unwrap());
            }
        });
        *self.link.lock().unwrap() = Some(Link { to, arrive, runs });
        self.say(
            &json!({"type": "hello", "api_revision": 64, "data_endpoint": self.dir.join("s")}),
        );
    }

    fn disconnect(&self) {
        let Some(link) = self.link.lock().unwrap().take() else {
            return;
        };
        let _ = link.to.shutdown(Shutdown::Both);
        for view in self.known().blocks.values().flat_map(|b| &b.views) {
            let _ = view.socket.shutdown(Shutdown::Both);
        }
        let ended = link.runs.join();
        assert!(ended.is_ok() || thread::panicking(), "the plugin panicked");
    }

    fn heard(&self, m: Value) {
        let mut known = self.known();
        match m["type"].as_str() {
            Some("reply") => {
                known.replies.insert(m["id"].as_u64().unwrap(), m);
            }
            Some("block.action") => {
                let event = &m["action"]["payload"];
                let name = event["name"].as_str().unwrap_or_default().to_owned();
                let block = m["block_id"].as_str().unwrap_or_default();
                if let Some(about) = known.blocks.get_mut(block) {
                    about.events.push((name, event["payload"].clone()));
                }
            }
            _ => {}
        }
        self.news.notify_all();
    }

    fn say(&self, m: &Value) {
        let mut link = self.link.lock().unwrap();
        writeln!(link.as_mut().expect("a plugin").to, "{m}").unwrap();
    }

    /// Sends a request, and says which number it has.
    fn request(&self, kind: &str, mut m: Value) -> u64 {
        let id = self.count.fetch_add(1, Ordering::Relaxed);
        m["type"] = kind.into();
        m["id"] = id.into();
        self.say(&m);
        id
    }

    fn reply(&self, id: u64) -> Result<Value, String> {
        let mut answer = None;
        let there = self.wait(|known| {
            answer = known.replies.remove(&id);
            answer.is_some()
        });
        assert!(there, "no answer to request {id}");
        let answer = answer.unwrap_or_default();
        match answer["error"]["message"].as_str() {
            Some(e) => Err(e.to_owned()),
            None => Ok(answer["result"].clone()),
        }
    }

    fn ask(&self, kind: &str, m: Value) -> Result<Value, String> {
        let id = self.request(kind, m);
        self.reply(id)
    }

    /// False when it did not happen in time.
    fn wait(&self, mut is: impl FnMut(&mut Known) -> bool) -> bool {
        let end = Instant::now() + PATIENCE;
        let mut known = self.known();
        loop {
            if is(&mut known) {
                return true;
            }
            if Instant::now() > end {
                return false;
            }
            let again = self.news.wait_timeout(known, LOOK_AGAIN);
            known = again.unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn view(self: &Arc<Self>, id: &str) {
        let room = self.known().blocks[id].room;
        let stream = self.count.fetch_add(1, Ordering::Relaxed);
        let request = self.request(
            "terminal.open",
            json!({"block_id": id, "stream_id": stream, "token": TOKEN,
                "size": {"columns": room.columns, "rows": room.rows,
                    "cell_width": room.cell_width, "cell_height": room.cell_height}}),
        );
        let (mut socket, _) = self.listener.accept().unwrap();
        self.reply(request).unwrap();
        let mut token = [0; 17];
        socket.read_exact(&mut token).unwrap();
        assert_eq!(Some(&token[1..]), from_base64url(TOKEN).as_deref());

        let screen = Arc::new(Mutex::new(Screen::new(room)));
        let view = View {
            socket: socket.try_clone().unwrap(),
            screen: screen.clone(),
        };
        let shows = screen.clone();
        let all = Arc::downgrade(self);
        thread::spawn(move || {
            let mut some = vec![0; 1 << 16];
            loop {
                while screen.lock().unwrap().stalled {
                    thread::sleep(LOOK_AGAIN);
                }
                let n = match socket.read(&mut some) {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let answer = screen.lock().unwrap().feed(&some[..n]);
                if !answer.is_empty() {
                    let _ = socket.write_all(&frame(TYPED, &answer));
                }
                let Some(all) = all.upgrade() else { return };
                all.news.notify_all();
            }
        });
        // Nobody types before there is something to see.
        let drawn = self.wait(|_| shows.lock().unwrap().drawings > 0);
        assert!(drawn, "{id} draws nothing");
        let mut known = self.known();
        known.placed.insert(id.into());
        known.blocks.get_mut(id).unwrap().views.push(view);
        drop(known);
        self.tell_placed();
    }

    fn tell_placed(&self) {
        let placed = self.known().placed.clone();
        let link = self.link.lock().unwrap();
        let _ = link.as_ref().unwrap().arrive.send(Arrived::Placed(placed));
    }
}

impl Pane {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Calls a method, as `rex` and agents do.
    pub fn call(&self, method: &str, args: Value) -> Result<Value, String> {
        let m = json!({"block_id": self.id, "method": method, "args": args});
        self.all.ask("block.call", m)
    }

    /// Types a character such as `a` or `+`, or presses a key such as
    /// `arrow_up`, `enter`, `ctrl+c` or `shift+tab`, and lets go.
    pub fn key(&self, name: &str) {
        self.hold(name);
        self.release(name);
    }

    /// Presses a key and does not let go.
    pub fn hold(&self, name: &str) {
        self.send(|s| Some(encode(name, s.releases, 1)));
    }

    /// Lets go of a key. A block that did not ask for this hears nothing.
    pub fn release(&self, name: &str) {
        self.send(|s| s.releases.then(|| encode(name, true, 3)));
    }

    pub fn paste(&self, text: &str) {
        self.send(|_| Some(format!("\x1b[200~{text}\x1b[201~")));
    }

    pub fn focus(&self, is: bool) {
        self.send(|_| Some(format!("\x1b[{}", if is { 'I' } else { 'O' })));
    }

    /// A click of the left button on a cell, counted from 0. A block that did
    /// not ask for the mouse hears nothing.
    pub fn click(&self, column: u16, row: u16) {
        self.mouse(0, column, row, true);
        self.mouse(0, column, row, false);
    }

    /// Down, or up when `lines` is negative.
    pub fn scroll(&self, lines: i32, column: u16, row: u16) {
        let button = if lines < 0 { 64 } else { 65 };
        for _ in 0..lines.abs() {
            self.mouse(button, column, row, true);
        }
    }

    fn mouse(&self, button: u16, column: u16, row: u16, down: bool) {
        let end = if down { 'M' } else { 'm' };
        let text = format!("\x1b[<{button};{};{}{end}", column + 1, row + 1);
        self.send(|s| s.mouse.then_some(text));
    }

    /// Every row of the screen, without the spaces at the end.
    pub fn text(&self) -> String {
        self.screen(Screen::text).unwrap_or_default()
    }

    /// The picture in pixels behind the text.
    pub fn picture(&self) -> Option<Picture> {
        self.screen(Screen::picture).flatten()
    }

    /// How many times the block has drawn itself on this screen.
    pub fn drawings(&self) -> u64 {
        self.screen(|s| s.drawings).unwrap_or(0)
    }

    /// The events that the block has sent, the oldest first.
    pub fn events(&self) -> Vec<(String, Value)> {
        self.all.known().blocks[&self.id].events.clone()
    }

    /// Goes on when this is so.
    ///
    /// # Panics
    /// After ten seconds, with what is on the screen.
    pub fn wait(&self, mut is: impl FnMut(&Self) -> bool) {
        let end = Instant::now() + PATIENCE;
        while !is(self) {
            assert!(
                Instant::now() < end,
                "waited in vain; the screen is\n{}",
                self.text()
            );
            let known = self.all.known();
            drop(self.all.news.wait_timeout(known, LOOK_AGAIN));
        }
    }

    pub fn wait_for(&self, text: &str) {
        self.wait(|p| p.text().contains(text));
    }

    /// One more app looks at the block.
    pub fn view(&self) {
        self.all.view(&self.id);
    }

    /// Every app stops looking, and Rex closes the terminals.
    pub fn hide(&self) {
        let mut known = self.all.known();
        for view in known.blocks.get_mut(&self.id).unwrap().views.drain(..) {
            view.screen.lock().unwrap().stalled = false;
            let _ = view.socket.shutdown(Shutdown::Both);
        }
    }

    /// A person closes the pane. Rex keeps the block and its terminal for some
    /// minutes; only [`Spec::closing`](crate::Spec::closing) makes this known.
    pub fn close(&self) {
        self.all.known().placed.remove(&self.id);
        self.all.tell_placed();
    }

    /// "Undo Close".
    pub fn undo_close(&self) {
        self.all.known().placed.insert(self.id.clone());
        self.all.tell_placed();
    }

    pub fn resize(&self, columns: u16, rows: u16) {
        let mut known = self.all.known();
        let about = known.blocks.get_mut(&self.id).unwrap();
        about.room.columns = columns;
        about.room.rows = rows;
        let room = about.room;
        let sides = [columns, rows, room.cell_width, room.cell_height];
        let bytes: Vec<u8> = sides
            .iter()
            .flat_map(|n| u32::from(*n).to_be_bytes())
            .collect();
        for view in &mut about.views {
            view.screen.lock().unwrap().resize(room);
            view.socket.write_all(&frame(RESIZED, &bytes)).unwrap();
        }
    }

    /// The app is busy and does not read what the block draws, until this is
    /// called with false.
    pub fn stall(&self, is: bool) {
        self.screen(|s| s.stalled = is);
    }

    /// Of the newest view, if there is one.
    fn screen<T>(&self, f: impl FnOnce(&mut Screen) -> T) -> Option<T> {
        let screen = {
            let known = self.all.known();
            known.blocks[&self.id].views.last()?.screen.clone()
        };
        let mut screen = screen.lock().unwrap();
        Some(f(&mut screen))
    }

    fn send(&self, text: impl FnOnce(&Screen) -> Option<String>) {
        let mut known = self.all.known();
        let about = known.blocks.get_mut(&self.id).unwrap();
        let view = about.views.last_mut().expect("nobody looks at the block");
        let text = text(&view.screen.lock().unwrap());
        if let Some(text) = text {
            view.socket
                .write_all(&frame(TYPED, text.as_bytes()))
                .unwrap();
        }
    }
}

fn frame(kind: u8, bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend((bytes.len() as u32).to_be_bytes());
    out.extend(bytes);
    out
}

/// What a terminal sends for a key: with `all`, every key is a sequence that
/// says if it goes down (1) or up (3).
fn encode(name: &str, all: bool, action: u8) -> String {
    let (mut mods, mut key) = (0, name);
    for (bit, prefix) in [(1, "shift+"), (2, "alt+"), (4, "ctrl+"), (1, "shift+")] {
        if let Some(rest) = key.strip_prefix(prefix).filter(|r| !r.is_empty()) {
            mods |= bit;
            key = rest;
        }
    }
    let tail = |mods: u32| match (all, mods) {
        (true, _) => format!("{}:{action}", mods + 1),
        (false, _) => (mods + 1).to_string(),
    };
    let plain = !all && mods == 0;
    let letter = |c: char| match plain {
        true => format!("\x1b[{c}"),
        false => format!("\x1b[1;{}{c}", tail(mods)),
    };
    let number = |n: u32| match plain {
        true => format!("\x1b[{n}~"),
        false => format!("\x1b[{n};{}~", tail(mods)),
    };
    let code = |c: char, short: &str| match plain {
        true => short.to_owned(),
        false => format!("\x1b[{};{}u", u32::from(c), tail(mods)),
    };
    match key {
        "arrow_up" => letter('A'),
        "arrow_down" => letter('B'),
        "arrow_right" => letter('C'),
        "arrow_left" => letter('D'),
        "home" => letter('H'),
        "end" => letter('F'),
        "insert" => number(2),
        "delete" => number(3),
        "page_up" => number(5),
        "page_down" => number(6),
        "enter" => code('\r', "\r"),
        "tab" => code('\t', "\t"),
        "backspace" => code('\x7f', "\x7f"),
        "escape" => code('\x1b', "\x1b[27u"),
        "space" => code(' ', " "),
        _ => {
            let mut chars = key.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                panic!("there is no key {name:?}");
            };
            code(c, key)
        }
    }
}

/// As much of a terminal as the library uses.
struct Screen {
    room: Room,
    /// Empty behind a wide character.
    cells: Vec<String>,
    column: usize,
    row: usize,
    rest: Vec<u8>,
    drawings: u64,
    releases: bool,
    mouse: bool,
    stalled: bool,
    picture: Option<Coded>,
    coming: Option<Coded>,
}

/// A picture as it came; only a test that looks at it has to read it.
#[derive(Clone, Default)]
struct Coded {
    area: Rect,
    width: u32,
    height: u32,
    data: String,
}

impl Screen {
    fn new(room: Room) -> Self {
        let mut screen = Self {
            room,
            cells: Vec::new(),
            column: 0,
            row: 0,
            rest: Vec::new(),
            drawings: 0,
            releases: false,
            mouse: false,
            stalled: false,
            picture: None,
            coming: None,
        };
        screen.resize(room);
        screen
    }

    fn resize(&mut self, room: Room) {
        self.room = room;
        self.clear();
    }

    fn clear(&mut self) {
        let count = usize::from(self.room.columns) * usize::from(self.room.rows);
        self.cells = vec![" ".into(); count];
    }

    fn text(&mut self) -> String {
        let rows = self.cells.chunks(usize::from(self.room.columns).max(1));
        let rows: Vec<_> = rows.map(|r| r.concat().trim_end().to_owned()).collect();
        rows.join("\n")
    }

    fn picture(&mut self) -> Option<Picture> {
        let coded = self.picture.as_ref()?;
        Some(Picture {
            area: coded.area,
            width: coded.width,
            height: coded.height,
            rgb: from_base64url(&coded.data).expect("a picture in base64"),
        })
    }

    /// What the terminal answers.
    fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.rest.extend_from_slice(bytes);
        let all = std::mem::take(&mut self.rest);
        let mut b = &all[..];
        let mut answer = Vec::new();
        while let Some(used) = self.next(b, &mut answer) {
            b = &b[used..];
        }
        self.rest = b.to_vec();
        answer
    }

    /// The length of the first thing in it, or nothing if its end is missing.
    fn next(&mut self, b: &[u8], answer: &mut Vec<u8>) -> Option<usize> {
        match b {
            [] | [0x1b] => None,
            [0x1b, b'[', rest @ ..] => {
                let end = rest.iter().position(|c| (0x40..=0x7e).contains(c))?;
                self.sequence(&String::from_utf8_lossy(&rest[..end]), rest[end]);
                Some(end + 3)
            }
            [0x1b, b'_', ..] => {
                let end = b.windows(2).position(|w| w == b"\x1b\\")?;
                let text = String::from_utf8_lossy(&b[3..end]);
                answer.extend(self.graphics(&text));
                Some(end + 2)
            }
            _ => {
                let end = b.iter().position(|c| *c == 0x1b).unwrap_or(b.len());
                let text = match std::str::from_utf8(&b[..end]) {
                    Ok(text) => text,
                    Err(e) if e.valid_up_to() > 0 => {
                        std::str::from_utf8(&b[..e.valid_up_to()]).unwrap_or_default()
                    }
                    Err(e) if e.error_len().is_none() && end == b.len() => return None,
                    Err(e) => panic!("the block drew what is not text: {e}"),
                };
                self.print(text);
                Some(text.len())
            }
        }
    }

    fn print(&mut self, text: &str) {
        let columns = usize::from(self.room.columns);
        for c in text.chars() {
            let c = c.to_string();
            let width = Span::raw(c.as_str()).width();
            // It does not wrap, and what is too long is not seen.
            if self.row < usize::from(self.room.rows) && self.column + width <= columns {
                let at = self.row * columns + self.column;
                if width == 0 {
                    if self.column > 0 {
                        self.cells[at - 1].push_str(&c);
                    }
                    continue;
                }
                self.cells[at] = c;
                for behind in &mut self.cells[at + 1..at + width] {
                    behind.clear();
                }
            }
            self.column += width;
        }
    }

    fn sequence(&mut self, params: &str, last: u8) {
        match (params, last) {
            (_, b'H') => {
                let mut numbers = params.split(';').map(|n| n.parse().unwrap_or(1));
                let mut number = || numbers.next().unwrap_or(1usize).max(1) - 1;
                (self.row, self.column) = (number(), number());
            }
            ("2", b'J') => self.clear(),
            ("=11;1", b'u') => self.releases = true,
            (_, b'h') if params.contains("1000") => self.mouse = true,
            ("?2026", b'l') => self.drawings += 1,
            _ => {}
        }
    }

    fn graphics(&mut self, text: &str) -> Vec<u8> {
        let (keys, data) = text.split_once(';').unwrap_or((text, ""));
        let get = |name: &str| {
            let mut keys = keys.split(',').filter_map(|k| k.split_once('='));
            keys.find(|(k, _)| *k == name).map(|(_, v)| v)
        };
        let number = |name| get(name).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        match get("a") {
            Some("d") => self.picture = None,
            Some("T") => {
                let (x, y) = (self.column as u16, self.row as u16);
                self.coming = Some(Coded {
                    area: Rect::new(x, y, number("c") as u16, number("r") as u16),
                    width: number("s"),
                    height: number("v"),
                    data: String::new(),
                });
            }
            _ => {}
        }
        if let Some(coming) = &mut self.coming {
            coming.data.push_str(data);
            if number("m") == 0 {
                self.picture = self.coming.take();
            }
        }
        if get("a") == Some("T") && get("q") == Some("0") {
            return b"\x1b_Gi=1;OK\x1b\\".to_vec();
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Event;
    use crate::input::Input;

    #[test]
    fn keys_arrive_as_they_were_named() {
        let through = |name: &str, all, action| {
            let events = Input::default().feed(encode(name, all, action).as_bytes());
            let [Event::Key(key)] = &events[..] else {
                panic!("{name}: {events:?}");
            };
            (key.name(), key.action.clone())
        };
        for name in ["a", "+", "å", "arrow_up", "page_down", "enter", "escape"] {
            for all in [false, true] {
                assert_eq!(through(name, all, 1), (name.into(), "press".into()));
            }
            assert_eq!(through(name, true, 3), (name.into(), "release".into()));
        }
        assert_eq!(through("shift+tab", false, 1).0, "shift+tab");
        assert_eq!(through("ctrl+c", false, 1).0, "ctrl+key_c");
        assert_eq!(through("ctrl+arrow_left", true, 1).0, "ctrl+arrow_left");
    }

    #[test]
    fn a_screen_shows_what_was_written() {
        let mut screen = Screen::new(Room {
            columns: 6,
            rows: 2,
            ..ROOM
        });
        // In two parts, with a character cut in the middle.
        let bytes = "\x1b[1;1Hab日c\x1b[0;1mdefg\x1b[2;3Hæ".as_bytes();
        let cut = bytes.len() - 1;
        assert!(screen.feed(&bytes[..cut]).is_empty());
        screen.feed(&bytes[cut..]);
        assert_eq!(screen.text(), "ab日cd\n  æ");
        screen.feed(b"\x1b[2J");
        assert_eq!(screen.text(), "\n");
    }

    #[test]
    fn a_picture_comes_through_whole() {
        let mut screen = Screen::new(ROOM);
        let mut picture = Picture::new(Rect::new(3, 2, 10, 5), 60, 50);
        picture.set(59, 49, [1, 2, 255]);
        let answer = screen.feed(picture.escape(true).unwrap().as_bytes());
        assert!(answer.starts_with(b"\x1b_G"));
        assert_eq!(screen.picture(), Some(picture));
        screen.feed(crate::picture::REMOVE.as_bytes());
        assert_eq!(screen.picture(), None);
    }
}
