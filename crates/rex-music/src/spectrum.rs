use rex_audio::spectrum;
use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::layout::Rect;
use rex_block::ratatui::style::Style;
use rex_block::{Picture, Room};
use rex_draw::{Canvas, Theme};

const BANDS: usize = 64;
/// How much of its height a bar loses per second, and a mark above the bars.
const FALL: f32 = 1.6;
const SINK: f32 = 0.35;

/// Bars that show how loud each pitch is. They rise at once and fall slowly, and a mark
/// stays at the recent maximum for a while.
pub struct Spectrum {
    bars: Vec<f32>,
    marks: Vec<f32>,
}

impl Default for Spectrum {
    fn default() -> Self {
        Self {
            bars: vec![0.0; BANDS],
            marks: vec![0.0; BANDS],
        }
    }
}

impl Spectrum {
    /// Moves on by this many seconds. No samples mean silence.
    pub fn hear(&mut self, samples: &[[f32; 2]], rate: f64, seconds: f32) {
        let now = spectrum::bands(samples, rate, BANDS);
        for ((bar, mark), now) in self.bars.iter_mut().zip(&mut self.marks).zip(now) {
            *bar = (*bar - FALL * seconds).max(now);
            *mark = (*mark - SINK * seconds).max(*bar);
        }
    }

    /// Whether anything is left to see.
    pub fn is_quiet(&self) -> bool {
        self.marks.iter().all(|m| *m <= 0.0)
    }

    pub fn loudest(&self) -> f32 {
        self.bars.iter().copied().fold(0.0, f32::max)
    }

    pub fn picture(&self, area: Rect, room: Room, theme: Theme) -> Option<Picture> {
        let mut canvas = Canvas::new(area, room, theme.surface())?;
        let unit = canvas.unit();
        let (margin, gap) = (f32::from(room.cell_width), 2.0 * unit);
        let base = canvas.height() - 2.0 * unit;
        let step = (canvas.width() - 2.0 * margin + gap) / BANDS as f32;
        let width = (step - gap).max(1.0);
        let top = 5.0 * unit;
        let color = theme.series()[0];
        for (i, (bar, mark)) in self.bars.iter().zip(&self.marks).enumerate() {
            let x = margin + i as f32 * step;
            let y = |level: f32| base - level * (base - top);
            canvas.rectangle(x, base, width, unit, theme.grid());
            if *bar > 0.01 {
                canvas.bar(x, width, base, y(*bar), 2.0 * unit, color);
            }
            if *mark > 0.02 {
                let y = y(*mark) - 3.0 * unit;
                canvas.rectangle(x, y, width, 1.5 * unit, theme.secondary_text());
            }
        }
        Some(canvas.finish())
    }

    /// For clients that cannot show pictures.
    pub fn draw(&self, buffer: &mut Buffer, area: Rect) {
        const PARTS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
        let width = area.width.saturating_sub(2);
        for column in 0..width {
            let bar = self.bars[usize::from(column) * BANDS / usize::from(width)];
            let eighths = (bar * f32::from(area.height) * 8.0) as usize;
            for row in 0..area.height {
                let below = usize::from(area.height - 1 - row) * 8;
                let part = PARTS[eighths.saturating_sub(below).min(8)];
                buffer.set_string(area.x + 1 + column, area.y + row, part, Style::new().blue());
            }
        }
    }
}
