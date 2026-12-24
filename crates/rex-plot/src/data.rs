//! Turns the arguments of `add` and `set` into points of a chart.

use jiff::Timestamp;
use rex_draw::{Chart, Kind, Series, X};
use serde::Deserialize;

/// More series than this cannot be told apart by color.
const MOST_SERIES: usize = 8;
const MOST_NAMES: usize = 1000;

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum OneOrMany<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> OneOrMany<T> {
    fn into_vec(self) -> Vec<T> {
        match self {
            Self::One(v) => vec![v],
            Self::Many(v) => v,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Place {
    Number(f64),
    /// A category, or a date and time in ISO 8601 format.
    Text(String),
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Points {
    #[serde(default = "value")]
    pub series: String,
    pub y: OneOrMany<Option<f64>>,
    pub x: Option<OneOrMany<Place>>,
    pub kind: Option<Kind>,
}

fn value() -> String {
    "value".into()
}

fn now() -> f64 {
    Timestamp::now().as_millisecond() as f64 / 1000.0
}

/// Adds points to a series, creating the series if necessary, and drops the oldest
/// points beyond `keep`. Nothing changes if there is an error.
pub fn add(chart: &mut Chart, new: Points, replace: bool, keep: usize) -> Result<(), String> {
    let y = new.y.into_vec();
    let at = chart.series.iter().position(|s| s.name == new.series);
    if at.is_none() && chart.series.len() >= MOST_SERIES {
        return Err(format!(
            "a chart can have at most {MOST_SERIES} series: remove one first, or combine the smallest ones"
        ));
    }
    let old = at.map(|i| &chart.series[i]).filter(|_| !replace);
    let mut kind_of_x = chart.x.clone();
    let x = match new.x {
        Some(x) => {
            let x = x.into_vec();
            if x.len() != y.len() {
                return Err(format!("x has {} values, but y has {}", x.len(), y.len()));
            }
            let empty = chart.series.iter().all(|s| s.points.is_empty());
            places(&mut kind_of_x, x, empty)?
        }
        None if kind_of_x == X::Time => {
            if y.len() > 1 {
                return Err("x is required to add several values to a time axis".into());
            }
            vec![now()]
        }
        None => {
            let last = old.and_then(|s| s.points.last()).map_or(0.0, |p| p.0 + 1.0);
            (0..y.len()).map(|i| last + i as f64).collect()
        }
    };
    chart.x = kind_of_x;
    let at = at.unwrap_or_else(|| {
        chart.series.push(Series {
            name: new.series,
            ..Series::default()
        });
        chart.series.len() - 1
    });
    let series = &mut chart.series[at];
    if replace {
        series.points.clear();
    }
    series.kind = new.kind.unwrap_or(series.kind);
    let finite = y.into_iter().map(|y| y.filter(|y| y.is_finite()));
    series.points.extend(x.into_iter().zip(finite));
    let extra = series.points.len().saturating_sub(keep);
    series.points.drain(..extra);
    Ok(())
}

/// Converts x values to numbers. The first text on an empty chart decides whether the
/// axis shows times or categories.
fn places(axis: &mut X, places: Vec<Place>, empty: bool) -> Result<Vec<f64>, String> {
    let mut out = Vec::with_capacity(places.len());
    for (i, place) in places.into_iter().enumerate() {
        let first = empty && i == 0;
        out.push(match (place, &mut *axis) {
            (Place::Number(_), X::Names(_)) => {
                return Err("this chart has categories, so x must be text".into());
            }
            (Place::Number(x), _) if x.is_finite() => x,
            (Place::Number(_), _) => return Err("x must be a finite number".into()),
            (Place::Text(t), X::Names(names)) => name(names, t)?,
            (Place::Text(t), axis) => {
                if let Some(time) = time(&t).filter(|_| first || *axis == X::Time) {
                    *axis = X::Time;
                    time
                } else if first && *axis == X::Number {
                    *axis = X::Names(vec![t]);
                    0.0
                } else {
                    return Err(format!("{t:?} does not fit the other x values"));
                }
            }
        });
    }
    Ok(out)
}

fn name(names: &mut Vec<String>, new: String) -> Result<f64, String> {
    let at = names.iter().position(|n| *n == new);
    if at.is_none() && names.len() >= MOST_NAMES {
        return Err(format!("a chart can have at most {MOST_NAMES} categories"));
    }
    Ok(at.unwrap_or_else(|| {
        names.push(new);
        names.len() - 1
    }) as f64)
}

/// Accepts `2026-01-31T12:00:00Z`, and local times such as `2026-01-31 12:00` and
/// `2026-01-31`.
fn time(text: &str) -> Option<f64> {
    let t = text.parse::<Timestamp>().ok().or_else(|| {
        let local = text.parse::<jiff::civil::DateTime>().ok()?;
        let zoned = local.to_zoned_datetime(jiff::tz::TimeZone::system()).ok()?;
        Some(zoned.timestamp())
    })?;
    Some(t.as_millisecond() as f64 / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rex_block::serde_json::{Value, from_value, json};

    fn put(chart: &mut Chart, args: Value) -> Result<(), String> {
        add(chart, from_value(args).unwrap(), false, 5)
    }

    fn xs(chart: &Chart, series: usize) -> Vec<f64> {
        let points = &chart.series[series].points;
        points.iter().map(|p| p.0).collect()
    }

    #[test]
    fn numbers_are_counted_and_the_oldest_are_dropped() {
        let mut c = Chart::default();
        put(&mut c, json!({"y": [1, 2, null]})).unwrap();
        put(&mut c, json!({"y": 4})).unwrap();
        assert_eq!(xs(&c, 0), [0.0, 1.0, 2.0, 3.0]);
        assert_eq!(c.series[0].points[2].1, None);
        put(&mut c, json!({"y": [5, 6, 7]})).unwrap();
        assert_eq!(xs(&c, 0), [2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(c.series[0].name, "value");
    }

    #[test]
    fn text_becomes_categories_or_times() {
        let mut c = Chart::default();
        put(
            &mut c,
            json!({"x": ["Oslo", "Bergen"], "y": [1, 2], "kind": "bar"}),
        )
        .unwrap();
        put(
            &mut c,
            json!({"series": "b", "x": ["Bergen", "Bod\u{f8}"], "y": [3, 4]}),
        )
        .unwrap();
        assert_eq!((xs(&c, 0), xs(&c, 1)), (vec![0.0, 1.0], vec![1.0, 2.0]));
        assert!(put(&mut c, json!({"x": 3, "y": 1})).is_err());

        let mut c = Chart::default();
        let day = json!({"x": ["2026-01-31T12:00:00Z", "2026-02-01T12:00:00Z"], "y": [1, 2]});
        put(&mut c, day).unwrap();
        assert_eq!(c.x, X::Time);
        assert_eq!(xs(&c, 0)[1] - xs(&c, 0)[0], 86400.0);
        assert!(time("2026-01-31").is_some() && time("2026-01-31 12:30").is_some());
        put(&mut c, json!({"y": 3})).unwrap();
        assert!(put(&mut c, json!({"y": [3, 4]})).is_err());
        assert!(put(&mut c, json!({"x": "Oslo", "y": 3})).is_err());
    }

    #[test]
    fn errors_change_nothing() {
        let mut c = Chart::default();
        put(&mut c, json!({"y": 1})).unwrap();
        let before = c.clone();
        assert!(put(&mut c, json!({"x": [1, 2], "y": [1]})).is_err());
        assert!(put(&mut c, json!({"x": [3, "Oslo"], "y": [1, 2]})).is_err());
        assert_eq!(c, before);
        for i in 0..7 {
            put(&mut c, json!({"series": format!("s{i}"), "y": 1})).unwrap();
        }
        assert!(put(&mut c, json!({"series": "ninth", "y": 1})).is_err());
        assert!(put(&mut c, json!({"series": "s3", "y": 1})).is_ok());
    }
}
