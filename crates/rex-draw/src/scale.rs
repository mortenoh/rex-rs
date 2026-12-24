//! Axis scales with round tick values, and the formatting of numbers and times.

use jiff::tz::TimeZone;
use jiff::{Timestamp, Unit};

/// A vertical scale whose ticks are always in the middle of a row, so that labels in
/// the terminal line up with grid lines drawn as pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Rows {
    /// The value in the middle of the bottom row.
    pub low: f64,
    pub per_row: f64,
    pub step: f64,
    pub rows_per_tick: u16,
    pub rows: u16,
}

/// Round numbers near this size, in ascending order.
fn round_steps(about: f64) -> impl Iterator<Item = f64> {
    let first = about.log10().floor().clamp(-300.0, 300.0) as i32 - 1;
    (first..first + 4).flat_map(|e| [1.0, 2.0, 5.0].map(|m| m * 10f64.powi(e)))
}

impl Rows {
    pub fn new(min: f64, max: f64, rows: u16) -> Self {
        let (min, max) = widen(min, max);
        let rows = rows.max(1);
        let steps = f64::from(rows.max(2) - 1);
        let mut best: Option<Self> = None;
        for step in round_steps((max - min) / steps * 4.0) {
            let low = (min / step + 1e-9).floor() * step;
            let ticks = (max - low) / step - 1e-9;
            let rows_per_tick = (steps / ticks).floor().min(steps);
            if rows_per_tick < 1.0 {
                continue;
            }
            let new = Self {
                low,
                per_row: step / rows_per_tick,
                step,
                rows_per_tick: rows_per_tick as u16,
                rows,
            };
            // Prefer ticks about four rows apart, and little unused space.
            let cost = |s: &Self| {
                let unused = 1.0 - (max - min) / (s.per_row * steps);
                (f64::from(s.rows_per_tick) / 4.0).ln().abs() + unused * 1.5
            };
            if best.as_ref().is_none_or(|b| cost(&new) < cost(b)) {
                best = Some(new);
            }
        }
        best.unwrap_or(Self {
            low: min,
            per_row: (max - min) / steps,
            step: max - min,
            rows_per_tick: rows,
            rows,
        })
    }

    /// The position of a value from the top, in rows.
    pub fn row(&self, value: f64) -> f64 {
        f64::from(self.rows) - 0.5 - (value - self.low) / self.per_row
    }

    /// The row and value of each tick, from the bottom up.
    pub fn ticks(&self) -> impl Iterator<Item = (u16, f64)> {
        (0..self.rows)
            .step_by(usize::from(self.rows_per_tick.max(1)))
            .enumerate()
            .map(|(i, up)| (self.rows - 1 - up, self.low + i as f64 * self.step))
    }
}

/// Makes sure that the range is finite and not empty.
pub(crate) fn widen(min: f64, max: f64) -> (f64, f64) {
    if !(min.is_finite() && max.is_finite() && min <= max) {
        return (0.0, 1.0);
    }
    let (min, max) = (min.clamp(-1e300, 1e300), max.clamp(-1e300, 1e300));
    let size = max.abs().max(min.abs());
    if max - min > (size * 1e-9).max(1e-290) {
        return (min, max);
    }
    let around = if size < 1e-290 { 1.0 } else { size * 0.1 };
    (min - around, max + around)
}

/// Round values between `min` and `max`, at most `count` of them, and their distance.
pub fn ticks(min: f64, max: f64, count: usize) -> (Vec<f64>, f64) {
    let about = (max - min) / count.max(1) as f64;
    let step = round_steps(about).find(|s| *s >= about).unwrap_or(about);
    (multiples(min, max, step, 0.0), step)
}

fn multiples(min: f64, max: f64, step: f64, offset: f64) -> Vec<f64> {
    if !(step.is_finite() && step > 0.0) {
        return Vec::new();
    }
    let first = ((min + offset) / step - 1e-9).ceil();
    let last = ((max + offset) / step + 1e-9).floor();
    let count = (last - first + 1.0).clamp(0.0, 1000.0) as usize;
    (0..count)
        .map(|i| (first + i as f64) * step - offset)
        .collect()
}

const MINUTE: f64 = 60.0;
const HOUR: f64 = 3600.0;
const DAY: f64 = 86400.0;
const TIME_STEPS: [f64; 19] = [
    1.0,
    2.0,
    5.0,
    10.0,
    30.0,
    MINUTE,
    2.0 * MINUTE,
    5.0 * MINUTE,
    10.0 * MINUTE,
    30.0 * MINUTE,
    HOUR,
    2.0 * HOUR,
    6.0 * HOUR,
    12.0 * HOUR,
    DAY,
    2.0 * DAY,
    7.0 * DAY,
    30.0 * DAY,
    365.0 * DAY,
];

/// Like [`ticks`], for Unix timestamps in seconds. Ticks are at full minutes, hours or
/// days in the local time zone.
pub fn time_ticks(min: f64, max: f64, count: usize) -> (Vec<f64>, f64) {
    let about = (max - min) / count.max(1) as f64;
    if about < 1.0 {
        return ticks(min, max, count);
    }
    let step = TIME_STEPS.iter().copied().find(|s| *s >= about);
    let step = step.unwrap_or_else(|| ticks(min, max, count).1);
    let offset = timestamp(min).map_or(0, |t| TimeZone::system().to_offset(t).seconds());
    (multiples(min, max, step, f64::from(offset)), step)
}

fn timestamp(seconds: f64) -> Option<Timestamp> {
    Timestamp::from_millisecond((seconds * 1000.0).round() as i64).ok()
}

/// Formats a Unix timestamp with the precision that suits the distance between ticks.
pub fn time(seconds: f64, step: f64) -> String {
    let Some(t) = timestamp(seconds) else {
        return String::new();
    };
    let t = t.to_zoned_datetime(TimeZone::system());
    let format = match step {
        s if s < 1.0 => "%H:%M:%S%.3f",
        s if s < MINUTE => "%H:%M:%S",
        s if s < DAY => "%H:%M",
        s if s < 300.0 * DAY => "%-d %b",
        _ => "%Y",
    };
    t.strftime(format).to_string()
}

/// Formats a Unix timestamp with its date.
pub fn full_time(seconds: f64) -> String {
    timestamp(seconds)
        .and_then(|t| t.round(Unit::Second).ok())
        .map(|t| t.to_zoned_datetime(TimeZone::system()))
        .map_or(String::new(), |t| {
            t.strftime("%Y-%m-%d %H:%M:%S").to_string()
        })
}

fn grouped(text: &str) -> String {
    let (sign, text) = text.strip_prefix('-').map_or(("", text), |t| ("-", t));
    let (whole, rest) = text.split_at(text.find('.').unwrap_or(text.len()));
    let mut out = String::from(sign);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out + rest
}

/// Formats a tick value. `largest` is the largest absolute value on the axis, so that
/// all ticks use the same style: 2,000 on a small axis and 20K on a large one.
pub fn tick(value: f64, step: f64, largest: f64) -> String {
    let scales = [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")];
    let scale = scales.into_iter().find(|s| largest >= s.0);
    let (size, suffix) = scale.filter(|_| largest >= 1e4).unwrap_or((1.0, ""));
    let value = if value.abs() < step * 1e-6 {
        0.0
    } else {
        value
    };
    if largest >= 1e15 || (largest < 1e-4 && largest > 0.0) {
        return if value == 0.0 {
            "0".into()
        } else {
            format!("{value:.1e}")
        };
    }
    let decimals = (-(step / size).log10() - 1e-9).ceil().clamp(0.0, 8.0) as usize;
    let suffix = if value == 0.0 { "" } else { suffix };
    grouped(&format!("{:.decimals$}", value / size)) + suffix
}

/// Formats a value for people, with about four significant digits.
pub fn number(value: f64) -> String {
    let size = value.abs();
    if size != 0.0 && !(1e-4..1e15).contains(&size) {
        return format!("{value:.3e}");
    }
    let decimals = if size == 0.0 {
        0
    } else {
        (3 - size.log10().floor() as i32).clamp(0, 8) as usize
    };
    let text = format!("{value:.decimals$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        &text
    };
    grouped(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_round_and_on_rows() {
        for (min, max, rows) in [
            (0.0, 100.0, 20),
            (0.0, 97.3, 17),
            (-3.0, 8.0, 12),
            (1e6, 1.2e6, 30),
            (0.001, 0.0042, 9),
            (0.0, 1.0, 3),
            (5.0, 5.0, 10),
        ] {
            let s = Rows::new(min, max, rows);
            let top = s.row(max);
            let bottom = s.row(min);
            assert!(top >= -0.01, "{min} {max} {rows}: {s:?}");
            assert!(bottom <= f64::from(rows), "{min} {max} {rows}: {s:?}");
            for (row, value) in s.ticks() {
                assert!((s.row(value) - f64::from(row) - 0.5).abs() < 1e-6);
            }
        }
        let s = Rows::new(0.0, 100.0, 21);
        assert_eq!((s.low, s.step), (0.0, 20.0));
    }

    #[test]
    fn strange_ranges_do_not_panic() {
        for (a, b) in [
            (f64::NAN, 1.0),
            (f64::NEG_INFINITY, f64::INFINITY),
            (2.0, 1.0),
            (-1e300, 1e300),
            (0.0, 0.0),
            (0.0, 5e-324),
        ] {
            for rows in [0, 1, 2, 40] {
                assert!(Rows::new(a, b, rows).ticks().count() <= 40);
            }
            let (a, b) = widen(a, b);
            let _ = (ticks(a, b, 5), time_ticks(a, b, 5));
        }
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(tick(2000.0, 1000.0, 5000.0), "2,000");
        assert_eq!(tick(20000.0, 10000.0, 50000.0), "20K");
        assert_eq!(tick(0.0, 10000.0, 50000.0), "0");
        assert_eq!(tick(2.5e6, 5e5, 5e6), "2.5M");
        assert_eq!(tick(0.30000000000000004, 0.1, 1.0), "0.3");
        assert_eq!(tick(-1500.0, 500.0, 2000.0), "-1,500");
        assert_eq!(number(1234567.0), "1,234,567");
        assert_eq!(number(2.34567), "2.346");
        assert_eq!(number(0.5), "0.5");
        assert_eq!(number(-100.0), "-100");
        assert_eq!(number(0.0), "0");
        assert_eq!(number(1.5e20), "1.500e20");
    }

    #[test]
    fn horizontal_ticks_fit_the_count() {
        let (t, step) = ticks(0.0, 100.0, 6);
        assert_eq!((t, step), (vec![0.0, 20.0, 40.0, 60.0, 80.0, 100.0], 20.0));
        let (t, step) = time_ticks(1.7e9, 1.7e9 + 3600.0, 7);
        assert_eq!(step, 600.0);
        assert!(t.len() >= 6 && t.iter().all(|t| t % 600.0 == 0.0));
    }
}
