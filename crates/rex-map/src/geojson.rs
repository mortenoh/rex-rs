//! Reads GeoJSON files.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use rex_block::serde_json::{self, Value};
use rex_draw::map::{Place, Shape};
use serde::de::{IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};

/// One feature of the file.
#[derive(Clone, Debug, Default)]
pub struct Feature {
    /// The id, or the name if there is none.
    pub id: String,
    pub name: String,
    /// The id of the area that this one belongs to.
    pub parent: Option<String>,
    pub shape: Arc<Shape>,
    pub numbers: BTreeMap<String, f64>,
}

/// A position may also have a height, which is not used.
struct Position(Place);

impl<'de> Deserialize<'de> for Position {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Reader;
        impl<'de> Visitor<'de> for Reader {
            type Value = Position;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a position with two numbers")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Position, A::Error> {
                let missing = |i| serde::de::Error::invalid_length(i, &self);
                let x = seq.next_element()?.ok_or_else(|| missing(0))?;
                let y = seq.next_element()?.ok_or_else(|| missing(1))?;
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Position((x, y)))
            }
        }
        from.deserialize_seq(Reader)
    }
}

type Line = Vec<Position>;

#[derive(Deserialize)]
#[serde(tag = "type")]
enum Geometry {
    Point {
        coordinates: Position,
    },
    MultiPoint {
        coordinates: Line,
    },
    LineString {
        coordinates: Line,
    },
    MultiLineString {
        coordinates: Vec<Line>,
    },
    Polygon {
        coordinates: Vec<Line>,
    },
    MultiPolygon {
        coordinates: Vec<Vec<Line>>,
    },
    #[serde(rename = "GeometryCollection")]
    Collection {
        geometries: Vec<Geometry>,
    },
}

#[derive(Default)]
struct Parts {
    polygons: Vec<Vec<Vec<Place>>>,
    lines: Vec<Vec<Place>>,
    places: Vec<Place>,
}

impl Parts {
    fn add(&mut self, geometry: Geometry) {
        let line = |l: Line| l.into_iter().map(|p| p.0).collect::<Vec<_>>();
        let lines = |all: Vec<Line>| all.into_iter().map(line).collect::<Vec<_>>();
        match geometry {
            Geometry::Point { coordinates } => self.places.push(coordinates.0),
            Geometry::MultiPoint { coordinates } => self.places.extend(line(coordinates)),
            Geometry::LineString { coordinates } => self.lines.push(line(coordinates)),
            Geometry::MultiLineString { coordinates } => self.lines.extend(lines(coordinates)),
            Geometry::Polygon { coordinates } => self.polygons.push(lines(coordinates)),
            Geometry::MultiPolygon { coordinates } => {
                self.polygons.extend(coordinates.into_iter().map(lines));
            }
            Geometry::Collection { geometries } => {
                geometries.into_iter().for_each(|g| self.add(g));
            }
        }
    }
}

#[derive(Deserialize)]
struct RawFeature {
    id: Option<Value>,
    #[serde(default)]
    properties: Option<serde_json::Map<String, Value>>,
    geometry: Option<Geometry>,
}

#[derive(Deserialize)]
struct File {
    #[serde(rename = "type")]
    kind: String,
    features: Option<Vec<RawFeature>>,
}

/// Properties that hold a name, from the most to the least specific.
const NAMES: [&str; 9] = [
    "name",
    "displayname",
    "shapename",
    "name_3",
    "name_2",
    "name_1",
    "admin",
    "title",
    "label",
];
const PARENTS: [&str; 2] = ["parent", "parentid"];
/// Numbers that describe the file and not the area.
const SKIP: [&str; 6] = ["id", "level", "fid", "objectid", "weight", "gid"];

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        Value::Object(o) => o.get("id").and_then(text),
        _ => None,
    }
}

impl RawFeature {
    /// The first of these properties that has a text. Capitals do not matter.
    fn find(&self, names: &[&str]) -> Option<String> {
        let all = self.properties.as_ref()?;
        names.iter().find_map(|name| {
            let (_, value) = all.iter().find(|(k, _)| k.eq_ignore_ascii_case(name))?;
            text(value)
        })
    }

    fn read(self, index: usize, name: Option<&str>) -> Feature {
        let id = self.id.as_ref().and_then(text);
        let id = id.or_else(|| self.find(&["id", "code"]));
        let named = match name {
            Some(name) => self.find(&[name]),
            None => self.find(&NAMES),
        };
        let named = named.or_else(|| id.clone());
        let name = named.unwrap_or_else(|| format!("Area {}", index + 1));
        let parent = self.find(&PARENTS);
        let properties = self.properties.unwrap_or_default().into_iter();
        let numbers = properties
            .filter(|(k, _)| !SKIP.iter().any(|s| k.eq_ignore_ascii_case(s)))
            .filter_map(|(k, v)| Some((k, v.as_f64()?)));
        let mut parts = Parts::default();
        if let Some(geometry) = self.geometry {
            parts.add(geometry);
        }
        Feature {
            id: id.unwrap_or_else(|| name.clone()),
            name,
            parent,
            shape: Arc::new(Shape::new(parts.polygons, parts.lines, parts.places)),
            numbers: numbers.collect(),
        }
    }
}

/// Reads the features of a file. `name` is the property that has their names.
pub fn read(bytes: &[u8], name: Option<&str>) -> Result<Vec<Feature>, String> {
    let wrong = |e: serde_json::Error| format!("this is not valid GeoJSON: {e}");
    let file: File = serde_json::from_slice(bytes).map_err(wrong)?;
    let features = match (file.kind.as_str(), file.features) {
        ("FeatureCollection", Some(features)) => features,
        ("Feature", _) => vec![serde_json::from_slice(bytes).map_err(wrong)?],
        _ => vec![RawFeature {
            id: None,
            properties: None,
            geometry: Some(serde_json::from_slice(bytes).map_err(wrong)?),
        }],
    };
    let features = features.into_iter().enumerate();
    let features = features.map(|(i, f)| f.read(i, name));
    let features: Vec<_> = features.filter(|f| !f.shape.is_empty()).collect();
    if features.is_empty() {
        return Err("the file has no shapes".into());
    }
    Ok(features)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_kind_of_geometry() {
        let file = r#"{"type": "FeatureCollection", "features": [
            {"type": "Feature", "id": 7, "properties": {"NAME_1": "Land", "people": 5, "level": 2},
             "geometry": {"type": "MultiPolygon", "coordinates": [[[[0,0,99],[4,0,99],[4,4,99],[0,0,99]]]]}},
            {"type": "Feature", "properties": null, "geometry": null},
            {"type": "Feature", "properties": {"id": "x", "name": " Town ", "parent": {"id": "7"}},
             "geometry": {"coordinates": [1, 0.5], "type": "Point"}},
            {"type": "Feature", "properties": {}, "geometry": {"type": "GeometryCollection", "geometries": [
                {"type": "LineString", "coordinates": [[0,0],[1,1]]},
                {"type": "MultiPoint", "coordinates": [[0,0],[1,1]]}]}}
        ]}"#;
        let all = read(file.as_bytes(), None).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!((all[0].id.as_str(), all[0].name.as_str()), ("7", "Land"));
        assert_eq!(
            all[0].numbers.iter().collect::<Vec<_>>(),
            [(&"people".to_owned(), &5.0)]
        );
        assert!(all[0].shape.contains((3.0, 1.0)));
        assert_eq!((all[1].id.as_str(), all[1].name.as_str()), ("x", "Town"));
        assert_eq!(all[1].parent.as_deref(), Some("7"));
        assert_eq!(all[2].name, "Area 4");
        let all = read(file.as_bytes(), Some("PEOPLE")).unwrap();
        assert_eq!(all[0].name, "5");
    }

    #[test]
    fn reads_a_single_geometry() {
        let all = read(br#"{"type":"Point","coordinates":[1,2]}"#, None).unwrap();
        assert_eq!(all[0].name, "Area 1");
        let one = br#"{"type":"Feature","properties":{"name":"A"},"geometry":{"type":"Point","coordinates":[1,2]}}"#;
        assert_eq!(read(one, None).unwrap()[0].name, "A");
    }

    #[test]
    fn says_what_is_wrong() {
        for (file, reason) in [
            ("{", "not valid"),
            (r#"{"type":"FeatureCollection","features":[]}"#, "no shapes"),
            (r#"{"type":"Point","coordinates":[1]}"#, "two numbers"),
            (r#"{"type":"Circle"}"#, "Circle"),
        ] {
            let error = read(file.as_bytes(), None).unwrap_err();
            assert!(error.contains(reason), "{error}");
        }
    }
}
