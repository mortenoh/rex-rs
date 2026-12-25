//! Hides and moves the pointer of macOS from a program in the background.
//!
//! macOS shows the pointer again when the program ends, however it ends.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as system;

#[cfg(not(target_os = "macos"))]
mod system {
    pub fn is_allowed() -> bool {
        false
    }
    pub fn place(_: f64, _: f64) -> bool {
        false
    }
    pub fn hide() -> bool {
        false
    }
    pub fn show() {}
}

/// Whether the other functions work on this system.
pub fn is_allowed() -> bool {
    system::is_allowed()
}

/// Moves the pointer to this point of the screen. The system normally ignores the mouse for a
/// quarter of a second after that, but not here. Returns whether it worked.
pub fn place(x: f64, y: f64) -> bool {
    system::place(x, y)
}

/// Hides the pointer, even while another program is in front. Returns whether it worked. Call
/// [`show`] once for every time that it did.
pub fn hide() -> bool {
    system::hide()
}

/// Shows the pointer again.
pub fn show() {
    system::show();
}
