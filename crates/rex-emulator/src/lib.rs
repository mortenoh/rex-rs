//! What emulators that are Rex blocks have in common: the list of games and its
//! search, zip files, the picture in pixels or characters, sound, keys, saved
//! memory, and methods for scripts. An emulator gives a [`Console`], and
//! [`serve`] makes it a block:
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
mod view;

pub use console::{Button, Console, Info, Screen};
pub use emulator::{plugin, serve};

#[cfg(test)]
mod tests;
