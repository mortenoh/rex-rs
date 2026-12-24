//! Turns the counts of a column into a chart.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use rex_block::serde_json::Value;
use rex_draw::{Chart, Kind, Ranking, Series, Theme, X, scale};

use crate::duck::Rows;
use crate::sql::{Field, Type};

/// The number of bars for numbers and times, and the largest number for integers.
pub const BINS: usize = 40;
pub const INTEGER_BINS: usize = 80;

pub enum Drawing {
    Chart(Chart),
    Ranking(Ranking),
}

/// A time without a time zone, as the moment when local clocks show it. The chart
/// displays local time, so this makes it display the time as written in the data.
fn as_written(seconds: f64) -> f64 {
    let shift = || {
        let utc = Timestamp::from_second(seconds.floor() as i64).ok()?;
        let written = TimeZone::UTC.to_datetime(utc);
        let local = TimeZone::system().to_zoned_datetime(written).ok()?;
        Some((local.timestamp().as_second() - utc.as_second()) as f64)
    };
    seconds + shift().unwrap_or(0.0)
}

fn number(row: &rex_block::serde_json::Map<String, Value>, name: &str) -> f64 {
    row.get(name).and_then(Value::as_f64).unwrap_or(0.0)
}

/// `rows` comes from [`Source::distribution`](crate::sql::Source::distribution).
pub fn draw(field: &Field, rows: &Rows, theme: Theme) -> Drawing {
    let Some(first) = rows.first() else {
        return Drawing::Chart(Chart {
            title: format!("{}   no values", field.name),
            theme,
            ..Chart::default()
        });
    };
    let empty = number(first, "empty") / number(first, "total").max(1.0) * 100.0;
    let title = |about: String| {
        let missing = match empty {
            0.0 => "none missing".to_owned(),
            0.0..1.0 => "less than 1% missing".to_owned(),
            _ => format!("{empty:.0}% missing"),
        };
        format!("{}   {about}   {missing}", field.name)
    };

    if field.kind == Type::Other {
        let entries = rows.iter().map(|r| {
            let name = match r["v"].as_str() {
                Some("") => "(empty text)",
                Some(text) => text,
                None => "",
            };
            (name.to_owned(), number(r, "n"))
        });
        let entries: Vec<_> = entries.collect();
        let shown = entries.iter().map(|e| e.1).sum::<f64>();
        let rest = number(first, "total") - number(first, "empty") - shown;
        let about = if rest > 0.0 {
            format!(
                "most common values, {} rows have others",
                scale::number(rest)
            )
        } else {
            "all values".to_owned()
        };
        return Drawing::Ranking(Ranking {
            title: title(about),
            theme,
            entries,
        });
    }

    let (lo, hi) = (number(first, "lo"), number(first, "hi"));
    let step = number(first, "step");
    let place = |v: f64| match field.kind {
        Type::Date => as_written(v),
        _ => v,
    };
    // A bar is centered on the values it counts.
    let (count, half) = if field.kind == Type::Integer {
        (((hi - lo) / step) as usize + 1, (step - 1.0) / 2.0)
    } else if hi == lo {
        (1, 0.0)
    } else {
        (BINS, step / 2.0)
    };
    let mut counts = vec![0.0; count];
    for row in rows {
        if let Some(count) = counts.get_mut(number(row, "bin") as usize) {
            *count = number(row, "n");
        }
    }
    let points = counts.iter().enumerate();
    let points = points.map(|(i, n)| (place(lo + i as f64 * step + half), Some(*n)));
    let time = matches!(field.kind, Type::Date | Type::Moment);
    let write = |v: f64| {
        if field.written == "DATE" {
            scale::full_date(place(v))
        } else if time {
            scale::full_time(place(v))
        } else {
            scale::number(v)
        }
    };
    let mean = write(number(first, "mean"));
    Drawing::Chart(Chart {
        title: title(format!("{} to {}, mean {mean}", write(lo), write(hi))),
        x: if time { X::Time } else { X::Number },
        series: vec![Series {
            name: "rows".into(),
            kind: Kind::Bar,
            points: points.collect(),
        }],
        theme,
        ..Chart::default()
    })
}
