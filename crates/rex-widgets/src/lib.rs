//! Widgets for Rex blocks that work with both the keyboard and the mouse.
//!
//! A widget keeps track of its own selection and scroll position. Pass it the key and
//! mouse events, act on the [`Action`] it returns, and draw it.

mod ansi;
mod editor;
mod field;
mod list;
pub mod panels;
mod rows;
mod runner;
mod table;
mod view;

pub use ansi::ansi;
pub use editor::Editor;
pub use field::Field;
pub use list::List;
pub use rows::Rows;
pub use runner::{Ended, Runner, typed};
pub use table::{Cell, Column, Table};
pub use view::View;

/// The number of rows to move per scroll step.
const WHEEL: usize = 3;

/// What an input event did to a widget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The widget does not use this event.
    None,
    /// The widget has to be drawn again.
    Changed,
    /// The user wants to open the selected entry: Enter, or a click on the entry that
    /// was already selected by a click.
    Open,
    /// The user clicked the heading of this column.
    Heading(usize),
}

/// The first visible row, moved only as far as needed to show the selected row. Rows
/// stay in place under the mouse this way.
fn scroll(top: usize, selected: usize, rows: usize, count: usize) -> usize {
    top.min(selected)
        .max((selected + 1).saturating_sub(rows))
        .min(count.saturating_sub(rows))
}
