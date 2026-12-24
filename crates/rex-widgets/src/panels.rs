//! A window with several panels, as in lazygit: lists on the left, a large view on the
//! right, and dialogs on top of them.

use std::cell::Cell;
use std::time::{Duration, Instant};

use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Color, Style};
use rex_block::ratatui::text::{Line, Span};
use rex_block::{Click, Key, Mouse};

use crate::{Action, Editor, Rows, View, WHEEL};

/// How long a message replaces the key hints.
const MESSAGE: Duration = Duration::from_secs(4);
/// Below this width, the view is under the lists and not beside them.
const WIDE: u16 = 90;

/// A panel with one or more pages, which are shown as tabs in its title.
#[derive(Default)]
pub struct Panel {
    pub tabs: Vec<String>,
    tab: usize,
    pages: Vec<Rows>,
    /// It only gets a single row, unless it has the focus.
    small: bool,
}

impl Panel {
    pub fn new(tabs: &[&str]) -> Self {
        Self {
            tabs: tabs.iter().map(|t| (*t).to_owned()).collect(),
            tab: 0,
            pages: tabs.iter().map(|_| Rows::default()).collect(),
            small: false,
        }
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn tab(&self) -> usize {
        self.tab
    }

    pub fn set_tab(&mut self, tab: usize) {
        self.tab = tab.min(self.pages.len() - 1);
    }

    /// The rows of the current page.
    pub fn rows(&self) -> &Rows {
        &self.pages[self.tab]
    }

    pub fn rows_mut(&mut self) -> &mut Rows {
        &mut self.pages[self.tab]
    }

    pub fn page(&self, tab: usize) -> &Rows {
        &self.pages[tab]
    }

    pub fn page_mut(&mut self, tab: usize) -> &mut Rows {
        &mut self.pages[tab]
    }

    /// The index of the selected row of the current page.
    pub fn selected(&self) -> Option<usize> {
        self.rows().selected()
    }
}

/// An entry of a menu.
#[derive(Clone, Debug)]
pub struct Item<A> {
    pub key: String,
    pub text: String,
    pub action: A,
}

impl<A> Item<A> {
    pub fn new(key: &str, text: impl Into<String>, action: A) -> Self {
        Self {
            key: key.into(),
            text: text.into(),
            action,
        }
    }
}

/// Keys of a block, and what they do.
pub type Keys = &'static [(&'static str, &'static str)];

/// The keys that [`Panels`] handles by itself.
const MOVES: Keys = &[
    (
        "1 2 3, tab, ←→",
        "go to a panel; the same number again shows its next tab",
    ),
    ("↑↓, j k", "select a row"),
    ("/", "show only rows with a text"),
    ("page up, page down, K J", "scroll the view on the right"),
    ("H L", "move the view sideways"),
    (", .", "show another tab of the view"),
    ("+ _", "make the view larger or smaller"),
    ("escape", "go back, or stop a command that is running"),
];

enum Kind<A> {
    /// The user has to agree.
    Ask(String, A),
    /// The user types a text.
    Type(Editor, String, A),
    Menu(Vec<Item<A>>, Rows),
    /// The user only reads.
    Tell(View),
}

struct Dialog<A> {
    title: String,
    kind: Kind<A>,
    area: Cell<Rect>,
}

/// What an event did.
#[derive(Clone, Debug, PartialEq)]
pub enum Did<A> {
    /// Nothing that the panels know about. It may be a command of the block.
    None,
    /// It has to be drawn again.
    Changed,
    /// Another row, page or panel is selected, so the view may have to change, too.
    Moved,
    /// The user wants to open the selected row.
    Open,
    /// The user went back from the view, or pressed Escape in a list.
    Back,
    /// The user agreed or chose this, with the typed text if there is one.
    Do(A, String),
}

/// How much room the view gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    #[default]
    Normal,
    Half,
    Full,
}

pub struct Panels<A> {
    pub panels: Vec<Panel>,
    focus: usize,
    /// The view has the focus, and not one of the panels.
    in_view: bool,
    pub view: View,
    /// Several things that the view can show. They replace its title.
    pub view_tabs: Vec<String>,
    view_tab: usize,
    size: Size,
    dialog: Option<Dialog<A>>,
    /// The user is typing a search text.
    searching: bool,
    message: Option<(String, bool, Instant)>,
    /// What is going on at the moment, such as `Pushing`.
    pub busy: Option<String>,
    /// A text of several lines that the user typed and then left with Escape.
    pub draft: String,
    /// Hints for the last row. [`Panels::hint`] sets them.
    pub hints: String,
    areas: Cell<[Rect; 8]>,
    view_area: Cell<Rect>,
}

fn style(focused: bool) -> Style {
    if focused {
        Style::new().fg(Color::Green).bold()
    } else {
        Style::new()
    }
}

fn width(text: &str) -> u16 {
    Span::raw(text).width() as u16
}

/// The titles of tabs, with the columns where they start.
fn titles(mut x: u16, tabs: &[String]) -> impl Iterator<Item = (u16, &str)> {
    tabs.iter().map(move |t| {
        let at = x;
        x += width(t) + 3;
        (at, t.as_str())
    })
}

fn draw_tabs(
    buffer: &mut Buffer,
    at: (u16, u16),
    end: u16,
    tabs: (&[String], usize),
    style: Style,
) {
    let (tabs, active) = tabs;
    for (tab, (x, title)) in titles(at.0, tabs).enumerate() {
        if x >= end {
            break;
        }
        let own = if tab == active && tabs.len() > 1 {
            Style::new().fg(Color::Green).bold()
        } else {
            style
        };
        if tab > 0 {
            buffer.set_string(x - 3, at.1, " - ", style);
        }
        buffer.set_stringn(x, at.1, title, usize::from(end - x), own);
    }
}

/// Draws a frame and returns the area inside.
fn frame(buffer: &mut Buffer, area: Rect, style: Style) -> Rect {
    // Some fonts have bold lines of another width.
    let style = style.not_bold();
    if area.width < 2 || area.height < 2 {
        return Rect::new(area.x, area.y, 0, 0);
    }
    let line = "─".repeat(usize::from(area.width) - 2);
    let (x, right) = (area.x, area.right() - 1);
    buffer.set_string(x, area.y, format!("╭{line}╮"), style);
    for y in area.y + 1..area.bottom() - 1 {
        buffer.set_string(x, y, "│", style);
        buffer.set_string(right, y, "│", style);
    }
    buffer.set_string(x, area.bottom() - 1, format!("╰{line}╯"), style);
    Rect::new(x + 1, area.y + 1, area.width - 2, area.height - 2)
}

fn contains(area: Rect, mouse: Mouse) -> bool {
    (area.x..area.right()).contains(&mouse.column) && (area.y..area.bottom()).contains(&mouse.row)
}

/// Breaks a text into lines of this width.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut now = String::new();
        for word in line.split(' ') {
            let mut word = word.to_owned();
            if !now.is_empty() && now.chars().count() + 1 + word.chars().count() > width {
                lines.push(std::mem::take(&mut now));
            } else if !now.is_empty() {
                now.push(' ');
            }
            while word.chars().count() > width.max(1) {
                let rest = word.chars().skip(width).collect();
                lines.push(word.chars().take(width).collect());
                word = rest;
            }
            now.push_str(&word);
        }
        lines.push(now);
    }
    lines
}

impl<A: Clone> Panels<A> {
    /// At most eight panels.
    pub fn new(panels: Vec<Panel>) -> Self {
        assert!((1..=8).contains(&panels.len()), "one to eight panels");
        Self {
            panels,
            focus: 0,
            in_view: false,
            view: View::default(),
            view_tabs: Vec::new(),
            view_tab: 0,
            size: Size::Normal,
            dialog: None,
            searching: false,
            message: None,
            busy: None,
            draft: String::new(),
            hints: String::new(),
            areas: Cell::default(),
            view_area: Cell::default(),
        }
    }

    /// The panel that has the focus, or had it before the view.
    pub fn focus(&self) -> usize {
        self.focus
    }

    pub fn set_focus(&mut self, panel: usize) {
        (self.focus, self.in_view) = (panel, false);
        self.searching = false;
    }

    pub fn is_in_view(&self) -> bool {
        self.in_view
    }

    pub fn view_tab(&self) -> usize {
        self.view_tab.min(self.view_tabs.len().saturating_sub(1))
    }

    pub fn set_view_tab(&mut self, tab: usize) {
        self.view_tab = tab;
    }

    pub fn enter_view(&mut self) {
        self.in_view = true;
    }

    pub fn leave_view(&mut self) {
        self.in_view = false;
    }

    pub fn panel(&self) -> &Panel {
        &self.panels[self.focus]
    }

    pub fn has_dialog(&self) -> bool {
        self.dialog.is_some()
    }

    fn open(&mut self, title: impl Into<String>, kind: Kind<A>) {
        self.searching = false;
        self.dialog = Some(Dialog {
            title: title.into(),
            kind,
            area: Cell::default(),
        });
    }

    /// Asks the user to agree before something happens.
    pub fn ask(&mut self, title: impl Into<String>, text: impl Into<String>, action: A) {
        self.open(title, Kind::Ask(text.into(), action));
    }

    /// Lets the user type a text. `lines` allows more than one line.
    pub fn type_in(&mut self, title: impl Into<String>, text: &str, lines: bool, action: A) {
        let hint = if lines {
            "enter: done   alt+enter: new line   esc: cancel"
        } else {
            "enter: done   esc: cancel"
        };
        let editor = Editor::new(text, lines);
        self.open(title, Kind::Type(editor, hint.into(), action));
    }

    pub fn menu(&mut self, title: impl Into<String>, items: Vec<Item<A>>) {
        let wide = items.iter().map(|i| i.key.chars().count()).max();
        let wide = wide.unwrap_or(0);
        let row = |i: &Item<A>| {
            let key = format!(" {:>wide$}  ", i.key);
            Line::from(vec![
                Span::styled(key, Style::new().fg(Color::Cyan)),
                Span::raw(i.text.clone()),
            ])
        };
        let mut rows = Rows::default();
        rows.set(items.iter().map(row).collect());
        self.open(title, Kind::Menu(items, rows));
    }

    /// Shows a text, such as the reason why something failed.
    pub fn tell(&mut self, title: impl Into<String>, lines: Vec<Line<'static>>) {
        let mut view = View::default();
        view.show("", lines);
        self.open(title, Kind::Tell(view));
    }

    /// Shows the most important keys in the last row.
    pub fn hint(&mut self, keys: Keys) {
        let short = keys.iter().take(8).map(|(k, text)| format!("{k}: {text}"));
        // The help comes first, because the row may be cut off.
        let all = std::iter::once("?: all keys".to_owned()).chain(short);
        self.hints = all.collect::<Vec<_>>().join("   ");
    }

    /// Lists all keys. `action` makes the action that stands for pressing one of them.
    pub fn help(&mut self, keys: &[Keys], action: impl Fn(&'static str) -> A) {
        let keys = keys.iter().flat_map(|k| k.iter());
        let mut items: Vec<_> = keys
            .map(|(key, text)| Item::new(key, *text, action(key)))
            .collect();
        items.push(Item::new("i", "how to move around", action("i")));
        self.menu("Keys", items);
    }

    /// Explains the keys that work in every block with panels, for `i` in the help.
    pub fn tell_moves(&mut self) {
        let row = |(keys, text): &(&'static str, &'static str)| {
            let keys = Span::styled(format!("{keys:>24}  "), Style::new().fg(Color::Cyan));
            Line::from(vec![keys, Span::raw(*text)])
        };
        self.tell("Moving around", MOVES.iter().map(row).collect());
    }

    /// Shows a short message in the last row for a few seconds.
    pub fn say(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), false, Instant::now()));
    }

    pub fn complain(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), true, Instant::now()));
    }

    /// Call this now and then. Returns whether a message has disappeared.
    pub fn tidy(&mut self) -> bool {
        self.message.take_if(|m| m.2.elapsed() > MESSAGE).is_some()
    }

    /// The name of a key as menus show it: `space`, `ctrl+a`.
    pub fn name(key: &Key) -> String {
        match key.name().as_str() {
            " " => "space".into(),
            name => name.replace("+key_", "+"),
        }
    }

    /// Handles a key. Commands of the block come back as [`Did::None`].
    pub fn key(&mut self, key: &Key) -> Did<A> {
        if !key.is_down() {
            return Did::None;
        }
        let name = Self::name(key);
        if self.dialog.is_some() {
            return self.dialog_key(key, &name);
        }
        if self.searching {
            return self.search_key(&name);
        }
        let count = self.panels.len();
        let new = match name.as_str() {
            "tab" | "arrow_right" | "l" if !self.in_view => (self.focus + 1) % count,
            "shift+tab" | "arrow_left" | "h" if !self.in_view => (self.focus + count - 1) % count,
            "tab" | "shift+tab" => self.focus,
            "," | "." if !self.view_tabs.is_empty() => {
                let count = self.view_tabs.len();
                let by = if name == "." { 1 } else { count - 1 };
                self.view_tab = (self.view_tab() + by) % count;
                return Did::Moved;
            }
            "+" => {
                self.size = match self.size {
                    Size::Normal => Size::Half,
                    _ => Size::Full,
                };
                return Did::Changed;
            }
            "_" => {
                self.size = match self.size {
                    Size::Full => Size::Half,
                    _ => Size::Normal,
                };
                return Did::Changed;
            }
            "page_up" | "page_down" => {
                let page = self.view.page();
                self.view
                    .scroll(if name == "page_up" { -page } else { page });
                return Did::Changed;
            }
            "K" | "shift+arrow_up" | "J" | "shift+arrow_down" => {
                let up = name == "K" || name == "shift+arrow_up";
                let by = WHEEL as isize;
                self.view.scroll(if up { -by } else { by });
                return Did::Changed;
            }
            "H" | "shift+arrow_left" => {
                self.view.shift(-8);
                return Did::Changed;
            }
            "L" | "shift+arrow_right" => {
                self.view.shift(8);
                return Did::Changed;
            }
            digit if digit.len() == 1 && ("1"..="8").contains(&digit) => {
                let panel = usize::from(digit.as_bytes()[0] - b'1');
                if panel >= count {
                    return Did::None;
                }
                if panel == self.focus && !self.in_view {
                    let panel = &mut self.panels[panel];
                    if panel.pages.len() == 1 {
                        return Did::None;
                    }
                    panel.tab = (panel.tab + 1) % panel.pages.len();
                }
                panel
            }
            "escape" if self.in_view => {
                self.in_view = false;
                return Did::Back;
            }
            _ if self.in_view => return self.view_key(&name),
            _ => return self.list_key(key, &name),
        };
        self.set_focus(new);
        Did::Moved
    }

    fn view_key(&mut self, name: &str) -> Did<A> {
        let moved = match name {
            "arrow_up" | "k" => self.view.scroll(-1),
            "arrow_down" | "j" => self.view.scroll(1),
            "home" => self.view.scroll(isize::MIN),
            "end" => self.view.scroll(isize::MAX),
            "arrow_left" | "h" => {
                self.view.shift(-8);
                true
            }
            "arrow_right" | "l" => {
                self.view.shift(8);
                true
            }
            _ => return Did::None,
        };
        if moved { Did::Changed } else { Did::None }
    }

    fn list_key(&mut self, key: &Key, name: &str) -> Did<A> {
        let rows = self.panels[self.focus].rows_mut();
        let action = match name {
            "arrow_up" | "k" => rows.step(-1),
            "arrow_down" | "j" => rows.step(1),
            "home" => rows.step(isize::MIN),
            "end" => rows.step(isize::MAX),
            "/" => {
                self.searching = true;
                return Did::Changed;
            }
            "enter" if key.action != "repeat" && rows.selected().is_some() => return Did::Open,
            "escape" if !rows.search().is_empty() => {
                rows.set_search("");
                return Did::Moved;
            }
            "escape" => return Did::Back,
            _ => return Did::None,
        };
        // An arrow at the end of the list is still not a command of the block.
        if action == Action::Changed {
            Did::Moved
        } else {
            Did::Changed
        }
    }

    fn search_key(&mut self, name: &str) -> Did<A> {
        let rows = self.panels[self.focus].rows_mut();
        let mut text = rows.search().to_owned();
        match name {
            "enter" => {
                self.searching = false;
                return Did::Changed;
            }
            "escape" => {
                self.searching = false;
                text.clear();
            }
            "arrow_up" => return self.moved(-1),
            "arrow_down" => return self.moved(1),
            "backspace" => {
                text.pop();
            }
            "ctrl+u" => text.clear(),
            "space" => text.push(' '),
            name if name.chars().count() == 1 => text.push_str(name),
            _ => return Did::Changed,
        }
        rows.set_search(&text);
        Did::Moved
    }

    fn moved(&mut self, by: isize) -> Did<A> {
        self.panels[self.focus].rows_mut().step(by);
        Did::Moved
    }

    fn dialog_key(&mut self, key: &Key, name: &str) -> Did<A> {
        let Some(dialog) = &mut self.dialog else {
            return Did::None;
        };
        if name == "escape" {
            if let Kind::Type(editor, ..) = &dialog.kind
                && editor.has_lines()
            {
                self.draft = editor.text();
            }
            self.dialog = None;
            return Did::Changed;
        }
        // A key that is still held must not answer the next question.
        let enter = name == "enter" && key.action != "repeat";
        let did = match &mut dialog.kind {
            Kind::Ask(_, action) if enter || name == "y" => Did::Do(action.clone(), String::new()),
            Kind::Ask(..) if name == "n" => {
                self.dialog = None;
                return Did::Changed;
            }
            Kind::Ask(..) => return Did::Changed,
            Kind::Type(editor, _, action) => {
                if !enter {
                    editor.key(key);
                    return Did::Changed;
                }
                Did::Do(action.clone(), editor.text())
            }
            Kind::Menu(items, rows) => {
                let chosen = items.iter().position(|i| i.key == name);
                let chosen = chosen.or_else(|| rows.selected().filter(|_| enter));
                if let Some(i) = chosen {
                    Did::Do(items[i].action.clone(), String::new())
                } else {
                    match name {
                        "arrow_up" | "k" => rows.step(-1),
                        "arrow_down" | "j" => rows.step(1),
                        "page_up" => rows.step(-rows.page()),
                        "page_down" => rows.step(rows.page()),
                        _ => Action::None,
                    };
                    return Did::Changed;
                }
            }
            Kind::Tell(view) => {
                match name {
                    "arrow_up" | "k" => view.scroll(-1),
                    "arrow_down" | "j" => view.scroll(1),
                    "page_up" => view.scroll(-view.page()),
                    "page_down" => view.scroll(view.page()),
                    _ if enter => {
                        self.dialog = None;
                        true
                    }
                    _ => false,
                };
                return Did::Changed;
            }
        };
        self.dialog = None;
        did
    }

    pub fn paste(&mut self, text: &str) -> Did<A> {
        if let Some(Dialog {
            kind: Kind::Type(editor, ..),
            ..
        }) = &mut self.dialog
        {
            editor.paste(text);
            return Did::Changed;
        }
        if self.searching && self.dialog.is_none() {
            let rows = self.panels[self.focus].rows_mut();
            let text = format!("{}{}", rows.search(), text.trim());
            rows.set_search(&text);
            return Did::Moved;
        }
        Did::None
    }

    pub fn mouse(&mut self, mouse: Mouse) -> Did<A> {
        if self.dialog.is_some() {
            return self.dialog_mouse(mouse);
        }
        let wheel = match mouse.what {
            Click::WheelUp => -(WHEEL as isize),
            Click::WheelDown => WHEEL as isize,
            Click::Left => 0,
            _ => return Did::None,
        };
        let view = self.view_area.get();
        if contains(view, mouse) {
            let tab = titles(view.x + 2, &self.view_tabs)
                .position(|(x, t)| x <= mouse.column && mouse.column < x + width(t));
            if let (0, Some(tab)) = (wheel, tab.filter(|_| mouse.row == view.y)) {
                self.view_tab = tab;
                return Did::Moved;
            } else if wheel != 0 {
                self.view.scroll(wheel);
            } else {
                self.in_view = true;
            }
            return Did::Changed;
        }
        let areas = self.areas.get();
        let Some(i) = (0..self.panels.len()).find(|i| contains(areas[*i], mouse)) else {
            return Did::None;
        };
        if wheel == 0 {
            let was = self.focus == i && !self.in_view;
            self.set_focus(i);
            if mouse.row == areas[i].y {
                if let Some(tab) = self.tab_at(i, mouse.column) {
                    self.panels[i].set_tab(tab);
                }
                return Did::Moved;
            }
            return match self.panels[i].rows_mut().mouse(mouse) {
                Action::Open if was => Did::Open,
                _ => Did::Moved,
            };
        }
        match self.panels[i].rows_mut().mouse(mouse) {
            Action::None => Did::None,
            _ if i == self.focus => Did::Moved,
            _ => Did::Changed,
        }
    }

    fn dialog_mouse(&mut self, mouse: Mouse) -> Did<A> {
        let Some(dialog) = &mut self.dialog else {
            return Did::None;
        };
        let inside = contains(dialog.area.get(), mouse);
        let did = match (&mut dialog.kind, mouse.what) {
            (Kind::Menu(items, rows), Click::Left) if inside => {
                if rows.mouse(mouse) == Action::None {
                    return Did::Changed;
                }
                match rows.selected() {
                    Some(i) => Did::Do(items[i].action.clone(), String::new()),
                    None => return Did::Changed,
                }
            }
            (Kind::Menu(_, rows), Click::WheelUp | Click::WheelDown) => {
                rows.mouse(mouse);
                return Did::Changed;
            }
            (Kind::Tell(view), Click::WheelUp) => {
                view.scroll(-(WHEEL as isize));
                return Did::Changed;
            }
            (Kind::Tell(view), Click::WheelDown) => {
                view.scroll(WHEEL as isize);
                return Did::Changed;
            }
            (_, Click::Left) if !inside => Did::Changed,
            _ => return Did::None,
        };
        self.dialog = None;
        did
    }

    /// Where the first tab of a panel starts, after the corner and the number.
    fn tabs_at(&self, i: usize) -> u16 {
        self.areas.get()[i].x + 5
    }

    fn tab_at(&self, i: usize, column: u16) -> Option<usize> {
        titles(self.tabs_at(i), &self.panels[i].tabs)
            .position(|(x, t)| x <= column && column < x + width(t))
    }

    /// Divides the pane into the areas of the panels and of the view.
    fn arrange(&self, area: Rect) {
        let area = Rect::new(area.x, area.y, area.width, area.height.saturating_sub(1));
        let wide = area.width >= WIDE;
        let (mut left, mut view) = (area, area);
        if self.size == Size::Full && self.in_view {
            left = Rect::ZERO;
        } else if self.size == Size::Full {
            view = Rect::ZERO;
        } else if wide {
            left.width = match self.size {
                Size::Half => area.width / 2,
                _ => area.width / 3,
            };
            view.x += left.width;
            view.width -= left.width;
        } else {
            left.height = match self.size {
                Size::Half => area.height / 2,
                _ => (area.height * 2 / 5).max(5),
            }
            .min(area.height);
            view.y += left.height;
            view.height -= left.height;
        }
        self.view_area.set(view);

        let count = self.panels.len();
        let mut heights = vec![0u16; count];
        // Every panel has a frame if they all fit. Otherwise only the one with the focus.
        let large = (0..count).filter(|i| !self.panels[*i].small || *i == self.focus);
        let large = large.count() as u16;
        let needed = large * 5 + (count as u16 - large) * 3;
        if left.height >= needed {
            let mut rest = left.height;
            for (i, height) in heights.iter_mut().enumerate() {
                if self.panels[i].small && i != self.focus {
                    *height = 3;
                    rest -= 3;
                }
            }
            let mut parts = large;
            for height in heights.iter_mut().filter(|h| **h == 0) {
                *height = rest / parts;
                rest -= *height;
                parts -= 1;
            }
        } else {
            let others = (count as u16 - 1).min(left.height.saturating_sub(3));
            for (i, height) in heights.iter_mut().enumerate() {
                *height = if i == self.focus {
                    left.height - others
                } else {
                    1
                };
            }
        }
        let mut areas = [Rect::ZERO; 8];
        let mut y = left.y;
        for (i, height) in heights.into_iter().enumerate() {
            let height = height.min(left.bottom().saturating_sub(y));
            areas[i] = Rect::new(left.x, y, left.width, height);
            y += height;
        }
        self.areas.set(areas);
    }

    pub fn draw(&self, buffer: &mut Buffer) {
        let area = buffer.area;
        if area.height < 5 || area.width < 20 {
            return;
        }
        self.arrange(area);
        for i in 0..self.panels.len() {
            self.draw_panel(buffer, i);
        }
        let view = self.view_area.get();
        if view.width > 2 && view.height > 1 {
            let inside = frame(buffer, view, style(self.in_view));
            let title = format!(" {} ", self.view.title);
            let width = usize::from(view.width).saturating_sub(4);
            if !self.view_tabs.is_empty() {
                let tabs = (self.view_tabs.as_slice(), self.view_tab());
                draw_tabs(
                    buffer,
                    (view.x + 2, view.y),
                    view.right() - 1,
                    tabs,
                    style(self.in_view),
                );
            } else if !self.view.title.is_empty() {
                buffer.set_stringn(view.x + 2, view.y, title, width, style(self.in_view));
            }
            self.view.draw(buffer, inside);
        }
        self.draw_foot(buffer);
        if let Some(dialog) = &self.dialog {
            dialog.draw(buffer);
        }
    }

    fn draw_panel(&self, buffer: &mut Buffer, i: usize) {
        let area = self.areas.get()[i];
        let panel = &self.panels[i];
        if area.height == 0 || area.width < 8 {
            return;
        }
        let focused = i == self.focus && !self.in_view;
        let border = style(focused);
        let inside = if area.height > 1 {
            Some(frame(buffer, area, border))
        } else {
            let line = "─".repeat(usize::from(area.width));
            buffer.set_string(area.x, area.y, line, border.not_bold());
            None
        };
        let end = area.right() - 1;
        buffer.set_string(area.x + 1, area.y, format!("[{}]", i + 1), border);
        let at = (self.tabs_at(i), area.y);
        draw_tabs(buffer, at, end, (&panel.tabs, panel.tab), border);
        let Some(inside) = inside else {
            // There is still room for the only row of a small panel.
            let last = titles(self.tabs_at(i), &panel.tabs).last();
            let x = last.map_or(area.x, |(x, t)| x + width(t)) + 1;
            if let (true, Some(row)) = (panel.small && x < end, panel.rows().row()) {
                buffer.set_string(x - 1, area.y, " ", Style::new());
                let (x, _) = buffer.set_line(x, area.y, row, end - x);
                buffer.set_stringn(x, area.y, " ", 1, Style::new());
            }
            return;
        };
        let rows = panel.rows();
        rows.draw(buffer, inside, focused);
        let place = rows.place();
        let width = place.len() as u16;
        if !panel.small && width + 4 < area.width && area.height > 2 {
            buffer.set_string(end - width - 1, area.bottom() - 1, place, border);
        }
    }

    fn draw_foot(&self, buffer: &mut Buffer) {
        let area = buffer.area;
        let (y, width) = (area.bottom() - 1, usize::from(area.width) - 2);
        let x = area.x + 1;
        let rows = self.panel().rows();
        let search = rows.search();
        if self.searching {
            let text = format!("Search: {search}█   enter: done   esc: clear");
            buffer.set_stringn(x, y, text, width, Style::new().fg(Color::Cyan));
        } else if let Some(busy) = &self.busy {
            buffer.set_stringn(x, y, busy, width, Style::new().fg(Color::Cyan));
        } else if let Some((text, bad, _)) = &self.message {
            let color = if *bad { Color::Red } else { Color::Yellow };
            buffer.set_stringn(x, y, text, width, Style::new().fg(color));
        } else if !search.is_empty() {
            let text = format!("Only rows with \"{search}\"   esc: show all");
            buffer.set_stringn(x, y, text, width, Style::new().fg(Color::Cyan));
        } else {
            buffer.set_stringn(x, y, &self.hints, width, Style::new().dim());
        }
    }
}

impl<A> Dialog<A> {
    fn draw(&self, buffer: &mut Buffer) {
        let screen = buffer.area;
        let most = screen.width.saturating_sub(4).clamp(16, 100);
        let hint = match &self.kind {
            Kind::Ask(..) => "enter: yes   esc: no",
            Kind::Type(_, hint, _) => hint.as_str(),
            Kind::Menu(..) => "enter: choose   esc: cancel",
            Kind::Tell(_) => "enter: close",
        };
        let least = (self.title.chars().count().max(hint.len()) + 6) as u16;
        let (width, height) = match &self.kind {
            Kind::Ask(text, _) => {
                let width = least.max(60).min(most);
                (width, wrap(text, usize::from(width) - 4).len())
            }
            Kind::Type(editor, ..) => (most.min(80), editor.text().split('\n').count().max(1)),
            Kind::Menu(items, rows) => {
                // The frame, the space around the key, and one at the end.
                let key = items.iter().map(|i| i.key.chars().count()).max();
                let text = items.iter().map(|i| i.text.chars().count()).max();
                let wide = (key.unwrap_or(0) + text.unwrap_or(0) + 6) as u16;
                (wide.max(least).max(40).min(most), rows.len())
            }
            Kind::Tell(view) => {
                let wide = view.lines().iter().map(Line::width).max().unwrap_or(0) as u16;
                (
                    wide.saturating_add(4).max(least).max(40).min(most),
                    view.lines().len(),
                )
            }
        };
        let height = (height as u16)
            .saturating_add(2)
            .min(screen.height.saturating_sub(2))
            .max(3);
        let area = Rect::new(
            screen.x + screen.width.saturating_sub(width) / 2,
            screen.y + screen.height.saturating_sub(height) / 2,
            width,
            height,
        )
        .intersection(screen);
        self.area.set(area);
        for y in area.y..area.bottom() {
            buffer.set_string(
                area.x,
                y,
                " ".repeat(usize::from(area.width)),
                Style::reset(),
            );
        }
        let border = Style::new().fg(Color::Green).bold();
        let inside = frame(buffer, area, border);
        let room = usize::from(area.width).saturating_sub(4);
        buffer.set_stringn(
            area.x + 2,
            area.y,
            format!(" {} ", self.title),
            room,
            border,
        );
        let y = area.bottom() - 1;
        buffer.set_stringn(area.x + 2, y, format!(" {hint} "), room, Style::new().dim());
        let text = Rect::new(
            inside.x + 1,
            inside.y,
            inside.width.saturating_sub(2),
            inside.height,
        );
        match &self.kind {
            Kind::Ask(question, _) => {
                let lines = wrap(question, usize::from(text.width));
                for (y, line) in (text.y..text.bottom()).zip(lines) {
                    buffer.set_string(text.x, y, line, Style::new());
                }
            }
            Kind::Type(editor, ..) => {
                let content = editor.text();
                let (line, column) = editor.cursor();
                let rows = usize::from(text.height).max(1);
                let top = (line + 1).saturating_sub(rows);
                // One column stays free for the cursor at the end of a line.
                let width = usize::from(text.width);
                let left = (column + 1).saturating_sub(width);
                for (y, row) in (text.y..text.bottom()).zip(content.split('\n').skip(top)) {
                    let row: String = row.chars().skip(left).collect();
                    buffer.set_stringn(text.x, y, row, width, Style::new());
                }
                let before = content.split('\n').nth(line).unwrap_or_default();
                let before: String = before.chars().skip(left).take(column - left).collect();
                let x = text.x + (Span::raw(before).width() as u16).min(text.width - 1);
                let at = Rect::new(x, text.y + (line - top) as u16, 1, 1);
                buffer.set_style(at.intersection(text), Style::new().reversed());
            }
            Kind::Menu(_, rows) => rows.draw(buffer, inside, true),
            Kind::Tell(view) => view.draw(buffer, text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list::tests::{click, key, text};

    #[derive(Clone, Debug, PartialEq)]
    enum Act {
        Drop,
        Name,
        One,
        Two,
    }

    fn panels() -> Panels<Act> {
        let mut panels = Panels::new(vec![
            Panel::new(&["Status"]).small(),
            Panel::new(&["Files", "Other"]),
            Panel::new(&["Commits"]),
        ]);
        let rows = |name: &str| (0..20).map(|i| Line::from(format!("{name} {i}"))).collect();
        panels.panels[1].page_mut(0).set(rows("file"));
        panels.panels[1].page_mut(1).set(rows("other"));
        panels.panels[2].page_mut(0).set(rows("commit"));
        panels.view.show(
            "Diff",
            (0..100).map(|i| format!("line {i}").into()).collect(),
        );
        panels.hints = "the hints".into();
        panels
    }

    fn drawn(panels: &Panels<Act>, width: u16, height: u16) -> String {
        let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
        panels.draw(&mut buffer);
        text(&buffer).join("\n")
    }

    #[test]
    fn every_panel_is_reached_with_the_keyboard() {
        let mut panels = panels();
        let screen = drawn(&panels, 120, 30);
        for part in [
            "[1]─Status",
            "[2]─Files",
            " - Other",
            "[3]─Commits",
            "Diff",
            "line 0",
            "the hints",
        ] {
            assert!(screen.contains(part), "{part}\n{screen}");
        }
        assert_eq!(panels.key(&key("2")), Did::Moved);
        assert_eq!(panels.key(&key("arrow_down")), Did::Moved);
        assert_eq!(panels.panel().selected(), Some(1));
        assert_eq!(panels.key(&key("enter")), Did::Open);
        // The same number again goes to the next tab, which has its own selection.
        assert_eq!(panels.key(&key("2")), Did::Moved);
        assert_eq!(
            (panels.panel().tab(), panels.panel().selected()),
            (1, Some(0))
        );
        assert_eq!(panels.key(&key("tab")), Did::Moved);
        assert_eq!(panels.focus(), 2);
        assert_eq!(panels.key(&key("tab")), Did::Moved);
        assert_eq!(panels.focus(), 0);
        assert_eq!(panels.key(&key("c")), Did::None, "a command of the block");
        assert_eq!(panels.key(&key("8")), Did::None);
    }

    #[test]
    fn the_view_scrolls_and_grows() {
        let mut panels = panels();
        drawn(&panels, 120, 30);
        panels.key(&key("page_down"));
        assert!(!drawn(&panels, 120, 30).contains("line 0 "));
        panels.enter_view();
        panels.key(&key("home"));
        assert!(drawn(&panels, 120, 30).contains("line 0 "));
        panels.key(&key("+"));
        panels.key(&key("+"));
        let full = drawn(&panels, 120, 30);
        assert!(
            !full.contains("Files") && full.contains("line 26"),
            "{full}"
        );
        assert_eq!(panels.key(&key("escape")), Did::Back);
        assert!(drawn(&panels, 120, 30).contains("Files"));
    }

    #[test]
    fn a_search_hides_rows() {
        let mut panels = panels();
        panels.set_focus(2);
        for name in ["/", "1", "9"] {
            panels.key(&key(name));
        }
        let screen = drawn(&panels, 120, 30);
        assert!(
            screen.contains("commit 19") && !screen.contains("commit 1 "),
            "{screen}"
        );
        assert_eq!(panels.panel().selected(), Some(19));
        panels.key(&key("enter"));
        assert_eq!(panels.key(&key("escape")), Did::Moved);
        assert_eq!(panels.panel().selected(), Some(19), "it stays selected");
        assert!(drawn(&panels, 120, 30).contains("commit 18"));
    }

    #[test]
    fn nothing_happens_before_the_user_agrees() {
        let mut panels = panels();
        panels.ask("Drop", "Really? This cannot be undone.", Act::Drop);
        assert!(drawn(&panels, 80, 20).contains("cannot be undone"));
        assert_eq!(panels.key(&key("2")), Did::Changed);
        assert_eq!(panels.focus(), 0, "the panels do not get the key");
        let mut held = key("enter");
        held.action = "repeat".into();
        assert_eq!(panels.key(&held), Did::Changed);
        assert_eq!(panels.key(&key("escape")), Did::Changed);
        assert!(!panels.has_dialog());

        panels.ask("Drop", "Really?", Act::Drop);
        assert_eq!(panels.key(&key("enter")), Did::Do(Act::Drop, String::new()));
        assert!(!panels.has_dialog());
        // A click beside the question means no.
        panels.ask("Drop", "Really?", Act::Drop);
        drawn(&panels, 80, 20);
        assert_eq!(panels.mouse(click(Click::Left, 0, 0)), Did::Changed);
        assert!(!panels.has_dialog());
    }

    #[test]
    fn dialogs_take_text_and_choices() {
        let mut panels = panels();
        panels.type_in("Name", "ab", false, Act::Name);
        for name in ["arrow_left", "x", "1"] {
            assert_eq!(panels.key(&key(name)), Did::Changed);
        }
        panels.paste("y");
        assert!(drawn(&panels, 80, 20).contains("ax1yb"));
        assert_eq!(
            panels.key(&key("enter")),
            Did::Do(Act::Name, "ax1yb".into())
        );

        let items = || {
            vec![
                Item::new("a", "First", Act::One),
                Item::new("b", "Second", Act::Two),
            ]
        };
        panels.menu("Choose", items());
        assert_eq!(panels.key(&key("b")), Did::Do(Act::Two, String::new()));
        panels.menu("Choose", items());
        panels.key(&key("arrow_down"));
        assert_eq!(panels.key(&key("enter")), Did::Do(Act::Two, String::new()));
        panels.menu("Choose", items());
        let screen = drawn(&panels, 80, 20);
        let row = screen.lines().position(|l| l.contains("First")).unwrap() as u16;
        assert_eq!(
            panels.mouse(click(Click::Left, 40, row)),
            Did::Do(Act::One, String::new())
        );
    }

    #[test]
    fn the_mouse_selects_tabs_and_rows() {
        let mut panels = panels();
        let screen = drawn(&panels, 120, 30);
        let find = |what: &str| {
            let (row, line) = screen
                .lines()
                .enumerate()
                .find(|l| l.1.contains(what))
                .unwrap();
            let at = line.find(what).unwrap();
            (line[..at].chars().count() as u16, row as u16)
        };
        let (x, y) = find("Other");
        assert_eq!(panels.mouse(click(Click::Left, x, y)), Did::Moved);
        assert_eq!((panels.focus(), panels.panel().tab()), (1, 1));
        let (x, y) = find("commit 3");
        assert_eq!(panels.mouse(click(Click::Left, x, y)), Did::Moved);
        assert_eq!((panels.focus(), panels.panel().selected()), (2, Some(3)));
        assert_eq!(panels.mouse(click(Click::Left, x, y)), Did::Open);
        let (x, y) = find("line 5");
        assert_eq!(panels.mouse(click(Click::WheelDown, x, y)), Did::Changed);
        assert!(!drawn(&panels, 120, 30).contains("line 0 "));
        assert_eq!(panels.mouse(click(Click::Left, x, y)), Did::Changed);
        assert!(panels.is_in_view());
    }

    #[test]
    fn the_view_can_have_tabs() {
        let mut panels = panels();
        panels.view_tabs = ["Logs", "Stats"].map(String::from).into();
        let screen = drawn(&panels, 120, 30);
        let top = screen.lines().next().unwrap();
        assert!(top.contains("Logs") && top.contains(" - Stats") && !top.contains("Diff"));
        assert_eq!(panels.key(&key(".")), Did::Moved);
        assert_eq!(panels.view_tab(), 1);
        panels.key(&key("."));
        assert_eq!(panels.view_tab(), 0);
        let x = top[..top.find("Stats").unwrap()].chars().count() as u16;
        assert_eq!(panels.mouse(click(Click::Left, x, 0)), Did::Moved);
        assert_eq!(panels.view_tab(), 1);
        panels.view_tabs.clear();
        assert_eq!(panels.view_tab(), 0);
    }

    #[test]
    fn it_fits_into_panes_of_any_size() {
        let mut panels = panels();
        panels.ask(
            "A title",
            "A question that is a bit longer than usual",
            Act::Drop,
        );
        for width in (0..130).step_by(7) {
            for height in 0..40 {
                drawn(&panels, width, height);
            }
        }
        panels.key(&key("escape"));
        panels.panels[0].rows_mut().set(vec!["on main".into()]);
        panels.set_focus(1);
        assert!(drawn(&panels, 60, 20).contains("Status on main ─"));
        for focus in 0..3 {
            panels.set_focus(focus);
            for height in 5..40 {
                let screen = drawn(&panels, 60, height);
                assert!(screen.contains("[1]") || height < 8, "{screen}");
            }
        }
    }
}
