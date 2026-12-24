use std::time::{Duration, Instant};

/// Frames missed by more than this are skipped instead of caught up with.
const LATE: u32 = 6;
/// The most frames to run in one go, so that the pane still gets drawn.
const AT_ONCE: u32 = 3;

/// Decides when to run the next frame of a game with a fixed frame rate.
#[derive(Debug)]
pub struct Pace {
    frame: Duration,
    next: Instant,
    /// Used to measure the speed: the start of the interval and the frames since then.
    since: Instant,
    frames: u32,
    fps: f64,
}

impl Pace {
    /// Starts now, with this number of frames per second.
    pub fn new(rate: f64) -> Self {
        let now = Instant::now();
        Self {
            frame: Duration::from_secs_f64(1.0 / rate),
            next: now,
            since: now,
            frames: 0,
            fps: 0.0,
        }
    }

    /// Continues after a pause, without catching up with the time that passed.
    pub fn resume(&mut self) {
        self.next = Instant::now();
    }

    /// The number of frames to run now.
    pub fn due(&mut self) -> u32 {
        self.due_at(Instant::now())
    }

    fn due_at(&mut self, now: Instant) -> u32 {
        let mut due = 0;
        while self.next <= now && due < AT_ONCE {
            self.next += self.frame;
            due += 1;
        }
        if self.next + self.frame * LATE < now {
            // The machine was asleep or is too slow.
            self.next = now;
        }
        self.frames += due;
        let time = now.saturating_duration_since(self.since);
        if time >= Duration::from_secs(1) {
            self.fps = f64::from(self.frames) / time.as_secs_f64();
            (self.since, self.frames) = (now, 0);
        }
        due
    }

    /// The time until the next frame, for [`Cx::wake_in`](rex_block::Cx::wake_in).
    pub fn wait(&self) -> Duration {
        self.next.saturating_duration_since(Instant::now())
    }

    /// The measured number of frames per second.
    pub fn fps(&self) -> f64 {
        self.fps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_rate_and_catches_up_a_little() {
        let mut pace = Pace::new(50.0);
        let start = pace.next;
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(pace.due_at(at(0)), 1);
        assert_eq!(pace.due_at(at(10)), 0);
        assert_eq!(pace.due_at(at(20)), 1);
        // Two frames late.
        assert_eq!(pace.due_at(at(85)), 3);
        assert_eq!(pace.due_at(at(90)), 0);
        // Asleep for ten seconds: only a few frames, then back to normal.
        assert_eq!(pace.due_at(at(10_000)), 3);
        assert_eq!(pace.due_at(at(10_001)), 1);
        assert_eq!(pace.due_at(at(10_002)), 0);
    }

    #[test]
    fn measures_the_speed() {
        let mut pace = Pace::new(50.0);
        let start = pace.next;
        for ms in (0..=2000).step_by(20) {
            pace.due_at(start + Duration::from_millis(ms));
        }
        assert!((pace.fps() - 50.0).abs() < 1.5, "{}", pace.fps());
    }
}
