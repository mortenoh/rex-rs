//! Areas, lines and places on a map, colored by amounts.

use std::cell::Cell;
use std::sync::Arc;

use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::{Color as TextColor, Style};
use rex_block::ratatui::text::Span;
use rex_block::{Picture, Room};

use crate::{Canvas, Color, Theme, scale};

/// Longitude and latitude in degrees.
pub type Place = (f64, f64);

/// Where something is on the map. It can have any mix of polygons, lines and places.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    /// The first ring of a polygon is its outline and the others are holes.
    polygons: Vec<Vec<Vec<Place>>>,
    lines: Vec<Vec<Place>>,
    places: Vec<Place>,
    bounds: Option<Bounds>,
}

/// The smallest and the largest longitude and latitude.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    min: Place,
    max: Place,
}

impl Bounds {
    fn join(self, other: Self) -> Self {
        Self {
            min: (self.min.0.min(other.min.0), self.min.1.min(other.min.1)),
            max: (self.max.0.max(other.max.0), self.max.1.max(other.max.1)),
        }
    }

    fn center(self) -> Place {
        (
            (self.min.0 + self.max.0) / 2.0,
            (self.min.1 + self.max.1) / 2.0,
        )
    }
}

impl Shape {
    pub fn new(polygons: Vec<Vec<Vec<Place>>>, lines: Vec<Vec<Place>>, places: Vec<Place>) -> Self {
        let all = polygons.iter().flatten().chain(&lines).flatten();
        let all = all.chain(&places).filter(|p| is_real(**p));
        let bounds = all
            .map(|p| Bounds { min: *p, max: *p })
            .reduce(Bounds::join);
        Self {
            polygons,
            lines,
            places,
            bounds,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bounds.is_none()
    }

    /// Whether a place is inside one of the polygons.
    pub fn contains(&self, place: Place) -> bool {
        let Some(b) = self.bounds else { return false };
        let inside =
            (b.min.0..=b.max.0).contains(&place.0) && (b.min.1..=b.max.1).contains(&place.1);
        inside && self.polygons.iter().any(|p| is_inside(p, place))
    }
}

fn is_real(place: Place) -> bool {
    place.0.is_finite() && place.1.is_finite()
}

/// Counts how many edges are to the right of the place.
fn is_inside(rings: &[Vec<Place>], (x, y): Place) -> bool {
    let crosses = |a: &Place, b: &Place| {
        (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0
    };
    let edges = rings
        .iter()
        .flat_map(|r| r.iter().zip(r.iter().cycle().skip(1)));
    edges.filter(|(a, b)| crosses(a, b)).count() % 2 == 1
}

/// One entry of the map.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Area {
    pub name: String,
    pub shape: Arc<Shape>,
    pub value: Option<f64>,
}

/// How to divide amounts into classes, each with its own color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Classes {
    /// Every class covers the same range. The limits are round numbers.
    #[default]
    Ranges,
    /// Every class has about the same number of areas, which suits very uneven amounts.
    Counts,
}

/// The number of classes to aim for. More colors are hard to tell apart.
const CLASSES: usize = 5;

impl Classes {
    /// The limits between the classes, including both ends.
    pub fn limits(self, values: impl IntoIterator<Item = f64>) -> Vec<f64> {
        let mut values: Vec<_> = values.into_iter().filter(|v| v.is_finite()).collect();
        values.sort_by(f64::total_cmp);
        let (Some(&min), Some(&max)) = (values.first(), values.last()) else {
            return Vec::new();
        };
        if min == max {
            return vec![min, max];
        }
        let mut limits = match self {
            Self::Ranges => {
                let (mut inner, step) = scale::ticks(min, max, CLASSES);
                if inner.first().is_none_or(|t| *t > min) {
                    inner.insert(0, inner.first().map_or(min, |t| t - step));
                }
                if inner.last().is_none_or(|t| *t < max) {
                    inner.push(inner.last().map_or(max, |t| t + step));
                }
                inner
            }
            Self::Counts => {
                let last = values.len() - 1;
                let at = |i: usize| values[(i * last).div_ceil(CLASSES).min(last)];
                (0..=CLASSES).map(at).collect()
            }
        };
        limits.dedup();
        limits
    }
}

/// The class of an amount, given the limits.
fn class(limits: &[f64], value: f64) -> usize {
    let count = limits.len().saturating_sub(1);
    let above = limits.iter().skip(1).filter(|l| **l <= value).count();
    above.min(count.saturating_sub(1))
}

/// The rows above the map: the title and the legend.
const ABOVE: u16 = 2;
const MOST_ZOOM: f64 = 5000.0;
/// Without shapes of any size, such as a single place, the map shows this many degrees.
const LEAST: f64 = 0.02;

/// A map of areas. Draw it with [`Map::picture`] for the shapes and [`Map::draw`] for the
/// text, using the same area of the pane for both.
///
/// Distances are shown correctly in the middle of the map. This is meant for countries
/// and regions, and good enough for the whole world.
#[derive(Clone, Debug, Default)]
pub struct Map {
    pub title: String,
    pub theme: Theme,
    /// Whether to write the names of areas that have room for them.
    pub names: bool,
    /// The areas are drawn in this order.
    pub areas: Vec<Area>,
    pub selected: Option<usize>,
    /// The limits between the classes. See [`Classes::limits`].
    pub limits: Vec<f64>,
    /// What the map shows, or everything.
    view: Option<View>,
    /// The size of a cell in pixels when the map was last drawn.
    cell: Cell<(u16, u16)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    center: Place,
    /// 1 shows everything.
    zoom: f64,
}

/// Translates between places and pixels of the map area.
#[derive(Clone, Copy, Debug)]
struct Frame {
    center: Place,
    /// Pixels per degree to the right and down.
    scale: (f64, f64),
    size: (f64, f64),
}

impl Frame {
    fn pixel(&self, place: Place) -> (f32, f32) {
        (
            ((place.0 - self.center.0) * self.scale.0 + self.size.0 / 2.0) as f32,
            ((self.center.1 - place.1) * self.scale.1 + self.size.1 / 2.0) as f32,
        )
    }

    fn place(&self, (x, y): (f64, f64)) -> Place {
        (
            (x - self.size.0 / 2.0) / self.scale.0 + self.center.0,
            self.center.1 - (y - self.size.1 / 2.0) / self.scale.1,
        )
    }

    /// Leaves out points that are too close together to see.
    fn path(&self, points: &[Place]) -> Vec<(f32, f32)> {
        let mut path: Vec<(f32, f32)> = Vec::new();
        let last = points.len().saturating_sub(1);
        for (i, place) in points.iter().enumerate().filter(|(_, p)| is_real(**p)) {
            let p = self.pixel(*place);
            let far = |q: &(f32, f32)| (p.0 - q.0).abs().max((p.1 - q.1).abs()) >= 0.7;
            if i == last || path.last().is_none_or(far) {
                path.push(p);
            }
        }
        path
    }

    fn shows(&self, bounds: Option<Bounds>) -> bool {
        bounds.is_some_and(|b| {
            let (left, bottom) = self.pixel(b.min);
            let (right, top) = self.pixel(b.max);
            // Places are drawn as circles that may reach into view.
            let near = 20.0;
            right > -near
                && bottom > -near
                && left < self.size.0 as f32 + near
                && top < self.size.1 as f32 + near
        })
    }
}

fn style(color: Color) -> Style {
    Style::new().fg(TextColor::Rgb(color[0], color[1], color[2]))
}

fn width(text: &str) -> u16 {
    Span::raw(text).width().min(1000) as u16
}

impl Map {
    fn body(area: Rect) -> Rect {
        let above = ABOVE.min(area.height);
        Rect::new(area.x, area.y + above, area.width, area.height - above)
    }

    fn cell(&self) -> (u16, u16) {
        match self.cell.get() {
            (0, _) | (_, 0) => (8, 16),
            cell => cell,
        }
    }

    fn bounds(&self) -> Option<Bounds> {
        let all = self.areas.iter().filter_map(|a| a.shape.bounds);
        all.reduce(Bounds::join)
    }

    fn frame(&self, body: Rect) -> Option<Frame> {
        let bounds = self.bounds()?;
        let (cw, ch) = self.cell();
        let size = (
            f64::from(body.width) * f64::from(cw),
            f64::from(body.height) * f64::from(ch),
        );
        if size.0 <= 0.0 || size.1 <= 0.0 {
            return None;
        }
        let middle = bounds.center();
        // Degrees of longitude are shorter away from the equator. Other numbers than
        // degrees come from maps with their own plane coordinates.
        let degrees = bounds.min.1 >= -90.0 && bounds.max.1 <= 90.0;
        let squeeze = if degrees {
            middle.1.to_radians().cos().max(0.05)
        } else {
            1.0
        };
        let wide = (bounds.max.0 - bounds.min.0).max(LEAST) * squeeze;
        let high = (bounds.max.1 - bounds.min.1).max(LEAST);
        let view = self.view.unwrap_or(View {
            center: middle,
            zoom: 1.0,
        });
        let scale = (size.0 / wide).min(size.1 / high) * 0.95 * view.zoom;
        Some(Frame {
            center: view.center,
            scale: (scale * squeeze, scale),
            size,
        })
    }

    /// Moves the view by a part of its width and height, to the right and down.
    pub fn pan(&mut self, area: Rect, right: f64, down: f64) {
        if let (Some(frame), Some(bounds)) = (self.frame(Self::body(area)), self.bounds()) {
            let (x, y) = frame.center;
            let x = x + right * frame.size.0 / frame.scale.0;
            let y = y - down * frame.size.1 / frame.scale.1;
            // Something always stays in view.
            let center = (
                x.clamp(bounds.min.0, bounds.max.0),
                y.clamp(bounds.min.1, bounds.max.1),
            );
            let zoom = self.view.map_or(1.0, |v| v.zoom);
            self.view = Some(View { center, zoom });
        }
    }

    /// Moves the view by a number of cells, for dragging the map with the mouse.
    pub fn drag(&mut self, area: Rect, columns: i32, rows: i32) {
        let body = Self::body(area);
        self.pan(
            area,
            f64::from(-columns) / f64::from(body.width.max(1)),
            f64::from(-rows) / f64::from(body.height.max(1)),
        );
    }

    /// Zooms in by a factor above 1, or out by one below 1. The place at this cell stays
    /// where it is, or the center without a cell.
    pub fn zoom(&mut self, area: Rect, at: Option<(u16, u16)>, factor: f64) {
        let body = Self::body(area);
        let Some(before) = self.frame(body) else {
            return;
        };
        let pixel = at
            .and_then(|(x, y)| self.pixel(body, x, y))
            .unwrap_or((before.size.0 / 2.0, before.size.1 / 2.0));
        let fixed = before.place(pixel);
        let zoom = self.view.map_or(1.0, |v| v.zoom) * factor;
        if zoom <= 1.0 {
            self.view = None;
            return;
        }
        let zoom = zoom.min(MOST_ZOOM);
        let center = before.center;
        self.view = Some(View { center, zoom });
        if let Some(after) = self.frame(body) {
            let moved = after.place(pixel);
            let center = (center.0 + fixed.0 - moved.0, center.1 + fixed.1 - moved.1);
            self.view = Some(View { center, zoom });
        }
    }

    /// Shows everything.
    pub fn fit(&mut self) {
        self.view = None;
    }

    /// Whether the map shows only a part of everything.
    pub fn is_zoomed(&self) -> bool {
        self.view.is_some()
    }

    /// Zooms so that this entry fills the map.
    pub fn zoom_to(&mut self, area: Rect, index: usize) {
        let one = self.areas.get(index).and_then(|a| a.shape.bounds);
        if let (Some(frame), Some(one)) = (self.frame(Self::body(area)), one) {
            let wide = (one.max.0 - one.min.0).max(LEAST) * frame.scale.0;
            let high = (one.max.1 - one.min.1).max(LEAST) * frame.scale.1;
            let factor = (frame.size.0 / wide).min(frame.size.1 / high) * 0.8;
            let zoom = self.view.map_or(1.0, |v| v.zoom) * factor;
            self.view = Some(View {
                center: one.center(),
                zoom: zoom.clamp(1.0, MOST_ZOOM),
            });
        }
    }

    /// The middle of a cell in pixels of the map.
    fn pixel(&self, body: Rect, column: u16, row: u16) -> Option<(f64, f64)> {
        let inside = body.contains((column, row).into());
        let (cw, ch) = self.cell();
        inside.then(|| {
            (
                (f64::from(column - body.x) + 0.5) * f64::from(cw),
                (f64::from(row - body.y) + 0.5) * f64::from(ch),
            )
        })
    }

    /// The area at a cell of the pane.
    pub fn find(&self, area: Rect, column: u16, row: u16) -> Option<usize> {
        let body = Self::body(area);
        let frame = self.frame(body)?;
        let pixel = self.pixel(body, column, row)?;
        let (cw, ch) = self.cell();
        let near = |p: &Place| {
            let (x, y) = frame.pixel(*p);
            (f64::from(x) - pixel.0).abs() <= f64::from(cw)
                && (f64::from(y) - pixel.1).abs() <= f64::from(ch) * 0.75
        };
        let place = frame.place(pixel);
        // What is drawn last is on top, and places are above areas.
        let mut all = self.areas.iter().enumerate().rev();
        let mut areas = all.clone();
        all.find(|(_, a)| a.shape.places.iter().any(near))
            .or_else(|| areas.find(|(_, a)| a.shape.contains(place)))
            .map(|(i, _)| i)
    }

    /// The color of an area.
    fn color(&self, area: &Area, colors: &[Color]) -> Color {
        let value = area.value.filter(|v| v.is_finite());
        let class = value.map(|v| class(&self.limits, v));
        let color = class.and_then(|c| colors.get(c)).copied();
        color.unwrap_or(self.theme.axis())
    }

    fn colors(&self) -> Vec<Color> {
        self.theme.amounts(self.limits.len().saturating_sub(1))
    }

    /// Draws the title, the legend and the names. Cells of the map stay without a
    /// background, so that the picture is visible.
    pub fn draw(&self, buffer: &mut Buffer, area: Rect) {
        let area = area.intersection(buffer.area);
        let surface = self.theme.surface();
        let back = Style::new().bg(TextColor::Rgb(surface[0], surface[1], surface[2]));
        let above = Rect::new(area.x, area.y, area.width, ABOVE.min(area.height));
        buffer.set_style(above, back);
        let room = area.width.saturating_sub(2).into();
        let text = style(self.theme.text());
        if area.height > 0 {
            buffer.set_stringn(area.x + 1, area.y, &self.title, room, text.bold());
        }
        if area.height > 1 {
            self.draw_legend(buffer, Rect::new(area.x, area.y + 1, area.width, 1));
        }
        if self.names {
            self.draw_names(buffer, Self::body(area));
        }
    }

    fn draw_legend(&self, buffer: &mut Buffer, row: Rect) {
        let colors = self.colors();
        if colors.is_empty() {
            return;
        }
        let quiet = style(self.theme.secondary_text());
        let number = |v: f64| scale::number(v);
        let mut entries: Vec<_> = self
            .limits
            .windows(2)
            .zip(&colors)
            .map(|(l, color)| match (number(l[0]), number(l[1])) {
                (from, to) if from == to => (*color, from),
                (from, to) => (*color, format!("{from} – {to}")),
            })
            .collect();
        if self.areas.iter().any(|a| a.value.is_none()) {
            entries.push((self.theme.axis(), "no data".into()));
        }
        let long: u16 = entries.iter().map(|(_, t)| width(t) + 6).sum();
        let end = row.right().saturating_sub(1);
        let mut x = row.x + 1;
        let mut write = |x: &mut u16, text: &str, style: Style| {
            let room = usize::from(end.saturating_sub(*x));
            *x = buffer.set_stringn(*x, row.y, text, room, style).0;
        };
        if long <= row.width + 2 {
            for (color, text) in entries {
                write(&mut x, "██", style(color));
                write(&mut x, &format!(" {text}   "), quiet);
            }
            return;
        }
        // Only the ends have numbers when there is little room.
        let ends = (self.limits.first(), self.limits.last());
        if let (Some(from), Some(to)) = ends {
            write(&mut x, &format!("{} ", number(*from)), quiet);
            for color in colors {
                write(&mut x, "██", style(color));
            }
            write(&mut x, &format!(" {}", number(*to)), quiet);
        }
    }

    /// Writes each name where its area is widest, if it fits there.
    fn draw_names(&self, buffer: &mut Buffer, body: Rect) {
        let Some(frame) = self.frame(body) else {
            return;
        };
        let colors = self.colors();
        let mut taken: Vec<Rect> = Vec::new();
        for a in self.areas.iter().filter(|a| frame.shows(a.shape.bounds)) {
            let long = width(&a.name);
            let Some((column, row)) = self.room_for(&frame, &a.shape, body, long) else {
                continue;
            };
            let place = Rect::new(column, row, long, 1);
            let around = Rect::new(column.saturating_sub(1), row, long + 2, 1);
            if long == 0 || taken.iter().any(|t| t.intersects(around)) {
                continue;
            }
            buffer.set_string(column, row, &a.name, style(self.theme.text()));
            // Letters are readable on whatever is behind them, also where the name of a
            // place crosses a border.
            for x in place.left()..place.right() {
                let behind = if a.shape.polygons.is_empty() {
                    let middle = self.pixel(body, x, row).map(|p| frame.place(p));
                    let mut areas = self.areas.iter().rev();
                    areas.find(|b| middle.is_some_and(|m| b.shape.contains(m)))
                } else {
                    Some(a)
                };
                if let (Some(b), Some(cell)) = (behind, buffer.cell_mut((x, row))) {
                    cell.set_style(style(Theme::text_on(self.color(b, &colors))));
                }
            }
            taken.push(place);
        }
    }

    /// The cell where a text of this width starts, or nothing if it does not fit.
    fn room_for(&self, frame: &Frame, shape: &Shape, body: Rect, long: u16) -> Option<(u16, u16)> {
        let (cw, ch) = self.cell();
        let (cw, ch) = (f32::from(cw), f32::from(ch));
        if shape.polygons.is_empty() {
            // Next to a place.
            let (x, y) = frame.pixel(*shape.places.first()?);
            let (column, row) = ((x / cw).floor() + 2.0, (y / ch).floor());
            let fits = column >= 0.0 && row >= 0.0 && row < f32::from(body.height);
            let fits = fits && column + f32::from(long) <= f32::from(body.width);
            return fits.then(|| (body.x + column as u16, body.y + row as u16));
        }
        // Where each row of cells crosses the outlines, separately for each polygon.
        let rows = usize::from(body.height);
        let mut best: Option<(f32, f32, usize)> = None;
        for polygon in &shape.polygons {
            let mut crossings = vec![Vec::new(); rows];
            for ring in polygon {
                let path = frame.path(ring);
                for (a, b) in path.iter().zip(path.iter().cycle().skip(1)) {
                    let (top, bottom) = (a.1.min(b.1), a.1.max(b.1));
                    let first = (top / ch - 0.5).ceil().max(0.0) as usize;
                    for (row, crossings) in crossings.iter_mut().enumerate().skip(first) {
                        let y = (row as f32 + 0.5) * ch;
                        if y >= bottom {
                            break;
                        }
                        crossings.push(a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1));
                    }
                }
            }
            for (row, mut xs) in crossings.into_iter().enumerate() {
                xs.sort_by(f32::total_cmp);
                for pair in xs.as_chunks::<2>().0 {
                    let from = pair[0].max(0.0);
                    let to = pair[1].min(frame.size.0 as f32);
                    if best.is_none_or(|(f, t, _)| to - from > t - f) {
                        best = Some((from, to, row));
                    }
                }
            }
        }
        let (from, to, row) = best?;
        let long_pixels = f32::from(long) * cw;
        if to - from < long_pixels + cw {
            return None;
        }
        let column = ((from + to - long_pixels) / 2.0 / cw).round() as u16;
        Some((body.x + column, body.y + row as u16))
    }

    /// Draws the shapes.
    pub fn picture(&self, area: Rect, room: Room) -> Option<Picture> {
        self.cell.set((room.cell_width, room.cell_height));
        let body = Self::body(area);
        let surface = self.theme.surface();
        let mut c = Canvas::new(body, room, surface)?;
        let Some(frame) = self.frame(body) else {
            return Some(c.finish());
        };
        let (colors, unit) = (self.colors(), c.unit());
        let border = match self.theme {
            Theme::Dark => surface,
            // White would not show between areas with low amounts.
            Theme::Light => self.theme.axis(),
        };
        let visible = || self.areas.iter().filter(|a| frame.shows(a.shape.bounds));
        for a in visible() {
            let color = self.color(a, &colors);
            for polygon in &a.shape.polygons {
                let rings: Vec<_> = polygon.iter().map(|r| frame.path(r)).collect();
                c.shape(&rings, color, Some((unit, border)));
            }
        }
        for a in visible() {
            let color = if a.value.is_some() {
                self.color(a, &colors)
            } else {
                self.theme.secondary_text()
            };
            for line in &a.shape.lines {
                c.line(&frame.path(line), 2.0 * unit, color);
            }
            for (x, y) in a.shape.places.iter().map(|p| frame.pixel(*p)) {
                c.circle(x, y, 5.5 * unit, surface);
                c.circle(x, y, 4.0 * unit, color);
            }
        }
        // Last, so that no neighbor covers it.
        if let Some(a) = self.selected.and_then(|i| self.areas.get(i)) {
            let mark = self.theme.text();
            for ring in a.shape.polygons.iter().flatten() {
                let mut path = frame.path(ring);
                path.extend(path.first().copied());
                c.line(&path, 2.5 * unit, mark);
            }
            for line in &a.shape.lines {
                c.line(&frame.path(line), 4.0 * unit, mark);
            }
            for (x, y) in a.shape.places.iter().map(|p| frame.pixel(*p)) {
                c.circle(x, y, 6.0 * unit, mark);
                c.circle(x, y, 3.5 * unit, self.color(a, &colors));
            }
        }
        Some(c.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Room = Room {
        columns: 40,
        rows: 22,
        cell_width: 8,
        cell_height: 16,
    };
    const AREA: Rect = Rect::new(0, 0, 40, 22);

    fn square(name: &str, x: f64, value: Option<f64>) -> Area {
        let ring = vec![(x, 0.0), (x + 10.0, 0.0), (x + 10.0, 10.0), (x, 10.0)];
        Area {
            name: name.into(),
            shape: Arc::new(Shape::new(vec![vec![ring]], Vec::new(), Vec::new())),
            value,
        }
    }

    fn map() -> Map {
        let mut map = Map {
            title: "Three".into(),
            names: true,
            areas: vec![
                square("West", 0.0, Some(0.0)),
                square("Middle", 10.0, Some(100.0)),
                square("East", 20.0, None),
            ],
            ..Map::default()
        };
        map.limits = Classes::Ranges.limits([0.0, 100.0]);
        map
    }

    fn pixel(p: &Picture, column: usize, row: usize) -> Color {
        let at = (row * 16 + 8) * p.width as usize + column * 8 + 4;
        p.rgb.as_chunks::<3>().0[at]
    }

    #[test]
    fn colors_show_the_amounts() {
        let map = map();
        assert_eq!(map.limits, [0.0, 20.0, 40.0, 60.0, 80.0, 100.0]);
        let p = map.picture(AREA, ROOM).unwrap();
        let colors = Theme::Dark.amounts(5);
        assert_eq!(pixel(&p, 7, 7), colors[0]);
        assert_eq!(pixel(&p, 20, 7), colors[4]);
        assert_eq!(pixel(&p, 33, 7), Theme::Dark.axis());
        assert_eq!(pixel(&p, 20, 0), Theme::Dark.surface());
    }

    #[test]
    fn names_and_the_legend_are_text() {
        let map = map();
        map.picture(AREA, ROOM);
        let mut buffer = Buffer::empty(AREA);
        map.draw(&mut buffer, AREA);
        let text = rex_block::screen::text(&buffer);
        assert!(text[0].contains("Three"));
        assert_eq!(text[1], " 0 ██████████ 100");
        for name in ["West", "Middle", "East"] {
            assert_eq!(text.iter().filter(|l| l.contains(name)).count(), 1);
        }
        let wide = Rect::new(0, 0, 100, 22);
        let mut buffer = Buffer::empty(wide);
        map.draw(&mut buffer, wide);
        let legend = &rex_block::screen::text(&buffer)[1];
        assert!(legend.contains("██ 0 – 20") && legend.contains("██ no data"));
    }

    #[test]
    fn the_name_of_a_place_is_readable_on_its_area() {
        let mut map = map();
        let place = Shape::new(Vec::new(), Vec::new(), vec![(11.0, 5.0)]);
        map.areas.push(Area {
            name: "Zoo".into(),
            shape: Arc::new(place),
            value: None,
        });
        map.picture(AREA, ROOM);
        let mut buffer = Buffer::empty(AREA);
        map.draw(&mut buffer, AREA);
        let cell = buffer.content.iter().find(|c| c.symbol() == "Z").unwrap();
        // The area behind it has the lightest color.
        assert_eq!(cell.fg, TextColor::Rgb(0x19, 0x19, 0x19));
    }

    #[test]
    fn finds_what_is_under_the_mouse() {
        let mut map = map();
        map.picture(AREA, ROOM);
        assert_eq!(map.find(AREA, 7, 11), Some(0));
        assert_eq!(map.find(AREA, 33, 11), Some(2));
        assert_eq!(map.find(AREA, 7, 0), None);
        assert_eq!(map.find(AREA, 7, 2), None);
        // A place is on top of an area, whatever the order.
        let place = Shape::new(Vec::new(), Vec::new(), vec![(5.0, 5.0)]);
        map.areas.insert(
            0,
            Area {
                name: "Town".into(),
                shape: Arc::new(place),
                value: None,
            },
        );
        assert_eq!(map.find(AREA, 7, 11), Some(0));
    }

    #[test]
    fn a_hole_belongs_to_nobody() {
        let ring = |a: f64, b: f64| vec![(a, a), (b, a), (b, b), (a, b), (a, a)];
        let shape = Shape::new(
            vec![vec![ring(0.0, 9.0), ring(3.0, 6.0)]],
            Vec::new(),
            Vec::new(),
        );
        assert!(shape.contains((1.0, 1.0)));
        assert!(!shape.contains((4.0, 4.0)));
        assert!(!shape.contains((10.0, 1.0)));
    }

    #[test]
    fn zooming_keeps_the_place_under_the_mouse() {
        let mut map = map();
        map.picture(AREA, ROOM);
        for _ in 0..12 {
            map.zoom(AREA, Some((33, 11)), 2.0);
            assert_eq!(map.find(AREA, 33, 11), Some(2));
        }
        assert!(map.picture(AREA, ROOM).is_some());
        for _ in 0..12 {
            map.zoom(AREA, None, 0.5);
        }
        assert!(!map.is_zoomed());
        map.zoom_to(AREA, 0);
        assert_eq!(map.find(AREA, 20, 11), Some(0));
        map.drag(AREA, -40, 0);
        assert_eq!(map.find(AREA, 20, 11), Some(1));
        map.pan(AREA, 1000.0, 1000.0);
        assert!(map.frame(Map::body(AREA)).unwrap().center.0 <= 30.0);
    }

    #[test]
    fn classes_fit_the_amounts() {
        let uneven = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10_000.0];
        let limits = Classes::Counts.limits(uneven);
        let mut counts = [0; 5];
        for v in uneven {
            counts[class(&limits, v)] += 1;
        }
        assert!(
            counts.iter().all(|c| (1..=3).contains(c)),
            "{limits:?} {counts:?}"
        );
        let ranges = Classes::Ranges.limits([-3.0, 14.0]);
        assert_eq!(ranges, [-5.0, 0.0, 5.0, 10.0, 15.0]);
        assert_eq!(Classes::Ranges.limits([7.0, 7.0]), [7.0, 7.0]);
        assert_eq!(class(&[7.0, 7.0], 7.0), 0);
        assert!(Classes::Counts.limits([f64::NAN]).is_empty());
    }

    #[test]
    fn unusual_shapes_do_not_panic() {
        let odd = Shape::new(
            vec![
                vec![vec![]],
                vec![vec![(1.0, 1.0)]],
                vec![vec![(f64::NAN, 2.0), (3.0, 4.0)]],
            ],
            vec![vec![(f64::INFINITY, 0.0)]],
            vec![],
        );
        for areas in [
            vec![],
            vec![Area::default()],
            vec![Area {
                shape: Arc::new(odd),
                ..Area::default()
            }],
        ] {
            let mut map = Map {
                areas,
                names: true,
                selected: Some(3),
                ..Map::default()
            };
            for area in [Rect::ZERO, Rect::new(0, 0, 1, 1), AREA] {
                map.picture(area, ROOM);
                map.draw(&mut Buffer::empty(area), area);
                map.zoom(area, None, 2.0);
                map.pan(area, 1.0, 1.0);
                map.find(area, 3, 3);
                map.zoom_to(area, 0);
            }
        }
    }
}
