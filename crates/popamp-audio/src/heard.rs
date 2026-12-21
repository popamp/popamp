//! Where the sound at the speakers is between the engine's reports.
//!
//! The engine reports the played frame only after each write, some 20
//! times a second, so a picture drawn at 144 Hz would see the same sound
//! for several frames and then jump. Each reader keeps its own clock that
//! runs the position on from the last report at the sample rate.

use std::time::Instant;

/// How far past a report the clock runs, in seconds: a stall in the engine
/// stops the picture instead of running it on into sound not yet written.
const AHEAD_S: f64 = 0.1;

/// One reader's estimate of the frame being heard now.
#[derive(Debug, Default)]
pub struct HeardClock {
    report: Option<(u64, Instant)>,
    last: u64,
}

impl HeardClock {
    pub fn new() -> HeardClock {
        HeardClock::default()
    }

    /// The frame heard at `now`, given the engine's latest `reported` frame.
    pub fn at(&mut self, reported: u64, rate: u32, now: Instant) -> u64 {
        let since = match self.report {
            Some((r, at)) if r == reported => at,
            _ => self.report.insert((reported, now)).1,
        };
        let frames = |s: f64| (s * f64::from(rate)).round() as u64;
        let run = reported + frames(now.saturating_duration_since(since).as_secs_f64().min(AHEAD_S));
        // A report trails the run a little when the engine was late; a
        // larger step back is a seek.
        let trails = run < self.last && self.last - run <= frames(AHEAD_S);
        self.last = if trails { self.last } else { run };
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const RATE: u32 = 44_100;

    fn ms(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    #[test]
    fn between_reports_the_position_runs_on_at_the_sample_rate() {
        let (mut clock, t0) = (HeardClock::new(), Instant::now());
        assert_eq!(clock.at(10_000, RATE, t0), 10_000);
        assert_eq!(clock.at(10_000, RATE, ms(t0, 10)), 10_441);
        assert_eq!(clock.at(10_000, RATE, ms(t0, 20)), 10_882);
    }

    #[test]
    fn a_new_report_starts_the_run_from_it() {
        let (mut clock, t0) = (HeardClock::new(), Instant::now());
        clock.at(10_000, RATE, t0);
        assert_eq!(clock.at(12_000, RATE, ms(t0, 40)), 12_000);
        assert_eq!(clock.at(12_000, RATE, ms(t0, 50)), 12_441);
    }

    #[test]
    fn a_stalled_engine_stops_the_clock_a_tenth_of_a_second_on() {
        let (mut clock, t0) = (HeardClock::new(), Instant::now());
        clock.at(10_000, RATE, t0);
        assert_eq!(clock.at(10_000, RATE, ms(t0, 500)), 14_410);
    }

    #[test]
    fn a_report_a_little_behind_the_run_does_not_step_the_picture_back() {
        let (mut clock, t0) = (HeardClock::new(), Instant::now());
        clock.at(10_000, RATE, t0);
        assert_eq!(clock.at(10_000, RATE, ms(t0, 40)), 11_764);
        assert_eq!(clock.at(11_700, RATE, ms(t0, 41)), 11_764);
        assert_eq!(clock.at(11_700, RATE, ms(t0, 51)), 12_141);
    }

    #[test]
    fn a_seek_back_is_followed() {
        let (mut clock, t0) = (HeardClock::new(), Instant::now());
        clock.at(500_000, RATE, t0);
        assert_eq!(clock.at(1_000, RATE, ms(t0, 10)), 1_000);
    }

    #[test]
    fn an_unknown_rate_keeps_the_reported_frame() {
        let (mut clock, t0) = (HeardClock::new(), Instant::now());
        clock.at(10_000, 0, t0);
        assert_eq!(clock.at(10_000, 0, ms(t0, 10)), 10_000);
    }
}
