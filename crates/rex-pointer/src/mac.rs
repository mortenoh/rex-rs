use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::OnceLock;

use core_foundation::base::{CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::string::{CFString, CFStringRef};

/// `RTLD_DEFAULT`
const ANYWHERE: *mut c_void = -2_isize as *mut c_void;

/// `CGPoint`
#[repr(C)]
struct Point {
    x: f64,
    y: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayHideCursor(display: u32) -> c_int;
    fn CGDisplayShowCursor(display: u32) -> c_int;
    fn CGSetLocalEventsSuppressionInterval(seconds: f64) -> c_int;
    fn CGWarpMouseCursorPosition(to: Point) -> c_int;
}

unsafe extern "C" {
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// Looks for a private function. Linking to it instead would keep the program from starting
/// on a system that lacks it.
fn find(name: &CStr) -> Option<*mut c_void> {
    // SAFETY: The name is a C string, and the search has no other effect.
    let found = unsafe { dlsym(ANYWHERE, name.as_ptr()) };
    (!found.is_null()).then_some(found)
}

/// Asks the system to let this program control the pointer while it is in the background.
pub fn is_allowed() -> bool {
    static ALLOWED: OnceLock<bool> = OnceLock::new();
    *ALLOWED.get_or_init(|| {
        type Own = unsafe extern "C" fn() -> c_int;
        type Set = unsafe extern "C" fn(c_int, c_int, CFStringRef, CFTypeRef) -> c_int;
        let (Some(own), Some(set)) = (
            find(c"CGSMainConnectionID"),
            find(c"CGSSetConnectionProperty"),
        ) else {
            return false;
        };
        let name = CFString::from_static_string("SetsCursorInBackground");
        let yes = CFBoolean::true_value();
        // SAFETY: These are the types of the two functions, and both objects outlive the
        // calls.
        unsafe {
            let own = std::mem::transmute::<*mut c_void, Own>(own)();
            let set = std::mem::transmute::<*mut c_void, Set>(set);
            set(own, own, name.as_concrete_TypeRef(), yes.as_CFTypeRef()) == 0
        }
    })
}

pub fn place(x: f64, y: f64) -> bool {
    // SAFETY: Both functions take and return only numbers.
    is_allowed()
        && unsafe {
            CGSetLocalEventsSuppressionInterval(0.0) == 0
                && CGWarpMouseCursorPosition(Point { x, y }) == 0
        }
}

pub fn hide() -> bool {
    // SAFETY: Both functions take and return only numbers.
    is_allowed() && unsafe { CGDisplayHideCursor(CGMainDisplayID()) } == 0
}

pub fn show() {
    // SAFETY: Both functions take and return only numbers.
    unsafe { CGDisplayShowCursor(CGMainDisplayID()) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a Mac with a screen. Leaves the pointer alone.
    #[test]
    #[ignore = "needs a screen"]
    fn this_system_allows_it() {
        assert!(is_allowed());
    }
}
