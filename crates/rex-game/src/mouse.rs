//! Captures the mouse, for games in which it turns the view.
//!
//! A terminal only reports which cell the pointer is over. This asks the system instead:
//! it reads how far the pointer has moved and puts it back. That works only if the block
//! runs on the machine that the user sits at, and so far only on macOS.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How often to look whether another window has come to the front.
const LOOK: Duration = Duration::from_millis(200);
/// Notifications go away sooner than this. Any other new window releases the mouse.
const STAYS: Duration = Duration::from_secs(8);

/// Movements reach the block within this time after the pointer has moved.
const APART: Duration = Duration::from_secs(1);

type Point = [f64; 2];

/// The pointer of the system, or a pretended one in tests.
trait Pointer: Send {
    fn place(&self) -> Option<Point>;
    /// Moves the pointer. Returns false if the system does not allow it.
    fn put(&self, to: Point) -> bool;
    /// The windows on the screen, the front one first.
    fn windows(&self) -> Vec<u32>;
}

struct Held {
    at: Point,
    windows: Vec<u32>,
    looked: Instant,
    /// When a new window was first seen in front of the others.
    covered: Option<Instant>,
}

/// The mouse, which a game can capture and release. Dropping it releases the mouse.
pub struct Capture {
    pointer: Option<Box<dyn Pointer>>,
    /// Where the pointer was at the last movement, and since when it has been there.
    noticed: Option<(Point, Instant)>,
    here: bool,
    held: Option<Held>,
}

impl Default for Capture {
    fn default() -> Self {
        Self::new(system())
    }
}

impl Capture {
    fn new(pointer: Option<Box<dyn Pointer>>) -> Self {
        Self {
            pointer,
            noticed: None,
            here: false,
            held: None,
        }
    }

    /// Captures a pretended pointer that [`simulate`] moves, for tests.
    pub fn simulated() -> Self {
        Self::new(Some(Box::new(Simulated)))
    }

    /// Call this whenever the block hears that the mouse has moved. If the pointer of this
    /// machine does not move along, the user sits at another one.
    pub fn notice(&mut self) {
        if self.held.is_some() {
            return;
        }
        let place = self.pointer.as_ref().and_then(|p| p.place());
        match (place, self.noticed) {
            (Some(place), Some((before, since))) if place == before => {
                // Several movements can arrive at once, after the pointer has stopped.
                self.here &= since.elapsed() < APART;
            }
            (Some(place), before) => {
                self.here = before.is_some();
                self.noticed = Some((place, Instant::now()));
            }
            (None, _) => self.here = false,
        }
    }

    /// Whether the mouse can be captured. Known after the mouse has moved twice.
    pub fn is_possible(&self) -> bool {
        self.here
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Captures the mouse, if that is possible.
    pub fn take(&mut self) {
        if self.held.is_some() || !self.here {
            return;
        }
        if let Some(pointer) = &self.pointer
            && let Some(at) = pointer.place()
        {
            self.held = Some(Held {
                at,
                windows: pointer.windows(),
                looked: Instant::now(),
                covered: None,
            });
        }
    }

    pub fn release(&mut self) {
        self.held = None;
    }

    /// How far the mouse has moved to the right and down since the last call, in points of
    /// the screen. Releases the mouse if another window has come to the front.
    pub fn moved(&mut self) -> [f32; 2] {
        let (Some(pointer), Some(held)) = (&self.pointer, &mut self.held) else {
            return [0.0; 2];
        };
        if held.looked.elapsed() >= LOOK {
            held.looked = Instant::now();
            if held.is_covered(&pointer.windows()) {
                self.held = None;
                return [0.0; 2];
            }
        }
        let Some(now) = pointer.place() else {
            self.held = None;
            return [0.0; 2];
        };
        let moved = [now[0] - held.at[0], now[1] - held.at[1]];
        if moved != [0.0; 2] && !pointer.put(held.at) {
            self.held = None;
        }
        moved.map(|m| m as f32)
    }
}

impl Held {
    fn is_covered(&mut self, now: &[u32]) -> bool {
        let known = |list: &[u32], other: &[u32]| -> Vec<u32> {
            list.iter().copied().filter(|w| other.contains(w)).collect()
        };
        if known(now, &self.windows) != known(&self.windows, now) {
            return true;
        }
        let new = now.first().is_some_and(|w| !self.windows.contains(w));
        if !new {
            self.covered = None;
            return false;
        }
        self.covered.get_or_insert_with(Instant::now).elapsed() > STAYS
    }
}

static SIMULATED: Mutex<Point> = Mutex::new([500.0; 2]);

/// Moves the pretended pointer by this much to the right and down.
pub fn simulate(by: [f64; 2]) {
    let mut at = SIMULATED.lock().unwrap_or_else(PoisonError::into_inner);
    *at = [at[0] + by[0], at[1] + by[1]];
}

struct Simulated;

impl Pointer for Simulated {
    fn place(&self) -> Option<Point> {
        Some(*SIMULATED.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn put(&self, to: Point) -> bool {
        *SIMULATED.lock().unwrap_or_else(PoisonError::into_inner) = to;
        true
    }

    fn windows(&self) -> Vec<u32> {
        vec![1]
    }
}

#[cfg(not(target_os = "macos"))]
fn system() -> Option<Box<dyn Pointer>> {
    None
}

#[cfg(target_os = "macos")]
fn system() -> Option<Box<dyn Pointer>> {
    Some(Box::new(mac::Mac))
}

#[cfg(target_os = "macos")]
mod mac {
    use core_graphics::display::CGDisplay;
    use core_graphics::event::CGEvent;
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use core_graphics::geometry::CGPoint;
    use core_graphics::window::{
        create_window_list, kCGNullWindowID, kCGWindowListExcludeDesktopElements,
        kCGWindowListOptionOnScreenOnly,
    };

    use super::{Point, Pointer};

    pub struct Mac;

    impl Pointer for Mac {
        fn place(&self) -> Option<Point> {
            let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
            let at = CGEvent::new(source).ok()?.location();
            Some([at.x, at.y])
        }

        fn put(&self, [x, y]: Point) -> bool {
            // Without the second call, the pointer would stand still for a quarter of a
            // second.
            CGDisplay::warp_mouse_cursor_position(CGPoint::new(x, y)).is_ok()
                && CGDisplay::associate_mouse_and_mouse_cursor_position(true).is_ok()
        }

        fn windows(&self) -> Vec<u32> {
            let which = kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements;
            let all = create_window_list(which, kCGNullWindowID);
            all.map_or_else(Vec::new, |all| all.iter().map(|w| *w).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_only_a_pointer_that_moves_along() {
        let mut mouse = Capture::simulated();
        mouse.notice();
        mouse.take();
        assert!(!mouse.is_held(), "one event tells nothing");
        mouse.notice();
        mouse.take();
        assert!(!mouse.is_held(), "the user sits elsewhere");
        simulate([3.0, 0.0]);
        mouse.notice();
        mouse.notice();
        assert!(mouse.is_possible());
        let (at, _) = mouse.noticed.unwrap();
        mouse.noticed = Instant::now().checked_sub(APART * 2).map(|t| (at, t));
        mouse.notice();
        assert!(!mouse.is_possible(), "the user has gone to another machine");
        simulate([3.0, 0.0]);
        mouse.notice();
        mouse.take();
        assert!(mouse.is_held());

        simulate([10.0, -4.0]);
        assert_eq!(mouse.moved(), [10.0, -4.0]);
        assert_eq!(mouse.moved(), [0.0; 2], "the pointer is back");
        mouse.release();
        simulate([5.0, 5.0]);
        assert_eq!(mouse.moved(), [0.0; 2]);
        let mut none = Capture::new(None);
        none.notice();
        none.notice();
        none.take();
        assert!(!none.is_held());
    }

    #[test]
    fn notices_another_window_in_front() {
        let mut held = Held {
            at: [0.0; 2],
            windows: vec![1, 2, 3],
            looked: Instant::now(),
            covered: None,
        };
        assert!(!held.is_covered(&[1, 2, 3]));
        assert!(!held.is_covered(&[1, 3]), "a window behind was closed");
        assert!(!held.is_covered(&[9, 1, 2, 3]), "maybe a notification");
        held.covered = Instant::now().checked_sub(STAYS * 2);
        assert!(held.is_covered(&[9, 1, 2, 3]));
        assert!(!held.is_covered(&[1, 2, 3, 9]));
        assert!(held.covered.is_none());
        assert!(held.is_covered(&[2, 1, 3]));
    }
}
