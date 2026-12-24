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

    /// The colors for data series, in the order they should be used. Do not reuse them
    /// for a ninth series.
    pub fn series(self) -> &'static [Color; 8] {
        match self {
            Self::Dark => &DARK,
            Self::Light => &LIGHT,
        }
    }
}
