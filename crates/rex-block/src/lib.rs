//! Block types for the Rex terminal server, written in Rust.
//!
//! A program that uses this crate is a block plugin: the server starts it,
//! asks which block types it has, and sends it their calls and events. See
//! `examples/hello.rs` for the least a block can be, and the README for the
//! protocol and for what each version of Rex can do with a block.

mod block;
mod error;
mod event;
mod host;
mod input;
mod log;
mod picture;
mod pipes;
mod placed;
pub mod screen;
mod serve;
mod spec;
mod store;
pub mod testing;
pub mod wire;

pub use block::{Block, Cx};
pub use error::Error;
pub use event::{Click, Event, Key, Mouse, Sibling};
pub use host::Host;
pub use picture::{Picture, Room};
pub use serve::{INFO_FD, Plugin};
pub use spec::{Method, Spec};
pub use store::Store;

pub use ratatui;
pub use serde_json;
