use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Color as TextColor, Style};
use rex_block::{Picture, Room};
use serde::{Deserialize, Serialize};

use crate::scale::{self, Rows, widen};
use crate::{Canvas, Color, Theme};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Line,
    Area,
    Scatter,
    Bar,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub name: String,
    pub kind: Kind,
    /// Pairs of x and y. A missing y leaves a gap in the line.
    pub points: Vec<(f64, Option<f64>)>,
}

/// The meaning of x values.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum X {
    #[default]
    Number,
    /// Unix timestamps in seconds, shown in the local time zone.
    Time,
    /// Categories. The x value is an index into the names.
    Names(Vec<String>),
}

/// A chart with one shared pair of axes. Draw it with [`Chart::picture`] for the marks
/// and [`Chart::draw`] for the text, using the same area for both.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chart {
    pub title: String,
    pub x: X,
    /// At most eight, because there are only eight distinguishable colors.
    pub series: Vec<Series>,
    pub theme: Theme,
    /// Shows only the latest part of the data, of this width.
    pub window: Option<f64>,
    /// The visible range of x after zooming.
    pub view: Option<(f64, f64)>,
    /// The x position whose values are shown.
    pub cursor: Option<f64>,
}

/// Rows above and below the plot: title, legend, and x labels.
const ABOVE: u16 = 2;
const BELOW: u16 = 1;
/// Above this number of visible points, scatter markers get smaller.
const MANY: usize = 1500;

struct Layout {
    plot: Rect,
    y: Rows,
    labels: Vec<(u16, String)>,
    min: f64,
    max: f64,
    /// The distance between neighboring bars, or 0 without bars.
    band: f64,
}

fn text_color(c: Color) -> TextColor {
    TextColor::Rgb(c[0], c[1], c[2])
}

fn length(text: &str) -> u16 {
    text.chars().count().min(1000) as u16
}

fn bounds(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    values
        .filter(|v| v.is_finite())
        .fold(None, |all, v| match all {
            None => Some((v, v)),
            Some((min, max)) => Some((v.min(min), v.max(max))),
        })
}

impl Chart {
    fn band(&self) -> f64 {
        let bars = self.series.iter().filter(|s| s.kind == Kind::Bar);
        let mut all: Vec<_> = bars.flat_map(|s| &s.points).map(|p| p.0).collect();
        if all.is_empty() {
            return 0.0;
        }
        if matches!(self.x, X::Names(_)) {
            return 1.0;
        }
        all.sort_by(f64::total_cmp);
        let gaps = all.windows(2).map(|w| w[1] - w[0]).filter(|g| *g > 0.0);
        let least = gaps.fold(f64::INFINITY, f64::min);
        if least.is_finite() { least } else { 1.0 }
    }

    /// The range of x for all the data.
    pub fn full_range(&self) -> (f64, f64) {
        let all = self.series.iter().flat_map(|s| &s.points).map(|p| p.0);
        let (min, max) = bounds(all).unwrap_or((0.0, 1.0));
        let min = self.window.map_or(min, |w| min.max(max - w));
        // Leave room for half a bar, or for markers at the edge.
        let scatter = self.series.iter().any(|s| s.kind == Kind::Scatter);
        let margin = if scatter { (max - min) * 0.015 } else { 0.0 };
        let margin = margin.max(self.band() / 2.0);
        widen(min - margin, max + margin)
    }

    /// The visible range of x.
    pub fn range(&self) -> (f64, f64) {
        self.view.unwrap_or_else(|| self.full_range())
    }

    fn layout(&self, area: Rect) -> Option<Layout> {
        if area.width < 12 || area.height < ABOVE + BELOW + 2 {
            return None;
        }
        let (min, max) = self.range();
        let visible = self.series.iter().flat_map(|s| {
            let zero = matches!(s.kind, Kind::Bar | Kind::Area).then_some(0.0);
            let points = s.points.iter().filter(|p| (min..=max).contains(&p.0));
            points.filter_map(|p| p.1).chain(zero)
        });
        let (low, high) = bounds(visible).unwrap_or((0.0, 1.0));
        // Start at zero if that wastes little space.
        let low = if low > 0.0 && low < high * 0.3 {
            0.0
        } else {
            low
        };
        let rows = area.height - ABOVE - BELOW;
        let y = Rows::new(low, high, rows);
        let ticks: Vec<_> = y.ticks().collect();
        let largest = ticks.iter().fold(0.0, |m: f64, t| m.max(t.1.abs()));
        let label = |(row, v)| (row, scale::tick(v, y.step, largest));
        let labels: Vec<_> = ticks.into_iter().map(label).collect();
        let widest = labels.iter().map(|l| length(&l.1)).max().unwrap_or(0);
        let gutter = (widest + 2).min(area.width / 2);
        Some(Layout {
            plot: Rect::new(
                area.x + gutter,
                area.y + ABOVE,
                area.width - gutter - 1,
                rows,
            ),
            y,
            labels,
            min,
            max,
            band: self.band(),
        })
    }

    /// The value of x at a column of the terminal, or `None` outside the plot.
    pub fn x_at(&self, area: Rect, column: u16) -> Option<f64> {
        let l = self.layout(area)?;
        let into = column.checked_sub(l.plot.x).filter(|c| *c < l.plot.width)?;
        let share = (f64::from(into) + 0.5) / f64::from(l.plot.width);
        Some(l.min + share * (l.max - l.min))
    }

    /// The nearest x in the data that is visible.
    pub fn nearest(&self, x: f64) -> Option<f64> {
        let (min, max) = self.range();
        let all = self.series.iter().flat_map(|s| &s.points);
        let near = all.filter(|p| p.1.is_some() && (min..=max).contains(&p.0));
        near.map(|p| p.0)
            .min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs()))
    }

    /// Moves the cursor to the next point in the data, or to the previous one.
    pub fn step_cursor(&mut self, forward: bool) {
        let (min, max) = self.range();
        let all = self.series.iter().flat_map(|s| &s.points);
        let visible = all.filter(|p| p.1.is_some() && (min..=max).contains(&p.0));
        let all: Vec<_> = visible.map(|p| p.0).collect();
        let Some(at) = self.cursor else {
            self.cursor = bounds(all.into_iter()).map(|b| if forward { b.0 } else { b.1 });
            return;
        };
        let next = if forward {
            all.into_iter().filter(|x| *x > at).min_by(f64::total_cmp)
        } else {
            all.into_iter().filter(|x| *x < at).max_by(f64::total_cmp)
        };
        self.cursor = next.or(self.cursor);
    }

    /// Zooms in for factors below 1 and out for factors above 1, keeping `around` in
    /// place. Zooming out completely shows new data again as it arrives.
    pub fn zoom(&mut self, around: f64, factor: f64) {
        let (min, max) = self.range();
        let full = self.full_range();
        let (new_min, new_max) = (
            around - (around - min) * factor,
            around + (max - around) * factor,
        );
        if new_min <= full.0 && new_max >= full.1 {
            self.view = None;
        } else if new_max - new_min > (full.1 - full.0) * 1e-6 {
            self.view = Some((new_min.max(full.0), new_max.min(full.1)));
        }
    }

    /// The value of a series at the cursor, or its latest value without a cursor.
    fn value(&self, series: &Series) -> Option<f64> {
        let Some(at) = self.cursor else {
            return series.points.iter().rev().find_map(|p| p.1);
        };
        let (min, max) = self.range();
        let points = series.points.iter().filter(|p| p.1.is_some());
        let near = points.min_by(|a, b| (a.0 - at).abs().total_cmp(&(b.0 - at).abs()))?;
        // Series need not have values at exactly the same x.
        ((near.0 - at).abs() <= (max - min) / 200.0)
            .then_some(near.1)
            .flatten()
    }

    /// Formats an x value for people.
    pub fn x_label(&self, x: f64) -> String {
        match &self.x {
            X::Number => scale::number(x),
            X::Time => scale::full_time(x),
            X::Names(names) => names.get(x as usize).cloned().unwrap_or_default(),
        }
    }

    /// Draws the title, legend and axis labels. Cells of the plot itself stay without a
    /// background, so that the picture is visible.
    pub fn draw(&self, buffer: &mut Buffer, area: Rect) {
        let area = area.intersection(buffer.area);
        let surface = Style::new().bg(text_color(self.theme.surface()));
        let text = surface.fg(text_color(self.theme.text()));
        let quiet = surface.fg(text_color(self.theme.secondary_text()));
        buffer.set_style(area, surface);
        let room = usize::from(area.width.saturating_sub(2));
        if area.height > 0 {
            buffer.set_stringn(area.x + 1, area.y, &self.title, room, text.bold());
        }
        let Some(l) = self.layout(area) else { return };
        self.draw_legend(buffer, area, text, quiet);
        for (row, label) in &l.labels {
            let x = l.plot.x.saturating_sub(length(label) + 1).max(area.x);
            buffer.set_stringn(x, l.plot.y + row, label, room, quiet);
        }
        for (x, label) in self.x_ticks(&l, area) {
            buffer.set_stringn(x, l.plot.bottom(), label, room, quiet);
        }
        buffer.set_style(l.plot, Style::reset());
    }

    fn draw_legend(&self, buffer: &mut Buffer, area: Rect, text: Style, quiet: Style) {
        let (mut x, y, end) = (area.x + 1, area.y + 1, area.right().saturating_sub(1));
        let mut put = |buffer: &mut Buffer, s: &str, style: Style| {
            let room = usize::from(end.saturating_sub(x));
            x = buffer.set_stringn(x, y, s, room, style).0;
        };
        if let Some(at) = self.cursor {
            put(buffer, &self.x_label(at), text);
            put(buffer, "   ", text);
        }
        for (s, color) in self.series.iter().zip(self.theme.series()) {
            if self.series.len() > 1 {
                let mark = match s.kind {
                    Kind::Line => "━━ ",
                    Kind::Scatter => "● ",
                    Kind::Area | Kind::Bar => "■ ",
                };
                put(buffer, mark, text.fg(text_color(*color)));
            }
            put(buffer, &s.name, quiet);
            put(buffer, " ", quiet);
            // The last point is the latest value of a line, but means nothing special
            // for bars and scatter plots.
            if self.cursor.is_some() || matches!(s.kind, Kind::Line | Kind::Area) {
                let value = self.value(s).map_or("-".into(), scale::number);
                put(buffer, &value, text);
            }
            put(buffer, "   ", quiet);
        }
    }

    /// The column and text of each x label.
    fn x_ticks(&self, l: &Layout, area: Rect) -> Vec<(u16, String)> {
        let place = |x: f64, label: String| {
            let share = (x - l.min) / (l.max - l.min);
            let middle = f64::from(l.plot.x) + share * f64::from(l.plot.width);
            let start = middle - f64::from(length(&label)) / 2.0;
            let last = area.right().saturating_sub(length(&label)).max(area.x);
            ((start.round().max(0.0) as u16).clamp(area.x, last), label)
        };
        if let X::Names(names) = &self.x {
            let widest = names.iter().map(|n| length(n)).max().unwrap_or(1);
            let widest = widest.min(l.plot.width / 2);
            let columns = f64::from(l.plot.width) / (l.max - l.min);
            let every = (f64::from(widest + 1) / columns).ceil().max(1.0) as usize;
            let shown = names.iter().enumerate().step_by(every);
            return shown
                .filter(|(i, _)| (l.min..=l.max).contains(&(*i as f64)))
                .map(|(i, n)| place(i as f64, n.chars().take(usize::from(widest)).collect()))
                .collect();
        }
        let largest = l.min.abs().max(l.max.abs());
        for count in (1..=usize::from(l.plot.width / 8).max(1)).rev() {
            let time = self.x == X::Time;
            let (values, step) = if time {
                scale::time_ticks(l.min, l.max, count)
            } else {
                scale::ticks(l.min, l.max, count)
            };
            let label = |x: f64| {
                if time {
                    scale::time(x, step)
                } else {
                    scale::tick(x, step, largest)
                }
            };
            let all: Vec<_> = values.into_iter().map(|x| place(x, label(x))).collect();
            if all
                .windows(2)
                .all(|w| w[0].0 + length(&w[0].1) + 2 <= w[1].0)
            {
                return all;
            }
        }
        Vec::new()
    }

    /// Draws the marks and grid lines.
    pub fn picture(&self, area: Rect, room: Room) -> Option<Picture> {
        let l = self.layout(area)?;
        let theme = self.theme;
        let mut c = Canvas::new(l.plot, room, theme.surface())?;
        let unit = c.unit();
        let row = c.height() / f32::from(l.plot.height);
        let line = unit.round().max(1.0);
        for (tick, value) in l.y.ticks() {
            let strong = value == 0.0 || tick + 1 == l.plot.height;
            let color = if strong { theme.axis() } else { theme.grid() };
            let y = (f32::from(tick) + 0.5) * row - line / 2.0;
            c.rectangle(0.0, y, c.width(), line, color);
        }
        let width = f64::from(c.width());
        let x_of = |x: f64| ((x - l.min) / (l.max - l.min) * width) as f32;
        let y_of = |y: f64| (l.y.row(y) * f64::from(row)) as f32;
        if let Some(at) = self.cursor {
            let x = x_of(at) - line / 2.0;
            c.rectangle(x, 0.0, line, c.height(), theme.secondary_text());
        }
        let bars: Vec<_> = self.series.iter().zip(theme.series()).collect();
        let bars: Vec<_> = bars.into_iter().filter(|s| s.0.kind == Kind::Bar).collect();
        for (i, (s, color)) in bars.iter().enumerate() {
            let band = (l.band / (l.max - l.min) * width) as f32;
            let count = bars.len() as f32;
            let gap = (2.0 * unit).min(band * 0.1);
            let size = ((band * 0.8 - gap * (count - 1.0)) / count).clamp(1.0, 24.0 * unit);
            let all = size * count + gap * (count - 1.0);
            for (x, y) in &s.points {
                let Some(y) = y.filter(|_| (l.min..=l.max).contains(x)) else {
                    continue;
                };
                let left = x_of(*x) - all / 2.0 + i as f32 * (size + gap);
                if y != 0.0 {
                    c.bar(left, size, y_of(0.0), y_of(y), 4.0 * unit, **color);
                }
            }
        }
        for (slot, (s, color)) in self.series.iter().zip(theme.series()).enumerate() {
            match s.kind {
                Kind::Bar => {}
                Kind::Scatter => {
                    let visible = s.points.iter().filter(|p| (l.min..=l.max).contains(&p.0));
                    let points: Vec<_> = visible
                        .filter_map(|p| Some((x_of(p.0), y_of(p.1?))))
                        .collect();
                    let many = points.len() > MANY;
                    for (x, y) in points {
                        if many {
                            c.circle(x, y, 2.0 * unit, *color);
                        } else {
                            marker(&mut c, x, y, theme.surface(), *color, slot);
                        }
                    }
                }
                Kind::Line | Kind::Area => {
                    for part in parts(s, l.min, l.max, x_of, y_of) {
                        if s.kind == Kind::Area {
                            let base = y_of(0.0).clamp(0.0, c.height());
                            let mut shape = part.clone();
                            shape.push((part[part.len() - 1].0, base));
                            shape.push((part[0].0, base));
                            c.polygon(&shape, *color, 0.12);
                        }
                        if part.len() == 1 {
                            c.circle(part[0].0, part[0].1, 2.0 * unit, *color);
                        }
                        c.line(&part, 2.0 * unit, *color);
                    }
                }
            }
        }
        if let Some(at) = self.cursor {
            for (s, color) in self.series.iter().zip(theme.series()) {
                if let Some(y) = self.value(s).filter(|_| s.kind != Kind::Bar) {
                    marker(&mut c, x_of(at), y_of(y), theme.surface(), *color, 0);
                }
            }
        }
        Some(c.finish())
    }
}

/// Draws a marker with a ring in the background color, so that overlapping markers stay
/// distinct. From the fourth series on the shape differs too, because more than three
/// colors are hard to tell apart in a scatter plot.
fn marker(c: &mut Canvas, x: f32, y: f32, surface: Color, color: Color, slot: usize) {
    let unit = c.unit();
    for (r, color) in [(6.0 * unit, surface), (4.0 * unit, color)] {
        let corner = |a: f32, b: f32| (x + a * r, y + b * r);
        match slot {
            0..=2 => c.circle(x, y, r, color),
            3 | 6 => {
                let s = 0.85;
                let square = [corner(-s, -s), corner(s, -s), corner(s, s), corner(-s, s)];
                c.polygon(&square, color, 1.0);
            }
            4 | 7 => {
                let s = 1.2;
                let diamond = [
                    corner(0.0, -s),
                    corner(s, 0.0),
                    corner(0.0, s),
                    corner(-s, 0.0),
                ];
                c.polygon(&diamond, color, 1.0);
            }
            _ => {
                let triangle = [corner(0.0, -1.2), corner(1.1, 0.8), corner(-1.1, 0.8)];
                c.polygon(&triangle, color, 1.0);
            }
        }
    }
}

/// The visible pieces of a line in pixels, split at gaps. Points in the same pixel
/// column are reduced to the first, lowest, highest and last, which looks the same.
fn parts(
    s: &Series,
    min: f64,
    max: f64,
    x_of: impl Fn(f64) -> f32,
    y_of: impl Fn(f64) -> f32,
) -> Vec<Vec<(f32, f32)>> {
    let inside = |i: usize| s.points.get(i).is_some_and(|p| (min..=max).contains(&p.0));
    let mut parts = vec![Vec::new()];
    let mut column: Vec<(f32, f32)> = Vec::new();
    let flush = |column: &mut Vec<(f32, f32)>, part: &mut Vec<(f32, f32)>| {
        if column.len() > 4 {
            let by_y = |a: &&(f32, f32), b: &&(f32, f32)| a.1.total_cmp(&b.1);
            let low = column.iter().min_by(by_y).copied();
            let high = column.iter().max_by(by_y).copied();
            part.extend(
                [Some(column[0]), low, high, column.last().copied()]
                    .into_iter()
                    .flatten(),
            );
            column.clear();
        }
        part.append(column);
    };
    for (i, (x, y)) in s.points.iter().enumerate() {
        // Keep the neighbors of visible points, so that lines continue to the edge.
        let near = inside(i) || inside(i + 1) || i > 0 && inside(i - 1);
        let last = parts.len() - 1;
        let Some(y) = y.filter(|_| near) else {
            flush(&mut column, &mut parts[last]);
            if !parts[last].is_empty() {
                parts.push(Vec::new());
            }
            continue;
        };
        let p = (x_of(*x), y_of(y));
        if column.first().is_some_and(|c| c.0.floor() != p.0.floor()) {
            flush(&mut column, &mut parts[last]);
        }
        column.push(p);
    }
    let last = parts.len() - 1;
    flush(&mut column, &mut parts[last]);
    parts.retain(|p| !p.is_empty());
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 0, 60, 20);
    const ROOM: Room = Room {
        columns: 60,
        rows: 20,
        cell_width: 8,
        cell_height: 18,
    };

    fn series(kind: Kind, y: &[f64]) -> Series {
        let points = y.iter().enumerate().map(|(i, y)| (i as f64, Some(*y)));
        Series {
            name: "speed".into(),
            kind,
            points: points.collect(),
        }
    }

    fn text(chart: &Chart) -> Vec<String> {
        let mut buffer = Buffer::empty(AREA);
        chart.draw(&mut buffer, AREA);
        let rows = buffer.content.chunks(usize::from(AREA.width));
        rows.map(|r| r.iter().map(|c| c.symbol()).collect::<String>())
            .collect()
    }

    fn has(picture: &Picture, color: Color) -> bool {
        picture.rgb.chunks(3).any(|p| p == color)
    }

    #[test]
    fn text_and_marks_agree() {
        let chart = Chart {
            title: "Test".into(),
            series: vec![series(Kind::Bar, &[0.0, 100.0])],
            ..Chart::default()
        };
        let text = text(&chart);
        assert!(text[0].contains("Test") && text[1].contains("speed"));
        // The bar ends in the row that is labeled 100.
        let row = text.iter().position(|l| l.contains(" 100 ")).unwrap();
        let label = text.iter().skip(2).position(|l| l.contains("100")).unwrap();
        let p = chart.picture(AREA, ROOM).unwrap();
        let blue = Theme::Dark.series()[0];
        let first = p.rgb.chunks(3).position(|c| c == blue).unwrap() / p.width as usize;
        assert_eq!(first / 18, label, "{row}");
        assert!((first % 18).abs_diff(9) <= 2);
    }

    #[test]
    fn every_kind_draws_in_its_color() {
        for kind in [Kind::Line, Kind::Area, Kind::Scatter, Kind::Bar] {
            for theme in [Theme::Dark, Theme::Light] {
                let chart = Chart {
                    series: vec![series(Kind::Line, &[1.0]), series(kind, &[3.0, -5.0, 9.0])],
                    theme,
                    ..Chart::default()
                };
                let p = chart.picture(AREA, ROOM).unwrap();
                assert!(has(&p, theme.series()[1]), "{kind:?}");
                assert!(has(&p, theme.surface()));
            }
        }
    }

    #[test]
    fn the_cursor_shows_values() {
        let mut chart = Chart {
            series: vec![series(Kind::Line, &[5.0, 7.5, 6.0])],
            ..Chart::default()
        };
        chart.cursor = chart.nearest(1.2);
        assert!(text(&chart)[1].starts_with(" 1   speed 7.5"));
        chart.step_cursor(true);
        assert_eq!(chart.cursor, Some(2.0));
        chart.step_cursor(true);
        assert_eq!(chart.cursor, Some(2.0));
        assert_eq!(chart.x_at(AREA, 0), None);
        let x = chart.x_at(AREA, 59 - 1).unwrap();
        assert!(x > 1.9);
    }

    #[test]
    fn zooming_out_follows_the_data_again() {
        let mut chart = Chart {
            series: vec![series(Kind::Line, &[1.0; 101])],
            ..Chart::default()
        };
        chart.zoom(50.0, 0.5);
        assert_eq!(chart.range(), (25.0, 75.0));
        chart.zoom(50.0, 4.0);
        assert_eq!((chart.view, chart.range()), (None, (0.0, 100.0)));
        chart.window = Some(10.0);
        assert_eq!(chart.range(), (90.0, 100.0));
    }

    #[test]
    fn names_are_labels() {
        let chart = Chart {
            x: X::Names(vec!["Oslo".into(), "Bergen".into(), "Troms\u{f8}".into()]),
            series: vec![series(Kind::Bar, &[3.0, 2.0, 1.0])],
            ..Chart::default()
        };
        let text = text(&chart);
        let last = text.last().unwrap();
        for name in ["Oslo", "Bergen", "Troms\u{f8}"] {
            assert!(last.contains(name), "{last}");
        }
    }

    #[test]
    fn long_lines_are_reduced_and_split_at_gaps() {
        let mut s = series(Kind::Line, &vec![1.0; 100_000]);
        s.points[50_000].1 = None;
        let parts = parts(&s, 0.0, 1e5, |x| (x / 1000.0) as f32, |y| y as f32);
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().map(Vec::len).sum::<usize>() < 420);
    }

    #[test]
    fn it_draws_at_every_size() {
        let mut chart = Chart {
            title: "A title that is longer than the pane".into(),
            series: vec![
                series(Kind::Line, &[1.0, f64::NAN, f64::INFINITY]),
                series(Kind::Bar, &[]),
                series(Kind::Scatter, &[1e300, -1e300]),
            ],
            cursor: Some(1.0),
            ..Chart::default()
        };
        for x in [X::Number, X::Time, X::Names(vec!["a".into()])] {
            chart.x = x;
            for (width, height) in [(0, 0), (1, 1), (12, 5), (13, 40), (200, 6)] {
                let area = Rect::new(0, 0, width, height);
                chart.draw(&mut Buffer::empty(area), area);
                let _ = chart.picture(area, ROOM);
            }
        }
    }
}
