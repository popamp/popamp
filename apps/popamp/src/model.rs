//! Application state and command handling, independent of windowing.

use crate::arrange::Corner;
use crate::cli::Remote;
use crate::dialogs::{DialogKind, DialogResult, Request};
use crate::menu::{MenuAction, MenuItem};
use crate::panels::PanelKind;
use crate::vis::Vis;
use popamp_audio::formats::Decoders;
use popamp_audio::source::{Context, Sources};
use popamp_audio::{Engine, EngineCmd, EngineEvent, EqSettings, Link, PlayState, ReplayGainSettings, StreamInfo};
use popamp_core::atf::Format;
use popamp_core::config::{BarEdge, Config, Paths, Settings, DEFAULT_READ_AHEAD_MB, DEFAULT_STREAM_BUFFER_S};
use popamp_core::eqf::{self, Preset};
use popamp_core::history::{self, History, Played};
use popamp_core::library::Track;
use popamp_core::meta::TrackMeta;
use popamp_core::playlist::{is_url, Entry, Playlist, SortKey};
use popamp_core::plformats::{self, Item};
use popamp_core::replaygain::{Scanned, Stamp};
use popamp_core::stats::Stats;
use popamp_core::text::format_duration_ms;
use popamp_core::Command;
use popamp_skin::layout::WindowKey;
use popamp_skin::Skin;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event_loop::EventLoopProxy;

/// Where background threads send their results. Headless rendering has
/// no event loop, so its sink drops everything.
#[derive(Clone)]
pub enum Events {
    Loop(EventLoopProxy<AppEvent>),
    Nowhere,
    /// To a test, which reads them itself; the plug-ins' tests do.
    #[cfg(test)]
    #[allow(dead_code)]
    Test(std::sync::mpsc::Sender<AppEvent>),
}

impl Events {
    /// Returns false once nobody is listening (or never was).
    pub fn send(&self, ev: AppEvent) -> bool {
        match self {
            Events::Loop(p) => p.send_event(ev).is_ok(),
            Events::Nowhere => false,
            #[cfg(test)]
            Events::Test(tx) => tx.send(ev).is_ok(),
        }
    }
}

/// Events delivered to the UI thread.
#[derive(Debug)]
pub enum AppEvent {
    Engine(EngineEvent),
    /// The tags read for a playlist entry, and the stamp of its file then.
    Meta(u64, Result<TrackMeta, String>, Option<Stamp>),
    /// The playlist's files that a look at the disk did not find.
    Missing(Vec<String>),
    Expanded {
        items: Vec<Item>,
        mode: AddMode,
    },
    Dialog(DialogResult),
    /// No dialog came up, and why.
    DialogFailed(crate::dialogs::DialogError),
    Remote(crate::ipc::Request),
    Museum(crate::museum::Fetched),
    Gallery(crate::gallery::Fetched),
    /// How a ReplayGain scan goes.
    Scan(crate::scan::ScanEvent),
    /// How a scan of the media library's folders goes.
    Library(crate::library::LibEvent),
    /// What popamp.app says the latest Popamp is.
    Update(Result<crate::update::Release, String>),
    /// What the plug-ins' threads say. A build without plug-ins has none,
    /// so never sends one.
    #[allow(dead_code)]
    Plugin(crate::plugins::PluginEvent),
    /// A visualizer's window has to close. A build without visualizers
    /// has none, so never sends one.
    #[allow(dead_code)]
    Visual(crate::visualizer::VisualEvent),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddMode {
    ReplaceAndPlay,
    Append,
    Insert(usize),
    /// Append, and play them next: they go to the front of the queue.
    PlayNext,
}

/// Things only the windowing layer can do.
#[derive(Debug)]
pub enum UiReq {
    Dialog(DialogKind, Request),
    /// Open (or raise) one of Popamp's own dialog windows.
    Panel(PanelKind),
    Menu(Vec<MenuItem>),
    /// The visualizer's scene to the whole screen, or back into its frame.
    /// A build without visualizers never asks.
    #[allow(dead_code)]
    SceneFullScreen,
    /// Window visibility/size/scale changed; re-layout and redraw.
    Layout,
    Minimize,
    Quit,
    Raise,
    SkinChanged,
    AlwaysOnTop,
    /// Put the windows into a top corner of the screen and fill it.
    Arrange(Corner),
}

#[derive(Debug, Default)]
pub struct Status {
    pub playing_id: Option<u64>,
    pub info: Option<StreamInfo>,
    pub stream_title: Option<String>,
    pub stream_name: Option<String>,
}

/// How close together remote Opens are one batch of files.
const OPEN_BURST: Duration = Duration::from_secs(2);

/// The list the player plays from: its playlist, or the library's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Playlist,
    Library,
}

pub struct Model {
    pub paths: Paths,
    pub config: Config,
    pub playlist: Playlist,
    /// What the library plays, apart from the playlist: the tracks it
    /// showed when one was played there.
    pub lib_queue: Playlist,
    /// Which of the two the player plays from.
    pub source: Source,
    /// The play queue: ids of playlist entries that play next, first one
    /// first, whichever list plays; the playlist then goes on after the
    /// last of them. An id gone from the playlist is passed over.
    pub queue: Vec<u64>,
    /// When the last remote Open came, for [`Model::open_mode`].
    last_open: Option<Instant>,
    /// While the files of a remote Open are being expanded: the files
    /// added after it, which wait so that its replacing the playlist
    /// cannot wipe them.
    opening: Option<Vec<String>>,
    pub engine: Engine,
    pub format: Arc<Format>,
    pub skin: Skin,
    /// The built-in skin, read when a window needs it: it frames the
    /// plug-in windows of a skin that does not.
    builtin_frame: std::cell::OnceCell<Skin>,
    pub skin_path: Option<PathBuf>,
    /// When the skin's files last changed, to reload it after edits.
    skin_changed_at: Option<std::time::SystemTime>,
    pub status: Status,
    pub stop_after_current: bool,
    /// The stream playing when it can be recorded, and its file while it is.
    pub record: Option<crate::recording::Record>,
    /// Temporary marquee text (volume, seek, errors) and when it expires.
    pub transient: Option<(String, Instant)>,
    /// A newer Popamp the site told of.
    pub update: Option<crate::update::Release>,
    pub eq_presets: Vec<Preset>,
    pub eq_auto: Vec<Preset>,
    /// Favourite files and streams, kept in `bookmarks.m3u8`.
    pub bookmarks: Vec<Item>,
    /// What was played, kept in `history.txt`.
    pub history: History,
    /// The ReplayGain values Popamp measured, kept in `replaygain.txt`.
    pub scanned: Arc<Scanned>,
    /// Where the ReplayGain scan is; its window shows it.
    pub scan: crate::scan::ScanState,
    /// The media library, kept in `library.jsonl`, and what its window shows.
    pub library: crate::library::LibraryPane,
    pub vis: Vis,
    pub ui: Vec<UiReq>,
    /// The windows are hidden; the tray icon is there to bring them back.
    pub in_tray: bool,
    pub quit: bool,
    pub(crate) events: Events,
    meta_tx: crossbeam_channel::Sender<MetaAsk>,
    /// The tags of the playlist's files outside the library, by the
    /// stamps of the files they were read from (`tags.jsonl`).
    tag_cache: popamp_core::library::Library,
    /// Counts the changes of `tag_cache`; the one written, and the one
    /// seen at the last tick, to write it once it keeps still.
    tag_cache_gen: (u64, u64, u64),
    pub(crate) sources: Arc<Sources>,
    /// The decoder plug-ins that are on; `sources` has them too.
    pub(crate) decoders: Decoders,
    /// The plug-ins' state. Only the plug-ins' module reads it, and a
    /// build without plug-ins has an empty one.
    #[allow(dead_code)]
    pub plugins: crate::plugins::Plugins,
    error_skips: usize,
    pub last_dir: Option<PathBuf>,
    /// Increments when anything visible in the playlist changes.
    pub pl_dirty: u64,
    /// The playlist's version written to the session's file, and the one
    /// the last timed save saw: see [`Model::save_due_settings`].
    pl_saved: u64,
    pl_seen: u64,
    /// Goes up whenever Popamp changes a file's tags, so covers are read again.
    pub tags_generation: u64,
    /// The cover of the track that plays, for plug-in panels.
    pub now_cover: crate::fileinfo::OneCover,
    /// The library track File info is about; none when it is about the
    /// playlist.
    pub info_file: Option<Entry>,
    /// The files File info changes the tags of at once; none when it is
    /// about one entry.
    pub tag_files: Vec<PathBuf>,
    /// The tracks Organize Files opens on.
    pub organize: Option<crate::organize::Request>,
    /// What a bar spans: the main window's monitor less the desktop's
    /// panels.
    pub screen: Option<crate::bar::Screen>,
    /// Where the maximized library goes: its monitor less the desktop's
    /// panels, in screen pixels; the player finds it.
    pub library_area: Option<crate::bar::Screen>,
    /// The window system has no place for a bar (Wayland): the main
    /// window is always a window.
    pub no_bar: bool,
    /// The desktop gives a bar its width itself, as on Wayland.
    pub bar_width_given: bool,
}

/// How a bookmark shows in menus and lists: its title, else its location.
fn bookmark_label(b: &Item) -> String {
    b.meta.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| b.location.clone())
}

/// Local files get their tags read; other entries only when they came
/// without a title (listings already carry one) and their source has tags.
/// Whether the tags of `e` are still to be read: a catalog's track from
/// the library has them.
pub(crate) fn wants_meta(e: &Entry) -> bool {
    e.meta.is_none() && (!e.is_url() || e.file_title.is_none())
}

/// The files among `locations` that are not on the disk; streams and
/// catalogs' tracks are none.
fn gone_files(locations: &[String]) -> Vec<String> {
    locations.iter().filter(|l| popamp_core::playlist::missing(l)).cloned().collect()
}

/// A playlist entry whose tags are wanted: its id, its location, and what
/// was read from its file before, used again while the file is unchanged.
type MetaAsk = (u64, String, Option<Track>);

fn spawn_meta_workers(events: Events, sources: Arc<Sources>) -> crossbeam_channel::Sender<MetaAsk> {
    let (tx, rx) = crossbeam_channel::unbounded::<MetaAsk>();
    for i in 0..2 {
        let rx = rx.clone();
        let (events, sources) = (events.clone(), sources.clone());
        let _ = std::thread::Builder::new().name(format!("popamp-meta{i}")).spawn(move || {
            for (id, path, before) in rx {
                // A track of a CUE sheet changes with its sheet.
                let file = popamp_core::cue::split_location(&path).map_or(path.as_str(), |(sheet, _)| sheet);
                let stamp = popamp_core::playlist::is_file(&path).then(|| Stamp::of(Path::new(file))).flatten();
                let res = match before.filter(|t| stamp == Some(t.stamp)) {
                    Some(t) => Ok(t.meta),
                    None => match sources.of(&path).describe(&path) {
                        Some(res) => res,
                        None => continue,
                    },
                };
                if !events.send(AppEvent::Meta(id, res, stamp)) {
                    return;
                }
            }
        });
    }
    tx
}

/// Expands folders, playlists and channels into playlist items; each
/// location goes to the source that takes it.
fn expand(sources: &Sources, locations: Vec<String>, cx: &Context) -> Vec<Item> {
    let mut out = Vec::new();
    for loc in locations {
        match sources.of(&loc).expand(&loc, cx) {
            Ok(Some(items)) => out.extend(items),
            Ok(None) => out.push(Item { location: loc, ..Item::default() }),
            Err(e) => log::warn!("cannot expand {loc}: {e}"),
        }
    }
    out
}

/// The commands that rate the playlist's selected files, by their stars.
const PL_RATE: [(u8, Command); 6] = [
    (0, Command::PlRate0),
    (1, Command::PlRate1),
    (2, Command::PlRate2),
    (3, Command::PlRate3),
    (4, Command::PlRate4),
    (5, Command::PlRate5),
];

impl Model {
    pub fn new(paths: Paths, config: Config, proxy: EventLoopProxy<AppEvent>) -> Model {
        // Headless models, for tests and `--render`, stay in English.
        crate::i18n::apply_setting(&config.settings.language);
        let engine_proxy = proxy.clone();
        // With plug-ins, tracks given at startup wait for them to load;
        // headless models have no event loop to load them through.
        let sources = Arc::new(if crate::plugins::ON { Sources::waiting() } else { Sources::default() });
        let engine = Engine::spawn(config.settings.output_device.clone(), sources.clone(), move |ev| {
            let _ = engine_proxy.send_event(AppEvent::Engine(ev));
        });
        let mut m = Self::with_engine(paths, config, engine, sources, Events::Loop(proxy));
        if m.settings().ml_scan_at_start {
            m.library.start_scan_at = Some(std::time::Instant::now() + crate::library::START_SCAN_DELAY);
        }
        m.check_for_update();
        m
    }

    /// A model with no audio device and no event loop, for drawing the
    /// windows offline (`--render`).
    pub fn headless(paths: Paths, config: Config) -> Model {
        Self::with_engine(paths, config, Engine::headless(), Arc::default(), Events::Nowhere)
    }

    /// A headless model with default settings and its own empty settings
    /// directory, for unit tests.
    #[cfg(test)]
    pub fn for_tests() -> Model {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("popamp-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self::headless(Paths::resolve(Some(dir.clone())), Config::load(dir.join("popamp.ini")))
    }
}

/// `skin` as `settings` want it shown: the library without its top strip
/// when that is turned off.
fn as_set(settings: &Settings, mut skin: Skin) -> Skin {
    if !settings.ml_top_strip {
        for w in skin.layout.windows.iter_mut().filter(|w| w.key == WindowKey::Library) {
            w.normal = w.normal.without_top_strip();
        }
    }
    skin
}

/// A test model's settings folder goes with it; only folders made by
/// `for_tests` are touched.
#[cfg(test)]
impl Drop for Model {
    fn drop(&mut self) {
        let dir = &self.paths.config_dir;
        let made_for_tests = dir.parent() == Some(std::env::temp_dir().as_path())
            && dir.file_name().is_some_and(|n| n.to_string_lossy().starts_with("popamp-test-"));
        if made_for_tests {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

impl Model {
    fn with_engine(paths: Paths, config: Config, engine: Engine, sources: Arc<Sources>, events: Events) -> Model {
        let meta_tx = spawn_meta_workers(events.clone(), sources.clone());
        let tag_cache = popamp_core::library::Library::load(&paths.tags_file());
        let eq_presets = eqf::read_file(&paths.eq_library()).unwrap_or_else(|_| eqf::builtin_presets());
        let eq_auto = eqf::read_file(&paths.eq_auto_library()).unwrap_or_default();
        let bookmarks = plformats::read_file(&paths.bookmarks_file()).unwrap_or_default();
        let history = History::load(&paths.history_file());
        let scanned = Arc::new(Scanned::load(&paths.replaygain_file()));
        let format = Format::cached(&config.settings.titlefmt);
        if let Err(e) = popamp_core::library_txt::migrate(&paths.library_file()) {
            log::warn!("library.txt not moved to library.jsonl: {e}");
        }
        let mut lib = popamp_core::library::Library::load(&paths.library_file());
        lib.stats = Stats::load(&paths.stats_file());
        let mut library = crate::library::LibraryPane::new(lib);
        library.covers = crate::albums::Covers::new(crate::albums::spawn_reader(events.clone()));
        #[cfg(not(test))] // tests keep them in a folder of their own
        crate::library::catalog_covers::keep_in(paths.catalog_covers());
        library.catalog_covers = crate::library::catalog_covers::CatalogCovers::new(crate::library::catalog_covers::spawn_fetcher(
            events.clone(),
            sources.clone(),
        ));
        library.smart = popamp_core::smart::load(&paths.smart_file());
        library.plain = popamp_core::plain::load(&paths.playlists_dir());
        library.columns = crate::library::Columns::parse(&config.settings.ml_columns);
        library.left = config.settings.ml_left;
        library.panes_h = config.settings.ml_panes;
        library.set_list_panes(config.settings.ml_list_panes);
        library.restore_tree_state(&config.settings.ml_tree, &config.settings.ml_view);
        library.recount();
        let skin = as_set(&config.settings, Skin::builtin_vector(Some(&config.settings.skin_colors)));
        let mut m = Model {
            library,
            paths,
            config,
            playlist: Playlist::new(),
            lib_queue: Playlist::new(),
            queue: Vec::new(),
            last_open: None,
            opening: None,
            source: Source::Playlist,
            engine,
            format,
            skin,
            skin_path: None,
            skin_changed_at: None,
            builtin_frame: std::cell::OnceCell::new(),
            status: Status::default(),
            stop_after_current: false,
            record: None,
            screen: None,
            library_area: None,
            no_bar: false,
            bar_width_given: false,
            transient: None,
            update: None,
            eq_presets,
            eq_auto,
            bookmarks,
            history,
            scanned,
            scan: Default::default(),
            vis: Vis::new(),
            ui: Vec::new(),
            in_tray: false,
            quit: false,
            events,
            meta_tx,
            tag_cache,
            tag_cache_gen: (0, 0, 0),
            sources,
            decoders: Decoders::default(),
            plugins: Default::default(),
            error_skips: 0,
            last_dir: None,
            pl_dirty: 0,
            pl_saved: 0,
            pl_seen: 0,
            tags_generation: 0,
            now_cover: crate::fileinfo::OneCover::default(),
            info_file: None,
            tag_files: Vec::new(),
            organize: None,
        };
        let skin = m.settings().skin.clone();
        if !skin.is_empty() {
            m.set_skin(Some(PathBuf::from(skin)));
        }
        m.push_engine_settings();
        m.load_plugins();
        m
    }

    pub fn settings(&self) -> &Settings {
        &self.config.settings
    }

    pub fn settings_mut(&mut self) -> &mut Settings {
        &mut self.config.settings
    }

    pub fn events(&self) -> &Events {
        &self.events
    }

    /// What sources need from the settings.
    pub(crate) fn source_context(&self) -> Context {
        Context {
            proxy: self.settings().proxy.clone(),
            soundfont: self.settings().soundfont.clone(),
            decoders: self.decoders.clone(),
            scanned: self.scanned.clone(),
            read_ahead_mb: NonZeroU32::new(self.settings().read_ahead_mb).unwrap_or(DEFAULT_READ_AHEAD_MB),
            stream_buffer_s: NonZeroU32::new(self.settings().stream_buffer_s).unwrap_or(DEFAULT_STREAM_BUFFER_S),
            listed: Arc::default(),
        }
    }

    pub fn push_engine_settings(&mut self) {
        let s = self.settings().clone();
        self.engine.send(EngineCmd::Volume(s.volume as u8));
        self.engine.send(EngineCmd::Balance(s.balance as i8));
        self.engine.send(EngineCmd::Config {
            device: s.output_device.clone(),
            buffer_ms: s.buffer_ms,
            fade_ms: s.fade_ms,
            crossfade_ms: s.crossfade_ms,
            cx: self.source_context(),
        });
        self.engine.send(EngineCmd::ListenedAt(s.listen_percent as u8));
        self.engine.send(EngineCmd::ReplayGain(ReplayGainSettings {
            enabled: s.replaygain,
            album: s.replaygain_mode == 1,
            preamp_db: s.replaygain_preamp,
            non_rg_db: s.replaygain_non_rg_gain,
        }));
        self.push_eq();
    }

    pub fn eq_settings(&self) -> EqSettings {
        let s = self.settings();
        EqSettings {
            enabled: s.use_eq,
            iso: s.eq_frequencies == 1,
            limiter: s.eq_limiter,
            bands_db: s.eq_bands().map(eqf::value_to_db),
            preamp_db: eqf::value_to_db(s.preamp as u8),
        }
    }

    pub fn push_eq(&mut self) {
        let eq = self.eq_settings();
        self.engine.send(EngineCmd::Eq(eq));
    }

    pub fn state(&self) -> PlayState {
        self.engine.shared().state()
    }

    pub fn flash(&mut self, text: impl Into<String>) {
        self.transient = Some((text.into(), Instant::now() + Duration::from_millis(1500)));
    }

    // --- playlist ------------------------------------------------------------

    pub fn add(&mut self, locations: Vec<String>, mode: AddMode) {
        // Skin archives are installed, not queued.
        let (skins, locations): (Vec<String>, Vec<String>) =
            locations.into_iter().partition(|l| !is_url(l) && popamp_skin::is_skin_archive(Path::new(l)));
        if let Some(skin) = skins.last() {
            self.install_skin(Path::new(skin));
        }
        if locations.is_empty() {
            return;
        }
        if let Some(first) = locations.iter().find(|l| popamp_core::playlist::is_file(l)) {
            // The folder that holds it: a file's neighbours, or the folder
            // beside the one picked, are a click away next time.
            self.last_dir = Path::new(first).parent().map(Path::to_path_buf);
        }
        let events = self.events.clone();
        let (sources, cx) = (self.sources.clone(), self.source_context());
        let _ = std::thread::Builder::new().name("popamp-expand".into()).spawn(move || {
            let items = expand(&sources, locations, &cx);
            events.send(AppEvent::Expanded { items, mode });
        });
    }

    /// Like `add`, but expands the locations and reads their tags on this
    /// thread. For headless rendering, which has no event loop to wait on.
    pub fn add_now(&mut self, locations: Vec<String>, mode: AddMode) {
        if locations.is_empty() {
            return;
        }
        let items = expand(&self.sources, locations, &self.source_context());
        self.on_expanded(items, mode);
        let local: Vec<(u64, String)> =
            self.playlist.entries().iter().filter(|e| e.is_file()).map(|e| (e.id, e.location.clone())).collect();
        for (id, path) in local {
            if let Some(res) = self.sources.of_now(&path).describe(&path) {
                self.on_meta(id, res, None);
            }
        }
    }

    pub fn on_expanded(&mut self, items: Vec<Item>, mode: AddMode) {
        if mode == AddMode::ReplaceAndPlay {
            if let Some(waiting) = self.opening.take().filter(|w| !w.is_empty()) {
                self.add(waiting, AddMode::Append);
            }
        }
        let mut entries: Vec<Entry> = items.into_iter().map(Entry::from).collect();
        if entries.is_empty() {
            self.flash(tr!("player.nothingToAdd"));
            return;
        }
        self.ask_meta(&mut entries);
        let first_id = entries[0].id;
        match mode {
            AddMode::ReplaceAndPlay => {
                self.engine.send(EngineCmd::Stop);
                self.playlist.clear();
                self.playlist.extend(entries);
            }
            AddMode::Append => self.playlist.extend(entries),
            AddMode::PlayNext => {
                let ids: Vec<u64> = entries.iter().map(|e| e.id).collect();
                self.playlist.extend(entries);
                self.queue_first(&ids);
            }
            AddMode::Insert(at) => self.playlist.insert(at, entries),
        }
        self.pl_dirty += 1;
        if mode == AddMode::ReplaceAndPlay {
            if let Some(i) = self.playlist.index_of_id(first_id) {
                self.play_index(i);
            }
        } else {
            self.update_next();
        }
    }

    /// Gives `entries` their tags: what the library holds at once, the
    /// rest from the tag workers, which read a file again only when it
    /// changed since `tag_cache` got its tags. A big playlist then starts
    /// without reading every file again (#112); the library's scan keeps
    /// its own tags up to date.
    fn ask_meta(&self, entries: &mut [Entry]) {
        let fmt = &self.format;
        let tags = self.library.lib.tags_by_path();
        let cached: HashMap<&str, &Track> = self.tag_cache.tracks.iter().map(|t| (t.path.as_str(), t)).collect();
        for e in entries.iter_mut().filter(|e| wants_meta(e)) {
            match tags.get(e.location.as_str()) {
                Some(&meta) => {
                    e.length_ms = meta.length_ms.or(e.length_ms);
                    e.meta = Some(Arc::new(meta.clone()));
                    e.refresh_display(fmt);
                }
                None => {
                    let before = cached.get(e.location.as_str()).map(|&t| t.clone());
                    let _ = self.meta_tx.send((e.id, e.location.clone(), before));
                }
            }
        }
    }

    /// Gives the playlist's tracks the library's tags where a scan found
    /// them changed.
    pub fn playlist_follows_library(&mut self) {
        let fmt = self.format.clone();
        let tags = self.library.lib.tags_by_path();
        let mut changed = false;
        for e in self.playlist.entries_mut() {
            let Some(&meta) = tags.get(e.location.as_str()) else { continue };
            if e.meta.as_deref().is_some_and(|m| m != meta) {
                e.length_ms = meta.length_ms.or(e.length_ms);
                e.meta = Some(Arc::new(meta.clone()));
                e.refresh_display(&fmt);
                changed = true;
            }
        }
        if changed {
            self.pl_dirty += 1;
        }
    }

    pub fn on_meta(&mut self, id: u64, meta: Result<TrackMeta, String>, stamp: Option<Stamp>) {
        let fmt = self.format.clone();
        if let Some(e) = self.playlist.find_mut_by_id(id) {
            match meta {
                Ok(m) => {
                    if let Some(stamp) = stamp {
                        let track = Track::new(e.location.clone(), stamp, 0, &m);
                        let cache = &mut self.tag_cache.tracks;
                        match cache.iter_mut().find(|t| t.path == e.location) {
                            Some(t) if *t == track => {}
                            Some(t) => *t = track,
                            None => cache.push(track),
                        }
                        self.tag_cache_gen.0 += 1;
                    }
                    e.length_ms = m.length_ms.or(e.length_ms);
                    e.meta = Some(Arc::new(m));
                    e.refresh_display(&fmt);
                }
                Err(err) => log::debug!("no tags for {}: {err}", e.location),
            }
            self.pl_dirty += 1;
        }
    }

    /// Looks on the disk, away from the window (a sleeping disk takes
    /// seconds to wake), for which of `locations` are gone; tells with
    /// `AppEvent::Missing`.
    fn look_for_missing(&self, locations: Vec<String>) {
        let events = self.events.clone();
        let _ = std::thread::Builder::new().name("popamp-missing".into()).spawn(move || {
            events.send(AppEvent::Missing(gone_files(&locations)));
        });
    }

    /// The playlist's files at `gone` are not there: they show as missing.
    pub fn on_missing(&mut self, gone: Vec<String>) {
        let gone: std::collections::HashSet<String> = gone.into_iter().collect();
        self.playlist.mark_missing(|location| gone.contains(location));
        self.pl_dirty += 1;
    }

    pub fn set_title_format(&mut self, fmt: &str) {
        self.settings_mut().titlefmt = fmt.to_string();
        self.format = Format::cached(fmt);
        let f = self.format.clone();
        self.playlist.refresh_all_displays(&f);
        self.pl_dirty += 1;
    }

    pub fn save_playlist_file(&self, path: &Path) -> std::io::Result<()> {
        plformats::write_file(path, &plformats::items_from_entries(self.playlist.entries()))
    }

    pub fn load_session(&mut self) {
        let path = self.paths.playlist_file();
        if let Ok(items) = plformats::read_file(&path) {
            let mut entries: Vec<Entry> = items.into_iter().map(Entry::from).collect();
            self.ask_meta(&mut entries);
            self.look_for_missing(entries.iter().map(|e| e.location.clone()).collect());
            self.playlist.extend(entries);
            let pos = self.settings().plpos.max(0) as usize;
            if pos < self.playlist.len() {
                self.playlist.set_current(Some(pos));
                self.playlist.cursor = pos;
            }
            self.pl_dirty += 1;
        }
        (self.pl_saved, self.pl_seen) = (self.playlist.version(), self.playlist.version());
    }

    pub fn save_session(&mut self) {
        self.note_places();
        self.save_session_playlist();
        if let Err(e) = self.config.save() {
            log::warn!("cannot save settings to {}: {e}", self.config.path().display());
        }
    }

    /// Writes changed settings, sliders once they keep still (see
    /// [`popamp_core::config::Config::save_when_due`]), and a changed
    /// playlist once it kept still since the last call: one being filled
    /// is written when full. A shutdown or a crash then keeps both.
    pub fn save_due_settings(&mut self) {
        let version = self.playlist.version();
        if version != self.pl_saved && version == self.pl_seen {
            self.save_session_playlist();
        }
        self.pl_seen = version;
        let (now, written, seen) = self.tag_cache_gen;
        if now != written && now == seen {
            self.save_tag_cache();
        }
        self.tag_cache_gen.2 = now;
        self.note_places();
        if let Err(e) = self.config.save_when_due(std::time::Instant::now()) {
            log::warn!("cannot save settings to {}: {e}", self.config.path().display());
        }
    }

    fn save_session_playlist(&mut self) {
        self.pl_saved = self.playlist.version();
        if let Err(e) = self.save_playlist_file(&self.paths.playlist_file()) {
            log::warn!("cannot save playlist: {e}");
        }
        self.save_tag_cache();
    }

    /// Writes `tag_cache` when it changed, only with the files the
    /// playlist has and the library does not.
    fn save_tag_cache(&mut self) {
        let here: std::collections::HashSet<&str> = self.playlist.entries().iter().map(|e| e.location.as_str()).collect();
        let lib = self.library.lib.tags_by_path();
        let before = self.tag_cache.tracks.len();
        self.tag_cache.tracks.retain(|t| here.contains(t.path.as_str()) && !lib.contains_key(t.path.as_str()));
        if self.tag_cache_gen.0 == self.tag_cache_gen.1 && self.tag_cache.tracks.len() == before {
            return;
        }
        self.tag_cache_gen.1 = self.tag_cache_gen.0;
        if let Err(e) = self.tag_cache.save(&self.paths.tags_file()) {
            log::warn!("cannot save {}: {e}", self.paths.tags_file().display());
        }
    }

    /// Puts the playlist's current track and the library's tree in the
    /// settings.
    fn note_places(&mut self) {
        self.settings_mut().plpos = self.playlist.current().unwrap_or(0) as i32;
        (self.config.settings.ml_tree, self.config.settings.ml_view) = self.library.tree_state();
    }

    // --- playback -----------------------------------------------------------

    /// The list the player plays from now.
    pub fn playing_list(&self) -> &Playlist {
        self.list(self.source)
    }

    fn list(&self, source: Source) -> &Playlist {
        match source {
            Source::Playlist => &self.playlist,
            Source::Library => &self.lib_queue,
        }
    }

    fn list_mut(&mut self, source: Source) -> &mut Playlist {
        match source {
            Source::Playlist => &mut self.playlist,
            Source::Library => &mut self.lib_queue,
        }
    }

    /// The track the player is at: playing, paused, or next to play.
    pub fn playing_entry(&self) -> Option<&Entry> {
        self.playing_list().current_entry()
    }

    /// The entry with `id` in either list.
    pub(crate) fn entry_by_id(&mut self, id: u64) -> Option<&mut Entry> {
        let in_playlist = self.playlist.index_of_id(id).is_some();
        if in_playlist {
            self.playlist.find_mut_by_id(id)
        } else {
            self.lib_queue.find_mut_by_id(id)
        }
    }

    pub fn play_index(&mut self, idx: usize) {
        self.play_in(Source::Playlist, idx);
    }

    /// Plays entry `idx` of the `source` list, which the player then goes on in.
    pub fn play_in(&mut self, source: Source, idx: usize) {
        let Some(e) = self.list(source).entry(idx) else { return };
        let (id, loc) = (e.id, e.location.clone());
        self.source = source;
        self.queue.retain(|&q| q != id);
        let list = self.list_mut(source);
        list.set_current(Some(idx));
        list.cursor = idx;
        self.status.stream_title = None;
        self.status.stream_name = None;
        if self.sources.of_now(&loc).slow() {
            self.flash(tr!("player.connecting"));
        }
        self.engine.send(EngineCmd::Open { id, location: loc, start_ms: 0 });
        self.pl_dirty += 1;
    }

    /// Tells the engine what to continue with when the current track ends.
    pub fn update_next(&mut self) {
        let s = self.settings();
        let (shuffle, repeat, adv) = (s.shuffle, s.repeat, s.pladv);
        if self.state() == PlayState::Stopped {
            return;
        }
        let next = if !adv || self.stop_after_current {
            None
        } else if let Some(i) = self.queued() {
            self.playlist.entry(i).map(|e| (e.id, e.location.clone()))
        } else {
            let list = self.list_mut(self.source);
            list.next_index(shuffle, repeat).and_then(|i| list.entry(i)).map(|e| (e.id, e.location.clone()))
        };
        self.engine.send(EngineCmd::SetNext(next));
    }

    pub fn play(&mut self) {
        match self.state() {
            PlayState::Paused => self.engine.send(EngineCmd::Pause(false)),
            _ => {
                let list = self.playing_list();
                let idx = list.current().or(if list.is_empty() { None } else { Some(0) });
                match idx {
                    Some(i) => self.play_in(self.source, i),
                    None => self.request_dialog(DialogKind::OpenFiles { play: true }),
                }
            }
        }
    }

    pub fn pause_toggle(&mut self) {
        match self.state() {
            PlayState::Playing => self.engine.send(EngineCmd::Pause(true)),
            PlayState::Paused => self.engine.send(EngineCmd::Pause(false)),
            PlayState::Stopped => {}
        }
    }

    pub fn next(&mut self) {
        let s = self.settings();
        let (shuffle, repeat) = (s.shuffle, s.repeat);
        if let Some(i) = self.queued() {
            return self.go_to_in(Source::Playlist, i);
        }
        // Manual "next" always wraps, like the original.
        if let Some(i) = self.list_mut(self.source).next_index(shuffle, true).or(if repeat { Some(0) } else { None }) {
            self.go_to(i);
        }
    }

    pub fn prev(&mut self) {
        let s = self.settings();
        let shuffle = s.shuffle;
        if let Some(i) = self.list_mut(self.source).prev_index(shuffle, true) {
            self.go_to(i);
        }
    }

    /// Plays `i` if something is playing, otherwise just selects it.
    fn go_to(&mut self, i: usize) {
        self.go_to_in(self.source, i);
    }

    /// Plays entry `i` of `source` if something is playing, otherwise just
    /// selects it there.
    fn go_to_in(&mut self, source: Source, i: usize) {
        if self.state() == PlayState::Stopped {
            self.source = source;
            let list = self.list_mut(source);
            list.set_current(Some(i));
            list.cursor = i;
            self.pl_dirty += 1;
        } else {
            self.play_in(source, i);
        }
    }

    /// Queues the playlist entries `ids` at the end, or takes those
    /// queued already off.
    pub fn queue_toggle(&mut self, ids: &[u64]) {
        for &id in ids {
            match self.queue.iter().position(|&q| q == id) {
                Some(at) => {
                    self.queue.remove(at);
                }
                None => self.queue.push(id),
            }
        }
        self.queue_changed();
    }

    /// Puts the playlist entries `ids` at the front of the queue, in order.
    pub fn queue_first(&mut self, ids: &[u64]) {
        self.queue.retain(|q| !ids.contains(q));
        self.queue.splice(0..0, ids.iter().copied());
        self.queue_changed();
    }

    /// Where entry `id` stands in the queue, 1 for the next to play.
    pub fn queue_position(&self, id: u64) -> Option<usize> {
        self.queue.iter().position(|&q| q == id).map(|at| at + 1)
    }

    /// What playlist row `i` shows before its time: its place in the
    /// queue as "[2] ", or nothing.
    pub fn queue_mark(&self, i: usize) -> String {
        let place = self.playlist.entry(i).and_then(|e| self.queue_position(e.id));
        place.map(|n| format!("[{n}] ")).unwrap_or_default()
    }

    /// The ids of the playlist's selected entries, top to bottom.
    fn selected_ids(&self) -> Vec<u64> {
        self.playlist.selected_indices().into_iter().filter_map(|i| self.playlist.entry(i)).map(|e| e.id).collect()
    }

    fn queue_changed(&mut self) {
        self.pl_dirty += 1;
        self.update_next();
    }

    /// The playlist index of the next queued track, passing over (and
    /// dropping) those gone from the playlist.
    fn queued(&mut self) -> Option<usize> {
        while let Some(&id) = self.queue.first() {
            if let Some(i) = self.playlist.index_of_id(id) {
                return Some(i);
            }
            self.queue.remove(0);
        }
        None
    }

    pub fn seek_relative(&mut self, delta_ms: i64) {
        if self.state() == PlayState::Stopped {
            return;
        }
        let pos = self.engine.position_ms() as i64;
        let len = self.engine.shared().length_ms().map(|l| l as i64).unwrap_or(i64::MAX);
        self.seek_to((pos + delta_ms).clamp(0, len.saturating_sub(500).max(0)) as u64);
    }

    pub fn seek_to(&mut self, ms: u64) {
        if self.state() != PlayState::Stopped {
            self.engine.send(EngineCmd::Seek(ms));
            self.tell_panels_seek(ms);
        }
    }

    pub fn set_volume(&mut self, v: i32) {
        let v = v.clamp(0, 255);
        self.settings_mut().volume = v;
        self.engine.send(EngineCmd::Volume(v as u8));
        self.flash(tr!("player.volumePct", pct = (v * 100 + 127) / 255));
    }

    pub fn set_balance(&mut self, b: i32) {
        let b = b.clamp(-127, 127);
        self.settings_mut().balance = b;
        self.engine.send(EngineCmd::Balance(b as i8));
        let pct = (b.abs() * 100 + 63) / 127;
        self.flash(match b {
            0 => tr!("player.balanceCenter").to_string(),
            b if b < 0 => tr!("player.balancePctLeft", pct),
            _ => tr!("player.balancePctRight", pct),
        });
    }

    pub fn on_engine(&mut self, ev: EngineEvent) {
        match ev {
            EngineEvent::Started { id, info, meta, stream } => {
                self.end_recording();
                self.record = stream.as_ref().and_then(|s| s.record_as).map(|ext| crate::recording::Record { ext, to: None });
                self.track_started(id, info, meta, stream.and_then(|s| s.name))
            }
            EngineEvent::TrackChanged { id, info, meta } => {
                // A queued track is in the playlist, whichever list played.
                if self.list(self.source).index_of_id(id).is_none() && self.playlist.index_of_id(id).is_some() {
                    self.source = Source::Playlist;
                }
                self.queue.retain(|&q| q != id);
                self.end_recording();
                self.record = None;
                let list = self.list_mut(self.source);
                if let Some(i) = list.index_of_id(id) {
                    list.set_current(Some(i));
                    list.cursor = i;
                }
                self.track_started(id, info, meta, None)
            }
            EngineEvent::Finished { .. } => {
                self.end_recording();
                self.record = None;
                self.stop_after_current = false;
                self.status.playing_id = None;
                // At the end of the list the cursor returns to the first entry.
                let (adv, repeat, shuffle) = (self.settings().pladv, self.settings().repeat, self.settings().shuffle);
                let list = self.list_mut(self.source);
                if !list.is_empty() && adv {
                    let last = list.current() == Some(list.len() - 1);
                    if last && !repeat && !shuffle {
                        list.set_current(Some(0));
                    }
                }
                self.pl_dirty += 1;
            }
            EngineEvent::Stopped => {
                self.end_recording();
                self.record = None;
                self.status.playing_id = None;
            }
            EngineEvent::RecordingFailed { message, .. } => {
                if let Some(r) = &mut self.record {
                    r.to = None;
                }
                self.flash(tr!("player.recordingFailed", message));
            }
            EngineEvent::Error { id, message } => {
                self.end_recording();
                self.record = None;
                self.flash(tr!("player.error", message));
                self.status.playing_id = None;
                let (source, shuffle, repeat) = (self.source, self.settings().shuffle, self.settings().repeat);
                let len = self.list(source).len();
                if self.settings().pladv && self.error_skips < len && len > 1 {
                    self.error_skips += 1;
                    if let Some(n) = self.queued() {
                        self.play_in(Source::Playlist, n);
                        return;
                    }
                    let list = self.list_mut(source);
                    if let Some(i) = list.index_of_id(id) {
                        list.set_current(Some(i));
                        if let Some(n) = list.next_index(shuffle, repeat) {
                            self.play_in(source, n);
                        }
                    }
                }
            }
            EngineEvent::StreamTitle { title, .. } => {
                self.status.stream_title = Some(title);
                if let Some(id) = self.status.playing_id {
                    self.tell_panels(id);
                }
            }
            EngineEvent::Listened { id } => self.listened(id),
        }
    }

    /// Starts recording the stream playing, or stops.
    fn toggle_recording(&mut self) {
        let Some(record) = &self.record else {
            return self.flash(tr!("player.cannotRecord"));
        };
        if record.to.is_some() {
            self.engine.send(EngineCmd::Record(None));
            return self.end_recording();
        }
        let station = self.station_name().unwrap_or_default();
        let folder = crate::recording::folder(&self.settings().record_folder, std::env::home_dir().as_deref());
        let name = crate::recording::file_name(&station, &jiff::Zoned::now(), record.ext);
        match crate::recording::create(&folder, &name) {
            Ok((path, file)) => {
                self.engine.send(EngineCmd::Record(Some(file)));
                self.flash(tr!("player.recordingTo", name));
                self.record = self.record.take().map(|r| crate::recording::Record { to: Some(path), ..r });
            }
            Err(e) => self.flash(tr!("player.recordingFailed", message = e)),
        }
    }

    /// What the station playing is called: its title, else the name its
    /// server gives, else its site.
    fn station_name(&self) -> Option<String> {
        let entry = self.playing_entry()?;
        let titled = (entry.display != entry.location).then(|| entry.display.clone());
        let site = || entry.location.split_once("://").and_then(|(_, rest)| rest.split(['/', ':', '?']).next()).map(str::to_string);
        titled.or_else(|| self.status.stream_name.clone()).or_else(site)
    }

    /// Tells where the recording that ends was saved.
    fn end_recording(&mut self) {
        if let Some(path) = self.record.as_mut().and_then(|r| r.to.take()) {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.flash(tr!("player.recordingSaved", name));
        }
    }

    fn track_started(&mut self, id: u64, info: StreamInfo, meta: TrackMeta, stream_name: Option<String>) {
        self.error_skips = 0;
        self.status.playing_id = Some(id);
        self.status.info = Some(info.clone());
        if stream_name.is_some() {
            self.status.stream_name = stream_name;
        }
        let fmt = self.format.clone();
        let autoload = self.settings().autoload_eq;
        let mut file_name = None;
        if let Some(e) = self.entry_by_id(id) {
            if e.meta.is_none() || e.length_ms.is_none() {
                e.length_ms = info.length_ms.or(e.length_ms);
                if e.is_file() || meta.title.is_some() {
                    e.meta = Some(Arc::new(meta));
                }
                e.refresh_display(&fmt);
            }
            file_name = Some(e.location.rsplit('/').next().unwrap_or("").to_string());
            let played = Played { at: history::now(), location: e.location.clone(), title: e.display.clone() };
            self.history.record(&self.paths.history_file(), played);
        }
        self.tell_station(id);
        self.tell_panels(id);
        if autoload {
            if let Some(name) = file_name {
                if let Some(p) = self.eq_auto.iter().find(|p| p.name.eq_ignore_ascii_case(&name)).cloned() {
                    self.apply_preset(&p);
                }
            }
        }
        self.pl_dirty += 1;
        self.update_next();
    }

    /// Counts a play of a file heard long enough; streams have no stats.
    fn listened(&mut self, id: u64) {
        let Some(e) = self.entry_by_id(id) else { return };
        if !e.is_url() {
            let location = e.location.clone();
            self.library.lib.stats.record_play(&self.paths.stats_file(), &location, history::now());
            self.library.recount();
        }
    }

    /// The playing entry's title, or what a stream's connection is up to.
    pub fn current_title(&self) -> String {
        let Some(e) = self.playing_entry() else { return String::new() };
        match self.engine.shared().link() {
            Some(Link::Connecting) => return tr!("player.connecting").into(),
            Some(Link::Buffering(pct)) => return tr!("player.buffering", pct),
            Some(Link::Lost) => return tr!("player.disconnected").into(),
            None => {}
        }
        let title = match (&self.status.stream_title, self.status.playing_id == Some(e.id)) {
            (Some(t), true) => t.clone(),
            _ => e.display.clone(),
        };
        let idx = self.playing_list().current().unwrap_or(0) + 1;
        match e.length_ms {
            Some(l) => format!("{idx}. {title} ({})", format_duration_ms(l)),
            None => format!("{idx}. {title}"),
        }
    }

    // --- equalizer ----------------------------------------------------------

    pub fn set_eq_band(&mut self, band: usize, value: i32) {
        let mut bands = self.settings().eq_bands();
        bands[band] = value.clamp(0, 63) as u8;
        self.settings_mut().set_eq_bands(&bands);
        self.push_eq();
        self.flash(tr!("player.eqBandDb", db = format!("{:+.1}", eqf::value_to_db(bands[band]))));
    }

    pub fn set_preamp(&mut self, value: i32) {
        self.settings_mut().preamp = value.clamp(0, 63);
        self.push_eq();
        self.flash(tr!("player.preampDb", db = format!("{:+.1}", eqf::value_to_db(value.clamp(0, 63) as u8))));
    }

    pub fn apply_preset(&mut self, p: &Preset) {
        self.settings_mut().set_eq_bands(&p.bands);
        self.settings_mut().preamp = p.preamp as i32;
        self.push_eq();
    }

    pub fn current_preset(&self, name: &str) -> Preset {
        Preset { name: name.to_string(), bands: self.settings().eq_bands(), preamp: self.settings().preamp as u8 }
    }

    /// Plays a track from the history: from the playlist when it is there,
    /// else added to its end.
    pub fn play_again(&mut self, played: &Played) {
        let at = self.playlist.entries().iter().position(|e| e.location == played.location);
        let at = at.unwrap_or_else(|| {
            let item =
                Item { location: played.location.clone(), meta: TrackMeta { title: Some(played.title.clone()), ..TrackMeta::default() } };
            self.on_expanded(vec![item], AddMode::Append);
            self.playlist.len() - 1
        });
        self.play_index(at);
    }

    // --- bookmarks ---------------------------------------------------------------

    fn add_bookmarks(&mut self, entries: &[Entry]) {
        if entries.is_empty() {
            return;
        }
        self.bookmarks.extend(plformats::items_from_entries(entries));
        self.save_bookmarks();
        self.flash(trn!(entries.len(), "menu.bookmarks.nBookmarksAdded"));
    }

    pub fn remove_bookmark(&mut self, i: usize) {
        if i < self.bookmarks.len() {
            self.bookmarks.remove(i);
            self.save_bookmarks();
        }
    }

    fn save_bookmarks(&self) {
        if let Err(e) = plformats::write_file(&self.paths.bookmarks_file(), &self.bookmarks) {
            log::warn!("cannot save bookmarks: {e}");
        }
    }

    /// "Bookmarks" in the main menu: managing them, then one item each.
    pub fn bookmarks_menu(&self) -> Vec<MenuItem> {
        use Command as C;
        let mut v = vec![
            MenuItem::cmd(tr!("menu.bookmarks.addCurrentAsBookmark"), "Alt+I", C::AddBookmark),
            MenuItem::cmd(tr!("menu.bookmarks.removeBookmark"), "Ctrl+Alt+I", C::RemoveBookmark),
        ];
        if !self.bookmarks.is_empty() {
            v.push(MenuItem::sep());
            v.extend(self.bookmarks.iter().enumerate().map(|(i, b)| MenuItem::action(&bookmark_label(b), "", MenuAction::PlayBookmark(i))));
        }
        v
    }

    fn save_eq_libraries(&self) {
        if let Err(e) = eqf::write_file(&self.paths.eq_library(), &self.eq_presets) {
            log::warn!("cannot save EQ presets: {e}");
        }
        if let Err(e) = eqf::write_file(&self.paths.eq_auto_library(), &self.eq_auto) {
            log::warn!("cannot save EQ auto presets: {e}");
        }
    }

    // --- skins ---------------------------------------------------------------

    pub fn set_skin(&mut self, path: Option<PathBuf>) {
        match &path {
            None => self.skin = self.builtin_skin(),
            Some(p) => match self.load_skin(p) {
                Ok(s) => self.skin = s,
                Err(e) => {
                    self.flash(tr!("player.skinError", e));
                    return;
                }
            },
        }
        self.warn_of_taken_hotkeys();
        self.settings_mut().skin = path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        self.skin_changed_at = path.as_deref().and_then(popamp_skin::changed_at);
        self.skin_path = path;
        self.ui.push(UiReq::SkinChanged);
    }

    /// Loads the skin again when its files have changed since, so a skin
    /// author sees each edit; a broken edit keeps the skin on screen.
    pub fn reload_skin_if_changed(&mut self) {
        let Some(path) = self.skin_path.clone() else { return };
        let now = popamp_skin::changed_at(&path);
        if now == self.skin_changed_at {
            return;
        }
        self.skin_changed_at = now;
        self.reload_skin(&path);
    }

    /// The skin that draws window `key`: the player's, or the built-in one
    /// for a plug-in window the player's skin has no frame for.
    pub fn skin_of(&self, key: WindowKey) -> &Skin {
        match self.skin.layout.window(key) {
            None if key == WindowKey::Plugin => self.builtin_frame.get_or_init(|| Skin::builtin_vector(None)),
            _ => &self.skin,
        }
    }

    /// How the skin that draws window `key` describes it.
    pub fn window_def(&self, key: WindowKey) -> Option<&popamp_skin::layout::WindowDef> {
        self.skin_of(key).layout.window(key)
    }

    /// How window `slot` is drawn: as the skin describes its kind, or, for
    /// a plug-in's panel without a frame, as the panel alone.
    pub fn slot_def(&self, slot: crate::win_slot::WinSlot) -> Option<&popamp_skin::layout::WindowDef> {
        slot.plugin_index().and_then(|n| self.plugin_window_def(n)).or_else(|| self.window_def(slot.def()))
    }

    /// The built-in skin with the colour set the user picked.
    fn builtin_skin(&self) -> Skin {
        as_set(self.settings(), Skin::builtin_vector(Some(&self.settings().skin_colors)))
    }

    /// Loads the skin with the colour set the user picked.
    pub fn load_skin(&self, path: &std::path::Path) -> Result<Skin, String> {
        Skin::load(path, Some(&self.settings().skin_colors)).map(|s| as_set(self.settings(), s))
    }

    /// Reads the skin on screen again, for a setting that changes how it
    /// is built: its colours, or the library's top strip.
    pub fn reload_current_skin(&mut self) {
        match self.skin_path.clone() {
            Some(path) => self.reload_skin(&path),
            None => {
                self.skin = self.builtin_skin();
                self.ui.push(UiReq::SkinChanged);
            }
        }
    }

    fn reload_skin(&mut self, path: &std::path::Path) {
        match self.load_skin(path) {
            Ok(s) => {
                self.skin = s;
                self.warn_of_taken_hotkeys();
                self.ui.push(UiReq::SkinChanged);
            }
            Err(e) => {
                log::warn!("{e}");
                self.flash(tr!("player.skinError", e));
            }
        }
    }

    // --- dialogs ---------------------------------------------------------------

    fn start_dir(&self) -> Option<PathBuf> {
        self.last_dir.clone().or_else(|| {
            std::env::home_dir().map(|h| {
                let music = h.join("Music");
                if music.is_dir() {
                    music
                } else {
                    h
                }
            })
        })
    }

    pub fn request_dialog(&mut self, kind: DialogKind) {
        let own = popamp_core::audio_extensions().chain(["m3u", "m3u8", "pls", "xspf", "cue"]).map(|e| format!("*.{e}"));
        let media_filter: Vec<String> = own.chain(self.decoders.extensions().iter().map(|e| format!("*.{e}"))).collect();
        let start = self.start_dir();
        let req = match &kind {
            DialogKind::OpenFiles { .. } => {
                Request::Files { title: tr!("dialog.openFiles").into(), multiple: true, filter: media_filter, start }
            }
            DialogKind::OpenFolder { .. } => Request::Folder { title: tr!("dialog.openFolder").into(), multiple: true, start },
            DialogKind::LibraryFolder => {
                Request::Folder { title: tr!("dialog.addLibraryFolders").into(), multiple: true, start: self.library_start().or(start) }
            }
            DialogKind::OpenUrl { .. } => {
                Request::Entry { title: tr!("dialog.openURL").into(), text: tr!("dialog.openUrlPrompt").into(), initial: String::new() }
            }
            DialogKind::LoadPlaylist => Request::Files {
                title: tr!("dialog.loadPlaylist").into(),
                multiple: false,
                filter: ["*.m3u", "*.m3u8", "*.pls", "*.xspf"].map(String::from).to_vec(),
                start,
            },
            DialogKind::SavePlaylist => Request::Save { title: tr!("dialog.savePlaylist").into(), name: "playlist.m3u8".into(), start },
            DialogKind::SaveHtml => Request::Save { title: tr!("dialog.generateHtmlPlaylist").into(), name: "playlist.html".into(), start },
            DialogKind::JumpToTime => {
                let len = self.engine.shared().length_ms().map(format_duration_ms).unwrap_or_else(|| "?".into());
                Request::Entry { title: tr!("dialog.jumpToTime").into(), text: tr!("dialog.jumpToTimePrompt", len), initial: String::new() }
            }
            DialogKind::EditEntry { id } => {
                let loc =
                    self.playlist.index_of_id(*id).and_then(|i| self.playlist.entry(i)).map(|e| e.location.clone()).unwrap_or_default();
                Request::Entry { title: tr!("dialog.editPlaylistEntry").into(), text: tr!("dialog.location").into(), initial: loc }
            }
            DialogKind::RemoveBookmark => Request::List {
                title: tr!("dialog.removeBookmark").into(),
                column: tr!("dialog.bookmark").into(),
                rows: self.bookmarks.iter().map(bookmark_label).collect(),
            },
            DialogKind::EqLoadPreset { auto } | DialogKind::EqDeletePreset { auto } => {
                let list = if *auto { &self.eq_auto } else { &self.eq_presets };
                Request::List {
                    title: tr!("dialog.eqPresets").into(),
                    column: tr!("dialog.preset").into(),
                    rows: list.iter().map(|p| p.name.clone()).collect(),
                }
            }
            DialogKind::EqSavePreset { auto } => {
                let initial = if *auto {
                    self.playing_entry().map(|e| e.location.rsplit('/').next().unwrap_or("").to_string()).unwrap_or_default()
                } else {
                    String::new()
                };
                Request::Entry { title: tr!("dialog.saveEQPreset").into(), text: tr!("dialog.presetName").into(), initial }
            }
            DialogKind::EqImport => Request::Files {
                title: tr!("dialog.loadEQPresetFile").into(),
                multiple: false,
                filter: vec!["*.eqf".into(), "*.q1".into()],
                start,
            },
            DialogKind::EqExport => Request::Save { title: tr!("dialog.saveEQPresetFile").into(), name: "preset.eqf".into(), start },
            DialogKind::InstallSkin => Request::Files {
                title: tr!("dialog.installSkin").into(),
                multiple: false,
                filter: popamp_skin::ARCHIVE_EXTENSIONS
                    .iter()
                    .chain(&["zip"])
                    .map(|e| format!("*.{e}"))
                    .chain([popamp_skin::vector::FILE.to_string()])
                    .collect(),
                start,
            },
            // A message carries its own text: see `C::About`.
            DialogKind::Info => return,
            DialogKind::PickCover { dir } => Request::Files {
                title: tr!("dialog.chooseCoverPicture").into(),
                multiple: false,
                filter: ["jpg", "jpeg", "png", "gif", "bmp"].iter().map(|e| format!("*.{e}")).collect(),
                start: dir.clone(),
            },
            DialogKind::Plugin(d) => d.request(),
            DialogKind::NewPlaylist => {
                Request::Entry { title: tr!("dialog.newPlaylist").into(), text: tr!("dialog.playlistName").into(), initial: String::new() }
            }
            DialogKind::RenamePlaylist { index } => Request::Entry {
                title: tr!("dialog.renamePlaylist").into(),
                text: tr!("dialog.playlistName").into(),
                initial: self.library.plain.get(*index).map_or(String::new(), |l| l.name.clone()),
            },
            DialogKind::RenameTrack { path } => Request::Entry {
                title: tr!("dialog.renameTrack").into(),
                text: tr!("dialog.trackTitle").into(),
                initial: self.library.lib.tracks.iter().find(|t| t.path == *path).map_or(String::new(), |t| t.title().to_string()),
            },
            DialogKind::DeletePlaylist { index } => Request::Question {
                default_no: false,
                title: tr!("dialog.deletePlaylist").into(),
                text: tr!("dialog.deletePlaylistAsk", name = self.library.plain.get(*index).map_or("", |l| l.name.as_str())),
            },
            DialogKind::WriteCover { image, paths } => Request::Question {
                default_no: false,
                title: tr!("dialog.writeCover").into(),
                text: {
                    let name = |p: &str| popamp_core::library::file_name(p).to_string();
                    let some: Vec<String> = paths.iter().take(10).map(|p| name(p)).collect();
                    let more = if paths.len() > 10 { "\n…" } else { "" };
                    let files = format!("{}{more}", some.join("\n"));
                    let image = name(image);
                    trn!(paths.len(), "dialog.writeCoverAsk", image, files)
                },
            },
            DialogKind::DeleteSmart { index } => Request::Question {
                default_no: false,
                title: tr!("dialog.deleteSmartPlaylist").into(),
                text: tr!(
                    "dialog.deleteSmartPlaylistAsk",
                    name = self.library.smart.get(*index).map_or("", |l| crate::library::smart_name(&l.name))
                ),
            },
            DialogKind::ConfirmPhysicalRemove { paths } => {
                let files = paths.iter().take(10).cloned().collect::<Vec<_>>().join("\n");
                let text = if self.settings().delete_skip_trash {
                    trn!(paths.len(), "dialog.deleteFilesAsk", files = files)
                } else {
                    trn!(paths.len(), "dialog.trashFilesAsk", files = files)
                };
                Request::Question { default_no: false, title: tr!("dialog.deleteFiles").into(), text }
            }
        };
        self.ui.push(UiReq::Dialog(kind, req));
    }

    /// Name/value rows describing the selected (or else the playing) entry.
    /// The entry File info is about: the library track it was opened on,
    /// else the first selected one, else the current one.
    pub fn info_entry(&self) -> Option<&Entry> {
        if let Some(e) = &self.info_file {
            return Some(e);
        }
        let idx = self.playlist.selected_indices().first().copied().or(self.playlist.current());
        idx.and_then(|i| self.playlist.entry(i))
    }

    /// Opens File info on the tags of the files at `locations` at once.
    fn edit_tags(&mut self, locations: Vec<String>) {
        self.info_file = None;
        self.tag_files = locations.into_iter().filter(|l| popamp_core::playlist::is_file(l)).map(PathBuf::from).collect();
        if self.tag_files.is_empty() {
            return self.flash(tr!("fileInfo.selectFiles"));
        }
        self.ui.push(UiReq::Panel(PanelKind::FileInfo));
    }

    /// Popamp changed the tags of the file at `location`: its entries read
    /// them again, and covers are read again.
    pub fn tags_changed(&mut self, location: &str) {
        self.tags_generation += 1;
        self.now_cover.forget();
        self.library_retag(location);
        let fmt = self.format.clone();
        let ids: Vec<u64> = self.playlist.entries().iter().filter(|e| e.location == location).map(|e| e.id).collect();
        for id in ids {
            if let Some(e) = self.playlist.find_mut_by_id(id) {
                e.meta = None;
                e.refresh_display(&fmt);
                let _ = self.meta_tx.send((e.id, e.location.clone(), None));
            }
        }
        self.pl_dirty += 1;
    }

    pub fn file_info_fields(&self) -> Vec<(String, String)> {
        let Some(e) = self.info_entry() else { return vec![("".into(), tr!("fileInfo.noFileSelected").into())] };
        let mut rows = vec![(tr!("fileInfo.location").to_string(), e.location.clone())];
        match (&e.meta, &e.file_title) {
            (Some(m), _) => rows.extend(meta_rows(m)),
            (None, Some(t)) => rows.push((tr!("fileInfo.title").into(), t.clone())),
            (None, None) => {}
        }
        let mut push = |k: &str, v: String| rows.push((k.to_string(), v));
        if self.status.playing_id == Some(e.id) {
            if let Some(n) = &self.status.stream_name {
                push(tr!("fileInfo.station"), n.clone());
            }
            if let Some(t) = &self.status.stream_title {
                push(tr!("fileInfo.nowPlaying"), t.clone());
            }
        }
        rows
    }

    pub fn on_dialog(&mut self, r: DialogResult) {
        let first = r.values.first().cloned();
        match r.kind {
            DialogKind::OpenFiles { play } | DialogKind::OpenFolder { play } | DialogKind::OpenUrl { play } => {
                let vals: Vec<String> = r.values.into_iter().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect();
                self.add(vals, if play { AddMode::ReplaceAndPlay } else { AddMode::Append });
            }
            DialogKind::LoadPlaylist => {
                if let Some(f) = first {
                    self.add(vec![f], AddMode::ReplaceAndPlay);
                }
            }
            DialogKind::SavePlaylist => {
                if let Some(f) = first {
                    let mut p = PathBuf::from(f);
                    if plformats::PlaylistFormat::from_path(&p).is_none() {
                        p.set_extension("m3u8");
                    }
                    if let Err(e) = self.save_playlist_file(&p) {
                        self.flash(tr!("dialog.saveFailed", e));
                    }
                }
            }
            DialogKind::SaveHtml => {
                if let Some(f) = first {
                    let mut p = PathBuf::from(f);
                    if p.extension().is_none() {
                        p.set_extension("html");
                    }
                    let html = plformats::html(&plformats::items_from_entries(self.playlist.entries()));
                    if let Err(e) = std::fs::write(&p, html) {
                        self.flash(tr!("dialog.saveFailed", e));
                    }
                }
            }
            DialogKind::JumpToTime => {
                if let Some(ms) = first.as_deref().and_then(crate::dialogs::parse_time) {
                    self.seek_to(ms);
                }
            }
            DialogKind::EditEntry { id } => {
                if let Some(loc) = first.filter(|l| !l.trim().is_empty()) {
                    let fmt = self.format.clone();
                    if let Some(e) = self.playlist.find_mut_by_id(id) {
                        e.location = loc.trim().to_string();
                        e.meta = None;
                        e.file_title = None;
                        e.refresh_display(&fmt);
                        if wants_meta(e) {
                            let _ = self.meta_tx.send((e.id, e.location.clone(), None));
                        }
                    }
                    self.pl_dirty += 1;
                }
            }
            DialogKind::EqLoadPreset { auto } => {
                let list = if auto { &self.eq_auto } else { &self.eq_presets };
                if let Some(p) = first.and_then(|s| s.trim().parse::<usize>().ok()).and_then(|i| list.get(i)).cloned() {
                    self.apply_preset(&p);
                }
            }
            DialogKind::RemoveBookmark => {
                if let Some(i) = first.and_then(|s| s.trim().parse::<usize>().ok()) {
                    self.remove_bookmark(i);
                }
            }
            DialogKind::EqDeletePreset { auto } => {
                if let Some(i) = first.and_then(|s| s.trim().parse::<usize>().ok()) {
                    let list = if auto { &mut self.eq_auto } else { &mut self.eq_presets };
                    if i < list.len() {
                        list.remove(i);
                        self.save_eq_libraries();
                    }
                }
            }
            DialogKind::EqSavePreset { auto } => {
                if let Some(name) = first.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                    let preset = self.current_preset(&name);
                    let list = if auto { &mut self.eq_auto } else { &mut self.eq_presets };
                    match list.iter_mut().find(|p| p.name.eq_ignore_ascii_case(&name)) {
                        Some(p) => *p = preset,
                        None => list.push(preset),
                    }
                    self.save_eq_libraries();
                }
            }
            DialogKind::EqImport => {
                if let Some(f) = first {
                    match eqf::read_file(Path::new(&f)) {
                        Ok(presets) if !presets.is_empty() => self.apply_preset(&presets[0]),
                        Ok(_) => self.flash(tr!("dialog.emptyEqFile")),
                        Err(e) => self.flash(tr!("dialog.eqFileError", e)),
                    }
                }
            }
            DialogKind::EqExport => {
                if let Some(f) = first {
                    let mut p = PathBuf::from(f);
                    if p.extension().is_none() {
                        p.set_extension("eqf");
                    }
                    let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    if let Err(e) = eqf::write_file(&p, &[self.current_preset(&name)]) {
                        self.flash(tr!("dialog.saveFailed", e));
                    }
                }
            }
            DialogKind::InstallSkin => {
                if let Some(f) = first {
                    self.install_skin(Path::new(&f));
                }
            }
            DialogKind::LibraryFolder => self.library_add_folders(&r.values),
            DialogKind::Info => {}
            // The File info window takes the picture (app.rs).
            DialogKind::PickCover { .. } => {}
            DialogKind::Plugin(d) => self.answer_plugin_dialog(d, first.as_deref() == Some("yes")),
            DialogKind::WriteCover { image, paths } => {
                if first.as_deref() == Some("yes") {
                    self.library_write_cover(&image, paths);
                }
            }
            DialogKind::DeleteSmart { index } => {
                if first.as_deref() == Some("yes") {
                    self.library_smart_remove(index);
                }
            }
            DialogKind::NewPlaylist => {
                if let Some(name) = first {
                    self.library_playlist_new(&name);
                }
            }
            DialogKind::RenamePlaylist { index } => {
                if let Some(name) = first {
                    self.library_playlist_rename(index, &name);
                }
            }
            DialogKind::RenameTrack { path } => {
                if let Some(title) = first {
                    self.library_rename(&path, &title);
                }
            }
            DialogKind::DeletePlaylist { index } => {
                if first.as_deref() == Some("yes") {
                    self.library_playlist_remove(index);
                }
            }
            DialogKind::ConfirmPhysicalRemove { paths } => {
                if first.as_deref() == Some("yes") {
                    self.delete_files(&paths);
                }
            }
        }
    }

    /// Asks whether to delete the files among `locations` from disk.
    fn ask_to_delete(&mut self, mut locations: Vec<String>) {
        locations.retain(|l| popamp_core::playlist::is_file(l));
        if !locations.is_empty() {
            self.request_dialog(DialogKind::ConfirmPhysicalRemove { paths: locations });
        }
    }

    /// Moves the files at `paths` to the system's trash, or deletes them
    /// for good when the settings say so, then forgets those gone: they
    /// leave the playlist, the library and its plays and ratings.
    pub(crate) fn delete_files(&mut self, paths: &[String]) {
        let skip_trash = self.settings().delete_skip_trash;
        let delete = |p: &String| {
            if skip_trash {
                std::fs::remove_file(p).map_err(|e| e.to_string())
            } else {
                trash::delete(p).map_err(|e| e.to_string())
            }
        };
        let gone: Vec<String> = paths
            .iter()
            .filter(|p| match delete(p) {
                Ok(()) => true,
                Err(e) => {
                    log::warn!("cannot delete {p}: {e}");
                    false
                }
            })
            .cloned()
            .collect();
        if gone.len() < paths.len() {
            self.flash(tr!("dialog.cannotDelete"));
        }
        self.playlist.remove_locations(&gone);
        self.lib_queue.remove_locations(&gone);
        self.library.lib.forget_files(&gone);
        self.save_library();
        if let Err(e) = self.library.lib.stats.save(&self.paths.stats_file()) {
            log::warn!("cannot save the play counts: {e}");
        }
        self.library.changed();
        self.pl_dirty += 1;
    }

    pub fn install_skin(&mut self, src: &Path) {
        // A skin's own skin.toml: its folder is the skin, put on where it is,
        // so a skin being made shows each change.
        if src.file_name().is_some_and(|n| n.eq_ignore_ascii_case(popamp_skin::vector::FILE)) {
            if let Some(folder) = src.parent() {
                self.set_skin(Some(folder.to_path_buf()));
            }
            return;
        }
        let dir = self.paths.skins_dir();
        let Some(name) = src.file_name() else { return };
        let dest = dir.join(name);
        let res = std::fs::create_dir_all(&dir).and_then(|_| if src != dest { std::fs::copy(src, &dest).map(|_| ()) } else { Ok(()) });
        match res {
            Ok(()) => self.set_skin(Some(dest)),
            Err(e) => self.flash(tr!("dialog.installFailed", e)),
        }
    }

    // --- commands ---------------------------------------------------------------

    pub fn exec(&mut self, cmd: Command) {
        use Command as C;
        match cmd {
            C::Exit => {
                self.quit = true;
                self.ui.push(UiReq::Quit);
            }
            // Translated by the window the element is in.
            C::CloseWindow | C::ToggleShade => {}
            C::Play => self.play(),
            C::Pause => self.pause_toggle(),
            C::PlayPause => match self.state() {
                PlayState::Stopped => self.play(),
                _ => self.pause_toggle(),
            },
            C::Stop => self.engine.send(EngineCmd::Stop),
            C::StopFadeout => self.engine.send(EngineCmd::StopFade),
            C::RecordStream => self.toggle_recording(),
            C::StopAfterCurrent => {
                self.stop_after_current = !self.stop_after_current;
                self.flash(if self.stop_after_current { tr!("player.stopAfterCurrentOn") } else { tr!("player.stopAfterCurrentOff") });
                self.update_next();
            }
            C::Next => self.next(),
            C::Previous => self.prev(),
            C::Back5s | C::Rewind5s => self.seek_relative(-5000),
            C::Fwd5s | C::Forward5s => self.seek_relative(5000),
            C::StartOfList => {
                if !self.playlist.is_empty() {
                    self.go_to(0)
                }
            }
            C::EndOfList => {
                if !self.playlist.is_empty() {
                    self.go_to(self.playlist.len() - 1)
                }
            }
            C::TenTracksBack | C::TenTracksForward => {
                if !self.playlist.is_empty() {
                    let cur = self.playlist.current().unwrap_or(0) as i64;
                    let d = if cmd == C::TenTracksBack { -10 } else { 10 };
                    self.go_to((cur + d).clamp(0, self.playlist.len() as i64 - 1) as usize);
                }
            }
            C::VolumeUp => self.set_volume(self.settings().volume + 5),
            C::VolumeDown => self.set_volume(self.settings().volume - 5),
            C::BalanceLeft => self.set_balance(self.settings().balance - 8),
            C::BalanceRight => self.set_balance(self.settings().balance + 8),
            C::ToggleRepeat => {
                let v = !self.settings().repeat;
                self.settings_mut().repeat = v;
                self.update_next();
            }
            C::ToggleShuffle => {
                let v = !self.settings().shuffle;
                self.settings_mut().shuffle = v;
                self.update_next();
            }
            C::ToggleManualAdvance => {
                let v = !self.settings().pladv;
                self.settings_mut().pladv = v;
                self.flash(if v { tr!("player.manualAdvanceOff") } else { tr!("player.manualAdvanceOn") });
                self.update_next();
            }
            C::OpenFile => self.request_dialog(DialogKind::OpenFiles { play: true }),
            C::OpenFolder => self.request_dialog(DialogKind::OpenFolder { play: true }),
            C::OpenUrl => self.request_dialog(DialogKind::OpenUrl { play: true }),
            C::PlAddFiles => self.request_dialog(DialogKind::OpenFiles { play: false }),
            C::PlAddFolder => self.request_dialog(DialogKind::OpenFolder { play: false }),
            C::PlAddUrl => self.request_dialog(DialogKind::OpenUrl { play: false }),
            C::PlaylistOpen => self.request_dialog(DialogKind::LoadPlaylist),
            C::PlaylistSave => self.request_dialog(DialogKind::SavePlaylist),
            C::JumpToTime => self.request_dialog(DialogKind::JumpToTime),
            C::JumpToFile => self.ui.push(UiReq::Panel(PanelKind::JumpToFile)),
            C::FileInfo => {
                self.info_file = None;
                self.tag_files.clear();
                self.ui.push(UiReq::Panel(PanelKind::FileInfo));
            }
            C::LibraryFileInfo => self.library_file_info(),
            C::LibraryOpenFolder => self.library_open_folder(),
            C::LibraryPlaylistNew => self.request_dialog(DialogKind::NewPlaylist),
            C::LibraryPlaylistRename => {
                if let Some(index) = self.library.plain_index() {
                    self.request_dialog(DialogKind::RenamePlaylist { index });
                }
            }
            C::LibraryPlaylistDelete => {
                if let Some(index) = self.library.plain_index() {
                    self.request_dialog(DialogKind::DeletePlaylist { index });
                }
            }
            C::LibraryPlaylistRemoveTracks => self.library_playlist_remove_tracks(),
            C::LibraryRenameTrack => {
                if let Some(path) = self.library.renamable() {
                    self.request_dialog(DialogKind::RenameTrack { path });
                }
            }
            C::LibraryCatalogRefresh => self.library.refresh_catalog_view(),
            C::LibraryDropOnPlaylist => self.library_drop_on_playlist(),
            C::PlGenerateHtml => self.request_dialog(DialogKind::SaveHtml),
            C::EqLoadDefault => {
                let p = self.settings().eq_default();
                self.apply_preset(&p);
            }
            C::EqSaveDefault => {
                let p = self.current_preset("Default");
                self.settings_mut().set_eq_default(&p);
            }
            C::AddBookmark => {
                let current = self.playing_entry().into_iter().cloned().collect::<Vec<_>>();
                self.add_bookmarks(&current);
            }
            C::BookmarkSelected => {
                let selected: Vec<Entry> = self.playlist.entries().iter().filter(|e| e.selected).cloned().collect();
                self.add_bookmarks(&selected);
            }
            C::RemoveBookmark => self.request_dialog(DialogKind::RemoveBookmark),
            C::EditPlaylistEntry => {
                let idx = self.playlist.selected_indices().first().copied().or(self.playlist.current());
                if let Some(id) = idx.and_then(|i| self.playlist.entry(i)).map(|e| e.id) {
                    self.request_dialog(DialogKind::EditEntry { id });
                }
            }
            C::SkinBrowser => self.ui.push(UiReq::Panel(PanelKind::SkinBrowser)),
            C::SkinMuseum => self.ui.push(UiReq::Panel(PanelKind::SkinMuseum)),
            C::Gallery => self.ui.push(UiReq::Panel(PanelKind::Gallery)),
            C::AlbumArt => self.ui.push(UiReq::Panel(PanelKind::AlbumArt)),
            C::History => self.ui.push(UiReq::Panel(PanelKind::History)),
            C::ScanReplayGain => self.scan_replaygain(),
            C::PlExploreFolder => self.explore_selected(),
            C::ToggleLibraryWindow => {
                let v = !self.settings().ml_open;
                self.settings_mut().ml_open = v;
                self.ui.push(UiReq::Layout);
            }
            C::LibraryPlay => self.library_play(),
            C::LibraryEnqueue => self.library_add(AddMode::Append),
            C::LibraryPlayNext => self.library_add(AddMode::PlayNext),
            C::PlQueueToggle => {
                let ids = self.selected_ids();
                self.queue_toggle(&ids);
            }
            C::PlPlayNext => {
                let ids = self.selected_ids();
                self.queue_first(&ids);
            }
            C::LibraryAudition => self.library_audition(),
            C::LibraryAddFolder => self.request_dialog(DialogKind::LibraryFolder),
            C::ArrangeTopLeft | C::ArrangeTopRight => {
                // A bar has its own place on the screen.
                if crate::bar::edge(self).is_none() {
                    self.ui.push(UiReq::Arrange(if cmd == C::ArrangeTopLeft { Corner::Left } else { Corner::Right }));
                }
            }
            C::LibraryRescan => self.library_rescan(crate::library::Reread::Every),
            C::LibraryRemoveFolder => self.library_remove_folder(),
            C::LibraryColumnArtist
            | C::LibraryColumnTitle
            | C::LibraryColumnAlbum
            | C::LibraryColumnTime
            | C::LibraryColumnGenre
            | C::LibraryColumnYear
            | C::LibraryColumnRating
            | C::LibraryColumnNumber
            | C::LibraryColumnFile
            | C::LibraryColumnComment
            | C::LibraryColumnBitrate
            | C::LibraryColumnPlays
            | C::LibraryColumnLastPlayed
            | C::LibraryColumnAdded
            | C::LibraryColumnAlbumArtist
            | C::LibraryColumnDisc
            | C::LibraryColumnComposer
            | C::LibraryColumnOriginalDate
            | C::LibraryColumnBpm
            | C::LibraryColumnLabel
            | C::LibraryColumnGrouping
            | C::LibraryColumnMusicBrainz
            | C::LibraryColumnCodec
            | C::LibraryColumnSampleRate
            | C::LibraryColumnChannels
            | C::LibraryColumnBitDepth
            | C::LibraryColumnTrackGain
            | C::LibraryColumnAlbumGain
            | C::LibraryColumnSize
            | C::LibraryColumnModified
            | C::LibraryColumnPublished
            | C::LibraryColumnPopularity
            | C::LibraryColumnDescription
            | C::LibraryColumnCountry
            | C::LibraryColumnLanguage
            | C::LibraryColumnHomepage
            | C::LibraryColumnsReset => {
                self.library_column_command(cmd);
            }
            C::PlRate0 => self.playlist_rate(0),
            C::PlRate1 => self.playlist_rate(1),
            C::PlRate2 => self.playlist_rate(2),
            C::PlRate3 => self.playlist_rate(3),
            C::PlRate4 => self.playlist_rate(4),
            C::PlRate5 => self.playlist_rate(5),
            C::LibraryRate0 => self.library_rate(0),
            C::LibraryRate1 => self.library_rate(1),
            C::LibraryRate2 => self.library_rate(2),
            C::LibraryRate3 => self.library_rate(3),
            C::LibraryRate4 => self.library_rate(4),
            C::LibraryRate5 => self.library_rate(5),
            C::LibrarySmartNew => self.library_smart_new(),
            C::LibrarySmartFromSearch => self.library_smart_from_search(),
            C::LibrarySmartEdit => self.library_smart_edit(),
            C::LibrarySmartDelete => self.library_smart_delete(),
            C::Plugins => self.open_plugins(),
            C::EqPresetLoad => self.request_dialog(DialogKind::EqLoadPreset { auto: false }),
            C::EqPresetSave => self.request_dialog(DialogKind::EqSavePreset { auto: false }),
            C::EqPresetDelete => self.request_dialog(DialogKind::EqDeletePreset { auto: false }),
            C::EqImportEqf => self.request_dialog(DialogKind::EqImport),
            C::EqExportEqf => self.request_dialog(DialogKind::EqExport),
            C::EqReset => {
                self.settings_mut().set_eq_bands(&[31; 10]);
                self.settings_mut().preamp = 31;
                self.push_eq();
            }
            C::ToggleEq => {
                let v = !self.settings().use_eq;
                self.settings_mut().use_eq = v;
                self.push_eq();
            }
            C::ToggleEqAutoload => {
                let v = !self.settings().autoload_eq;
                self.settings_mut().autoload_eq = v;
            }
            C::ClearPlaylist => {
                self.playlist.clear();
                self.pl_dirty += 1;
                self.update_next();
            }
            C::PlRemoveSelected => {
                self.playlist.remove_selected();
                self.pl_dirty += 1;
                self.update_next();
            }
            C::PlCropSelected => {
                self.playlist.crop_selected();
                self.pl_dirty += 1;
                self.update_next();
            }
            C::RemoveMissing => {
                self.playlist.remove_missing();
                self.pl_dirty += 1;
            }
            C::RemoveDuplicates => {
                self.playlist.remove_duplicates();
                self.pl_dirty += 1;
            }
            C::LibraryPlaylistRemoveDuplicates => self.edit_plain(|list, lib| list.remove_duplicates(lib)),
            C::LibraryPlaylistRemoveMissing => self.edit_plain(|list, _| list.remove_missing()),
            C::PhysicallyRemove => {
                let paths: Vec<String> =
                    self.playlist.selected_indices().iter().filter_map(|&i| self.playlist.entry(i)).map(|e| e.location.clone()).collect();
                self.ask_to_delete(paths);
            }
            C::LibraryDeleteFiles => self.ask_to_delete(self.library.selected_paths()),
            C::EditSelectionTags => {
                let files = self.playlist.entries().iter().filter(|e| e.selected).map(|e| e.location.clone()).collect();
                self.edit_tags(files);
            }
            C::LibraryEditTags => self.edit_tags(self.library.selected_paths()),
            C::CopyToLibrary => self.organize_tracks(self.playlist_picked_tracks(), true),
            C::MoveToLibrary => self.organize_tracks(self.playlist_picked_tracks(), false),
            C::LibraryOrganizeFiles => self.organize_tracks(self.library.picked_tracks(), false),
            C::SelectAll => {
                self.playlist.select_all(true);
                self.pl_dirty += 1;
            }
            C::SelectNone => {
                self.playlist.select_all(false);
                self.pl_dirty += 1;
            }
            C::InvertSelection => {
                self.playlist.invert_selection();
                self.pl_dirty += 1;
            }
            C::SortByTitle | C::SortByFileName | C::SortByPath => {
                self.playlist.sort(match cmd {
                    C::SortByTitle => SortKey::Title,
                    C::SortByFileName => SortKey::FileName,
                    _ => SortKey::Path,
                });
                self.pl_dirty += 1;
                self.update_next();
            }
            C::ReverseList => {
                self.playlist.reverse();
                self.pl_dirty += 1;
                self.update_next();
            }
            C::RandomizeList => {
                self.playlist.randomize();
                self.pl_dirty += 1;
                self.update_next();
            }
            C::MoveSelectionUp | C::MoveSelectionDown => {
                self.playlist.move_selected(if cmd == C::MoveSelectionUp { -1 } else { 1 });
                self.pl_dirty += 1;
                self.update_next();
            }
            C::PlaySelected => {
                let idx = self.playlist.selected_indices().first().copied().unwrap_or(self.playlist.cursor);
                self.play_index(idx);
            }
            C::TimeElapsed => self.settings_mut().timeleftmode = false,
            C::TimeRemaining => self.settings_mut().timeleftmode = true,
            C::ToggleTimeMode => {
                let v = !self.settings().timeleftmode;
                self.settings_mut().timeleftmode = v;
            }
            C::ToggleAutoscroll => {
                let v = !self.settings().autoscrollname;
                self.settings_mut().autoscrollname = v;
            }
            C::CycleVisMode => {
                let v = (self.settings().sa + 1) % 3;
                self.settings_mut().sa = v;
            }
            C::ToggleAlwaysOnTop => {
                let v = !self.settings().aot;
                self.settings_mut().aot = v;
                self.ui.push(UiReq::AlwaysOnTop);
            }
            C::ToggleDoubleSize => {
                let v = !self.settings().dsize;
                self.settings_mut().dsize = v;
                self.ui.push(UiReq::Layout);
            }
            C::ToggleEasyMove => {
                let v = !self.settings().easymove;
                self.settings_mut().easymove = v;
            }
            C::ToggleGroupMove => {
                let v = !self.settings().groupmove;
                self.settings_mut().groupmove = v;
            }
            C::ToggleWindowshade => {
                let v = !self.settings().windowshade;
                self.settings_mut().windowshade = v;
                self.ui.push(UiReq::Layout);
            }
            C::ToggleEqShade => {
                let v = !self.settings().eq_ws;
                self.settings_mut().eq_ws = v;
                self.ui.push(UiReq::Layout);
            }
            C::TogglePlShade => {
                let v = !self.settings().pe_ws;
                self.settings_mut().pe_ws = v;
                self.ui.push(UiReq::Layout);
            }
            C::ToggleLibraryMaximize => {
                let s = self.settings_mut();
                s.ml_max = !s.ml_max;
                s.ml_open |= s.ml_max;
                self.ui.push(UiReq::Layout);
            }
            C::ToggleEqWindow => {
                let v = !self.settings().eq_open;
                self.settings_mut().eq_open = v;
                self.ui.push(UiReq::Layout);
            }
            C::TogglePlaylistWindow => {
                let v = !self.settings().pe_open;
                self.settings_mut().pe_open = v;
                self.ui.push(UiReq::Layout);
            }
            C::ToggleMainWindow => self.raise(),
            C::Minimize if self.settings().minimize_to_tray => {
                self.in_tray = true;
                self.ui.push(UiReq::Layout);
            }
            C::Minimize => self.ui.push(UiReq::Minimize),
            C::Preferences => self.ui.push(UiReq::Panel(PanelKind::Preferences)),
            C::SelectVisPlugin => {
                self.ui.push(UiReq::Menu(self.options_menu()));
            }
            C::ToggleVis => self.exec(C::CycleVisMode),
            C::About => {
                let text = tr!("player.aboutText", title = crate::edition::title(), config = self.config.path().display());
                let title = tr!("player.aboutName", name = crate::edition::NAME);
                self.ui.push(UiReq::Dialog(DialogKind::Info, Request::Info { title, text }));
            }
        }
    }

    pub fn on_menu(&mut self, action: MenuAction) {
        match action {
            MenuAction::Cmd(c) => self.exec(c),
            MenuAction::Skin(p) => self.set_skin(p),
            MenuAction::VisMode(m) => self.settings_mut().sa = m,
            MenuAction::Visualizer(id) => self.open_visualizer(id),
            MenuAction::Plugin(item) => self.plugin_menu(item),
            MenuAction::Window(key) => self.toggle_window(key),
            MenuAction::SaStyle(s) => self.settings_mut().sa_style = s,
            MenuAction::OscStyle(s) => self.settings_mut().osc_style = s,
            MenuAction::SaPeaks => {
                let v = !self.settings().sa_peaks;
                self.settings_mut().sa_peaks = v;
            }
            MenuAction::SaThick => {
                let v = !self.settings().sa_thick;
                self.settings_mut().sa_thick = v;
            }
            MenuAction::EqBands(iso) => {
                self.settings_mut().eq_frequencies = iso as i32;
                self.push_eq();
            }
            MenuAction::EqLimiter => {
                let v = !self.settings().eq_limiter;
                self.settings_mut().eq_limiter = v;
                self.push_eq();
            }
            MenuAction::Zoom(pct) => {
                let s = self.settings_mut();
                s.dsize = pct > 100;
                if s.dsize {
                    s.zoom = pct;
                }
                self.ui.push(UiReq::Layout);
            }
            MenuAction::Scaling(mode) => {
                self.settings_mut().wsz_scaling = mode;
                self.ui.push(UiReq::Layout);
            }
            MenuAction::UpdateDownload => self.update_download(),
            MenuAction::UpdateSkip => self.update_skip(),
            MenuAction::SkinColors(set) => {
                self.settings_mut().skin_colors = set;
                // The pictures are read with their colours, so read them again.
                self.reload_current_skin();
            }
            MenuAction::MainAsBar(bar) => {
                self.settings_mut().main_bar = bar;
                // A bar is another kind of window to the desktop.
                self.ui.push(UiReq::SkinChanged);
            }
            MenuAction::BarEdge(edge) => {
                self.settings_mut().bar_edge = Some(edge);
                self.ui.push(UiReq::Layout);
            }
            MenuAction::BarZoom(pct) => {
                self.settings_mut().bar_zoom = pct;
                self.ui.push(UiReq::Layout);
            }
            MenuAction::BarUnderSidePanels => {
                let s = self.settings_mut();
                s.bar_under_side_panels = !s.bar_under_side_panels;
                self.ui.push(UiReq::Layout);
            }
            MenuAction::ReplayGain(mode) => {
                let s = self.settings_mut();
                match mode {
                    None => s.replaygain = false,
                    Some(m) => {
                        s.replaygain = true;
                        s.replaygain_mode = m;
                    }
                }
                self.push_engine_settings();
            }
            MenuAction::TitleFormat(f) => self.set_title_format(&f),
            MenuAction::EqPreset(i, auto) => {
                let list = if auto { &self.eq_auto } else { &self.eq_presets };
                if let Some(p) = list.get(i).cloned() {
                    self.apply_preset(&p);
                }
            }
            MenuAction::EqDialog(kind) => self.request_dialog(kind),
            MenuAction::PlaySelected => self.exec(Command::PlaySelected),
            MenuAction::PlayBookmark(i) => {
                if let Some(b) = self.bookmarks.get(i) {
                    self.add(vec![b.location.clone()], AddMode::ReplaceAndPlay);
                }
            }
        }
    }

    // --- menus -------------------------------------------------------------------

    pub fn main_menu(&self) -> Vec<MenuItem> {
        use Command as C;
        let s = self.settings();
        let st = self.state();
        let mut items: Vec<MenuItem> = self.update_menu().into_iter().collect();
        items.extend([
            MenuItem::cmd(tr!("menu.main.aboutPopamp"), "Ctrl+F1", C::About),
            MenuItem::sep(),
            MenuItem::sub(
                tr!("menu.main.play"),
                vec![
                    MenuItem::cmd(tr!("menu.main.file"), "L", C::OpenFile),
                    MenuItem::cmd(tr!("menu.main.url"), "Ctrl+L", C::OpenUrl),
                    MenuItem::cmd(tr!("menu.main.folder"), "Shift+L", C::OpenFolder),
                ],
            ),
            MenuItem::cmd(tr!("menu.main.viewFileInfo"), "Alt+3", C::FileInfo),
            MenuItem::cmd(tr!("menu.main.albumArt"), "Alt+A", C::AlbumArt),
            MenuItem::cmd(tr!("menu.main.history"), "Ctrl+H", C::History),
            MenuItem::sub(tr!("menu.main.bookmarks"), self.bookmarks_menu()),
            MenuItem::sep(),
            MenuItem::cmd(tr!("menu.main.mainWindow"), "Alt+W", C::ToggleMainWindow),
        ]);
        // The player's other windows, those the skin has.
        let windows = [
            (WindowKey::Playlist, MenuItem::cmd(tr!("menu.main.playlistEditor"), "Alt+E", C::TogglePlaylistWindow).checked(s.pe_open)),
            (WindowKey::Eq, MenuItem::cmd(tr!("menu.main.equalizer"), "Alt+G", C::ToggleEqWindow).checked(s.eq_open)),
            (WindowKey::Library, MenuItem::cmd(tr!("menu.main.mediaLibrary"), "Alt+L", C::ToggleLibraryWindow).checked(s.ml_open)),
        ];
        items.extend(windows.into_iter().filter(|(key, _)| self.window_def(*key).is_some()).map(|(_, item)| item));
        items.extend(self.own_window_items());
        items.extend(self.plugin_window_items());
        // A bar has its own place on the screen.
        if crate::bar::edge(self).is_none() {
            items.push(MenuItem::sub(
                tr!("menu.main.arrangeWindows"),
                vec![
                    MenuItem::cmd(tr!("menu.main.arrangeTopLeft"), "Ctrl+Shift+Left", C::ArrangeTopLeft),
                    MenuItem::cmd(tr!("menu.main.arrangeTopRight"), "Ctrl+Shift+Right", C::ArrangeTopRight),
                ],
            ));
        }
        if self.skin.color_sets.len() > 1 {
            let set = |(i, name): (usize, &String)| {
                MenuItem::action(name, "", MenuAction::SkinColors(name.clone())).checked(i == self.skin.color_set)
            };
            items.push(MenuItem::sub(tr!("menu.main.colours"), self.skin.color_sets.iter().enumerate().map(set).collect()));
        }
        if let Some(edge) = crate::bar::chosen_edge(self) {
            let mut mode = Vec::new();
            // A skin with a window too lets the bar be turned off.
            if self.skin.layout.window(WindowKey::Main).is_some_and(|w| w.bar.is_some()) {
                let on = |label: &str, bar: bool| MenuItem::action(label, "", MenuAction::MainAsBar(bar)).checked(s.main_bar == bar);
                mode.extend([on(tr!("menu.main.on"), true), on(tr!("menu.main.off"), false), MenuItem::sep()]);
            }
            let at = |label: &str, e: BarEdge| MenuItem::action(label, "", MenuAction::BarEdge(e)).checked(edge == e);
            mode.push(MenuItem::sub(
                tr!("menu.main.position"),
                vec![at(tr!("menu.main.topOfScreen"), BarEdge::Top), at(tr!("menu.main.bottomOfScreen"), BarEdge::Bottom)],
            ));
            mode.push(MenuItem::sub(
                tr!("menu.main.size"),
                zooms(&crate::bind::bar_zooms(self), crate::bind::bar_zoom(self), MenuAction::BarZoom),
            ));
            if !self.bar_width_given {
                let under = MenuItem::action(tr!("menu.main.fullWidthUnderSidePanels"), "", MenuAction::BarUnderSidePanels);
                mode.push(under.checked(s.bar_under_side_panels));
            }
            items.push(MenuItem::sub(tr!("menu.main.toolbarMode"), mode));
        }
        items.extend([
            MenuItem::sep(),
            MenuItem::sub(tr!("menu.main.options"), self.options_menu()),
            MenuItem::sub(
                tr!("menu.main.playback"),
                vec![
                    MenuItem::cmd(tr!("menu.main.previous"), "Z", C::Previous),
                    MenuItem::cmd(tr!("menu.main.play"), "X", C::Play),
                    MenuItem::cmd(tr!("menu.main.pause"), "C", C::Pause).checked(st == PlayState::Paused),
                    MenuItem::cmd(tr!("menu.main.stop"), "V", C::Stop),
                    MenuItem::cmd(tr!("menu.main.next"), "B", C::Next),
                    MenuItem::sep(),
                    MenuItem::cmd(tr!("menu.main.stopWithFadeout"), "Shift+V", C::StopFadeout),
                    MenuItem::cmd(tr!("menu.main.stopAfterCurrent"), "Ctrl+V", C::StopAfterCurrent).checked(self.stop_after_current),
                    MenuItem::cmd(tr!("menu.main.recordStream"), "", C::RecordStream)
                        .checked(self.record.as_ref().is_some_and(|r| r.to.is_some())),
                    MenuItem::cmd(tr!("menu.main.back5Seconds"), "Left", C::Back5s),
                    MenuItem::cmd(tr!("menu.main.fwd5Seconds"), "Right", C::Fwd5s),
                    MenuItem::cmd(tr!("menu.main.startOfList"), "Ctrl+Z", C::StartOfList),
                    MenuItem::cmd(tr!("menu.main.endOfList"), "Ctrl+B", C::EndOfList),
                    MenuItem::cmd(tr!("menu.main.n10TracksBack"), "Num 1", C::TenTracksBack),
                    MenuItem::cmd(tr!("menu.main.n10TracksFwd"), "Num 3", C::TenTracksForward),
                    MenuItem::sep(),
                    MenuItem::cmd(tr!("menu.main.jumpToTime"), "Ctrl+J", C::JumpToTime),
                    MenuItem::cmd(tr!("menu.main.jumpToFile"), "J", C::JumpToFile),
                ],
            ),
            MenuItem::sub(tr!("menu.main.visualization"), self.vis_menu()),
            MenuItem::sub(tr!("menu.main.skins"), self.skins_menu()),
            MenuItem::sep(),
            MenuItem::cmd(tr!("menu.main.exit"), "Alt+F4", C::Exit),
        ]);
        items
    }

    /// The window sizes and how classic skins are scaled to them.
    fn size_menu(&self) -> Vec<MenuItem> {
        use popamp_core::config::Scaling;
        let s = self.settings();
        let mut items = zooms(&popamp_core::config::ZOOMS, if s.dsize { s.zoom } else { 100 }, MenuAction::Zoom);
        items.push(MenuItem::sep());
        let modes = [
            (Scaling::Sharp, tr!("menu.size.sharpScaling")),
            (Scaling::Integer, tr!("menu.size.wholeMultiplesOnly")),
            (Scaling::Nearest, tr!("menu.size.nearestPixel")),
        ];
        items.extend(modes.map(|(m, label)| MenuItem::action(label, "", MenuAction::Scaling(m)).checked(s.wsz_scaling == m)));
        items
    }

    pub fn options_menu(&self) -> Vec<MenuItem> {
        use Command as C;
        let s = self.settings();
        let fmt = |label: &str, f: &str| MenuItem::action(label, "", MenuAction::TitleFormat(f.to_string())).checked(s.titlefmt == f);
        let mut items = vec![MenuItem::cmd(tr!("menu.options.preferences"), "Ctrl+P", C::Preferences)];
        items.extend(self.plugin_option_items());
        items.extend([
            MenuItem::cmd(tr!("menu.options.galleryPopampApp"), "", C::Gallery),
            MenuItem::sep(),
            MenuItem::cmd(tr!("menu.options.timeElapsed"), "Ctrl+T", C::TimeElapsed).checked(!s.timeleftmode),
            MenuItem::cmd(tr!("menu.options.timeRemaining"), "Ctrl+T", C::TimeRemaining).checked(s.timeleftmode),
            MenuItem::sep(),
            MenuItem::cmd(tr!("menu.options.alwaysOnTop"), "Ctrl+A", C::ToggleAlwaysOnTop).checked(s.aot),
            MenuItem::cmd(tr!("menu.options.largerSize"), "Ctrl+D", C::ToggleDoubleSize).checked(s.dsize),
            MenuItem::sub(tr!("menu.options.size"), self.size_menu()),
            MenuItem::cmd(tr!("menu.options.easyMove"), "Ctrl+E", C::ToggleEasyMove).checked(s.easymove),
            MenuItem::cmd(tr!("menu.options.moveDockedWindowsTogether"), "", C::ToggleGroupMove).checked(s.groupmove),
            MenuItem::cmd(tr!("menu.options.windowshade"), "Ctrl+W", C::ToggleWindowshade).checked(s.windowshade),
            MenuItem::sep(),
            MenuItem::cmd(tr!("menu.options.repeat"), "R", C::ToggleRepeat).checked(s.repeat),
            MenuItem::cmd(tr!("menu.options.shuffle"), "S", C::ToggleShuffle).checked(s.shuffle),
            MenuItem::cmd(tr!("menu.options.manualPlaylistAdvance"), "Shift+R", C::ToggleManualAdvance).checked(!s.pladv),
            MenuItem::sep(),
            MenuItem::sub(
                tr!("menu.options.replayGain"),
                vec![
                    MenuItem::action(tr!("menu.options.off"), "", MenuAction::ReplayGain(None)).checked(!s.replaygain),
                    MenuItem::action(tr!("menu.options.trackGain"), "", MenuAction::ReplayGain(Some(0)))
                        .checked(s.replaygain && s.replaygain_mode == 0),
                    MenuItem::action(tr!("menu.options.albumGain"), "", MenuAction::ReplayGain(Some(1)))
                        .checked(s.replaygain && s.replaygain_mode == 1),
                ],
            ),
            MenuItem::sub(
                tr!("menu.options.titleFormat"),
                vec![
                    fmt(tr!("menu.options.artistTitle"), popamp_core::config::DEFAULT_TITLE_FORMAT),
                    fmt(
                        tr!("menu.options.artistAlbumNumberTitle"),
                        "[%artist% - ][%album% - ][$num(%track%,2) - ]$if2(%title%,$filepart(%filename%))",
                    ),
                    fmt(tr!("menu.options.title"), "$if2(%title%,$filepart(%filename%))"),
                    fmt(tr!("menu.options.fileName"), "$filepart(%filename%)"),
                ],
            ),
            MenuItem::sub(
                tr!("menu.options.equalizer"),
                vec![
                    MenuItem::action(tr!("menu.options.winampBands"), "", MenuAction::EqBands(false)).checked(s.eq_frequencies == 0),
                    MenuItem::action(tr!("menu.options.isoBands"), "", MenuAction::EqBands(true)).checked(s.eq_frequencies == 1),
                    MenuItem::sep(),
                    MenuItem::action(tr!("menu.options.limiterPreventsClipping"), "", MenuAction::EqLimiter).checked(s.eq_limiter),
                ],
            ),
        ]);
        items
    }

    pub fn vis_menu(&self) -> Vec<MenuItem> {
        let s = self.settings();
        let mut items = vec![
            MenuItem::action(tr!("menu.visualization.spectrumAnalyzer"), "", MenuAction::VisMode(1)).checked(s.sa == 1),
            MenuItem::action(tr!("menu.visualization.oscilloscope"), "", MenuAction::VisMode(2)).checked(s.sa == 2),
            MenuItem::action(tr!("menu.visualization.off"), "", MenuAction::VisMode(0)).checked(s.sa == 0),
            MenuItem::sep(),
            MenuItem::action(tr!("menu.visualization.normalStyle"), "", MenuAction::SaStyle(0)).checked(s.sa_style == 0),
            MenuItem::action(tr!("menu.visualization.fireStyle"), "", MenuAction::SaStyle(1)).checked(s.sa_style == 1),
            MenuItem::action(tr!("menu.visualization.lineStyle"), "", MenuAction::SaStyle(2)).checked(s.sa_style == 2),
            MenuItem::action(tr!("menu.visualization.showPeaks"), "", MenuAction::SaPeaks).checked(s.sa_peaks),
            MenuItem::action(tr!("menu.visualization.thickBands"), "", MenuAction::SaThick).checked(s.sa_thick),
            MenuItem::sep(),
            MenuItem::action(tr!("menu.visualization.scopeDots"), "", MenuAction::OscStyle(0)).checked(s.osc_style == 0),
            MenuItem::action(tr!("menu.visualization.scopeLines"), "", MenuAction::OscStyle(1)).checked(s.osc_style == 1),
            MenuItem::action(tr!("menu.visualization.scopeSolid"), "", MenuAction::OscStyle(2)).checked(s.osc_style == 2),
            MenuItem::action(tr!("menu.visualization.scopeAfterglow"), "", MenuAction::OscStyle(3)).checked(s.osc_style == 3),
        ];
        items.extend(self.visualizer_items());
        items
    }

    pub fn skins_menu(&self) -> Vec<MenuItem> {
        let mut items = vec![
            MenuItem::cmd(tr!("menu.skins.skinBrowser"), "Alt+S", Command::SkinBrowser),
            MenuItem::cmd(tr!("menu.skins.galleryPopampApp"), "", Command::Gallery),
            MenuItem::cmd(tr!("menu.skins.skinMuseumOnline"), "", Command::SkinMuseum),
            MenuItem::sep(),
        ];
        items.push(MenuItem::action("Popamp Default", "", MenuAction::Skin(None)).checked(self.skin_path.is_none()));
        for p in popamp_skin::list_skins(&self.paths.skins_dirs()).into_iter().take(40) {
            let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let checked = self.skin_path.as_deref() == Some(p.as_path());
            items.push(MenuItem::action(&name, "", MenuAction::Skin(Some(p))).checked(checked));
        }
        items
    }

    pub fn eq_presets_menu(&self) -> Vec<MenuItem> {
        let presets = |auto: bool| -> Vec<MenuItem> {
            let list = if auto { &self.eq_auto } else { &self.eq_presets };
            let mut v: Vec<MenuItem> =
                list.iter().enumerate().take(40).map(|(i, p)| MenuItem::action(&p.name, "", MenuAction::EqPreset(i, auto))).collect();
            if v.is_empty() {
                v.push(MenuItem::label(tr!("menu.equalizer.none")));
            }
            v
        };
        vec![
            MenuItem::sub(tr!("menu.equalizer.load"), {
                let mut v = presets(false);
                v.push(MenuItem::sep());
                v.push(MenuItem::sub(tr!("menu.equalizer.autoLoadPresets"), presets(true)));
                v.push(MenuItem::cmd(tr!("menu.equalizer.default"), "", Command::EqLoadDefault));
                v.push(MenuItem::cmd(tr!("menu.equalizer.fromEQF"), "", Command::EqImportEqf));
                v
            }),
            MenuItem::sub(
                tr!("common.save"),
                vec![
                    MenuItem::cmd(tr!("menu.equalizer.preset"), "", Command::EqPresetSave),
                    MenuItem::action(
                        tr!("menu.equalizer.autoLoadPreset"),
                        "",
                        MenuAction::EqDialog(DialogKind::EqSavePreset { auto: true }),
                    ),
                    MenuItem::cmd(tr!("menu.equalizer.default"), "", Command::EqSaveDefault),
                    MenuItem::sep(),
                    MenuItem::cmd(tr!("menu.equalizer.toEQF"), "", Command::EqExportEqf),
                ],
            ),
            MenuItem::sub(
                tr!("menu.equalizer.delete"),
                vec![
                    MenuItem::cmd(tr!("menu.equalizer.preset"), "", Command::EqPresetDelete),
                    MenuItem::action(
                        tr!("menu.equalizer.autoLoadPreset"),
                        "",
                        MenuAction::EqDialog(DialogKind::EqDeletePreset { auto: true }),
                    ),
                ],
            ),
            MenuItem::sep(),
            MenuItem::cmd(tr!("menu.equalizer.resetToFlat"), "", Command::EqReset),
        ]
    }

    /// The folders of the selected files, each once, in playlist order;
    /// streams have none.
    pub fn explore_folders(&self) -> Vec<String> {
        let mut folders: Vec<String> = Vec::new();
        let picked = self.playlist.entries().iter().filter(|e| e.selected && e.is_file());
        for folder in picked.filter_map(|e| std::path::Path::new(&e.location).parent()) {
            let folder = folder.to_string_lossy().into_owned();
            if !folder.is_empty() && !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        folders
    }

    /// Shows the selected files' folders in the desktop's file manager.
    fn explore_selected(&mut self) {
        for folder in self.explore_folders() {
            if let Err(e) = crate::update::open_page(&folder) {
                log::warn!("cannot open {folder}: {e}");
                self.flash(tr!("common.cannotOpenFolder"));
            }
        }
    }

    /// Gives the selected files `stars`; streams are not rated.
    fn playlist_rate(&mut self, stars: u8) {
        let files: Vec<String> = self.playlist.entries().iter().filter(|e| e.selected && !e.is_url()).map(|e| e.location.clone()).collect();
        self.rate(&files, stars);
    }

    pub fn playlist_row_menu(&self) -> Vec<MenuItem> {
        use Command as C;
        // As Strawberry's playlist menu: a collection track can be organized,
        // other local files copied or moved into the collection.
        let local = self.playlist.entries().iter().any(|e| e.selected && e.is_file());
        let organize = match (local, self.picked_in_collection()) {
            (false, _) => vec![],
            (true, true) => vec![MenuItem::cmd(tr!("menu.playlist.organizeFiles"), "", C::MoveToLibrary)],
            (true, false) => vec![
                MenuItem::cmd(tr!("menu.playlist.copyToLibrary"), "", C::CopyToLibrary),
                MenuItem::cmd(tr!("menu.playlist.moveToLibrary"), "", C::MoveToLibrary),
            ],
        };
        let mut items = vec![
            MenuItem::action(tr!("menu.playlist.playItem"), "Enter", MenuAction::PlaySelected),
            MenuItem::cmd(tr!("menu.playlist.queueItems"), "Q", C::PlQueueToggle),
            MenuItem::cmd(tr!("menu.playlist.playNext"), "Shift+Q", C::PlPlayNext),
            MenuItem::sep(),
            MenuItem::cmd(tr!("menu.playlist.removeItems"), "Del", C::PlRemoveSelected),
            MenuItem::cmd(tr!("menu.playlist.cropItems"), "Ctrl+Del", C::PlCropSelected),
            MenuItem::cmd(tr!("menu.buttons.deleteSelectedFiles"), "", C::PhysicallyRemove),
            MenuItem::sep(),
            MenuItem::cmd(tr!("menu.playlist.viewFileInfo"), "Alt+3", C::FileInfo),
            MenuItem::cmd(tr!("menu.playlist.editTags"), "Shift+E", C::EditSelectionTags),
            MenuItem::cmd(tr!("menu.playlist.playlistEntry"), "Ctrl+E", C::EditPlaylistEntry),
            MenuItem::cmd(tr!("menu.playlist.bookmarkItems"), "Alt+I", C::BookmarkSelected),
            MenuItem::cmd(tr!("menu.playlist.scanReplayGain"), "", C::ScanReplayGain),
            MenuItem::cmd(tr!("menu.playlist.exploreFolder"), "Ctrl+F", C::PlExploreFolder),
            MenuItem::sub(tr!("menu.playlist.rateItems"), crate::library::rate_menu(&PL_RATE)),
            MenuItem::sep(),
            MenuItem::sub(tr!("menu.playlist.sort"), self.sort_menu()),
            // As Clementine's and Strawberry's, after the playlist's order.
            MenuItem::cmd(tr!("menu.playlist.removeDuplicates"), "", C::RemoveDuplicates),
            MenuItem::cmd(tr!("menu.buttons.removeMissingFiles"), "Alt+Del", C::RemoveMissing),
        ];
        // Before "Delete from disk...", as in Strawberry.
        let at = items.iter().position(|i| i.label == tr!("menu.buttons.deleteSelectedFiles")).unwrap_or(items.len());
        items.splice(at..at, organize);
        items
    }

    /// The playlist's MISC > Misc options menu.
    pub fn playlist_misc_menu(&self) -> Vec<MenuItem> {
        vec![
            MenuItem::cmd(tr!("menu.playlist.generateHtmlPlaylist"), "", Command::PlGenerateHtml),
            MenuItem::sep(),
            MenuItem::sub(tr!("menu.playlist.options"), self.options_menu()),
        ]
    }

    pub fn sort_menu(&self) -> Vec<MenuItem> {
        use Command as C;
        vec![
            MenuItem::cmd(tr!("menu.playlist.sortListByTitle"), "Ctrl+Shift+1", C::SortByTitle),
            MenuItem::cmd(tr!("menu.playlist.sortListByFilename"), "Ctrl+Shift+2", C::SortByFileName),
            MenuItem::cmd(tr!("menu.playlist.sortListByPath"), "Ctrl+Shift+3", C::SortByPath),
            MenuItem::sep(),
            MenuItem::cmd(tr!("menu.playlist.reverseList"), "Ctrl+R", C::ReverseList),
            MenuItem::cmd(tr!("menu.playlist.randomizeList"), "Ctrl+Shift+R", C::RandomizeList),
        ]
    }

    // --- remote control --------------------------------------------------------

    /// How a remote Open at `now` adds its files: it replaces the playlist
    /// and plays, unless it comes within [`OPEN_BURST`] of the one before.
    /// A file manager starts one popamp per picked file, so they come
    /// one by one; all go into the playlist the first one made (#101).
    pub fn open_mode(&mut self, now: Instant) -> AddMode {
        let together = self.last_open.is_some_and(|t| now.saturating_duration_since(t) < OPEN_BURST);
        self.last_open = Some(now);
        if together {
            AddMode::Append
        } else {
            AddMode::ReplaceAndPlay
        }
    }

    /// Appends the files, after the files of a remote Open that are still
    /// being expanded, if any.
    fn append_after_opening(&mut self, files: Vec<String>) {
        match &mut self.opening {
            Some(waiting) => waiting.extend(files),
            None => self.add(files, AddMode::Append),
        }
    }

    pub fn on_remote(&mut self, remotes: Vec<Remote>) -> String {
        let mut reply = "ok".to_string();
        for r in remotes {
            match r {
                Remote::Open(files) => match self.open_mode(Instant::now()) {
                    AddMode::ReplaceAndPlay => {
                        self.opening = Some(Vec::new());
                        self.add(files, AddMode::ReplaceAndPlay);
                    }
                    _ => self.append_after_opening(files),
                },
                Remote::Add(files) => self.append_after_opening(files),
                Remote::Cmd(c) => self.exec(c),
                Remote::SetVolumePercent(p) => self.set_volume((p as i32 * 255 + 50) / 100),
                Remote::VolumeStep(d) => self.set_volume(self.settings().volume + d * 255 / 100),
                Remote::SetPan(p) => self.set_balance(p),
                Remote::PanStep(d) => self.set_balance(self.settings().balance + d * 127 / 100),
                Remote::Shuffle(v) => {
                    let v = v.unwrap_or(!self.settings().shuffle);
                    self.settings_mut().shuffle = v;
                    self.update_next();
                }
                Remote::Repeat(v) => {
                    let v = v.unwrap_or(!self.settings().repeat);
                    self.settings_mut().repeat = v;
                    self.update_next();
                }
                Remote::SeekMs(ms) => self.seek_to(ms),
                Remote::Clear => self.exec(Command::ClearPlaylist),
                Remote::Show => self.raise(),
                Remote::Quit => self.exec(Command::Exit),
                Remote::Status => reply = self.status_json(),
            }
        }
        reply
    }

    /// Brings the windows up, out of the tray if they are there.
    fn raise(&mut self) {
        if std::mem::take(&mut self.in_tray) {
            self.ui.push(UiReq::Layout);
        }
        self.ui.push(UiReq::Raise);
    }

    pub fn media_snapshot(&self) -> crate::media::Snapshot {
        let s = self.settings();
        let status = match self.state() {
            PlayState::Playing => "Playing",
            PlayState::Paused => "Paused",
            PlayState::Stopped => "Stopped",
        };
        let track = self.playing_entry().map(|e| {
            let playing = self.status.playing_id == Some(e.id);
            let meta = e.meta.as_deref();
            let title = match (&self.status.stream_title, playing) {
                (Some(t), true) => t.clone(),
                _ => meta.and_then(|m| m.title.clone()).unwrap_or_else(|| e.display.clone()),
            };
            crate::media::Track {
                id: e.id,
                title,
                artist: meta.and_then(|m| m.artist.clone()),
                album: meta.and_then(|m| m.album.clone()),
                url: e.location.clone(),
                length_ms: e.length_ms,
                cover: self.library.catalog_covers.here(&e.location),
            }
        });
        crate::media::Snapshot {
            status,
            repeat: s.repeat,
            shuffle: s.shuffle,
            volume: s.volume as f64 / 255.0,
            track,
            notify: s.notify_tracks,
            tray: s.tray_icon || self.in_tray,
        }
    }

    pub fn status_json(&self) -> String {
        fn esc(s: &str) -> String {
            let mut o = String::new();
            for c in s.chars() {
                match c {
                    '"' => o.push_str("\\\""),
                    '\\' => o.push_str("\\\\"),
                    c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
                    c => o.push(c),
                }
            }
            o
        }
        let sh = self.engine.shared();
        let state = match sh.state() {
            PlayState::Playing => "playing",
            PlayState::Paused => "paused",
            PlayState::Stopped => "stopped",
        };
        let s = self.settings();
        let cur = self.playing_entry();
        format!(
            "{{\"state\":\"{state}\",\"position_ms\":{},\"length_ms\":{},\"volume\":{},\"balance\":{},\"shuffle\":{},\"repeat\":{},\"index\":{},\"count\":{},\"title\":\"{}\",\"location\":\"{}\"}}",
            self.engine.position_ms(),
            sh.length_ms().map(|l| l.to_string()).unwrap_or_else(|| "null".into()),
            s.volume,
            s.balance,
            s.shuffle,
            s.repeat,
            self.playing_list().current().map(|i| i.to_string()).unwrap_or_else(|| "null".into()),
            self.playing_list().len(),
            esc(&cur.map(|e| e.display.clone()).unwrap_or_default()),
            esc(&cur.map(|e| e.location.clone()).unwrap_or_default()),
        )
    }
}

/// A menu of the `offered` sizes, with `current` checked.
fn zooms(offered: &[i32], current: i32, action: fn(i32) -> MenuAction) -> Vec<MenuItem> {
    offered.iter().map(|&pct| MenuItem::action(&format!("×{}", pct as f32 / 100.0), "", action(pct)).checked(pct == current)).collect()
}

/// The tags and format of a track as File info lists them.
pub fn meta_rows(m: &TrackMeta) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut push = |k: &str, v: String| rows.push((k.to_string(), v));
    let fields = [
        (tr!("fileInfo.title"), &m.title),
        (tr!("fileInfo.artist"), &m.artist),
        (tr!("fileInfo.album"), &m.album),
        (tr!("fileInfo.albumArtist"), &m.album_artist),
        (tr!("fileInfo.year"), &m.year),
        (tr!("fileInfo.track"), &m.track),
        (tr!("fileInfo.disc"), &m.disc),
        (tr!("fileInfo.genre"), &m.genre),
        (tr!("fileInfo.composer"), &m.composer),
        (tr!("fileInfo.comment"), &m.comment),
        (tr!("fileInfo.codec"), &m.codec),
    ];
    for (k, v) in fields {
        if let Some(v) = v {
            push(k, v.clone());
        }
    }
    if let Some(l) = m.length_ms {
        push(tr!("fileInfo.length"), format_duration_ms(l));
    }
    if let (Some(r), Some(c)) = (m.sample_rate, m.channels) {
        let bitrate = m.bitrate_kbps.map(|b| tr!("fileInfo.bitrateKbps", b)).unwrap_or_default();
        push(tr!("fileInfo.format"), trn!(c, "fileInfo.sampleRateChannels", r, bitrate));
    }
    if let Some(g) = m.replaygain_track_gain {
        push(tr!("fileInfo.replayGain"), tr!("fileInfo.gainTrack", gain = format!("{g:+.2}")));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_gone_from_the_disk_shows_as_missing_after_a_look() {
        let mut m = with_songs(2);
        let here = std::env::temp_dir().join(format!("popamp-here-{}.mp3", std::process::id()));
        std::fs::write(&here, b"x").unwrap();
        m.playlist.extend([Entry::new(here.to_string_lossy()), Entry::new("https://radio.example/stream")]);
        let locations: Vec<String> = m.playlist.entries().iter().map(|e| e.location.clone()).collect();
        m.on_missing(gone_files(&locations));
        let missing: Vec<bool> = m.playlist.entries().iter().map(|e| e.missing).collect();
        assert_eq!(missing, [true, true, false, false], "files not there; a file there and a stream are not");
        std::fs::remove_file(&here).unwrap();
    }

    /// A model whose playlist holds `n` local entries titled "Song 1"...
    fn with_songs(n: usize) -> Model {
        let mut m = Model::for_tests();
        let items = (1..=n)
            .map(|i| Item {
                location: format!("/music/{i}.mp3"),
                meta: TrackMeta { title: Some(format!("Song {i}")), ..TrackMeta::default() },
            })
            .collect();
        m.on_expanded(items, AddMode::Append);
        m
    }

    #[test]
    fn a_file_heard_long_enough_counts_a_play_that_lasts_a_restart() {
        let mut m = with_songs(1);
        m.add_now(vec!["http://radio.example/live".into()], AddMode::Append);
        let ids: Vec<u64> = m.playlist.entries().iter().map(|e| e.id).collect();
        assert_eq!(ids.len(), 2, "a file and a stream");
        for id in ids {
            m.on_engine(EngineEvent::Listened { id });
        }
        m.on_engine(EngineEvent::Listened { id: 999 });
        let again = Stats::load(&m.paths.stats_file());
        assert_eq!((again.get("/music/1.mp3").plays, again.get("http://radio.example/live").plays), (1, 0));
    }

    #[test]
    fn the_share_that_counts_as_a_play_is_kept_to_steps_of_five() {
        let mut m = Model::for_tests();
        for (given, kept) in [(7, 50), (77, 75), (100, 100), (400, 100)] {
            m.settings_mut().listen_percent = given;
            m.settings_mut().sanitize();
            assert_eq!(m.settings().listen_percent, kept);
        }
    }

    fn titles(m: &Model) -> Vec<String> {
        m.bookmarks.iter().map(|b| b.meta.title.clone().unwrap_or_default()).collect()
    }

    #[test]
    fn the_options_menu_offers_plugins_only_in_a_build_with_them() {
        let m = Model::for_tests();
        let offered = m.options_menu().iter().any(|i| i.label == "Plug-ins…");
        assert_eq!(offered, crate::plugins::ON);
    }

    #[test]
    fn the_skin_browser_is_in_the_skins_menu_not_in_options() {
        let m = Model::for_tests();
        let has = |items: Vec<MenuItem>| items.iter().any(|i| i.label == "Skin browser…");
        assert!(has(m.skins_menu()));
        assert!(!has(m.options_menu()));
    }

    #[test]
    fn the_main_menu_arranges_the_windows_into_either_top_corner() {
        let mut m = Model::for_tests();
        let menu = m.main_menu();
        let sub = menu.iter().find(|i| i.label == "Arrange windows").expect("in the main menu");
        let items: Vec<(&str, &str)> = sub.sub.iter().map(|i| (i.label.as_str(), i.accel.as_str())).collect();
        // A Mac shows its own shortcuts.
        let (left, right) = if cfg!(target_os = "macos") { ("⇧⌘Left", "⇧⌘Right") } else { ("Ctrl+Shift+Left", "Ctrl+Shift+Right") };
        assert_eq!(items, [("Top left", left), ("Top right", right)]);
        m.exec(Command::ArrangeTopLeft);
        m.exec(Command::ArrangeTopRight);
        let asked: Vec<&UiReq> = m.ui.iter().filter(|r| matches!(r, UiReq::Arrange(_))).collect();
        assert!(matches!(asked[..], [UiReq::Arrange(Corner::Left), UiReq::Arrange(Corner::Right)]), "{asked:?}");
    }

    #[test]
    fn the_options_menu_opens_the_preferences() {
        let mut m = Model::for_tests();
        let item = m.options_menu().into_iter().find(|i| i.label == "Preferences…").expect("in the menu");
        m.on_menu(item.action.expect("does something"));
        assert!(m.ui.iter().any(|r| matches!(r, UiReq::Panel(PanelKind::Preferences))));
    }

    #[test]
    fn adding_expands_each_location_through_its_source() {
        let dir = std::env::temp_dir().join(format!("popamp-add-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("album")).unwrap();
        for f in ["2.mp3", "1.mp3"] {
            std::fs::write(dir.join("album").join(f), b"").unwrap();
        }
        std::fs::write(dir.join("list.m3u"), "x.ogg\n").unwrap();
        let mut m = Model::for_tests();
        let at = |f: &str| f.split('/').fold(dir.clone(), |p, part| p.join(part)).to_string_lossy().into_owned();
        m.add_now(vec![at("album"), at("list.m3u"), "http://radio:8000/stream".into()], AddMode::Append);
        let got: Vec<_> = m.playlist.entries().iter().map(|e| e.location.clone()).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, [at("album/1.mp3"), at("album/2.mp3"), at("x.ogg"), "http://radio:8000/stream".into()]);
    }

    #[test]
    fn a_test_model_takes_its_settings_folder_with_it() {
        let m = Model::for_tests();
        let dir = m.paths.config_dir.clone();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bookmarks.m3u8"), "#EXTM3U\n").unwrap();
        drop(m);
        assert!(!dir.exists(), "{dir:?} left behind");
    }

    #[test]
    fn an_opened_vector_skin_archive_is_installed_not_queued() {
        let mut m = Model::for_tests();
        let src = m.paths.config_dir.join("Mine.psz");
        std::fs::create_dir_all(&m.paths.config_dir).unwrap();
        let mut w = zip::ZipWriter::new(std::fs::File::create(&src).unwrap());
        w.start_file("skin.toml", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut w, b"[meta]\nname = \"Mine\"\nformat_version = 1\n").unwrap();
        w.finish().unwrap();
        m.add(vec![src.to_string_lossy().into_owned()], AddMode::Append);
        assert_eq!(m.skin.name, "Mine");
        assert!(m.paths.skins_dir().join("Mine.psz").is_file());
        assert_eq!(m.playlist.len(), 0);
    }

    #[test]
    fn a_skin_toml_picked_to_install_puts_on_its_folder_where_it_is() {
        let mut m = Model::for_tests();
        let dir = m.paths.config_dir.join("work").join("my-skin");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("skin.toml"), "[meta]\nname = \"Work\"\nformat_version = 1\n").unwrap();
        m.install_skin(&dir.join("skin.toml"));
        assert_eq!(m.skin.name, "Work");
        assert!(!m.paths.skins_dir().join("skin.toml").exists(), "nothing copied");
        assert_eq!(m.settings().skin, dir.to_string_lossy(), "the folder is remembered");
    }

    #[test]
    fn the_built_in_skin_offers_its_colour_sets() {
        let mut m = Model::for_tests();
        let colours = |m: &Model| m.main_menu().into_iter().find(|i| i.label == "Colours").unwrap().sub;
        let sets = colours(&m);
        assert!(sets[0].checked);
        // The main window's panel, as the skin draws it.
        let panel = |m: &Model| {
            let main = m.skin.layout.window(popamp_skin::layout::WindowKey::Main).unwrap();
            let mut images = main.normal.elements.iter().filter_map(|e| match &e.kind {
                popamp_skin::layout::Kind::Image { look, .. } => look.normal,
                _ => None,
            });
            let p = images.next().expect("a panel");
            let popamp_skin::Picture::Svg(id) = p.picture else { panic!("a picture of the skin's own") };
            m.skin.svgs.raster(id, p.src, p.src.w, p.src.h).unwrap().px.clone()
        };
        let before = panel(&m);
        m.on_menu(sets[1].action.clone().unwrap());
        assert!(colours(&m)[1].checked);
        assert_ne!(panel(&m), before, "the pictures in the other set");
        assert!(matches!(m.ui.last(), Some(UiReq::SkinChanged)));
    }

    #[test]
    fn a_skin_with_colour_sets_offers_them_and_remembers_the_pick() {
        let mut m = Model::for_tests();
        let colours = |m: &Model| m.main_menu().into_iter().find(|i| i.label == "Colours");
        let dir = m.paths.skins_dir().join("tinted");
        std::fs::create_dir_all(&dir).unwrap();
        let toml = "[meta]\nname = \"Tinted\"\nformat_version = 1\n[colors.day]\nback = \"#ffffff\"\n\
            [colors.night]\nback = \"#000020\"\n[playlist]\nnormal_bg = \"back\"\n";
        std::fs::write(dir.join("skin.toml"), toml).unwrap();
        m.set_skin(Some(dir.clone()));
        let sets = colours(&m).unwrap().sub;
        assert_eq!(sets.iter().map(|i| (i.label.as_str(), i.checked)).collect::<Vec<_>>(), [("day", true), ("night", false)]);
        m.on_menu(sets[1].action.clone().unwrap());
        assert_eq!(m.skin.pl.normal_bg, 0x000020);
        assert!(matches!(m.ui.last(), Some(UiReq::SkinChanged)));
        assert!(colours(&m).unwrap().sub[1].checked);
        m.set_skin(None);
        m.set_skin(Some(dir));
        assert_eq!(m.skin.pl.normal_bg, 0x000020, "night again after another skin");
    }

    #[test]
    fn an_edited_skin_is_loaded_again() {
        let mut m = Model::for_tests();
        let dir = m.paths.skins_dir().join("vector");
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str| std::fs::write(dir.join("skin.toml"), format!("[meta]\nname = \"{name}\"\nformat_version = 1\n")).unwrap();
        write("First");
        m.set_skin(Some(dir.clone()));
        assert_eq!(m.skin.name, "First");
        m.reload_skin_if_changed();
        assert_eq!(m.ui.len(), 1, "nothing changed: no reload");
        std::thread::sleep(std::time::Duration::from_millis(20));
        write("Second");
        m.reload_skin_if_changed();
        assert_eq!(m.skin.name, "Second");
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("skin.toml"), "[meta]\nname = 1\n").unwrap();
        m.reload_skin_if_changed();
        assert_eq!(m.skin.name, "Second", "a broken edit keeps the skin");
        assert!(m.transient.as_ref().is_some_and(|t| t.0.starts_with("SKIN ERROR: ")));
    }

    #[test]
    fn minimizing_to_the_tray_shows_the_icon_until_the_windows_come_back() {
        let mut m = Model::for_tests();
        m.settings_mut().tray_icon = false;
        m.exec(Command::Minimize);
        assert!(matches!(m.ui.pop(), Some(UiReq::Minimize)), "to the taskbar");
        assert!(!m.media_snapshot().tray);

        m.settings_mut().minimize_to_tray = true;
        m.exec(Command::Minimize);
        assert!(m.in_tray && matches!(m.ui.pop(), Some(UiReq::Layout)), "the windows hide");
        assert!(m.media_snapshot().tray, "the icon comes for them");

        m.on_remote(vec![Remote::Show]);
        assert!(!m.in_tray && !m.media_snapshot().tray, "back up, the icon goes");
        assert!(matches!(m.ui[..], [UiReq::Layout, UiReq::Raise]));

        m.settings_mut().tray_icon = true;
        m.exec(Command::Minimize);
        m.exec(Command::ToggleMainWindow);
        assert!(m.media_snapshot().tray, "an icon asked for stays");
    }

    /// The entry `label` of the main menu's Toolbar mode.
    fn toolbar(m: &Model, label: &str) -> Option<MenuItem> {
        let mode = m.main_menu().into_iter().find(|i| i.label == "Toolbar mode")?;
        mode.sub.into_iter().find(|i| i.label == label)
    }

    #[test]
    fn maximizing_the_library_opens_it_whole() {
        let mut m = Model::for_tests();
        m.settings_mut().ml_open = false;
        m.exec(Command::ToggleLibraryMaximize);
        let s = m.settings();
        assert!(s.ml_max && s.ml_open, "shown");
        assert!(matches!(m.ui.last(), Some(UiReq::Layout)));
        m.exec(Command::ToggleLibraryMaximize);
        assert!(!m.settings().ml_max && m.settings().ml_open, "back to its own size, still open");
    }

    #[test]
    fn a_bar_skin_offers_the_edge_in_the_main_menu() {
        let mut m = Model::for_tests();
        m.skin.layout.windows[0].bar = None; // the built-in skin has a bar view
        assert!(m.main_menu().iter().all(|i| i.label != "Toolbar mode"), "no bar, no choice");
        m.skin.layout.windows[0].placement = popamp_skin::layout::Placement::Bar(BarEdge::Bottom);
        assert!(toolbar(&m, "On").is_none() && toolbar(&m, "Size").is_some(), "a bar it is, with a size");
        let items = toolbar(&m, "Position").unwrap().sub;
        assert!(items[1].checked && !items[0].checked, "the skin's edge");
        m.on_menu(items[0].action.clone().unwrap());
        assert_eq!(crate::bar::edge(&m), Some(BarEdge::Top));
        assert!(matches!(m.ui.last(), Some(UiReq::Layout)));
    }

    #[test]
    fn a_skin_with_both_lets_the_user_pick_window_or_bar() {
        use popamp_skin::layout::{Bar, Placement, View};
        let mut m = Model::for_tests();
        m.skin.layout.windows[0].bar = None; // the built-in skin has one
        m.settings_mut().main_bar = true;
        assert!(toolbar(&m, "On").is_none(), "the skin has no bar view");
        assert_eq!(crate::bar::edge(&m), None, "and stays a window whatever the setting");
        m.settings_mut().main_bar = false;
        let main = &mut m.skin.layout.windows[0];
        main.bar = Some(Bar { edge: BarEdge::Top, mode: main.normal.clone() });
        let (on, off) = (toolbar(&m, "On").unwrap(), toolbar(&m, "Off").unwrap());
        assert!(off.checked && !on.checked, "a window at first");
        let top = toolbar(&m, "Position").unwrap().sub[0].clone();
        assert!(top.checked && toolbar(&m, "Size").is_some(), "where and how big it will be, chosen before it is on");
        m.on_menu(on.action.unwrap());
        assert!(matches!(m.ui.last(), Some(UiReq::SkinChanged)), "the window is made again as a bar");
        assert_eq!(crate::bind::view(&m, WindowKey::Main.into()), View::Bar);
        assert_eq!(crate::bind::placement(&m, WindowKey::Main.into()), Placement::Bar(BarEdge::Top));
        assert_eq!(crate::bind::view(&m, WindowKey::Eq.into()), View::Normal);
        assert!(toolbar(&m, "On").unwrap().checked);
        m.settings_mut().windowshade = true;
        assert_eq!(crate::bind::view(&m, WindowKey::Main.into()), View::Bar, "a bar has no shade mode");
    }

    #[test]
    fn a_bar_has_its_own_size_in_the_main_menu() {
        let mut m = Model::for_tests();
        m.skin.layout.windows[0].placement = popamp_skin::layout::Placement::Bar(BarEdge::Bottom);
        let sizes = toolbar(&m, "Size").unwrap().sub;
        let checked: Vec<_> = sizes.iter().filter(|i| i.checked).map(|i| i.label.as_str()).collect();
        assert_eq!(checked, ["×2"]);
        let x15 = sizes.iter().find(|i| i.label == "×1.5").unwrap();
        m.on_menu(x15.action.clone().unwrap());
        assert_eq!(m.settings().bar_zoom, 150);
        assert!(!m.settings().dsize, "the windows keep their size");
        assert!(matches!(m.ui.last(), Some(UiReq::Layout)));
    }

    #[test]
    fn the_bar_goes_under_side_panels_only_when_asked_and_where_it_can() {
        let mut m = Model::for_tests();
        m.skin.layout.windows[0].placement = popamp_skin::layout::Placement::Bar(BarEdge::Bottom);
        let item = toolbar(&m, "Full width, under side panels").unwrap();
        assert!(!item.checked, "off at first");
        m.on_menu(item.action.unwrap());
        assert!(m.settings().bar_under_side_panels);
        assert!(matches!(m.ui.last(), Some(UiReq::Layout)));
        assert!(toolbar(&m, "Full width, under side panels").unwrap().checked);
        m.bar_width_given = true;
        assert!(toolbar(&m, "Full width, under side panels").is_none(), "the desktop sizes the bar");
    }

    #[test]
    fn the_bar_size_menu_offers_only_the_sizes_that_fit_the_monitor() {
        let mut m = Model::for_tests();
        m.skin.layout.windows[0].bar = None;
        m.skin.layout.windows[0].placement = popamp_skin::layout::Placement::Bar(BarEdge::Bottom);
        m.skin.layout.windows[0].normal.width = popamp_skin::layout::Dim::Free { min: 400, step: 1 };
        m.screen = Some(crate::bar::Screen { x: 0, y: 0, w: 700, h: 600 });
        let sizes = toolbar(&m, "Size").unwrap().sub;
        let labels: Vec<_> = sizes.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, ["×1", "×1.25", "×1.5", "×1.75"]);
        let checked: Vec<_> = sizes.iter().filter(|i| i.checked).map(|i| i.label.as_str()).collect();
        assert_eq!(checked, ["×1.75"], "the size shown, x2 being chosen");
    }

    #[test]
    fn size_menu_sets_double_size_and_its_zoom() {
        let mut m = Model::for_tests();
        m.on_menu(MenuAction::Zoom(150));
        assert!(m.settings().dsize && m.settings().zoom == 150);
        m.exec(Command::ToggleDoubleSize);
        assert!(!m.settings().dsize);
        m.exec(Command::ToggleDoubleSize);
        assert_eq!(crate::scale::Scale::of(m.settings()).px(100), 150, "Ctrl+D returns to the chosen size");
        m.on_menu(MenuAction::Zoom(100));
        assert!(!m.settings().dsize && m.settings().zoom == 150);
    }

    #[test]
    fn bookmarks_current_and_selected_and_persist() {
        let mut m = with_songs(3);
        m.exec(Command::AddBookmark); // nothing playing: nothing to add
        assert!(m.bookmarks.is_empty());
        m.playlist.set_current(Some(1));
        m.exec(Command::AddBookmark);
        m.playlist.select_only(0);
        m.playlist.select_range(0, 2);
        m.exec(Command::BookmarkSelected);
        assert_eq!(titles(&m), ["Song 2", "Song 1", "Song 2", "Song 3"]);
        assert_eq!(m.bookmarks[0].location, "/music/2.mp3");
        // Saved: a new model on the same settings directory sees them.
        let again = Model::headless(m.paths.clone(), Config::load(m.paths.ini_file()));
        assert_eq!(titles(&again), titles(&m));
    }

    #[test]
    fn eq_default_preset_saves_and_loads() {
        let mut m = Model::for_tests();
        m.set_eq_band(0, 10);
        m.exec(Command::EqSaveDefault);
        m.exec(Command::EqReset);
        assert_eq!(m.settings().eq_bands()[0], 31);
        m.exec(Command::EqLoadDefault);
        assert_eq!(m.settings().eq_bands()[0], 10);
    }

    #[test]
    fn about_names_every_system_popamp_runs_on() {
        let mut m = with_songs(0);
        m.exec(Command::About);
        let Some(UiReq::Dialog(DialogKind::Info, Request::Info { text, .. })) = m.ui.last() else { panic!("no About") };
        assert!(text.contains("macOS, Linux and Windows"), "{text}");
    }

    #[test]
    fn generates_an_html_playlist() {
        let mut m = with_songs(2);
        m.exec(Command::PlGenerateHtml);
        assert!(matches!(m.ui.last(), Some(UiReq::Dialog(DialogKind::SaveHtml, _))));
        let path = m.paths.config_dir.join("list");
        std::fs::create_dir_all(&m.paths.config_dir).unwrap();
        m.on_dialog(DialogResult { kind: DialogKind::SaveHtml, values: vec![path.to_string_lossy().into_owned()] });
        let html = std::fs::read_to_string(path.with_extension("html")).unwrap();
        assert!(html.contains("<li>Song 2 <span>(?)</span></li>"));
    }

    #[test]
    fn explore_opens_each_folder_of_the_picked_files_once() {
        let mut m = with_songs(2);
        let more = ["/other/a.flac", "http://radio.example/stream", "/music/sub/b.ogg"]
            .map(|l| Item { location: l.to_string(), ..Item::default() });
        m.on_expanded(more.into(), AddMode::Append);
        m.playlist.select_range(0, 4);
        assert_eq!(m.explore_folders(), ["/music", "/other", "/music/sub"]);
        m.playlist.select_only(3);
        assert!(m.explore_folders().is_empty(), "a stream has no folder");
        assert!(m.playlist_row_menu().iter().any(|i| matches!(i.action, Some(MenuAction::Cmd(Command::PlExploreFolder)))));
    }

    #[test]
    fn selected_playlist_files_are_rated_from_the_menu() {
        let mut m = with_songs(3);
        m.on_expanded(vec![Item { location: "http://radio.example/stream".into(), ..Item::default() }], AddMode::Append);
        let rate = m.playlist_row_menu().into_iter().find(|i| i.label == "Rate item(s)").expect("in the item menu");
        let labels: Vec<&str> = rate.sub.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, ["★★★★★", "★★★★☆", "★★★☆☆", "★★☆☆☆", "★☆☆☆☆", "No rating"]);
        m.playlist.select_only(1);
        m.playlist.select_range(1, 3);
        m.exec(Command::PlRate4);
        let kept = popamp_core::stats::Stats::load(&m.paths.stats_file());
        let stars = |p: &str| kept.get(p).rating.stars();
        assert_eq!([stars("/music/1.mp3"), stars("/music/2.mp3"), stars("/music/3.mp3")], [0, 4, 4]);
        assert_eq!(stars("http://radio.example/stream"), 0, "a stream is not rated");
    }

    #[test]
    fn removing_and_playing_bookmarks() {
        let mut m = with_songs(2);
        m.playlist.select_range(0, 1);
        m.exec(Command::BookmarkSelected);
        m.remove_bookmark(0);
        m.remove_bookmark(7); // out of range: ignored
        assert_eq!(titles(&m), ["Song 2"]);
        let menu = m.bookmarks_menu();
        assert!(menu.iter().any(|i| i.label == "Song 2"));
    }

    #[test]
    fn the_next_dialog_opens_where_the_last_pick_was() {
        let mut m = Model::for_tests();
        m.add(vec!["/music/Album A".into()], AddMode::Append);
        assert_eq!(m.start_dir(), Some(PathBuf::from("/music")), "beside a picked folder");
        m.add(vec!["http://radio/".into(), "/music/Album B/1.flac".into()], AddMode::Append);
        assert_eq!(m.start_dir(), Some(PathBuf::from("/music/Album B")), "with a picked file");
    }

    // --- the play queue (#108) ---------------------------------------------

    /// What plays (or would play) now.
    fn at(m: &Model) -> Option<&str> {
        m.playing_entry().map(|e| e.location.as_str())
    }

    fn id_of(m: &Model, i: usize) -> u64 {
        m.playlist.entry(i).unwrap().id
    }

    /// The engine says it plays, so Next plays rather than only picks.
    fn sounding(m: &Model) {
        let info = popamp_audio::StreamInfo {
            sample_rate: 44_100,
            channels: 2,
            length_ms: Some(1000),
            bitrate_kbps: None,
            codec: "mp3".into(),
            seekable: true,
        };
        m.engine.simulate(PlayState::Playing, 0, &info);
    }

    #[test]
    fn queued_tracks_play_next_then_the_playlist_goes_on_after_the_last() {
        let mut m = with_songs(5);
        m.play_index(0);
        sounding(&m);
        let (four, two) = (id_of(&m, 3), id_of(&m, 1));
        m.queue_toggle(&[four]);
        m.queue_toggle(&[two]);
        assert_eq!(m.queue_position(four), Some(1));
        m.next();
        assert_eq!(at(&m), Some("/music/4.mp3"));
        m.next();
        assert_eq!(at(&m), Some("/music/2.mp3"));
        assert!(m.queue.is_empty(), "played tracks leave the queue");
        m.next();
        assert_eq!(at(&m), Some("/music/3.mp3"), "the playlist goes on after the last queued track");
    }

    #[test]
    fn play_next_goes_before_the_queue_and_a_second_toggle_dequeues() {
        let mut m = with_songs(4);
        m.play_index(0);
        sounding(&m);
        let (two, three, four) = (id_of(&m, 1), id_of(&m, 2), id_of(&m, 3));
        m.queue_toggle(&[four, two]);
        m.queue_toggle(&[two]);
        assert_eq!(m.queue_position(two), None, "toggled off");
        m.queue_first(&[three]);
        assert_eq!(m.queue, [three, four]);
        m.next();
        assert_eq!(at(&m), Some("/music/3.mp3"));
    }

    #[test]
    fn after_the_library_the_queue_plays_then_the_playlist() {
        let mut m = with_songs(2);
        m.lib_queue.extend(["/lib/a.mp3", "/lib/b.mp3"].map(Entry::new));
        m.play_in(Source::Library, 0);
        sounding(&m);
        let item = Item { location: "/lib/z.mp3".into(), ..Item::default() };
        m.on_expanded(vec![item], AddMode::PlayNext);
        assert_eq!(m.playlist.len(), 3, "Play next adds to the playlist");
        m.next();
        assert_eq!((m.source, at(&m)), (Source::Playlist, Some("/lib/z.mp3")));
        m.next();
        assert_eq!((m.source, at(&m)), (Source::Playlist, Some("/music/1.mp3")), "the playlist, not the library");
    }

    #[test]
    fn a_gapless_switch_into_a_queued_track_leaves_the_library() {
        let mut m = with_songs(2);
        m.lib_queue.extend(["/lib/a.mp3", "/lib/b.mp3"].map(Entry::new));
        m.play_in(Source::Library, 0);
        let two = id_of(&m, 1);
        m.queue_toggle(&[two]);
        let info = popamp_audio::StreamInfo {
            sample_rate: 44_100,
            channels: 2,
            length_ms: Some(1000),
            bitrate_kbps: None,
            codec: "mp3".into(),
            seekable: true,
        };
        m.on_engine(EngineEvent::TrackChanged { id: two, info, meta: TrackMeta::default() });
        assert_eq!((m.source, at(&m)), (Source::Playlist, Some("/music/2.mp3")));
        assert!(m.queue.is_empty());
    }

    #[test]
    fn the_playlist_menu_queues_the_picked_items_and_the_rows_show_where() {
        let mut m = with_songs(4);
        let labels: Vec<String> = m.playlist_row_menu().into_iter().map(|i| i.label).collect();
        assert!(labels.iter().any(|l| l == "Queue item(s)") && labels.iter().any(|l| l == "Play next"), "{labels:?}");
        let (two, three, four) = (id_of(&m, 1), id_of(&m, 2), id_of(&m, 3));
        m.playlist.select_only(3);
        m.exec(Command::PlQueueToggle);
        m.playlist.select_only(1);
        m.playlist.select_range(1, 2);
        m.exec(Command::PlPlayNext);
        assert_eq!(m.queue, [two, three, four]);
        assert_eq!(m.queue_mark(3), "[3] ");
        m.playlist.select_only(3);
        m.exec(Command::PlQueueToggle);
        assert_eq!((m.queue.len(), m.queue_mark(3)), (2, String::new()), "Queue again takes it off");
    }

    #[test]
    fn a_file_is_read_again_only_when_it_changed_since_its_tags_were_kept() {
        let dir = std::env::temp_dir().join(format!("popamp-tagcache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.flac");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-audio/tests/fixtures/silence.flac");
        std::fs::copy(fixture, &file).unwrap();
        let path = file.to_string_lossy().into_owned();
        let stamp = Stamp::of(&file).unwrap();
        let kept = |stamp| Track::new(path.clone(), stamp, 0, &TrackMeta { title: Some("Kept".into()), ..TrackMeta::default() });
        let (tx, rx) = std::sync::mpsc::channel();
        let ask = spawn_meta_workers(Events::Test(tx), Arc::new(Sources::default()));
        let title = |rx: &std::sync::mpsc::Receiver<AppEvent>| match rx.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(AppEvent::Meta(_, Ok(m), Some(s))) => (m.title, s),
            _ => panic!("no tags"),
        };
        ask.send((1, path.clone(), Some(kept(stamp)))).unwrap();
        assert_eq!(title(&rx), (Some("Kept".into()), stamp), "unchanged: not read");
        ask.send((2, path.clone(), Some(kept(Stamp { size: 1, modified: 1 })))).unwrap();
        assert_eq!(title(&rx).0, None, "changed: read again, and the file has no title");
        // What is read is kept for the next start, for the playlist's files only.
        let mut m = Model::for_tests();
        m.playlist.extend([Entry::new(path.clone())]);
        let id = m.playlist.entry(0).unwrap().id;
        m.on_meta(id, Ok(TrackMeta { title: Some("Read".into()), ..TrackMeta::default() }), Some(stamp));
        m.tag_cache.tracks.push(Track { path: "/gone.mp3".into(), ..Track::default() });
        m.save_session();
        let saved = popamp_core::library::Library::load(&m.paths.tags_file());
        assert_eq!(saved.tracks.iter().map(|t| (t.path.as_str(), t.title())).collect::<Vec<_>>(), [(path.as_str(), "Read")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_playlist_menu_removes_duplicates_and_missing_files() {
        let mut m = with_songs(3);
        let cmds: Vec<_> = m.playlist_row_menu().into_iter().filter_map(|i| i.action).collect();
        assert!(cmds.iter().any(|a| matches!(a, MenuAction::Cmd(Command::RemoveDuplicates))));
        assert!(cmds.iter().any(|a| matches!(a, MenuAction::Cmd(Command::RemoveMissing))));
        let first = m.playlist.entry(0).unwrap().location.clone();
        m.playlist.extend([popamp_core::playlist::Entry::new(first)]);
        m.exec(Command::RemoveDuplicates);
        assert_eq!(m.playlist.len(), 3, "the same file twice is one song");
    }

    /// A file manager starts one popamp per file; the instance gets their
    /// opens one after another and keeps them all (#101).
    #[test]
    fn opens_that_come_together_add_to_the_first() {
        let mut m = Model::for_tests();
        let t = std::time::Instant::now();
        assert_eq!(m.open_mode(t), AddMode::ReplaceAndPlay);
        assert_eq!(m.open_mode(t + Duration::from_millis(500)), AddMode::Append);
        assert_eq!(m.open_mode(t + Duration::from_millis(2300)), AddMode::Append, "each one keeps the burst going");
        assert_eq!(m.open_mode(t + Duration::from_millis(5000)), AddMode::ReplaceAndPlay, "a later open is a new one");
    }

    /// Each open is expanded on its own thread; the first one, which
    /// replaces the playlist, may come back last and must not wipe the
    /// files that came with it.
    #[test]
    fn opens_that_come_together_survive_the_first_coming_back_last() {
        let mut m = Model::for_tests();
        let (tx, rx) = std::sync::mpsc::channel();
        m.events = Events::Test(tx);
        m.on_remote(vec![Remote::Open(vec!["/music/a.mp3".into()])]);
        m.on_remote(vec![Remote::Open(vec!["/music/b.mp3".into()])]);
        let mut expanded = Vec::new();
        while let Ok(ev) = rx.recv_timeout(Duration::from_millis(500)) {
            if let AppEvent::Expanded { items, mode } = ev {
                expanded.push((items, mode));
            }
        }
        // The appends first, then the replace: the worst order.
        expanded.sort_by_key(|(_, mode)| *mode == AddMode::ReplaceAndPlay);
        for (items, mode) in expanded {
            m.on_expanded(items, mode);
        }
        while let Ok(ev) = rx.recv_timeout(Duration::from_millis(500)) {
            if let AppEvent::Expanded { items, mode } = ev {
                m.on_expanded(items, mode);
            }
        }
        let locations: Vec<&str> = m.playlist.entries().iter().map(|e| e.location.as_str()).collect();
        assert_eq!(locations, ["/music/a.mp3", "/music/b.mp3"]);
    }

    #[test]
    fn a_queued_track_taken_off_the_playlist_is_skipped() {
        let mut m = with_songs(4);
        m.play_index(0);
        sounding(&m);
        let (three, four) = (id_of(&m, 2), id_of(&m, 3));
        m.queue_toggle(&[three, four]);
        m.playlist.select_only(2);
        m.exec(Command::PlRemoveSelected);
        m.next();
        assert_eq!(at(&m), Some("/music/4.mp3"));
    }

    /// The question waits; the selection may change meanwhile.
    #[test]
    fn delete_from_disk_in_the_row_menu_deletes_the_files_it_asked_about() {
        let mut m = Model::for_tests();
        let music = m.paths.config_dir.join("music");
        std::fs::create_dir_all(&music).unwrap();
        let [a, b] = ["a.mp3", "b.mp3"].map(|n| {
            std::fs::write(music.join(n), b"not music").unwrap();
            music.join(n).to_string_lossy().into_owned()
        });
        let items = [a.as_str(), b.as_str(), "https://radio.example/live"]
            .map(|l| Item { location: l.to_string(), meta: TrackMeta::default() })
            .to_vec();
        m.on_expanded(items, AddMode::Append);
        assert!(m.playlist_row_menu().iter().any(|i| i.label.starts_with("Physically remove")), "in the row menu");
        m.playlist.select_all(true);
        m.exec(Command::PhysicallyRemove);
        let Some(UiReq::Dialog(_, Request::Question { text, .. })) = m.ui.pop() else { panic!("no question") };
        assert!(text.starts_with("Move 2 files to the trash"), "by default, and a stream is no file: {text}");
        // For good, past the trash, so that the test leaves nothing in it.
        m.settings_mut().delete_skip_trash = true;
        m.exec(Command::PhysicallyRemove);
        let Some(UiReq::Dialog(kind, Request::Question { text, .. })) = m.ui.pop() else { panic!("no question") };
        assert!(text.starts_with("Permanently delete 2 files"), "a stream is no file: {text}");
        m.playlist.select_all(false);
        m.on_dialog(DialogResult { kind, values: vec!["yes".into()] });
        assert!(!Path::new(&a).exists() && !Path::new(&b).exists());
        let left: Vec<&str> = m.playlist.entries().iter().map(|e| e.location.as_str()).collect();
        assert_eq!(left, ["https://radio.example/live"]);
    }

    /// Its stream has no tags; the catalog's stay.
    #[test]
    fn a_catalog_track_keeps_its_title_when_it_plays() {
        let mut m = Model::for_tests();
        let station = Item { location: "radio:96064".into(), meta: TrackMeta { title: Some("Jazz FM".into()), ..TrackMeta::default() } };
        m.on_expanded(vec![station], AddMode::Append);
        m.play_index(0);
        let info = popamp_audio::StreamInfo {
            sample_rate: 44_100,
            channels: 2,
            length_ms: None,
            bitrate_kbps: None,
            codec: "mp3".into(),
            seekable: false,
        };
        m.on_engine(EngineEvent::Started { id: id_of(&m, 0), info, meta: TrackMeta::default(), stream: None });
        assert_eq!(m.playing_entry().map(|e| e.display.as_str()), Some("Jazz FM"));
    }

    /// A station playing from the catalog, sent as `record_as`.
    fn station_playing(m: &mut Model, record_as: Option<&'static str>) {
        let station = Item { location: "radio:96064".into(), meta: TrackMeta { title: Some("Jazz FM".into()), ..TrackMeta::default() } };
        m.on_expanded(vec![station], AddMode::Append);
        m.play_index(0);
        let info = popamp_audio::StreamInfo {
            sample_rate: 44_100,
            channels: 2,
            length_ms: None,
            bitrate_kbps: None,
            codec: "mp3".into(),
            seekable: false,
        };
        let stream = popamp_audio::stream::StreamHeaders { record_as, ..Default::default() };
        m.on_engine(EngineEvent::Started { id: id_of(m, 0), info, meta: TrackMeta::default(), stream: Some(stream) });
    }

    fn record_item(m: &Model) -> MenuItem {
        let playback = m.main_menu().into_iter().flat_map(|i| i.sub).find(|i| i.label == "Record the stream");
        playback.expect("in the Playback menu")
    }

    fn told(m: &Model) -> String {
        m.transient.as_ref().map(|(t, _)| t.clone()).unwrap_or_default()
    }

    #[test]
    fn the_playlist_is_written_once_it_keeps_still_so_a_crash_keeps_it() {
        let mut m = Model::for_tests();
        let on_disk = |m: &Model| plformats::read_file(&m.paths.playlist_file()).map(|items| items.len()).unwrap_or(0);
        m.playlist.push(Entry::new("/music/a.mp3"));
        m.save_due_settings();
        assert_eq!(on_disk(&m), 0, "it may still be filling");
        m.playlist.push(Entry::new("/music/b.mp3"));
        m.save_due_settings();
        assert_eq!(on_disk(&m), 0, "it was still filling");
        m.save_due_settings();
        assert_eq!(on_disk(&m), 2);
    }

    #[test]
    fn a_station_is_recorded_into_a_file_named_after_it_until_asked_to_stop() {
        let mut m = Model::for_tests();
        let folder = m.paths.config_dir.join("recordings");
        m.settings_mut().record_folder = folder.to_string_lossy().into_owned();
        station_playing(&mut m, Some("mp3"));
        assert!(!record_item(&m).checked);
        m.exec(Command::RecordStream);
        let files: Vec<String> =
            std::fs::read_dir(&folder).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert!(matches!(&files[..], [f] if f.starts_with("Jazz FM 20") && f.ends_with(".mp3")), "{files:?}");
        assert_eq!(told(&m), format!("RECORDING: {}", files[0]));
        assert!(record_item(&m).checked);
        m.exec(Command::RecordStream);
        assert_eq!(told(&m), format!("RECORDING SAVED: {}", files[0]));
        assert!(!record_item(&m).checked);
    }

    #[test]
    fn an_address_with_no_title_is_recorded_under_its_site() {
        let mut m = Model::for_tests();
        let folder = m.paths.config_dir.join("recordings");
        m.settings_mut().record_folder = folder.to_string_lossy().into_owned();
        let url = Item { location: "https://cdn.example:8443/live/index.m3u8".into(), meta: TrackMeta::default() };
        m.on_expanded(vec![url], AddMode::Append);
        m.play_index(0);
        let info = popamp_audio::StreamInfo {
            sample_rate: 48_000,
            channels: 2,
            length_ms: None,
            bitrate_kbps: None,
            codec: "aac".into(),
            seekable: false,
        };
        let stream = popamp_audio::stream::StreamHeaders { record_as: Some("aac"), ..Default::default() };
        m.on_engine(EngineEvent::Started { id: id_of(&m, 0), info, meta: TrackMeta::default(), stream: Some(stream) });
        m.exec(Command::RecordStream);
        assert!(told(&m).starts_with("RECORDING: cdn.example 20"), "{}", told(&m));
    }

    #[test]
    fn a_recording_ends_with_its_stream_and_an_ogg_stream_is_not_recorded() {
        let mut m = Model::for_tests();
        m.settings_mut().record_folder = m.paths.config_dir.join("recordings").to_string_lossy().into_owned();
        station_playing(&mut m, Some("aac"));
        m.exec(Command::RecordStream);
        m.on_engine(EngineEvent::Stopped);
        assert!(told(&m).starts_with("RECORDING SAVED: Jazz FM "), "{}", told(&m));
        station_playing(&mut m, None);
        m.exec(Command::RecordStream);
        assert_eq!(told(&m), "ONLY AN MP3 OR AAC STREAM CAN BE RECORDED");
        assert!(!record_item(&m).checked);
    }

    fn cannot_open(m: &mut Model) {
        let id = m.playing_entry().expect("a track").id;
        m.on_engine(EngineEvent::Error { id, message: "no network".into() });
    }

    /// A catalog track with no network, like a file on an unplugged disk.
    #[test]
    fn a_track_that_does_not_open_is_skipped() {
        let mut m = with_songs(3);
        m.play_index(0);
        cannot_open(&mut m);
        assert_eq!(at(&m), Some("/music/2.mp3"));
    }

    #[test]
    fn when_no_track_opens_the_player_stops_after_one_round() {
        let mut m = with_songs(3);
        m.settings_mut().repeat = true;
        m.play_index(0);
        for _ in 0..4 {
            cannot_open(&mut m);
        }
        assert_eq!(at(&m), Some("/music/1.mp3"), "1, 2, 3, 1 failed: no further");
    }
}
