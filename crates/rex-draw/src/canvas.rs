use rex_block::ratatui::layout::Rect;
use rex_block::{Picture, Room};
use tiny_skia::{
    FillRule, FilterQuality, IntSize, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap,
    PixmapPaint, Stroke, Transform,
};

/// Red, green and blue.
pub type Color = [u8; 3];

/// Draws anti-aliased shapes. Positions are in pixels from the top left corner.
pub struct Canvas {
    area: Rect,
    pixels: Pixmap,
    unit: f32,
}

impl Canvas {
    /// Creates a canvas that covers `area`, given in cells. Returns `None` if the area
    /// is empty or the client did not report its cell size.
    pub fn new(area: Rect, room: Room, background: Color) -> Option<Self> {
        let width = u32::from(area.width) * u32::from(room.cell_width);
        let height = u32::from(area.height) * u32::from(room.cell_height);
        let mut pixels = Pixmap::new(width, height)?;
        pixels.fill(solid(background, 1.0));
        Some(Self {
            area,
            pixels,
            unit: (f32::from(room.cell_height) / 18.0).max(1.0),
        })
    }

    pub fn width(&self) -> f32 {
        self.pixels.width() as f32
    }

    pub fn height(&self) -> f32 {
        self.pixels.height() as f32
    }

    /// The size of one logical pixel: 1 on a standard display, about 2 on a
    /// high-density one. Multiply line widths and marker sizes by this.
    pub fn unit(&self) -> f32 {
        self.unit
    }

    /// Draws connected lines through the points.
    pub fn line(&mut self, points: &[(f32, f32)], width: f32, color: Color) {
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        if let Some(path) = path(points, false) {
            let no_change = Transform::identity();
            self.pixels
                .stroke_path(&path, &paint(color, 1.0), &stroke, no_change, None);
        }
    }

    /// Fills the shape enclosed by the points. `opacity` ranges from 0 to 1.
    pub fn polygon(&mut self, points: &[(f32, f32)], color: Color, opacity: f32) {
        if let Some(path) = path(points, true) {
            self.fill(&path, color, opacity);
        }
    }

    /// Fills a shape that may have holes, and draws a border around all of its rings.
    pub fn shape(&mut self, rings: &[Vec<(f32, f32)>], fill: Color, border: Option<(f32, Color)>) {
        let mut b = PathBuilder::new();
        for ring in rings {
            let Some((first, rest)) = ring.split_first() else {
                continue;
            };
            b.move_to(first.0, first.1);
            for p in rest {
                b.line_to(p.0, p.1);
            }
            b.close();
        }
        let Some(path) = b.finish() else { return };
        let no_change = Transform::identity();
        let color = paint(fill, 1.0);
        self.pixels
            .fill_path(&path, &color, FillRule::EvenOdd, no_change, None);
        if let Some((width, color)) = border {
            let stroke = Stroke {
                width,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            self.pixels
                .stroke_path(&path, &paint(color, 1.0), &stroke, no_change, None);
        }
    }

    pub fn circle(&mut self, x: f32, y: f32, radius: f32, color: Color) {
        if let Some(path) = PathBuilder::from_circle(x, y, radius) {
            self.fill(&path, color, 1.0);
        }
    }

    /// Fills a rectangle without anti-aliasing, so that thin lines stay sharp.
    pub fn rectangle(&mut self, x: f32, y: f32, width: f32, height: f32, color: Color) {
        let mut paint = paint(color, 1.0);
        paint.anti_alias = false;
        let rect = tiny_skia::Rect::from_xywh(
            x.round(),
            y.round(),
            width.round().max(1.0),
            height.round().max(1.0),
        );
        if let Some(rect) = rect {
            self.pixels
                .fill_rect(rect, &paint, Transform::identity(), None);
        }
    }

    /// Fills a bar from `base` to `end` whose far corners are rounded.
    pub fn bar(&mut self, x: f32, width: f32, base: f32, end: f32, radius: f32, color: Color) {
        let r = radius.min(width / 2.0).min((end - base).abs());
        let inner = end + if end < base { r } else { -r };
        let mut b = PathBuilder::new();
        b.move_to(x, base);
        b.line_to(x, inner);
        b.quad_to(x, end, x + r, end);
        b.line_to(x + width - r, end);
        b.quad_to(x + width, end, x + width, inner);
        b.line_to(x + width, base);
        b.close();
        if let Some(path) = b.finish() {
            self.fill(&path, color, 1.0);
        }
    }

    /// Draws an image of RGB pixels, scaled to the given rectangle. Does nothing if
    /// the data does not match the size.
    pub fn image(&mut self, rgb: &[u8], size: (u32, u32), at: (f32, f32), scaled: (f32, f32)) {
        if rgb.len() != size.0 as usize * size.1 as usize * 3 {
            return;
        }
        let (rgb, _) = rgb.as_chunks::<3>();
        let rgba = rgb.iter().flat_map(|[r, g, b]| [*r, *g, *b, 255]);
        let image = IntSize::from_wh(size.0, size.1)
            .and_then(|size| Pixmap::from_vec(rgba.collect(), size));
        if let Some(image) = image {
            let (x, y) = (scaled.0 / size.0 as f32, scaled.1 / size.1 as f32);
            let paint = PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            let place = Transform::from_row(x, 0.0, 0.0, y, at.0, at.1);
            self.pixels
                .draw_pixmap(0, 0, image.as_ref(), &paint, place, None);
        }
    }

    fn fill(&mut self, path: &Path, color: Color, opacity: f32) {
        self.pixels.fill_path(
            path,
            &paint(color, opacity),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }

    pub fn finish(self) -> Picture {
        let mut picture = Picture::new(self.area, self.pixels.width(), self.pixels.height());
        // The canvas is opaque, so its premultiplied colors are the final ones.
        let (from, _) = self.pixels.data().as_chunks::<4>();
        let (to, _) = picture.rgb.as_chunks_mut::<3>();
        for (to, [r, g, b, _]) in to.iter_mut().zip(from) {
            *to = [*r, *g, *b];
        }
        picture
    }
}

fn solid(c: Color, opacity: f32) -> tiny_skia::Color {
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    tiny_skia::Color::from_rgba8(c[0], c[1], c[2], alpha)
}

fn paint(color: Color, opacity: f32) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(solid(color, opacity));
    paint
}

fn path(points: &[(f32, f32)], closed: bool) -> Option<Path> {
    let mut b = PathBuilder::new();
    let (first, rest) = points.split_first()?;
    b.move_to(first.0, first.1);
    for p in rest {
        b.line_to(p.0, p.1);
    }
    if closed {
        b.close();
    }
    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Room = Room {
        columns: 10,
        rows: 5,
        cell_width: 8,
        cell_height: 16,
    };

    fn canvas() -> Canvas {
        Canvas::new(Rect::new(1, 1, 4, 2), ROOM, [0; 3]).unwrap()
    }

    fn pixel(p: &Picture, x: usize, y: usize) -> &[u8] {
        &p.rgb[(y * p.width as usize + x) * 3..][..3]
    }

    #[test]
    fn shapes_end_up_where_they_belong() {
        let mut c = canvas();
        c.line(&[(0.0, 4.0), (32.0, 4.0)], 2.0, [255, 0, 0]);
        c.circle(16.0, 20.0, 4.0, [0, 255, 0]);
        c.bar(24.0, 6.0, 32.0, 12.0, 2.0, [0, 0, 255]);
        let p = c.finish();
        assert_eq!((p.width, p.height, p.area), (32, 32, Rect::new(1, 1, 4, 2)));
        assert_eq!(pixel(&p, 16, 4), [255, 0, 0]);
        assert_eq!(pixel(&p, 16, 20), [0, 255, 0]);
        assert_eq!(pixel(&p, 27, 30), [0, 0, 255]);
        assert_eq!(pixel(&p, 27, 8), [0, 0, 0]);
    }

    #[test]
    fn a_shape_can_have_a_hole() {
        let mut c = canvas();
        let square = |a: f32, b: f32| vec![(a, a), (b, a), (b, b), (a, b)];
        let border = Some((2.0, [0, 0, 255]));
        c.shape(
            &[square(2.0, 30.0), square(10.0, 22.0)],
            [255, 0, 0],
            border,
        );
        c.shape(&[Vec::new()], [255; 3], border);
        let p = c.finish();
        assert_eq!(pixel(&p, 6, 16), [255, 0, 0]);
        assert_eq!(pixel(&p, 16, 16), [0, 0, 0]);
        assert_eq!(pixel(&p, 10, 16), [0, 0, 255]);
    }

    #[test]
    fn an_image_is_scaled() {
        let mut c = canvas();
        c.image(&[9, 90, 200], (1, 1), (8.0, 8.0), (16.0, 16.0));
        c.image(&[1, 2], (1, 1), (0.0, 0.0), (32.0, 32.0));
        let p = c.finish();
        assert_eq!(pixel(&p, 16, 16), [9, 90, 200]);
        assert_eq!(pixel(&p, 2, 2), [0, 0, 0]);
    }

    #[test]
    fn unusual_shapes_do_not_panic() {
        let mut c = canvas();
        c.line(&[], 2.0, [255; 3]);
        c.line(&[(f32::NAN, 1.0), (2.0, f32::INFINITY)], 2.0, [255; 3]);
        c.circle(1.0, 1.0, -3.0, [255; 3]);
        c.bar(0.0, 0.0, 5.0, 5.0, 4.0, [255; 3]);
        c.rectangle(1e9, -1e9, 1e9, 1e9, [255; 3]);
        assert!(Canvas::new(Rect::new(0, 0, 0, 3), ROOM, [0; 3]).is_none());
    }
}
