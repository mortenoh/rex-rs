//! Shared code for running console emulators as Rex blocks: a searchable list of
//! games, zip support, video as pixels or characters, sound, input, battery saves
//! and methods for scripts. Implement [`Console`] for your emulator, and [`serve`]
//! turns it into a block:
//!
//! ```no_run
//! # use rex_emulator::{Console, Info, Screen};
//! # struct Nes;
//! # impl Console for Nes {
//! #     const INFO: Info = Info { id: "demo.rust.nes", name: "NES", folder: "rex-nes",
//! #         extensions: &["nes"], frames: 60.0, buttons: &[], never_both: &[], help: "" };
//! #     fn load(_: &[u8]) -> Result<Self, String> { Ok(Self) }
//! #     fn set_rate(&mut self, _: f64) {}
//! #     fn frame(&mut self, _: [u32; 2], _: &mut Vec<[f32; 2]>) {}
//! #     fn screen(&self) -> Screen { Screen::new(1, 1, 1.0) }
//! # }
//! fn main() -> std::io::Result<()> {
//!     rex_emulator::serve::<Nes>()
//! }
//! ```

mod console;
mod emulator;
pub mod film;
pub mod learn;
pub mod library;
mod pads;
mod rewind;
pub mod states;
pub mod steps;

pub use console::{Button, Console, Info};
pub use emulator::{plugin, serve};
pub use rex_game::Screen;
pub use rex_state as state;

#[cfg(test)]
mod tests;
