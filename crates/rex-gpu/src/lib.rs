//! Runs fragment shaders on the GPU and returns the pixels, for blocks that draw them
//! with the terminal's picture protocol. There is no window.
//!
//! [`Renderer`] does the work in a thread of its own, so that a slow shader does not
//! hold up the block.

mod gpu;
mod language;
mod renderer;

pub use gpu::{Gpu, Shader};
pub use language::{Language, Problem, check};
pub use renderer::{Answer, Frame, Renderer};

/// What a shader can know about the moment. Positions are in pixels from the top left
/// corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scene {
    /// Seconds since the start, and since the frame before.
    pub time: f32,
    pub delta: f32,
    /// The number of frames before this one.
    pub frame: u32,
    /// Where the pointer is.
    pub mouse: [f32; 2],
    /// Where the pointer was while a button was last held, and where that began.
    pub drag: [f32; 2],
    pub click: [f32; 2],
    /// Whether a button is held.
    pub pressed: bool,
}
