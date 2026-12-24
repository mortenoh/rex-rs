//! Shapes and charts for Rex blocks.
//!
//! [`Canvas`] draws smooth lines, shapes and images as pixels. [`Chart`] draws line,
//! area, scatter and bar charts: the marks as pixels, and all text as normal terminal
//! text on top, in the user's own font. [`Ranking`] draws horizontal bars with a name for
//! each.

mod canvas;
mod chart;
mod ranking;
pub mod scale;
mod theme;

pub use canvas::{Canvas, Color};
pub use chart::{Chart, Kind, Series, X};
pub use ranking::Ranking;
pub use theme::Theme;
