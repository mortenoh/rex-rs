use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;
use std::{env, fs};

use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Color, Style};
use rex_block::serde_json::{self, Value, json};
use rex_block::{Block, Click, Cx, Error, Event, Job, Key, Method, Mouse, Picture, Room, Spec};
use rex_draw::map::{Area, Classes, Map};
use rex_draw::{Theme, scale};
use rex_widgets::{Action, List};
use serde::{Deserialize, Serialize};

use crate::geojson::{self, Feature};

/// How often to look whether the file has been read.
const LOOK: Duration = Duration::from_millis(20);
/// The number of unknown names to report.
const UNKNOWN: usize = 20;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    path: Option<String>,
    name: Option<String>,
    title: Option<String>,
    theme: Theme,
}

/// Values that a script has sent.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Set {
    name: String,
    /// Sets with the same scale have the same colors for the same values.
    scale: String,
    /// By the id or name of the area.
    values: BTreeMap<String, Option<f64>>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct State {
    path: Option<String>,
    /// The property with the names of the areas.
    name: Option<String>,
    title: Option<String>,
    theme: Theme,
    names: bool,
    classes: Classes,
    sets: Vec<Set>,
    /// The name of the set or property that is shown.
    shown: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    path: String,
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetValues {
    values: BTreeMap<String, Option<f64>>,
    name: Option<String>,
    scale: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Name {
    name: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Configure {
    title: Option<String>,
    theme: Option<Theme>,
    names: Option<bool>,
    classes: Option<Classes>,
    show: Option<String>,
}

pub struct MapBlock {
    state: State,
    features: Vec<Feature>,
    map: Map,
    /// The features on the map, in the order of `map.areas`.
    on_map: Vec<usize>,
    /// The areas that were entered, from the outermost to the current one.
    path: Vec<usize>,
    reading: Option<Job<Vec<Feature>>>,
    message: Option<String>,
    /// All features by name, while the list is open.
    list: Option<List>,
    /// Where a mouse button was pressed, and whether the mouse has moved since then.
    drag: Option<(Mouse, bool)>,
    /// The size of the pane when it was last drawn.
    size: Cell<Rect>,
}

fn expand(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => path.into(),
    }
}

fn map_area(area: Rect) -> Rect {
    Rect::new(area.x, area.y, area.width, area.height.saturating_sub(1))
}

impl MapBlock {
    fn open(&mut self, path: &str, name: Option<String>, cx: &mut Cx<'_>) {
        self.state.path = Some(path.into());
        self.state.name = name.clone();
        self.features.clear();
        self.path.clear();
        self.list = None;
        self.message = None;
        self.update();
        let file = expand(path);
        self.reading = Some(Job::new(move || {
            let bytes = fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            geojson::read(&bytes, name.as_deref())
        }));
        cx.wake_in(LOOK);
        cx.redraw();
    }

    /// The sets of values, and the numbers in the file.
    fn choices(&self) -> Vec<String> {
        let mut names: Vec<_> = self.state.sets.iter().map(|s| s.name.clone()).collect();
        let numbers = self.features.iter().flat_map(|f| f.numbers.keys());
        let mut numbers: Vec<_> = numbers.collect::<HashSet<_>>().into_iter().collect();
        numbers.sort();
        for name in numbers {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        names
    }

    fn value(set: &Set, feature: &Feature) -> Option<f64> {
        let by_id = set.values.get(&feature.id);
        *by_id.or_else(|| set.values.get(&feature.name))?
    }

    /// The value of a feature for the shown set or property.
    fn shown_value(&self, feature: &Feature) -> Option<f64> {
        let shown = self.state.shown.as_ref()?;
        match self.state.sets.iter().find(|s| s.name == *shown) {
            Some(set) => Self::value(set, feature),
            None => feature.numbers.get(shown).copied(),
        }
    }

    /// The features directly inside an area. Without an area, those that are in no other.
    fn inside(&self, parent: Option<usize>) -> Vec<usize> {
        let all = self.features.iter().enumerate();
        if let Some(parent) = parent {
            let id = Some(&self.features[parent].id);
            return all
                .filter(|(_, f)| f.parent.as_ref() == id)
                .map(|(i, _)| i)
                .collect();
        }
        let ids: HashSet<_> = self.features.iter().map(|f| &f.id).collect();
        let outer = |f: &Feature| {
            let parent = f.parent.as_ref();
            parent.is_none_or(|p| *p == f.id || !ids.contains(p))
        };
        all.filter(|(_, f)| outer(f)).map(|(i, _)| i).collect()
    }

    /// Puts the current areas and values on the map.
    fn update(&mut self) {
        let choices = self.choices();
        let known = |s: &String| choices.contains(s);
        if !self.state.shown.as_ref().is_some_and(known) {
            self.state.shown = choices.first().cloned();
        }
        let selected = self.map.selected.and_then(|i| self.on_map.get(i)).copied();
        self.on_map = self.inside(self.path.last().copied());
        if self.on_map.is_empty() {
            // A file where areas belong to each other in a circle.
            self.on_map = (0..self.features.len()).collect();
        }
        let area = |i: &usize| {
            let f = &self.features[*i];
            Area {
                name: f.name.clone(),
                shape: f.shape.clone(),
                value: self.shown_value(f),
            }
        };
        self.map.areas = self.on_map.iter().map(area).collect();
        self.map.selected = self.on_map.iter().position(|i| Some(*i) == selected);
        self.map.theme = self.state.theme;
        self.map.names = self.state.names;
        self.map.title = self.title();
        // Sets with the same scale share their limits.
        let set = |s: &&Set| Some(&s.name) == self.state.shown.as_ref();
        let values: Vec<f64> = match self.state.sets.iter().find(set) {
            Some(shown) => {
                let sets = self.state.sets.iter().filter(|s| s.scale == shown.scale);
                let on_map = |s| self.on_map.iter().map(move |i| (s, *i));
                sets.flat_map(on_map)
                    .filter_map(|(s, i)| Self::value(s, &self.features[i]))
                    .collect()
            }
            None => self.map.areas.iter().filter_map(|a| a.value).collect(),
        };
        self.map.limits = self.state.classes.limits(values);
    }

    fn title(&self) -> String {
        let path = self.state.path.as_deref().unwrap_or_default();
        let stem = PathBuf::from(path);
        let stem = stem.file_stem().unwrap_or_default().to_string_lossy();
        let mut title = match &self.state.title {
            Some(title) if !title.is_empty() => title.clone(),
            _ if path.is_empty() => "Map".into(),
            _ => stem.into_owned(),
        };
        for i in &self.path {
            title.push_str(&format!(" / {}", self.features[*i].name));
        }
        if let Some(shown) = self.state.shown.as_ref().filter(|s| !s.is_empty()) {
            title.push_str(&format!(": {shown}"));
        }
        title
    }

    /// Shows the areas inside the selected one, or else zooms to it.
    fn enter(&mut self) {
        let Some(selected) = self.map.selected else {
            return;
        };
        let feature = self.on_map[selected];
        if !self.path.contains(&feature) && !self.inside(Some(feature)).is_empty() {
            self.path.push(feature);
            self.map.fit();
            self.update();
        } else {
            self.map.zoom_to(map_area(self.size.get()), selected);
        }
    }

    /// Undoes one step: the zoom, the area that was entered, or the selection.
    fn back(&mut self) {
        if self.map.is_zoomed() {
            self.map.fit();
        } else if let Some(left) = self.path.pop() {
            self.update();
            self.map.selected = self.on_map.iter().position(|i| *i == left);
        } else {
            self.map.selected = None;
        }
    }

    /// Selects a feature, also when it is inside another area.
    fn go_to(&mut self, feature: usize) {
        let mut path = Vec::new();
        let mut at = &self.features[feature];
        while let Some(parent) = &at.parent {
            let up = self.features.iter().position(|f| f.id == *parent);
            let Some(up) = up.filter(|up| *up != feature && !path.contains(up)) else {
                break;
            };
            path.insert(0, up);
            at = &self.features[up];
        }
        if path != self.path {
            self.path = path;
            self.map.fit();
            self.update();
        }
        self.map.selected = self.on_map.iter().position(|i| *i == feature);
    }

    fn step(&mut self, by: isize) {
        // In alphabetical order, because the order in the file means nothing to a reader.
        let mut order: Vec<_> = (0..self.map.areas.len()).collect();
        order.sort_by_key(|i| self.map.areas[*i].name.to_lowercase());
        let count = order.len() as isize;
        if count == 0 {
            return;
        }
        let selected = self.map.selected;
        let at = order.iter().position(|i| Some(*i) == selected);
        let next = match at {
            Some(at) => (at as isize + by).rem_euclid(count),
            None if by > 0 => 0,
            None => count - 1,
        };
        self.map.selected = Some(order[next as usize]);
    }

    /// Shows the next set of values.
    fn next_values(&mut self, by: isize) {
        let choices = self.choices();
        let at = choices
            .iter()
            .position(|c| Some(c) == self.state.shown.as_ref());
        let at = at.map_or(0, |at| at as isize + by);
        let next = at.rem_euclid(choices.len().max(1) as isize);
        self.state.shown = choices.get(next as usize).cloned();
        self.update();
    }

    fn open_list(&mut self) {
        let row = |f: &Feature| match self.shown_value(f) {
            Some(value) => format!("{}   {}", f.name, scale::number(value)),
            None => f.name.clone(),
        };
        let mut list = List::new(self.features.iter().map(row));
        if let Some(i) = self.map.selected {
            list.select(self.on_map[i]);
        }
        self.list = Some(list);
    }

    fn in_list(&mut self, action: Action) -> bool {
        let Some(list) = &self.list else { return false };
        if action == Action::Open {
            let selected = list.selected();
            self.list = None;
            if let Some(feature) = selected {
                self.go_to(feature);
            }
        }
        action != Action::None
    }

    fn key(&mut self, key: &Key) -> bool {
        if let Some(list) = &mut self.list {
            let action = list.key(key);
            if key.key == "escape" && action == Action::None {
                self.list = None;
                return true;
            }
            return self.in_list(action);
        }
        let area = map_area(self.size.get());
        match key.name().as_str() {
            "arrow_left" => self.map.pan(area, -0.2, 0.0),
            "arrow_right" => self.map.pan(area, 0.2, 0.0),
            "arrow_up" => self.map.pan(area, 0.0, -0.2),
            "arrow_down" => self.map.pan(area, 0.0, 0.2),
            "+" => self.map.zoom(area, None, 1.5),
            "-" => self.map.zoom(area, None, 1.0 / 1.5),
            "0" => self.map.fit(),
            "tab" => self.step(1),
            "shift+tab" => self.step(-1),
            "enter" => self.enter(),
            "escape" => self.back(),
            "v" => self.next_values(1),
            "V" => self.next_values(-1),
            "/" | "t" if !self.features.is_empty() => self.open_list(),
            "n" => {
                self.state.names = !self.state.names;
                self.update();
            }
            "c" => {
                self.state.classes = match self.state.classes {
                    Classes::Ranges => Classes::Counts,
                    Classes::Counts => Classes::Ranges,
                };
                self.update();
            }
            _ => return false,
        }
        true
    }

    fn mouse(&mut self, mouse: Mouse) -> bool {
        if let Some(list) = &mut self.list {
            let action = list.mouse(mouse);
            return self.in_list(action);
        }
        let area = map_area(self.size.get());
        let found = self.map.find(area, mouse.column, mouse.row);
        match (mouse.what, self.drag) {
            (Click::Move, Some((from, _))) => {
                let by = |to: u16, from: u16| i32::from(to) - i32::from(from);
                let (columns, rows) = (by(mouse.column, from.column), by(mouse.row, from.row));
                self.drag = Some((mouse, true));
                self.map.drag(area, columns, rows);
                true
            }
            (Click::Move, None) if found.is_some() => {
                std::mem::replace(&mut self.map.selected, found) != found
            }
            (Click::Left, _) => {
                self.drag = Some((mouse, false));
                false
            }
            (Click::Release, Some((_, moved))) => {
                self.drag = None;
                if moved {
                    return false;
                }
                let again = found.is_some() && self.map.selected == found;
                self.map.selected = found;
                if again {
                    self.enter();
                }
                true
            }
            (Click::WheelUp | Click::WheelDown, _) => {
                let factor = if mouse.what == Click::WheelUp {
                    1.25
                } else {
                    0.8
                };
                self.map.zoom(area, Some((mouse.column, mouse.row)), factor);
                true
            }
            _ => false,
        }
    }

    fn set(&mut self, args: SetValues) -> Value {
        let name = args.name.unwrap_or_else(|| "value".into());
        let set = Set {
            scale: args.scale.unwrap_or_else(|| name.clone()),
            values: args.values,
            name: name.clone(),
        };
        let features = self.features.iter();
        let known: HashSet<_> = features.flat_map(|f| [&f.id, &f.name]).collect();
        let unknown = set.values.keys().filter(|k| !known.contains(k));
        let unknown: Vec<_> = unknown.cloned().collect();
        let matched = set.values.len() - unknown.len();
        match self.state.sets.iter_mut().find(|s| s.name == name) {
            Some(old) => *old = set,
            None => self.state.sets.push(set),
        }
        self.state.shown = Some(name);
        self.update();
        json!({
            "matched": matched,
            "unknown": unknown.iter().take(UNKNOWN).collect::<Vec<_>>(),
            "reading": self.reading.is_some(),
        })
    }

    fn footer(&self) -> String {
        if let Some(message) = &self.message {
            return message.clone();
        }
        if self.reading.is_some() {
            return "Reading the file ...".into();
        }
        if let Some(list) = &self.list {
            return format!(
                "Search: {}_   enter: show on the map   esc: map",
                list.search()
            );
        }
        if self.features.is_empty() {
            return "Open a GeoJSON file with the open method.".into();
        }
        let hints = "tab: next   enter: go in   +/-: zoom   /: search   n: names   v: values";
        match self.map.selected.and_then(|i| self.map.areas.get(i)) {
            Some(area) => {
                let value = area.value.map_or("no data".into(), scale::number);
                let value = if self.map.limits.is_empty() {
                    String::new()
                } else {
                    format!("   {value}")
                };
                format!("{}{value}", area.name)
            }
            None => hints.into(),
        }
    }

    fn data(&self) -> Value {
        let areas = self.on_map.iter().zip(&self.map.areas);
        let areas = areas
            .map(|(i, a)| json!({"id": self.features[*i].id, "name": a.name, "value": a.value}));
        let selected = self.map.selected.map(|i| &self.map.areas[i].name);
        json!({
            "title": self.map.title,
            "message": self.message,
            "reading": self.reading.is_some(),
            "features": self.features.len(),
            "selected": selected,
            "shown": self.state.shown,
            "choices": self.choices(),
            "limits": self.map.limits,
            "areas": areas.collect::<Vec<_>>(),
        })
    }
}

impl Block for MapBlock {
    type Options = Options;
    type State = State;

    fn spec() -> Spec {
        let string = json!({"type": "string"});
        let maybe = json!({"type": ["string", "null"]});
        let theme = json!({"type": "string", "enum": ["dark", "light"]});
        let name = json!({"type": ["string", "null"], "description": "The property that has the names of the areas. By default the usual ones are tried."});
        Spec::new("demo.rust.map", "Map", "Shows a GeoJSON file as a map, colored by values.")
            .options(json!({
                "path": {"type": "string", "description": "The GeoJSON file to open."},
                "name": name,
                "title": string,
                "theme": theme,
            }))
            .mouse_movement()
            .method(Method::new("open", "Open a GeoJSON file.").args(json!({"path": string, "name": name})))
            .method(
                Method::new("set", "Color the areas by values. Returns how many of the names are on the map.")
                    .args(json!({
                        "values": {"type": "object", "description": "Values by the id or name of the area."},
                        "name": {"type": ["string", "null"], "description": "What the values are. A map can have several sets. Defaults to \"value\"."},
                        "scale": {"type": ["string", "null"], "description": "Sets with the same scale use the same colors for the same values, for example the months of a year. Defaults to the name."},
                    }))
                    .returns_anything(),
            )
            .method(Method::new("remove", "Remove a set of values, or all of them without a name.").args(json!({"name": maybe})))
            .method(Method::new("select", "Select an area by its id or name, or none.").args(json!({"name": maybe})))
            .method(Method::new("configure", "Change how the map looks.").args(json!({
                "title": maybe,
                "theme": {"type": ["string", "null"]},
                "names": {"type": ["boolean", "null"]},
                "classes": {"type": ["string", "null"], "description": "ranges: every color covers the same range of values. counts: every color has about the same number of areas."},
                "show": {"type": ["string", "null"], "description": "The set of values or the property of the file to show."},
            })))
            .method(Method::new("data", "Get the areas on the map with their values.").returns_anything())
    }

    fn new(options: Options, saved: Option<State>, cx: &mut Cx<'_>) -> Result<Self, Error> {
        let state = saved.unwrap_or(State {
            path: options.path,
            name: options.name,
            title: options.title,
            theme: options.theme,
            names: true,
            classes: Classes::default(),
            sets: Vec::new(),
            shown: None,
        });
        let mut block = Self {
            state,
            features: Vec::new(),
            map: Map::default(),
            on_map: Vec::new(),
            path: Vec::new(),
            reading: None,
            message: None,
            list: None,
            drag: None,
            size: Rect::ZERO.into(),
        };
        let shown = block.state.shown.clone();
        match block.state.path.clone() {
            Some(path) => block.open(&path, block.state.name.clone(), cx),
            None => block.update(),
        }
        // The file may have to be read before this exists.
        block.state.shown = shown;
        Ok(block)
    }

    fn state(&self) -> State {
        self.state.clone()
    }

    fn call(&mut self, method: &str, args: Value, cx: &mut Cx<'_>) -> Result<Value, Error> {
        let result = match method {
            "open" => {
                let Open { path, name } =
                    serde_json::from_value(args).map_err(Error::bad_request)?;
                self.open(&path, name, cx);
                json!({})
            }
            "set" => {
                let args = serde_json::from_value(args).map_err(Error::bad_request)?;
                self.set(args)
            }
            "remove" => {
                let Name { name } = serde_json::from_value(args).map_err(Error::bad_request)?;
                let count = self.state.sets.len();
                let stays = |s: &Set| name.as_ref().is_some_and(|n| *n != s.name);
                self.state.sets.retain(stays);
                if let Some(name) = name
                    && self.state.sets.len() == count
                {
                    return Err(Error::not_found(format!("no values named {name:?}")));
                }
                self.update();
                json!({})
            }
            "select" => {
                let Name { name } = serde_json::from_value(args).map_err(Error::bad_request)?;
                match name {
                    None => self.map.selected = None,
                    Some(name) => {
                        let same = |f: &Feature| f.id == name || f.name == name;
                        let found = self.features.iter().position(same);
                        let found = found
                            .ok_or_else(|| Error::not_found(format!("no area named {name:?}")))?;
                        self.go_to(found);
                    }
                }
                json!({})
            }
            "configure" => {
                let new: Configure = serde_json::from_value(args).map_err(Error::bad_request)?;
                if let Some(show) = new.show {
                    if !self.choices().contains(&show) {
                        return Err(Error::not_found(format!("no values named {show:?}")));
                    }
                    self.state.shown = Some(show);
                }
                self.state.title = new.title.or(self.state.title.take());
                self.state.theme = new.theme.unwrap_or(self.state.theme);
                self.state.names = new.names.unwrap_or(self.state.names);
                self.state.classes = new.classes.unwrap_or(self.state.classes);
                self.update();
                json!({})
            }
            "data" => return Ok(self.data()),
            _ => return Err(Error::method_not_found(method)),
        };
        cx.redraw();
        Ok(result)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<'_>) {
        let changed = match event {
            Event::Key(key) if key.is_down() => self.key(&key),
            Event::Mouse(mouse) => self.mouse(mouse),
            Event::Paste(text) if self.list.is_some() => {
                self.list.iter_mut().for_each(|l| l.paste(&text));
                true
            }
            _ => false,
        };
        if changed {
            cx.redraw();
        }
    }

    fn wake(&mut self, cx: &mut Cx<'_>) {
        let Some(job) = &self.reading else { return };
        let Some(result) = job.poll() else {
            return cx.wake_in(LOOK);
        };
        self.reading = None;
        match result {
            Ok(features) => self.features = features,
            Err(e) => self.message = Some(e),
        }
        self.map.fit();
        self.update();
        cx.redraw();
    }

    fn draw(&self, buffer: &mut Buffer) {
        let area = buffer.area;
        self.size.set(area);
        let above = map_area(area);
        let rgb = |c: [u8; 3]| Color::Rgb(c[0], c[1], c[2]);
        let theme = self.state.theme;
        let base = Style::new().bg(rgb(theme.surface()));
        if let Some(list) = &self.list {
            buffer.set_style(above, base.fg(rgb(theme.text())));
            list.draw(buffer, above);
        } else {
            self.map.draw(buffer, above);
        }
        if area.height > above.height {
            let foot = Rect::new(area.x, above.bottom(), area.width, 1);
            let selected = self.map.selected.is_some() && self.list.is_none();
            let color = if selected || self.message.is_some() {
                theme.text()
            } else {
                theme.secondary_text()
            };
            let style = base.fg(rgb(color));
            buffer.set_style(foot, style);
            let room = usize::from(area.width.saturating_sub(2));
            buffer.set_stringn(foot.x + 1, foot.y, self.footer(), room, style);
        }
    }

    fn picture(&self, room: Room) -> Option<Picture> {
        if self.list.is_some() {
            return None;
        }
        let area = Rect::new(0, 0, room.columns, room.rows);
        self.map.picture(map_area(area), room)
    }
}
