//! A station on the air: a thread of its own takes what the engine put
//! in the tap and feeds it to a broadcast plug-in, with silence at the
//! real-time pace while nothing plays, so the server keeps its listeners.
//! The engine and the UI never wait for it.

use popamp_audio::tap::Tap;
use popamp_plugin_api::{Feed, TrackMeta};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What a station calls; a broadcast plug-in, or a stand-in in tests.
pub trait OnAir: Send {
    fn start(&mut self) -> Result<(), String>;
    fn feed(&mut self, feed: &Feed) -> Result<(), String>;
    fn track(&mut self, tags: &TrackMeta) -> Result<(), String>;
    fn stop(&mut self);
    /// Why its station ends: the plug-in ended it, or was switched off
    /// after failing.
    fn off(&self) -> Option<String>;
}

/// Told once when the station goes off: why, or `None` when it was asked to.
pub type Ended = Box<dyn FnOnce(Option<String>) + Send>;

/// How long the thread waits for the tap before it looks again.
const LOOK: Duration = Duration::from_millis(50);

/// A station on the air; off when stopped or dropped.
pub struct Station {
    control: Arc<Control>,
}

#[derive(Default)]
struct Control {
    stop: AtomicBool,
    track: Mutex<Option<TrackMeta>>,
}

impl Station {
    /// Puts `air` on the air with what comes into `tap`.
    pub fn start(air: Box<dyn OnAir>, tap: Arc<Tap>, ended: Ended) -> Station {
        let control = Arc::new(Control::default());
        let c = control.clone();
        let spawned = std::thread::Builder::new().name("popamp-broadcast".into()).spawn(move || {
            let why = run(air, &tap, &c);
            ended(why);
        });
        if let Err(e) = spawned {
            log::warn!("cannot start the broadcast thread: {e}");
        }
        Station { control }
    }

    /// Tells the station the track that plays now.
    pub fn track(&self, tags: TrackMeta) {
        *self.control.track.lock().unwrap_or_else(|e| e.into_inner()) = Some(tags);
    }

    pub fn stop(&self) {
        self.control.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Station {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The station's thread; why it went off, `None` when asked to.
fn run(mut air: Box<dyn OnAir>, tap: &Tap, control: &Control) -> Option<String> {
    if let Err(e) = air.start() {
        return Some(e);
    }
    let started = Instant::now();
    let mut pacer = Pacer::default();
    loop {
        if control.stop.load(Ordering::Relaxed) {
            air.stop();
            return None;
        }
        if let Some(why) = air.off() {
            return Some(why);
        }
        if let Some(tags) = control.track.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = air.track(&tags);
        }
        let blocks = tap.take(LOOK);
        let now = started.elapsed().as_secs_f64();
        for feed in joined(blocks) {
            pacer.music(now, feed.rate, feed.music.len() / 2);
            let _ = air.feed(&feed);
        }
        let quiet = pacer.silence(now);
        if quiet > 0 {
            let _ = air.feed(&Feed { rate: pacer.rate, music: vec![0.0; quiet * 2] });
        }
    }
}

/// The blocks as feeds, one per run of blocks at the same rate.
fn joined(blocks: popamp_audio::tap::Blocks) -> Vec<Feed> {
    let mut feeds: Vec<Feed> = Vec::new();
    for (rate, block) in blocks {
        match feeds.last_mut() {
            Some(last) if last.rate == rate => last.music.extend(block),
            _ => feeds.push(Feed { rate, music: block }),
        }
    }
    feeds
}

/// Keeps the stream at the pace of the clock while nothing plays.
/// While music comes it sets the pace itself, at the sound card's clock;
/// silence only fills the time after it stops.
#[derive(Debug)]
struct Pacer {
    /// Up to when, in seconds since the start, the stream has sound.
    sent: f64,
    /// When music last came; silence waits [`Pacer::QUIET`] after it.
    music_at: Option<f64>,
    /// The rate of the last music, which silence keeps.
    rate: u32,
}

impl Default for Pacer {
    fn default() -> Pacer {
        Pacer { sent: 0.0, music_at: None, rate: 44_100 }
    }
}

impl Pacer {
    /// No music this long, and silence fills in.
    const QUIET: f64 = 0.25;

    fn music(&mut self, now: f64, rate: u32, frames: usize) {
        self.sent = self.sent.max(now) + frames as f64 / rate.max(1) as f64;
        self.music_at = Some(now);
        self.rate = rate.max(1);
    }

    /// Frames of silence due at `now`.
    fn silence(&mut self, now: f64) -> usize {
        if self.music_at.is_some_and(|t| now - t < Self::QUIET) || now <= self.sent {
            return 0;
        }
        let frames = ((now - self.sent) * self.rate as f64).ceil() as usize;
        self.sent += frames as f64 / self.rate as f64;
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_nothing_playing_silence_keeps_the_pace_of_the_clock() {
        let mut p = Pacer::default();
        let total: usize = (1..=20).map(|i| p.silence(i as f64 * 0.05)).sum();
        assert!((44_100..=44_120).contains(&total), "{total} frames in 1 s");
    }

    #[test]
    fn silence_comes_only_after_the_music_that_was_sent_ahead_has_played() {
        let mut p = Pacer::default();
        p.music(0.0, 48_000, 24_000);
        assert_eq!((p.silence(0.3), p.silence(0.5)), (0, 0), "half a second was sent");
        assert_eq!(p.silence(0.6), 4_800, "then 0.1 s at the music's rate");
    }

    #[test]
    fn music_that_falls_behind_the_clock_gets_no_silence_in_between() {
        let mut p = Pacer::default();
        // The sound card runs slower than the clock: each 0.1 s comes 0.11 s apart.
        for i in 0..100 {
            let now = i as f64 * 0.11;
            p.music(now, 44_100, 4_410);
            assert_eq!(p.silence(now + 0.05), 0, "at {now}");
        }
    }

    /// Writes down what it is asked.
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<String>>>);

    struct Fake {
        log: Log,
        start: Result<(), String>,
    }

    impl OnAir for Fake {
        fn start(&mut self) -> Result<(), String> {
            self.log.0.lock().unwrap().push("start".into());
            self.start.clone()
        }
        fn feed(&mut self, feed: &Feed) -> Result<(), String> {
            let what = if feed.music.iter().all(|s| *s == 0.0) { "silence" } else { "music" };
            self.log.0.lock().unwrap().push(format!("{what} {} {}", feed.rate, feed.music.len() / 2));
            Ok(())
        }
        fn track(&mut self, tags: &TrackMeta) -> Result<(), String> {
            self.log.0.lock().unwrap().push(format!("track {}", tags.title.as_deref().unwrap_or("")));
            Ok(())
        }
        fn stop(&mut self) {
            self.log.0.lock().unwrap().push("stop".into());
        }
        fn off(&self) -> Option<String> {
            None
        }
    }

    fn on_air(start: Result<(), String>) -> (Station, Arc<Tap>, Log, std::sync::mpsc::Receiver<Option<String>>) {
        let (log, tap, (tx, rx)) = (Log::default(), Tap::new(), std::sync::mpsc::channel());
        let air = Box::new(Fake { log: log.clone(), start });
        let station = Station::start(air, tap.clone(), Box::new(move |why| tx.send(why).unwrap()));
        (station, tap, log, rx)
    }

    fn wait_for(log: &Log, what: &str) -> Vec<String> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let seen = log.0.lock().unwrap().clone();
            if seen.iter().any(|s| s.starts_with(what)) || Instant::now() > until {
                return seen;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_station_feeds_what_plays_tells_the_track_and_stops_when_asked() {
        let (station, tap, log, ended) = on_air(Ok(()));
        tap.push(44_100, &[0.5; 200]);
        tap.push(44_100, &[0.5; 100]);
        // The station takes what is there each time it looks: both
        // pushes at once, or one by one.
        let frames = |seen: &[String]| -> usize {
            seen.iter().filter_map(|s| s.strip_prefix("music 44100 ")).map(|n| n.parse::<usize>().unwrap()).sum()
        };
        let until = Instant::now() + Duration::from_secs(5);
        while frames(&log.0.lock().unwrap()) < 150 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(frames(&log.0.lock().unwrap()), 150, "{:?}", log.0.lock().unwrap());
        station.track(TrackMeta { title: Some("Song".into()), ..TrackMeta::default() });
        wait_for(&log, "track");
        station.stop();
        assert_eq!(ended.recv_timeout(Duration::from_secs(5)), Ok(None));
        let seen = log.0.lock().unwrap().clone();
        assert_eq!((seen.first().map(String::as_str), seen.last().map(String::as_str)), (Some("start"), Some("stop")));
        assert!(seen.contains(&"track Song".to_string()), "{seen:?}");
    }

    #[test]
    fn a_station_with_nothing_playing_sends_silence() {
        let (_station, _tap, log, _ended) = on_air(Ok(()));
        let seen = wait_for(&log, "silence");
        assert!(seen.iter().any(|s| s.starts_with("silence 44100 ")), "{seen:?}");
    }

    #[test]
    fn a_station_that_cannot_start_says_why_and_sends_nothing() {
        let (_station, tap, log, ended) = on_air(Err("no server".into()));
        tap.push(44_100, &[0.5; 2]);
        assert_eq!(ended.recv_timeout(Duration::from_secs(5)), Ok(Some("no server".into())));
        assert_eq!(*log.0.lock().unwrap(), ["start"]);
    }
}
