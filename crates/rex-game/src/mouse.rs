//! Captures the mouse, for games in which it turns the view.
//!
//! A terminal only reports which cell the pointer is over. This asks the system instead:
//! it hides the pointer, reads how far it has moved, and moves it back to the middle of the
//! pane when it is about to leave. That works only if the block runs on the machine that the
//! user sits at, and so far only on macOS.
//!
//! If `rex-pointer` does not work on this version of macOS, the pointer stays visible, and
//! macOS ignores the mouse for a quarter of a second whenever a program has moved it. The
//! pointer then goes almost to the other side instead, so that it happens as rarely as
//! possible.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How often to look whether another window has come to the front.
const LOOK: Duration = Duration::from_millis(200);
/// Notifications go away sooner than this. Any other new window releases the mouse.
const STAYS: Duration = Duration::from_secs(8);

/// How long a frame waits for the pointer.
const PATIENCE: Duration = Duration::from_millis(4);
/// Movements reach the block within this time after the pointer has moved.
const APART: Duration = Duration::from_secs(1);

/// How long the system ignores the mouse after the pointer was moved, unless `rex-pointer`
/// works.
const PAUSE: Duration = Duration::from_millis(250);
/// The pointer turns back this far from the edge of the pane, in points of the screen.
const MARGIN: f64 = 16.0;
/// Without a pause it turns back earlier, at this share of the pane. A quick movement then
/// stays in the pane.
const EARLY: f64 = 0.2;
/// Without a pause, a pointer that has rested this long also returns to the middle.
const REST: Duration = Duration::from_millis(100);
/// A movement that has lasted this long is assumed to go on during the pause.
const STEADY: Duration = Duration::from_millis(100);

type Point = [f64; 2];

/// How far the pointer may move from where it is, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Around {
    pub left: f64,
    pub right: f64,
    pub up: f64,
    pub down: f64,
}

impl Around {
    fn scaled(self, by: f64) -> Self {
        Self {
            left: self.left * by,
            right: self.right * by,
            up: self.up * by,
            down: self.down * by,
        }
    }
}

/// The pointer of the system, or a pretended one in tests.
trait Pointer: Send + Sync {
    fn place(&self) -> Option<Point>;
    /// Pixels per point at this place, which is 2 on Retina screens.
    fn scale(&self, at: Point) -> f64;
    /// Moves the pointer. Returns false if the system does not allow it.
    fn put(&self, to: Point) -> bool;
    /// How long the system ignores the mouse after [`Pointer::put`].
    fn pause(&self) -> Duration {
        PAUSE
    }
    /// Hides the pointer. Returns false if the system does not allow it.
    fn hide(&self) -> bool {
        false
    }
    fn show(&self) {}
    /// The windows on the screen, the front one first.
    fn windows(&self) -> Vec<u32>;
}

/// A captured pointer. A thread moves it, because the system sometimes takes longer for that
/// than a frame lasts.
struct Held {
    /// Asks the thread to look. The thread ends when this is dropped.
    look: Sender<()>,
    /// The movements since the previous look, or nothing if the mouse was released.
    moves: Receiver<Option<Point>>,
    /// The thread has not answered yet.
    waiting: bool,
}

/// The mouse, which a game can capture and release. Dropping it releases the mouse.
pub struct Capture {
    pointer: Option<Arc<dyn Pointer>>,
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
    fn new(pointer: Option<Arc<dyn Pointer>>) -> Self {
        Self {
            pointer,
            noticed: None,
            here: false,
            held: None,
        }
    }

    /// Captures a pretended pointer that [`simulate`] moves, for tests.
    pub fn simulated() -> Self {
        Self::new(Some(Arc::new(Simulated)))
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

    /// Captures the mouse, if that is possible. The pointer then stays within this area, so
    /// that clicks still reach the pane.
    pub fn take(&mut self, around: Around) {
        if self.held.is_some() || !self.here {
            return;
        }
        if let Some(pointer) = &self.pointer
            && let Some(at) = pointer.place()
        {
            let (look, looks) = channel();
            let (tell, moves) = channel();
            let pointer = pointer.clone();
            let around = around.scaled(1.0 / pointer.scale(at));
            let track = Track::new(at, around, pointer.pause(), Instant::now());
            thread::spawn(move || {
                let _hidden = Hidden::new(&*pointer, at);
                hold(&*pointer, track, &looks, &tell);
            });
            self.held = Some(Held {
                look,
                moves,
                waiting: false,
            });
        }
    }

    pub fn release(&mut self) {
        self.held = None;
    }

    /// How far the mouse has moved to the right and down since the last call, in points of
    /// the screen. Releases the mouse if another window has come to the front.
    pub fn moved(&mut self) -> [f32; 2] {
        let mut sum = [0.0; 2];
        let Some(held) = &mut self.held else {
            return sum;
        };
        if !held.waiting {
            held.waiting = held.look.send(()).is_ok();
        }
        match held.moves.recv_timeout(PATIENCE) {
            Ok(Some(by)) => {
                sum = by.map(|m| m as f32);
                held.waiting = false;
            }
            // The answer comes with a later frame.
            Err(RecvTimeoutError::Timeout) => {}
            Ok(None) | Err(RecvTimeoutError::Disconnected) => self.held = None,
        }
        sum
    }
}

/// Keeps the pointer hidden. When dropped, it appears again where it was before.
struct Hidden<'a> {
    pointer: &'a dyn Pointer,
    at: Point,
    done: bool,
}

impl<'a> Hidden<'a> {
    fn new(pointer: &'a dyn Pointer, at: Point) -> Self {
        let done = pointer.hide();
        Self { pointer, at, done }
    }
}

impl Drop for Hidden<'_> {
    fn drop(&mut self) {
        if self.done {
            self.pointer.put(self.at);
            self.pointer.show();
        }
    }
}

/// Reads the pointer whenever asked to, and keeps it in the pane.
fn hold(
    pointer: &dyn Pointer,
    mut track: Track,
    looks: &Receiver<()>,
    tell: &Sender<Option<Point>>,
) {
    let mut cover = Cover::new(pointer.windows());
    let mut looked = Instant::now();
    while looks.recv().is_ok() {
        if looked.elapsed() >= LOOK {
            looked = Instant::now();
            if cover.is_covered(&pointer.windows()) {
                break;
            }
        }
        let Some(now) = pointer.place() else { break };
        let (moved, jump) = track.follow(now, Instant::now());
        if jump.is_some_and(|to| !pointer.put(to)) || tell.send(Some(moved)).is_err() {
            break;
        }
    }
    let _ = tell.send(None);
}

/// Follows a captured pointer.
struct Track {
    /// The first and last place that the pointer may have, for both directions.
    area: [[f64; 2]; 2],
    /// How long the system ignores the mouse after a jump.
    pause: Duration,
    last: Point,
    at: Instant,
    /// When the mouse last moved.
    moved: Instant,
    jump: Option<Jump>,
    /// The latest movements and when they ended.
    recent: VecDeque<(Instant, Point)>,
}

struct Jump {
    /// Where the pointer was. The system may still report that place for a moment.
    from: Option<Point>,
    since: Instant,
    /// How fast the mouse was moving, in points per second.
    speed: Point,
}

fn between(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

impl Track {
    fn new(at: Point, around: Around, pause: Duration, now: Instant) -> Self {
        let area = [
            [at[0] - around.left, at[0] + around.right],
            [at[1] - around.up, at[1] + around.down],
        ]
        .map(|[first, last]| {
            let size = (last - first).max(0.0);
            let margin = if pause.is_zero() {
                size * EARLY
            } else {
                // In the middle of a pane that is too small for a margin.
                MARGIN.min(size / 4.0)
            };
            [first + margin, last - margin]
        });
        Self {
            area,
            pause,
            last: at,
            at: now,
            moved: now,
            jump: None,
            recent: VecDeque::new(),
        }
    }

    /// Returns how far the mouse has moved, and where to put the pointer if it is about to
    /// leave the pane.
    fn follow(&mut self, place: Point, now: Instant) -> (Point, Option<Point>) {
        let passed = now.duration_since(self.at).as_secs_f64();
        self.at = now;
        if let Some(jump) = &mut self.jump
            && let Some(from) = &mut jump.from
        {
            if between(place, *from) < between(place, self.last) && jump.since.age(now) < PAUSE {
                let moved = [place[0] - from[0], place[1] - from[1]];
                *from = place;
                return (moved, None);
            }
            jump.from = None;
        }
        let moved = [place[0] - self.last[0], place[1] - self.last[1]];
        self.last = place;
        if let Some(jump) = &self.jump {
            let since = jump.since.age(now);
            if moved == [0.0; 2] && since < self.pause {
                // The mouse has probably moved on, but nobody can tell. Slow down in case it
                // has not.
                let left = 1.0 - since.as_secs_f64() / self.pause.as_secs_f64();
                return (jump.speed.map(|speed| speed * passed * left), None);
            }
            self.jump = None;
        }
        self.recent.push_back((now, moved));
        while self
            .recent
            .front()
            .is_some_and(|(at, _)| at.age(now) > STEADY)
        {
            self.recent.pop_front();
        }
        let mut to = place;
        for (to, [first, last]) in to.iter_mut().zip(self.area) {
            // Not all the way across, so that turning back does not jump again at once.
            let far = (last - first) * 0.75;
            if *to < first {
                *to = (first + far).round();
            } else if *to > last {
                *to = (last - far).round();
            }
        }
        if self.pause.is_zero() {
            // The middle leaves the most room in every direction.
            let middle = self
                .area
                .map(|[first, last]| f64::midpoint(first, last).trunc());
            if moved != [0.0; 2] {
                self.moved = now;
            }
            if to != place || (self.moved.age(now) > REST && between(place, middle) > MARGIN) {
                to = middle;
            }
        }
        if to == place {
            return (moved, None);
        }
        // The system only has whole points, and what is left would count as a movement.
        let to = to.map(f64::round);
        self.jump = Some(Jump {
            from: Some(place),
            since: now,
            speed: self.speed(now),
        });
        self.recent.clear();
        self.last = to;
        (moved, Some(to))
    }

    /// How fast the mouse has been moving in both halves of the last moments, or nothing if
    /// it has only just started or has turned.
    fn speed(&self, now: Instant) -> Point {
        let half = STEADY / 2;
        let mut sums = [[0.0; 2]; 2];
        for (at, moved) in &self.recent {
            let sum = &mut sums[usize::from(at.age(now) < half)];
            *sum = [sum[0] + moved[0], sum[1] + moved[1]];
        }
        [0, 1].map(|way| {
            let [a, b] = sums.map(|sum: Point| sum[way]);
            let both = if a * b > 0.0 {
                a.abs().min(b.abs())
            } else {
                0.0
            };
            both.copysign(b) / half.as_secs_f64()
        })
    }
}

trait Age {
    fn age(&self, now: Instant) -> Duration;
}

impl Age for Instant {
    fn age(&self, now: Instant) -> Duration {
        now.saturating_duration_since(*self)
    }
}

/// Tells whether another window has come to the front.
struct Cover {
    windows: Vec<u32>,
    /// When a new window was first seen in front of the others.
    since: Option<Instant>,
}

impl Cover {
    fn new(windows: Vec<u32>) -> Self {
        Self {
            windows,
            since: None,
        }
    }

    fn is_covered(&mut self, now: &[u32]) -> bool {
        let known = |list: &[u32], other: &[u32]| -> Vec<u32> {
            list.iter().copied().filter(|w| other.contains(w)).collect()
        };
        if known(now, &self.windows) != known(&self.windows, now) {
            return true;
        }
        let new = now.first().is_some_and(|w| !self.windows.contains(w));
        if !new {
            self.since = None;
            return false;
        }
        self.since.get_or_insert_with(Instant::now).elapsed() > STAYS
    }
}

/// Where the pretended pointer is, and when a program last moved it.
static SIMULATED: Mutex<(Point, Option<Instant>)> = Mutex::new(([500.0; 2], None));

/// Moves the pretended mouse by this much to the right and down. As on macOS, nothing
/// happens shortly after a program has moved the pointer.
pub fn simulate(by: [f64; 2]) {
    let mut held = SIMULATED.lock().unwrap_or_else(PoisonError::into_inner);
    let (at, put) = *held;
    if put.is_none_or(|put| put.elapsed() >= PAUSE) {
        held.0 = [at[0] + by[0], at[1] + by[1]];
    }
}

struct Simulated;

impl Pointer for Simulated {
    fn place(&self) -> Option<Point> {
        let held = SIMULATED.lock().unwrap_or_else(PoisonError::into_inner);
        Some(held.0)
    }

    fn scale(&self, _: Point) -> f64 {
        1.0
    }

    /// The system drops the fractions.
    fn put(&self, to: Point) -> bool {
        *SIMULATED.lock().unwrap_or_else(PoisonError::into_inner) =
            (to.map(f64::trunc), Some(Instant::now()));
        true
    }

    fn windows(&self) -> Vec<u32> {
        vec![1]
    }
}

#[cfg(not(target_os = "macos"))]
fn system() -> Option<Arc<dyn Pointer>> {
    None
}

#[cfg(target_os = "macos")]
fn system() -> Option<Arc<dyn Pointer>> {
    Some(Arc::new(mac::Mac))
}

#[cfg(target_os = "macos")]
mod mac {
    use std::time::Duration;

    use core_graphics::display::CGDisplay;
    use core_graphics::event::CGEvent;
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use core_graphics::geometry::CGPoint;
    use core_graphics::window::{
        create_window_list, kCGNullWindowID, kCGWindowListExcludeDesktopElements,
        kCGWindowListOptionOnScreenOnly,
    };

    use super::{PAUSE, Point, Pointer};

    pub struct Mac;

    impl Pointer for Mac {
        fn place(&self) -> Option<Point> {
            let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
            let at = CGEvent::new(source).ok()?.location();
            Some([at.x, at.y])
        }

        fn scale(&self, [x, y]: Point) -> f64 {
            let found = CGDisplay::displays_with_point(CGPoint::new(x, y), 1).ok();
            let mode =
                found.and_then(|(displays, _)| CGDisplay::new(*displays.first()?).display_mode());
            mode.filter(|m| m.width() > 0 && m.pixel_width() > 0)
                .map_or(1.0, |m| m.pixel_width() as f64 / m.width() as f64)
        }

        fn pause(&self) -> Duration {
            if rex_pointer::is_allowed() {
                Duration::ZERO
            } else {
                PAUSE
            }
        }

        fn hide(&self) -> bool {
            rex_pointer::hide()
        }

        fn show(&self) {
            rex_pointer::show();
        }

        fn put(&self, [x, y]: Point) -> bool {
            if rex_pointer::place(x, y) {
                return true;
            }
            // The second call ends the pause for the program in front, but usually not for a
            // block, which runs in the background.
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

    const PANE: Around = Around {
        left: 200.0,
        right: 200.0,
        up: 100.0,
        down: 100.0,
    };

    /// Follows a mouse that moves by this much per frame, on a system that ignores it for a
    /// while after each jump. Returns how far the view turned, how far the mouse really
    /// moved, and the number of jumps.
    fn play(frames: impl Iterator<Item = Point>) -> (Point, Point, usize) {
        play_with(PAUSE, frames)
    }

    fn play_with(pause: Duration, frames: impl Iterator<Item = Point>) -> (Point, Point, usize) {
        let mut now = Instant::now();
        let mut at = [500.4, 500.7];
        let mut track = Track::new(at, PANE, pause, now);
        let (mut turned, mut real, mut jumps) = ([0.0; 2], [0.0; 2], 0);
        let mut put: Option<Instant> = None;
        for by in frames {
            now += Duration::from_millis(16);
            real = [real[0] + by[0], real[1] + by[1]];
            if put.is_none_or(|put| put.age(now) >= pause) {
                at = [at[0] + by[0], at[1] + by[1]];
            }
            let (moved, jump) = track.follow(at, now);
            turned = [turned[0] + moved[0], turned[1] + moved[1]];
            if let Some(to) = jump {
                assert!((300.0..=700.0).contains(&to[0]) && (400.0..=600.0).contains(&to[1]));
                at = to.map(f64::trunc);
                put = Some(now);
                jumps += 1;
            }
        }
        (turned, real, jumps)
    }

    fn near(a: Point, b: Point) -> bool {
        between(a, b) < 0.01
    }

    #[test]
    fn small_movements_never_move_the_pointer() {
        let circle = (0..600).map(|i| {
            let angle = f64::from(i) / 20.0;
            [angle.cos() * 7.0, angle.sin() * 2.0]
        });
        let (turned, real, jumps) = play(circle);
        assert_eq!(jumps, 0);
        assert!(near(turned, real), "{turned:?} {real:?}");
    }

    #[test]
    fn a_resting_mouse_does_not_turn_the_view() {
        let push = std::iter::repeat_n([60.0, 0.0], 4);
        let (turned, _, jumps) = play(push.clone());
        assert_eq!(jumps, 1);
        let (later, ..) = play(push.chain(std::iter::repeat_n([0.0; 2], 600)));
        let drift = later[0] - turned[0];
        assert!((0.0..200.0).contains(&drift), "{drift}");
        assert!((later[1] - turned[1]).abs() < f64::EPSILON);
    }

    #[test]
    fn a_long_turn_goes_on_across_the_edge() {
        let (turned, real, jumps) = play(std::iter::repeat_n([10.0, 0.0], 600));
        assert!(jumps > 3);
        let share = turned[0] / real[0];
        assert!((0.75..=1.0).contains(&share), "{share}");
    }

    #[test]
    fn a_sudden_stop_at_the_edge_stays_there() {
        let flick = [[250.0, 0.0]].into_iter();
        let (turned, real, jumps) = play(flick.chain(std::iter::repeat_n([0.0; 2], 60)));
        assert_eq!(jumps, 1);
        assert!(near(turned, real), "{turned:?}");
    }

    #[test]
    fn without_a_pause_no_movement_is_lost() {
        // Across the whole pane in a tenth of a second, again and again.
        let push = std::iter::repeat_n([60.0, 7.0], 300);
        let rest = std::iter::repeat_n([0.0; 2], 60);
        let back = std::iter::repeat_n([-35.0, 0.0], 100);
        let frames = push.chain(rest.clone()).chain(back).chain(rest);
        let (turned, real, jumps) = play_with(Duration::ZERO, frames);
        assert!(jumps > 50);
        assert!(near(turned, real), "{turned:?} {real:?}");
    }

    #[test]
    fn without_a_pause_a_resting_pointer_returns_to_the_middle_once() {
        let nudge = std::iter::once([90.0, 0.0]);
        let rest = std::iter::repeat_n([0.0; 2], 300);
        let (turned, real, jumps) = play_with(Duration::ZERO, nudge.chain(rest));
        assert_eq!(jumps, 1);
        assert!(near(turned, real), "{turned:?} {real:?}");
    }

    /// Counts how often it is hidden, and remembers where it was put.
    #[derive(Default)]
    struct Shy(Mutex<(i32, Option<Point>)>);

    impl Pointer for Shy {
        fn place(&self) -> Option<Point> {
            Some([7.0, 9.0])
        }
        fn scale(&self, _: Point) -> f64 {
            1.0
        }
        fn put(&self, to: Point) -> bool {
            self.0.lock().unwrap().1 = Some(to);
            true
        }
        fn hide(&self) -> bool {
            self.0.lock().unwrap().0 += 1;
            true
        }
        fn show(&self) {
            self.0.lock().unwrap().0 -= 1;
        }
        fn windows(&self) -> Vec<u32> {
            vec![1]
        }
    }

    #[test]
    fn hides_the_pointer_only_while_captured() {
        let shy = Arc::new(Shy::default());
        let wait = |hidden: i32| {
            let start = Instant::now();
            while shy.0.lock().unwrap().0 != hidden {
                assert!(start.elapsed() < Duration::from_secs(5), "never {hidden}");
                thread::sleep(Duration::from_millis(1));
            }
        };
        let mut mouse = Capture::new(Some(shy.clone()));
        mouse.here = true;
        mouse.take(PANE);
        wait(1);
        mouse.moved();
        mouse.release();
        wait(0);
        assert_eq!(
            shy.0.lock().unwrap().1,
            Some([7.0, 9.0]),
            "back where it was"
        );
        mouse.take(PANE);
        wait(1);
        drop(mouse);
        wait(0);
    }

    #[test]
    fn captures_only_a_pointer_that_moves_along() {
        let mut mouse = Capture::simulated();
        mouse.notice();
        mouse.take(PANE);
        assert!(!mouse.is_held(), "one event tells nothing");
        mouse.notice();
        mouse.take(PANE);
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
        mouse.take(PANE);
        assert!(mouse.is_held());

        simulate([10.0, -4.0]);
        let mut sum = [0.0; 2];
        for _ in 0..100 {
            let by = mouse.moved();
            sum = [sum[0] + by[0], sum[1] + by[1]];
        }
        assert_eq!(sum, [10.0, -4.0], "the pointer moves only once");
        mouse.release();
        simulate([5.0, 5.0]);
        assert_eq!(mouse.moved(), [0.0; 2]);
        let mut none = Capture::new(None);
        none.notice();
        none.notice();
        none.take(PANE);
        assert!(!none.is_held());
    }

    /// A pointer that takes a second for every movement.
    struct Slow;

    impl Pointer for Slow {
        fn place(&self) -> Option<Point> {
            Some([1.0; 2])
        }
        fn scale(&self, _: Point) -> f64 {
            1.0
        }
        fn put(&self, _: Point) -> bool {
            thread::sleep(Duration::from_secs(1));
            true
        }
        fn windows(&self) -> Vec<u32> {
            thread::sleep(Duration::from_secs(1));
            Vec::new()
        }
    }

    #[test]
    fn a_slow_system_does_not_stop_the_game() {
        let mut mouse = Capture::new(Some(Arc::new(Slow)));
        mouse.here = true;
        mouse.take(PANE);
        let start = Instant::now();
        for _ in 0..10 {
            mouse.moved();
        }
        mouse.release();
        assert!(start.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn notices_another_window_in_front() {
        let mut cover = Cover::new(vec![1, 2, 3]);
        assert!(!cover.is_covered(&[1, 2, 3]));
        assert!(!cover.is_covered(&[1, 3]), "a window behind was closed");
        assert!(!cover.is_covered(&[9, 1, 2, 3]), "maybe a notification");
        cover.since = Instant::now().checked_sub(STAYS * 2);
        assert!(cover.is_covered(&[9, 1, 2, 3]));
        assert!(!cover.is_covered(&[1, 2, 3, 9]));
        assert!(cover.since.is_none());
        assert!(cover.is_covered(&[2, 1, 3]));
    }
}
