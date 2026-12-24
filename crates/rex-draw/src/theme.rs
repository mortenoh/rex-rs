use serde::{Deserialize, Serialize};

use crate::Color;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

/// Neighboring colors stay distinguishable with the common forms of color blindness,
/// in this order.
const DARK: [Color; 8] = [
    [0x33, 0x8c, 0xed],
    [0xe7, 0x66, 0x24],
    [0x00, 0xa8, 0x88],
    [0xd2, 0x8e, 0x05],
    [0xe2, 0x4d, 0x8b],
    [0x0a, 0xac, 0x23],
    [0x98, 0x87, 0xef],
    [0xeb, 0x62, 0x63],
];
const LIGHT: [Color; 8] = [
    [0x25, 0x7d, 0xe0],
    [0xf4, 0x72, 0x30],
    [0x00, 0xb8, 0x94],
    [0xf2, 0xa6, 0x00],
    [0xee, 0x7f, 0xac],
    [0x00, 0x8a, 0x17],
    [0x6a, 0x4c, 0xe2],
    [0xec, 0x46, 0x47],
];

/// One hue from light to dark.
const RAMP: [Color; 13] = [
    [0xcc, 0xe3, 0xfd],
    [0xb6, 0xd5, 0xf8],
    [0x9d, 0xc8, 0xf7],
    [0x84, 0xb9, 0xf3],
    [0x6a, 0xab, 0xf1],
    [0x51, 0x9c, 0xed],
    [0x33, 0x8c, 0xed],
    [0x25, 0x7d, 0xe0],
    [0x23, 0x70, 0xcd],
    [0x1b, 0x64, 0xbe],
    [0x17, 0x57, 0xac],
    [0x0f, 0x4a, 0x96],
    [0x0e, 0x3d, 0x7e],
];

impl Theme {
    fn pick(self, dark: Color, light: Color) -> Color {
        match self {
            Self::Dark => dark,
            Self::Light => light,
        }
    }

    pub fn surface(self) -> Color {
        self.pick([0x19; 3], [0xff; 3])
    }

    pub fn text(self) -> Color {
        self.pick([0xef; 3], [0x19; 3])
    }

    pub fn secondary_text(self) -> Color {
        self.pick([0x9c; 3], [0x66; 3])
    }

    pub fn grid(self) -> Color {
        self.pick([0x30; 3], [0xe7; 3])
    }

    pub fn axis(self) -> Color {
        self.pick([0x47; 3], [0xc2; 3])
    }

    /// Colors for amounts, from low to high. Low amounts are close to the background and
    /// high ones stand out.
    pub fn amounts(self, count: usize) -> Vec<Color> {
        // The darkest color is hard to see on a dark background.
        let (first, last) = match self {
            Self::Dark => (11.0, 0.0),
            Self::Light => (0.0, 12.0),
        };
        let steps = count.saturating_sub(1).max(1) as f64;
        let at = |i: usize| first + (last - first) * i as f64 / steps;
        (0..count).map(|i| RAMP[at(i).round() as usize]).collect()
    }

    /// The color of text on top of a fill.
    pub fn text_on(fill: Color) -> Color {
        let [r, g, b] = fill.map(u32::from);
        if r * 299 + g * 587 + b * 114 > 140_000 {
            [0x19; 3]
        } else {
            [0xff; 3]
        }
    }

    /// The colors for data series, in the order they should be used. Do not reuse them
    /// for a ninth series.
    pub fn series(self) -> &'static [Color; 8] {
        match self {
            Self::Dark => &DARK,
            Self::Light => &LIGHT,
        }
    }
}
