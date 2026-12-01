//! A plug-in with events: a thread of its own calls its handlers one at a
//! time, so it needs no locks, and the player never waits for it. Of each
//! kind only the newest event waits. What a handler published is passed
//! on when it returns, unless the track changed meanwhile: a slow lyrics
//! site never puts the last song's words over this one's.

use popamp_plugin_api::{calls, Event, NowPlaying, PanelCommand, PlayState, Publish, Seek, SetTimer, StateChange, Timer, When};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What a handler did besides returning.
#[derive(Debug, Default, PartialEq)]
pub struct Called {
    /// Everything it published, later words over earlier.
    pub published: Option<Publish>,
    /// Timers it set, or cancelled (`None`), in order.
    pub timers: Vec<(String, Option<When>)>,
}

/// Why a handler failed.
#[derive(Debug, PartialEq)]
pub struct Failed {
    pub why: String,
    /// The plug-in was started afresh and has forgotten everything: it is
    /// loaded again before its next event.
    pub fresh: bool,
}

/// What the thread calls: a plug-in, or a stand-in in tests.
pub trait Handler: Send {
    /// Calls `export` with `input`, JSON.
    fn call(&mut self, export: &str, input: &str) -> Result<Called, Failed>;
    /// True when the plug-in exports `export`.
    fn has(&self, export: &str) -> bool;
    /// Stops the call that runs, from another thread.
    fn canceller(&self) -> Box<dyn Fn() + Send + Sync>;
    /// The track its next calls are about, where it is included, before
    /// its `on_track`: the player keeps the files beside it.
    fn hear(&mut self, _track: &NowPlaying) {}
}

/// Gets what a handler published, on the plug-in's thread.
pub type Sink = Box<dyn Fn(Publish) + Send>;

/// An event waiting for its handler.
#[derive(Debug, Clone, PartialEq)]
enum Due {
    Load,
    Track(NowPlaying),
    State(PlayState),
    Seek(u64),
    Timer(String),
    /// A button of its panel ran one of its commands.
    Command(String),
}

impl Due {
    /// Two events of one kind: the newer replaces the older.
    fn same_kind(&self, other: &Due) -> bool {
        match (self, other) {
            (Due::Timer(a), Due::Timer(b)) | (Due::Command(a), Due::Command(b)) => a == b,
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }

    fn export(&self) -> &'static str {
        match self {
            Due::Load => calls::ON_LOAD,
            Due::Track(_) => calls::ON_TRACK,
            Due::State(_) => calls::ON_STATE,
            Due::Seek(_) => calls::ON_SEEK,
            Due::Timer(_) => calls::ON_TIMER,
            Due::Command(_) => calls::ON_COMMAND,
        }
    }

    /// What the plug-in is given; where a track is only when it may read
    /// files.
    fn input(&self, reads_files: bool) -> String {
        let json = match self {
            Due::Load => Ok("{}".to_string()),
            Due::Track(t) if reads_files => serde_json::to_string(t),
            Due::Track(t) => serde_json::to_string(&NowPlaying { location: None, ..t.clone() }),
            Due::State(state) => serde_json::to_string(&StateChange { state: *state }),
            Due::Seek(ms) => serde_json::to_string(&Seek { ms: *ms }),
            Due::Timer(id) => serde_json::to_string(&Timer { id: id.clone() }),
            Due::Command(c) => serde_json::to_string(&PanelCommand { command: c.clone() }),
        };
        json.unwrap_or_default()
    }
}

/// A timer: when it runs out next, and how often after that.
struct Running {
    at: Instant,
    every: Option<Duration>,
}

#[derive(Default)]
struct Queue {
    due: VecDeque<Due>,
    /// Tracks the player told of; the plug-in is up to date when it heard
    /// the last of them.
    tracks: u64,
    timers: HashMap<String, Running>,
    stop: bool,
    /// Since when a handler runs.
    busy: Option<Instant>,
}

impl Queue {
    fn push(&mut self, due: Due) {
        self.due.retain(|d| !d.same_kind(&due));
        self.due.push_back(due);
    }

    /// Moves the timers that ran out into the queue; when the next one
    /// runs out.
    fn ring(&mut self, now: Instant) -> Option<Instant> {
        let mut rang = Vec::new();
        for (id, timer) in &mut self.timers {
            if timer.at <= now {
                rang.push(id.clone());
                // A plug-in that was busy for a while hears a repeating
                // timer once, not once for each time it missed.
                timer.at = timer.every.map_or(now, |every| now + every);
            }
        }
        for id in rang {
            if self.timers.get(&id).is_some_and(|t| t.every.is_none()) {
                self.timers.remove(&id);
            }
            self.push(Due::Timer(id));
        }
        self.timers.values().map(|t| t.at).min()
    }

    fn set_timers(&mut self, changes: Vec<(String, Option<When>)>, now: Instant) {
        for (id, when) in changes {
            match when {
                None => {
                    self.timers.remove(&id);
                }
                Some(When::After(ms)) => {
                    self.timers.insert(id, Running { at: now + Duration::from_millis(ms), every: None });
                }
                Some(When::Every(ms)) => {
                    let every = Duration::from_millis(ms);
                    self.timers.insert(id, Running { at: now + every, every: Some(every) });
                }
            }
        }
    }
}

struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A plug-in with events, listening; it stops when dropped.
pub struct Listener {
    shared: Arc<Shared>,
    listen: Vec<Event>,
    cancel: Box<dyn Fn() + Send + Sync>,
}

impl Listener {
    /// Starts calling `handler` for the events in `listen`, `on_load`
    /// first; what it publishes goes to `sink`.
    pub fn start(handler: Box<dyn Handler>, listen: Vec<Event>, reads_files: bool, sink: Sink) -> Result<Listener, String> {
        let shared = Arc::new(Shared { queue: Mutex::new(Queue::default()), changed: Condvar::new() });
        shared.lock().push(Due::Load);
        let cancel = handler.canceller();
        let behind = shared.clone();
        std::thread::Builder::new()
            .name("popamp-plugin-events".into())
            .spawn(move || run(handler, &behind, &sink, reads_files))
            .map_err(|e| format!("cannot start the plug-in's thread: {e}"))?;
        Ok(Listener { shared, listen, cancel })
    }

    /// A new track is heard. The plug-in learns where it is only when it
    /// may read files (`reads_files` of [`Listener::start`]).
    pub fn track(&self, track: NowPlaying) {
        self.send(Event::Track, Due::Track(track));
    }

    /// How long a handler of the plug-in has been running, if one is.
    pub fn busy_for(&self) -> Option<Duration> {
        self.shared.lock().busy.map(|since| since.elapsed())
    }

    pub fn state(&self, state: PlayState) {
        self.send(Event::State, Due::State(state));
    }

    /// The user moved the position to `ms`.
    pub fn seek(&self, ms: u64) {
        self.send(Event::Seek, Due::Seek(ms));
    }

    /// A button of its panel ran its command `command`.
    pub fn command(&self, command: &str) {
        self.push(Due::Command(command.to_string()));
    }

    fn send(&self, event: Event, due: Due) {
        if !self.listen.contains(&event) {
            return;
        }
        if event == Event::Track {
            self.shared.lock().tracks += 1;
        }
        self.push(due);
    }

    fn push(&self, due: Due) {
        let mut queue = self.shared.lock();
        queue.push(due);
        self.shared.changed.notify_all();
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let mut queue = self.shared.lock();
        queue.stop = true;
        queue.due.clear();
        self.shared.changed.notify_all();
        drop(queue);
        (self.cancel)();
    }
}

/// The plug-in's thread: one event at a time until it is stopped.
fn run(mut handler: Box<dyn Handler>, shared: &Shared, sink: &Sink, reads_files: bool) {
    // The track the plug-in heard last, by the count of tracks.
    let mut heard = 0;
    while let Some((due, tracks)) = next(shared) {
        if let Due::Track(t) = &due {
            heard = tracks;
            handler.hear(t);
        }
        if !handler.has(due.export()) {
            continue;
        }
        shared.lock().busy = Some(Instant::now());
        let called = handler.call(due.export(), &due.input(reads_files));
        let mut queue = shared.lock();
        queue.busy = None;
        match called {
            Ok(called) => {
                queue.set_timers(called.timers, Instant::now());
                let late = queue.tracks != heard;
                if let Some(published) = called.published.filter(|_| !late && !queue.stop) {
                    drop(queue);
                    sink(published);
                }
            }
            Err(failed) => {
                log::warn!("plug-in event {}: {}", due.export(), failed.why);
                if failed.fresh {
                    queue.timers.clear();
                    queue.due.retain(|d| !matches!(d, Due::Timer(_)));
                    queue.due.push_front(Due::Load);
                }
            }
        }
    }
}

/// Waits for the next event, the timers' included; `None` once stopped.
fn next(shared: &Shared) -> Option<(Due, u64)> {
    let mut queue = shared.lock();
    loop {
        if queue.stop {
            return None;
        }
        let next_timer = queue.ring(Instant::now());
        if let Some(due) = queue.due.pop_front() {
            return Some((due, queue.tracks));
        }
        queue = match next_timer {
            Some(at) => {
                shared.changed.wait_timeout(queue, at.saturating_duration_since(Instant::now())).unwrap_or_else(|e| e.into_inner()).0
            }
            None => shared.changed.wait(queue).unwrap_or_else(|e| e.into_inner()),
        };
    }
}

/// Checks a timer a plug-in asks for.
pub fn check_timer(timer: &SetTimer) -> Result<(), String> {
    let ms = match timer.when {
        When::After(ms) | When::Every(ms) => ms,
    };
    match ms >= popamp_plugin_api::TIMER_MIN_MS {
        true => Ok(()),
        false => Err(format!("timer {:?} is shorter than {} ms", timer.id, popamp_plugin_api::TIMER_MIN_MS)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    type Script = Box<dyn FnMut(&str, &str) -> Result<Called, Failed> + Send>;

    /// A plug-in that tells the test each call and answers by `script`.
    struct Stub {
        calls: mpsc::Sender<(String, String)>,
        heard: mpsc::Sender<NowPlaying>,
        exports: Vec<&'static str>,
        script: Script,
    }

    impl Handler for Stub {
        fn call(&mut self, export: &str, input: &str) -> Result<Called, Failed> {
            let _ = self.calls.send((export.into(), input.into()));
            (self.script)(export, input)
        }

        fn has(&self, export: &str) -> bool {
            self.exports.contains(&export)
        }

        fn canceller(&self) -> Box<dyn Fn() + Send + Sync> {
            Box::new(|| {})
        }

        fn hear(&mut self, track: &NowPlaying) {
            let _ = self.heard.send(track.clone());
        }
    }

    const ALL: [&str; 5] = [calls::ON_LOAD, calls::ON_TRACK, calls::ON_STATE, calls::ON_SEEK, calls::ON_TIMER];
    /// Long enough for a loaded machine; only a failing test waits it out.
    const SOON: Duration = Duration::from_secs(10);

    struct Run {
        listener: Listener,
        calls: mpsc::Receiver<(String, String)>,
        heard: mpsc::Receiver<NowPlaying>,
        shown: mpsc::Receiver<Publish>,
    }

    impl Run {
        fn next_call(&self) -> (String, String) {
            self.calls.recv_timeout(SOON).expect("a call")
        }

        fn no_call_for(&self, wait: Duration) -> bool {
            self.calls.recv_timeout(wait).is_err()
        }
    }

    fn start(exports: &[&'static str], listen: &[Event], reads_files: bool, script: Script) -> Run {
        let (calls, calls_rx) = mpsc::channel();
        let (shown, shown_rx) = mpsc::channel();
        let (heard, heard_rx) = mpsc::channel();
        let stub = Stub { calls, heard, exports: exports.to_vec(), script };
        let sink: Sink = Box::new(move |p| {
            let _ = shown.send(p);
        });
        let listener = Listener::start(Box::new(stub), listen.to_vec(), reads_files, sink).unwrap();
        Run { listener, calls: calls_rx, heard: heard_rx, shown: shown_rx }
    }

    fn quiet() -> Script {
        Box::new(|_, _| Ok(Called::default()))
    }

    fn song(id: u64) -> NowPlaying {
        NowPlaying { id, title: Some(format!("Song {id}")), location: Some("/home/me/a.mp3".into()), ..NowPlaying::default() }
    }

    fn id_of(input: &str) -> u64 {
        serde_json::from_str::<NowPlaying>(input).unwrap().id
    }

    #[test]
    fn it_loads_first_then_hears_only_what_it_listens_to() {
        let run = start(&ALL, &[Event::Track, Event::Seek], false, quiet());
        assert_eq!(run.next_call(), ("on_load".into(), "{}".into()));
        run.listener.state(PlayState::Paused);
        run.listener.seek(61_000);
        assert_eq!(run.next_call(), ("on_seek".into(), r#"{"ms":61000}"#.into()), "no on_state: it does not listen to it");
        run.listener.track(song(1));
        assert_eq!(id_of(&run.next_call().1), 1);
    }

    #[test]
    fn a_plugin_that_may_not_read_files_does_not_learn_where_a_track_is() {
        for reads_files in [false, true] {
            let run = start(&ALL, &[Event::Track], reads_files, quiet());
            run.next_call();
            run.listener.track(song(1));
            let heard: NowPlaying = serde_json::from_str(&run.next_call().1).unwrap();
            assert_eq!(heard.location.is_some(), reads_files);
            assert_eq!(heard.title.as_deref(), Some("Song 1"));
            let own = run.heard.recv_timeout(SOON).unwrap();
            assert_eq!(own.location.as_deref(), Some("/home/me/a.mp3"), "the player knows, for the files beside it");
        }
    }

    #[test]
    fn a_plugin_is_busy_while_its_handler_runs() {
        let (release, released) = mpsc::channel();
        let run = start(&ALL, &[Event::Track], false, held(released));
        run.next_call();
        run.listener.track(song(1));
        run.next_call();
        assert!(run.listener.busy_for().is_some(), "busy while it searches");
        release.send(()).unwrap();
        run.shown.recv_timeout(SOON).unwrap();
        let deadline = Instant::now() + SOON;
        while run.listener.busy_for().is_some() && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(run.listener.busy_for(), None, "done once it answered");
    }

    /// A script whose `on_track` waits for the test before it answers.
    fn held(release: mpsc::Receiver<()>) -> Script {
        Box::new(move |export, input| {
            if export != calls::ON_TRACK {
                return Ok(Called::default());
            }
            release.recv_timeout(SOON).unwrap();
            let text = format!("words of {}", id_of(input));
            Ok(Called { published: Some(Publish::default().text("status", &text)), timers: vec![] })
        })
    }

    #[test]
    fn three_skips_while_it_is_busy_bring_one_call_for_the_last_track() {
        let (release, released) = mpsc::channel();
        let run = start(&ALL, &[Event::Track], false, held(released));
        run.next_call();
        run.listener.track(song(1));
        assert_eq!(id_of(&run.next_call().1), 1);
        for id in 2..=4 {
            run.listener.track(song(id));
        }
        release.send(()).unwrap();
        assert_eq!(id_of(&run.next_call().1), 4);
        release.send(()).unwrap();
        assert!(run.no_call_for(Duration::from_millis(200)));
    }

    #[test]
    fn what_comes_after_the_track_changed_is_dropped() {
        let (release, released) = mpsc::channel();
        let run = start(&ALL, &[Event::Track], false, held(released));
        run.next_call();
        run.listener.track(song(1));
        run.next_call();
        run.listener.track(song(2));
        release.send(()).unwrap();
        run.next_call();
        release.send(()).unwrap();
        assert_eq!(run.shown.recv_timeout(SOON).unwrap().texts["status"], "words of 2");
        assert!(run.shown.recv_timeout(Duration::from_millis(200)).is_err(), "the first song's words were shown");
    }

    #[test]
    fn a_plugin_behind_on_the_track_shows_nothing_until_it_heard_the_new_one() {
        let (release, released) = mpsc::channel::<()>();
        let script: Script = Box::new(move |export, _| {
            if export == calls::ON_SEEK {
                released.recv_timeout(SOON).unwrap();
            }
            Ok(Called { published: Some(Publish::default().text("from", export)), timers: vec![] })
        });
        let run = start(&ALL, &[Event::Track, Event::Seek], false, script);
        run.next_call();
        assert_eq!(run.shown.recv_timeout(SOON).unwrap().texts["from"], "on_load");
        run.listener.seek(5);
        run.next_call();
        run.listener.track(song(1));
        release.send(()).unwrap();
        run.next_call();
        assert_eq!(run.shown.recv_timeout(SOON).unwrap().texts["from"], "on_track", "the seek's answer was for the old track");
    }

    #[test]
    fn a_timer_runs_out_once_again_and_again_or_not_once_cancelled() {
        let (set, to_set) = mpsc::channel::<Vec<(String, Option<When>)>>();
        let script: Script = Box::new(move |_, _| Ok(Called { published: None, timers: to_set.try_recv().unwrap_or_default() }));
        let run = start(&ALL, &[Event::Seek], false, script);
        run.next_call();
        set.send(vec![("once".into(), Some(When::After(100))), ("poll".into(), Some(When::Every(100)))]).unwrap();
        run.listener.seek(0);
        run.next_call();
        let mut rang = Vec::new();
        for _ in 0..4 {
            let (export, input) = run.next_call();
            assert_eq!(export, "on_timer");
            rang.push(serde_json::from_str::<Timer>(&input).unwrap().id);
        }
        assert_eq!(rang.iter().filter(|id| *id == "once").count(), 1, "{rang:?}");
        assert_eq!(rang.iter().filter(|id| *id == "poll").count(), 3, "{rang:?}");
        set.send(vec![("poll".into(), None)]).unwrap();
        // The stub reads it in the call under way or in the next one.
        let after: Vec<_> = std::iter::from_fn(|| run.calls.recv_timeout(Duration::from_millis(400)).ok()).take(3).collect();
        assert!(after.len() <= 1, "a cancelled timer rang: {after:?}");
    }

    #[test]
    fn a_plugin_started_afresh_is_loaded_again_and_forgets_its_timers() {
        let mut first = true;
        let script: Script = Box::new(move |export, _| match export {
            calls::ON_LOAD if first => {
                first = false;
                Ok(Called { published: None, timers: vec![("poll".into(), Some(When::Every(150)))] })
            }
            calls::ON_SEEK => Err(Failed { why: "wasm trap".into(), fresh: true }),
            _ => Ok(Called::default()),
        });
        let run = start(&ALL, &[Event::Seek], false, script);
        run.next_call();
        run.listener.seek(1);
        let (export, _) = run.next_call();
        let export = if export == "on_timer" { run.next_call().0 } else { export };
        assert_eq!(export, "on_seek");
        assert_eq!(run.next_call().0, "on_load");
        assert!(run.no_call_for(Duration::from_millis(400)), "the timer of the crashed instance rang");
    }

    #[test]
    fn an_event_without_its_handler_is_not_called() {
        let run = start(&[calls::ON_TRACK], &[Event::Track, Event::Seek], false, quiet());
        run.listener.seek(1);
        run.listener.track(song(1));
        assert_eq!(run.next_call().0, "on_track", "no on_load and no on_seek were exported");
    }

    #[test]
    fn a_stopped_listener_calls_nothing_more_and_cancels_what_runs() {
        let (calls, calls_rx) = mpsc::channel();
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        struct Cancels(Stub, Arc<std::sync::atomic::AtomicBool>);
        impl Handler for Cancels {
            fn call(&mut self, e: &str, i: &str) -> Result<Called, Failed> {
                self.0.call(e, i)
            }
            fn has(&self, e: &str) -> bool {
                self.0.has(e)
            }
            fn canceller(&self) -> Box<dyn Fn() + Send + Sync> {
                let c = self.1.clone();
                Box::new(move || c.store(true, std::sync::atomic::Ordering::Relaxed))
            }
        }
        let stub = Stub { calls, heard: mpsc::channel().0, exports: ALL.to_vec(), script: quiet() };
        let listener = Listener::start(Box::new(Cancels(stub, cancelled.clone())), vec![Event::Seek], false, Box::new(|_| {})).unwrap();
        calls_rx.recv_timeout(SOON).unwrap();
        let sender = listener.shared.clone();
        drop(listener);
        assert!(cancelled.load(std::sync::atomic::Ordering::Relaxed));
        sender.lock().push(Due::Seek(1));
        sender.changed.notify_all();
        assert!(calls_rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn a_timer_is_at_least_the_shortest() {
        assert!(check_timer(&SetTimer { id: "a".into(), when: When::After(100) }).is_ok());
        assert_eq!(check_timer(&SetTimer { id: "a".into(), when: When::Every(99) }).unwrap_err(), "timer \"a\" is shorter than 100 ms");
    }
}
