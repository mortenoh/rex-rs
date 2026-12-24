use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Color, Style};
use rex_block::serde_json::{self, Value, json};
use rex_block::{Block, Click, Cx, Error, Event, Key, Method, Picture, Room, Spec};
use rex_draw::{Chart, Theme, X};
use serde::{Deserialize, Serialize};

use crate::data::{self, Points};

/// The number of points kept per series, unless configured.
const KEEP: usize = 5000;
const MOST: usize = 100_000;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    title: String,
    theme: Theme,
    time: bool,
    window: Option<f64>,
    keep: Option<usize>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Configure {
    title: Option<String>,
    theme: Option<Theme>,
    /// 0 turns the window off.
    window: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Remove {
    series: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct State {
    chart: Chart,
    keep: usize,
    table: bool,
}

pub struct Plot {
    state: State,
    /// The number of table rows scrolled back from the end.
    back: usize,
    /// The size of the pane when it was last drawn, to locate mouse events.
    size: std::cell::Cell<Rect>,
}

fn window(value: Option<f64>) -> Result<Option<f64>, Error> {
    match value {
        Some(w) if w < 0.0 || !w.is_finite() => {
            Err(Error::bad_request("window must be a positive number"))
        }
        other => Ok(other.filter(|w| *w > 0.0)),
    }
}

fn chart_area(area: Rect) -> Rect {
    Rect::new(area.x, area.y, area.width, area.height.saturating_sub(1))
}

impl Plot {
    fn points(&mut self, args: Value, replace: bool) -> Result<Value, Error> {
        let points: Points = serde_json::from_value(args).map_err(Error::bad_request)?;
        let State { chart, keep, .. } = &mut self.state;
        data::add(chart, points, replace, *keep).map_err(Error::bad_request)?;
        let count: usize = chart.series.iter().map(|s| s.points.len()).sum();
        Ok(json!({"series": chart.series.len(), "points": count}))
    }

    fn key(&mut self, key: &Key) -> bool {
        let page = usize::from(self.size.get().height.saturating_sub(4)).max(1);
        let State { chart, table, .. } = &mut self.state;
        let (min, max) = chart.range();
        let around = chart.cursor.unwrap_or((min + max) / 2.0);
        match key.name().as_str() {
            "t" => *table = !*table,
            "arrow_up" if *table => self.back += 1,
            "arrow_down" if *table => self.back = self.back.saturating_sub(1),
            "page_up" if *table => self.back += page,
            "page_down" if *table => self.back = self.back.saturating_sub(page),
            "arrow_left" => chart.step_cursor(false),
            "arrow_right" => chart.step_cursor(true),
            "+" => chart.zoom(around, 0.5),
            "-" => chart.zoom(around, 2.0),
            "0" => chart.view = None,
            "escape" => (chart.cursor, chart.view) = (None, None),
            _ => return false,
        }
        true
    }

    fn mouse(&mut self, what: Click, column: u16) -> bool {
        let State { chart, table, .. } = &mut self.state;
        if *table {
            match what {
                Click::WheelUp => self.back += 3,
                Click::WheelDown => self.back = self.back.saturating_sub(3),
                _ => return false,
            }
            return true;
        }
        let at = chart.x_at(chart_area(self.size.get()), column);
        match (what, at) {
            (Click::Move | Click::Left, Some(x)) => {
                let cursor = chart.nearest(x);
                std::mem::replace(&mut chart.cursor, cursor) != cursor
            }
            (Click::Move, None) => chart.cursor.take().is_some(),
            (Click::WheelUp, Some(x)) => {
                chart.zoom(x, 0.8);
                true
            }
            (Click::WheelDown, Some(x)) => {
                chart.zoom(x, 1.25);
                true
            }
            _ => false,
        }
    }

    /// Every x value with the values of all series, so that no information depends on
    /// colors or on a precise pointer.
    fn draw_table(&self, buffer: &mut Buffer, area: Rect) {
        let chart = &self.state.chart;
        let rgb = |c: [u8; 3]| Color::Rgb(c[0], c[1], c[2]);
        let base = Style::new().bg(rgb(chart.theme.surface()));
        let text = base.fg(rgb(chart.theme.text()));
        let quiet = base.fg(rgb(chart.theme.secondary_text()));
        buffer.set_style(area, base);
        let mut xs: Vec<f64> = chart
            .series
            .iter()
            .flat_map(|s| s.points.iter().map(|p| p.0))
            .collect();
        xs.sort_by(f64::total_cmp);
        xs.dedup();
        const WIDTH: u16 = 14;
        const X_WIDTH: u16 = 22;
        let columns = usize::from(area.width.saturating_sub(X_WIDTH) / WIDTH);
        let mut row = |y: u16, first: &str, rest: &mut dyn Iterator<Item = String>, style| {
            if y >= area.height {
                return;
            }
            let room = usize::from(area.width.min(X_WIDTH).saturating_sub(2));
            buffer.set_stringn(area.x + 1, area.y + y, first, room, style);
            for (i, cell) in rest.take(columns).enumerate() {
                let cell: String = cell.chars().take(usize::from(WIDTH) - 2).collect();
                let x = area.x + X_WIDTH + i as u16 * WIDTH;
                let cell = format!("{cell:>width$}", width = usize::from(WIDTH) - 2);
                buffer.set_stringn(x, area.y + y, cell, usize::from(WIDTH), style);
            }
        };
        row(0, &chart.title, &mut std::iter::empty(), text.bold());
        let mut names = chart.series.iter().map(|s| s.name.clone());
        let first = match chart.x {
            X::Time => "time",
            _ => "x",
        };
        row(1, first, &mut names, quiet);
        let rows = usize::from(area.height.saturating_sub(2));
        let end = xs.len().saturating_sub(self.back).max(rows.min(xs.len()));
        for (i, x) in xs[end.saturating_sub(rows)..end].iter().enumerate() {
            let mut values = chart.series.iter().map(|s| {
                let point = s.points.iter().rev().find(|p| p.0 == *x);
                point
                    .and_then(|p| p.1)
                    .map_or("-".into(), rex_draw::scale::number)
            });
            row(i as u16 + 2, &chart.x_label(*x), &mut values, text);
        }
    }
}

impl Block for Plot {
    type Options = Options;
    type State = State;

    fn spec() -> Spec {
        let series =
            json!({"type": "string", "description": "Name of the series. Defaults to \"value\"."});
        let kind = json!({"type": "string", "enum": ["line", "area", "scatter", "bar"], "description": "Defaults to line for a new series."});
        let number = json!({"type": ["number", "null"]});
        let place = json!({"type": ["number", "string"]});
        let points = json!({
            "series": series,
            "y": {"anyOf": [number, {"type": "array", "items": number}], "description": "One value or several. null leaves a gap."},
            "x": {"anyOf": [place, {"type": "array", "items": place}], "description": "As many values as y: numbers, ISO 8601 times or category names. Defaults to counting up, or to the current time on a time axis."},
            "kind": kind,
        });
        let theme = json!({"type": "string", "enum": ["dark", "light"]});
        Spec::new(
            "demo.rust.plot",
            "Plot",
            "A chart that scripts and agents can send data to.",
        )
        .options(json!({
            "title": {"type": "string"},
            "theme": theme,
            "time": {"type": "boolean", "description": "Use a time axis, so that values without x are placed at the current time."},
            "window": {"type": "number", "description": "Show only the latest part of the data: a number of x units, or seconds on a time axis."},
            "keep": {"type": "integer", "minimum": 1, "maximum": MOST, "description": "The number of points to keep per series. Defaults to 5000."},
        }))
        .mouse_movement()
        .method(
            Method::new("add", "Add points to a series. The chart updates immediately.")
                .args(points.clone())
                .returns_anything(),
        )
        .method(
            Method::new("set", "Replace all points of a series.")
                .args(points)
                .returns_anything(),
        )
        .method(
            Method::new("remove", "Remove a series, or all data if no series is given.")
                .args(json!({"series": {"type": ["string", "null"]}}))
                .action("remove_all", "Plot: Remove All Data", json!({})),
        )
        .method(
            Method::new("configure", "Change the title, theme or window.").args(json!({
                "title": {"type": ["string", "null"]},
                "theme": {"type": ["string", "null"]},
                "window": {"type": ["number", "null"], "description": "0 shows all data."},
            })),
        )
        .method(Method::new("data", "Get the chart with all its data.").returns_anything())
    }

    fn new(options: Options, saved: Option<State>, _: &mut Cx<'_>) -> Result<Self, Error> {
        let keep = options.keep.unwrap_or(KEEP);
        if !(1..=MOST).contains(&keep) {
            return Err(Error::bad_request(format!(
                "keep must be between 1 and {MOST}"
            )));
        }
        let state = match saved {
            Some(state) => state,
            None => State {
                chart: Chart {
                    title: options.title,
                    theme: options.theme,
                    x: if options.time { X::Time } else { X::Number },
                    window: window(options.window)?,
                    ..Chart::default()
                },
                keep,
                table: false,
            },
        };
        Ok(Self {
            state,
            back: 0,
            size: Rect::ZERO.into(),
        })
    }

    fn state(&self) -> State {
        self.state.clone()
    }

    fn call(&mut self, method: &str, args: Value, cx: &mut Cx<'_>) -> Result<Value, Error> {
        let chart = &mut self.state.chart;
        let result = match method {
            "add" => self.points(args, false)?,
            "set" => self.points(args, true)?,
            "remove" => {
                let Remove { series } = serde_json::from_value(args).map_err(Error::bad_request)?;
                if let Some(series) = series {
                    let at = chart.series.iter().position(|s| s.name == series);
                    let at = at.ok_or_else(|| Error::not_found(format!("no series {series:?}")))?;
                    chart.series.remove(at);
                } else {
                    chart.series.clear();
                    (chart.cursor, chart.view) = (None, None);
                    if let X::Names(_) = chart.x {
                        chart.x = X::Number;
                    }
                }
                json!({})
            }
            "configure" => {
                let new: Configure = serde_json::from_value(args).map_err(Error::bad_request)?;
                if new.window.is_some() {
                    chart.window = window(new.window)?;
                }
                chart.title = new.title.unwrap_or(std::mem::take(&mut chart.title));
                chart.theme = new.theme.unwrap_or(chart.theme);
                json!({})
            }
            "data" => return serde_json::to_value(&*chart).map_err(Error::internal),
            _ => return Err(Error::method_not_found(method)),
        };
        cx.redraw();
        Ok(result)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<'_>) {
        let changed = match event {
            Event::Key(key) if key.is_down() => self.key(&key),
            Event::Mouse(mouse) => self.mouse(mouse.what, mouse.column),
            _ => false,
        };
        if changed {
            cx.redraw();
        }
    }

    fn draw(&self, buffer: &mut Buffer) {
        let area = buffer.area;
        self.size.set(area);
        let chart = &self.state.chart;
        let above = chart_area(area);
        if self.state.table {
            self.draw_table(buffer, above);
        } else {
            chart.draw(buffer, above);
        }
        let rgb = |c: [u8; 3]| Color::Rgb(c[0], c[1], c[2]);
        let quiet = Style::new()
            .fg(rgb(chart.theme.secondary_text()))
            .bg(rgb(chart.theme.surface()));
        if area.height > above.height {
            let foot = Rect::new(area.x, above.bottom(), area.width, 1);
            buffer.set_style(foot, quiet);
            let hints = if self.state.table {
                "up/down: scroll   t: chart"
            } else if chart.series.is_empty() {
                "No data yet. Send some with the add method."
            } else {
                "left/right: values   +/-: zoom   0: fit   t: table"
            };
            let room = usize::from(area.width.saturating_sub(2));
            buffer.set_stringn(foot.x + 1, foot.y, hints, room, quiet);
        }
    }

    fn picture(&self, room: Room) -> Option<Picture> {
        if self.state.table {
            return None;
        }
        let area = Rect::new(0, 0, room.columns, room.rows);
        self.state.chart.picture(chart_area(area), room)
    }
}
