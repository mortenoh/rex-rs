//! Axis scales with round tick values, and the formatting of numbers and times.

use jiff::civil::{Date, Time, date};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, Unit};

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
const TIME_STEPS: [f64; 14] = [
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
];
const MONTH: f64 = 30.0 * DAY;
const YEAR: f64 = 365.0 * DAY;

/// Like [`ticks`], for Unix timestamps in seconds. Ticks are at full minutes, hours,
/// days, months or years in the local time zone. The distance is approximate for months
/// and years.
pub fn time_ticks(min: f64, max: f64, count: usize) -> (Vec<f64>, f64) {
    let about = (max - min) / count.max(1) as f64;
    if about < 1.0 {
        return ticks(min, max, count);
    }
    let Some(step) = TIME_STEPS.iter().copied().find(|s| *s >= about) else {
        return calendar_ticks(min, max, about);
    };
    let offset = timestamp(min).map_or(0, |t| TimeZone::system().to_offset(t).seconds());
    (multiples(min, max, step, f64::from(offset)), step)
}

/// Ticks at midnight. Days, months and years differ in length, so these are counted in
/// the calendar and not in seconds.
fn calendar_ticks(min: f64, max: f64, about: f64) -> (Vec<f64>, f64) {
    let zone = TimeZone::system();
    let Some(first) = timestamp(min) else {
        return (Vec::new(), about);
    };
    let first = zone.to_datetime(first).date();
    let find = |steps: &[i32], unit: f64| {
        let step = steps.iter().find(|s| f64::from(**s) * unit >= about);
        step.map(|s| (*s, unit))
    };
    let years = || {
        let step = round_steps(about / YEAR).find(|s| *s >= (about / YEAR).max(1.0));
        (step.unwrap_or(1.0).min(10_000.0) as i32, YEAR)
    };
    let (step, unit) = find(&[1, 2, 7], DAY)
        .or(find(&[1, 3, 6], MONTH))
        .unwrap_or_else(years);

    // Every date is a number of units from a fixed start.
    let start = date(1970, 1, 1);
    let months = (i32::from(first.year()) - 1970) * 12 + i32::from(first.month()) - 1;
    let number = match unit {
        DAY => start.until(first).map_or(0, |s| s.get_days()),
        MONTH => months,
        _ => i32::from(first.year()),
    };
    let place = |number: i32| {
        let day = match unit {
            DAY => start.checked_add(number.days()).ok()?,
            MONTH => start.checked_add(number.months()).ok()?,
            _ => Date::new(number.try_into().ok()?, 1, 1).ok()?,
        };
        let at = zone.to_zoned_datetime(day.to_datetime(Time::midnight()));
        Some(at.ok()?.timestamp().as_second() as f64)
    };
    let first = number.div_euclid(step) * step;
    let all = (0..1000).map_while(|i| place(first + i * step));
    let all = all.take_while(|t| *t <= max).filter(|t| *t >= min);
    (all.collect(), f64::from(step) * unit)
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
        s if s < MONTH => "%-d %b",
        s if s < YEAR => "%b %Y",
        _ => "%Y",
    };
    t.strftime(format).to_string()
}

/// Formats only the date of a Unix timestamp.
pub fn full_date(seconds: f64) -> String {
    let t = timestamp(seconds).map(|t| TimeZone::system().to_datetime(t));
    t.map_or(String::new(), |t| t.date().to_string())
}

/// Formats a Unix timestamp with its date and time.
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
    fn long_times_follow_the_calendar() {
        let at = |year: i16, month: i8, day: i8| {
            let day = date(year, month, day).to_datetime(Time::midnight());
            let at = TimeZone::system().to_zoned_datetime(day).unwrap();
            at.timestamp().as_second() as f64
        };
        let labels = |from: f64, to: f64, count| {
            let (all, step) = time_ticks(from, to, count);
            all.iter().map(|t| time(*t, step)).collect::<Vec<_>>()
        };
        let (from, to) = (at(2020, 1, 1), at(2025, 6, 22));
        let (all, _) = time_ticks(from, to, 8);
        assert_eq!(all[0], from);
        assert_eq!(all[5], at(2025, 1, 1));
        assert_eq!(
            labels(from, to, 8).join(" "),
            "2020 2021 2022 2023 2024 2025"
        );
        assert_eq!(
            labels(at(2024, 1, 15), at(2025, 1, 2), 5).join(", "),
            "Apr 2024, Jul 2024, Oct 2024, Jan 2025"
        );
        // Clocks change on one of these days in many countries.
        assert_eq!(
            labels(at(2026, 3, 27), at(2026, 3, 31), 6).join(", "),
            "27 Mar, 28 Mar, 29 Mar, 30 Mar, 31 Mar"
        );
        assert_eq!(
            labels(at(1000, 1, 1), at(2000, 1, 1), 5).join(" "),
            "1000 1500 2000"
        );
        assert_eq!(full_date(from), "2020-01-01");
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
