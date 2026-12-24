//! Persistent settings (`popamp.ini`, section `[Popamp]`).
//!
//! Key names follow the original `winamp.ini` keys wherever the setting has
//! the same meaning.

use crate::eqf::Preset;
use crate::ini::Ini;
pub use crate::plugin_store::PluginConfig;
use crate::plugin_store::PluginStore;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const SECTION: &str = "Popamp";
pub const DEFAULT_TITLE_FORMAT: &str = "[%artist% - ]$if2(%title%,$filepart(%filename%))";

pub trait IniValue: Sized {
    fn parse_ini(s: &str) -> Option<Self>;
    fn to_ini(&self) -> String;
}

impl IniValue for i32 {
    fn parse_ini(s: &str) -> Option<Self> {
        s.trim().parse().ok()
    }
    fn to_ini(&self) -> String {
        self.to_string()
    }
}

impl IniValue for u32 {
    fn parse_ini(s: &str) -> Option<Self> {
        s.trim().parse().ok()
    }
    fn to_ini(&self) -> String {
        self.to_string()
    }
}

impl IniValue for f32 {
    fn parse_ini(s: &str) -> Option<Self> {
        s.trim().parse().ok().filter(|v: &f32| v.is_finite())
    }
    fn to_ini(&self) -> String {
        self.to_string()
    }
}

impl IniValue for bool {
    fn parse_ini(s: &str) -> Option<Self> {
        match s.trim() {
            "1" | "true" | "yes" | "on" => Some(true),
            "0" | "false" | "no" | "off" => Some(false),
            _ => None,
        }
    }
    fn to_ini(&self) -> String {
        if *self { "1" } else { "0" }.to_string()
    }
}

impl IniValue for String {
    fn parse_ini(s: &str) -> Option<Self> {
        Some(s.to_string())
    }
    fn to_ini(&self) -> String {
        self.clone()
    }
}

/// How classic skin pixels are scaled to the screen (`wsz_scaling`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scaling {
    /// Whole multiples only; a fractional size rounds down.
    Integer,
    /// Each screen pixel averages the skin pixels it covers: crisp edges,
    /// no uneven pixel steps at fractional sizes.
    Sharp,
    /// Each screen pixel copies the nearest skin pixel.
    Nearest,
}

impl IniValue for Scaling {
    fn parse_ini(s: &str) -> Option<Self> {
        match s.trim() {
            "integer" => Some(Scaling::Integer),
            "sharp" => Some(Scaling::Sharp),
            "nearest" => Some(Scaling::Nearest),
            _ => None,
        }
    }
    fn to_ini(&self) -> String {
        match self {
            Scaling::Integer => "integer",
            Scaling::Sharp => "sharp",
            Scaling::Nearest => "nearest",
        }
        .to_string()
    }
}

/// The screen edge a bar skin's main window sits at (`bar_edge`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarEdge {
    Top,
    Bottom,
}

/// Unset: the edge the skin chose.
impl IniValue for Option<BarEdge> {
    fn parse_ini(s: &str) -> Option<Self> {
        match s.trim() {
            "" => Some(None),
            "top" => Some(Some(BarEdge::Top)),
            "bottom" => Some(Some(BarEdge::Bottom)),
            _ => None,
        }
    }
    fn to_ini(&self) -> String {
        match self {
            None => "",
            Some(BarEdge::Top) => "top",
            Some(BarEdge::Bottom) => "bottom",
        }
        .to_string()
    }
}

/// The longest wait between the library's scans: a day.
pub const MAX_RESCAN_MINUTES: u32 = 24 * 60;

/// How far ahead a played file is read, in megabytes.
pub const DEFAULT_READ_AHEAD_MB: std::num::NonZeroU32 = std::num::NonZeroU32::new(2).unwrap();
pub const MAX_READ_AHEAD_MB: u32 = 1024;

/// Seconds of an internet stream gathered before it plays, and again
/// after the connection stalled long enough to use them up.
pub const DEFAULT_STREAM_BUFFER_S: std::num::NonZeroU32 = std::num::NonZeroU32::new(2).unwrap();
pub const MAX_STREAM_BUFFER_S: u32 = 60;
/// The window sizes offered, in percent.
pub const ZOOMS: [i32; 7] = [100, 125, 150, 175, 200, 250, 300];

macro_rules! settings {
    ($( $(#[$doc:meta])* $field:ident : $ty:ty = $default:expr ),* $(,)?) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct Settings { $( $(#[$doc])* pub $field: $ty ),* }

        impl Default for Settings {
            fn default() -> Self { Self { $( $field: $default ),* } }
        }

        impl Settings {
            pub fn from_ini(ini: &Ini) -> Self {
                let mut s = Self::default();
                $(
                    if let Some(raw) = ini.get(SECTION, stringify!($field)) {
                        match <$ty as IniValue>::parse_ini(raw) {
                            Some(v) => s.$field = v,
                            None => log::warn!("config: ignoring bad value {:?} for {}", raw, stringify!($field)),
                        }
                    }
                )*
                s.sanitize();
                s
            }

            pub fn write_ini(&self, ini: &mut Ini) {
                $( ini.set(SECTION, stringify!($field), self.$field.to_ini()); )*
            }
        }
    };
}

settings! {
    // Window placement (logical pixels at 1x).
    wx: i32 = 100,
    wy: i32 = 100,
    windowshade: bool = false,
    eq_open: bool = true,
    eq_wx: i32 = 100,
    eq_wy: i32 = 216,
    eq_ws: bool = false,
    pe_open: bool = true,
    pe_wx: i32 = 100,
    pe_wy: i32 = 332,
    pe_width: i32 = 275,
    pe_height: i32 = 232,
    pe_ws: bool = false,
    // The media library window.
    ml_open: bool = false,
    ml_wx: i32 = 375,
    ml_wy: i32 = 100,
    ml_width: i32 = 550,
    ml_height: i32 = 348,
    /// The library window is shaded: only its title bar shows.
    ml_max: bool = false,
    /// Look for new and changed files in the library's folders at start.
    ml_scan_at_start: bool = true,
    /// A file moved into the collection takes its folder along when it
    /// leaves that folder empty; the collection's own folders stay.
    ml_remove_empty_folders: bool = true,
    /// Deleting files from disk deletes them for good, past the system's
    /// trash; off, they go to the trash, to be had back from there.
    delete_skip_trash: bool = false,
    // Organize files, as Strawberry keeps them; written by its "Save
    // settings" button only.
    organize_format: String = crate::organize::DEFAULT_FORMAT.to_string(),
    organize_remove_problematic: bool = true,
    organize_remove_non_fat: bool = false,
    organize_remove_non_ascii: bool = false,
    organize_allow_ascii_ext: bool = false,
    organize_replace_spaces: bool = true,
    organize_overwrite: bool = false,
    organize_albumcover: bool = true,
    /// The destination last saved, as its list shows it.
    organize_destination: String = String::new(),
    /// Look through them again from time to time while Popamp runs: each
    /// `ml_rescan_minutes`. Off by default, as a scan of a large library
    /// keeps the disk busy.
    ml_rescan: bool = false,
    ml_rescan_minutes: u32 = 60,
    /// The library table's columns, left to right, with their widths:
    /// `artist:70,title:90`; empty for the first ones.
    ml_columns: String = String::new(),
    /// The width of the library's left panel as dragged, in skin pixels;
    /// 0 for three tenths of the window.
    ml_left: i32 = 0,
    /// The height of its artists and albums over the table as dragged;
    /// 0 for two fifths of the room the three share.
    ml_panes: i32 = 0,
    /// Playlists show their artists and albums over the table too, as
    /// All Music does. Off by default: a playlist is often short.
    ml_list_panes: bool = false,
    /// The library shows the skin's strip over its lists: the track
    /// playing and a visualizer, as the main window does (#107).
    ml_top_strip: bool = true,
    /// The open nodes of the library's views tree, split by tabs, and the
    /// view it shows; see `LibraryPane::tree_state`.
    ml_tree: String = "b:folders\tb:playlists\tb:smart".to_string(),
    ml_view: String = "all".to_string(),
    /// A play counts once this many percent of the track was heard:
    /// 50..=100 in steps of 5.
    listen_percent: u32 = 50,
    // Playback.
    /// 0..=255, Winamp scale.
    volume: i32 = 200,
    /// -127..=127, 0 = centre.
    balance: i32 = 0,
    shuffle: bool = false,
    repeat: bool = false,
    /// Auto-advance to the next track (Shift+R toggles "manual advance").
    pladv: bool = true,
    /// Playlist index to resume at.
    plpos: i32 = 0,
    shuffle_morph_rate: i32 = 50,
    /// The output device, by the name the sound system gives it.
    output_device: String = "default".to_string(),
    buffer_ms: u32 = 150,
    /// How far ahead a played file is read, so a busy disk does not
    /// break the sound.
    read_ahead_mb: u32 = DEFAULT_READ_AHEAD_MB.get(),
    /// Seconds of internet radio gathered ahead, so a slow connection
    /// does not break the sound.
    stream_buffer_s: u32 = DEFAULT_STREAM_BUFFER_S.get(),
    fade_ms: u32 = 1000,
    /// How long one track fades into the next, 0 = gapless.
    crossfade_ms: u32 = 0,
    /// Enter and a double click in the library add to the playlist
    /// instead of replacing it.
    // Window behaviour.
    snap: bool = true,
    snaplen: i32 = 10,
    easymove: bool = true,
    /// Dragging the equalizer or the playlist by its title bar, while docked
    /// to the main window, moves all the docked windows together.
    groupmove: bool = false,
    aot: bool = false,
    /// Windows drawn at `zoom` instead of 1x ("Larger Size", Ctrl+D).
    dsize: bool = false,
    /// The size "Larger Size" switches to, in percent (125..=300).
    zoom: i32 = 200,
    wsz_scaling: Scaling = Scaling::Sharp,
    keeponscreen: bool = true,
    /// On a Wayland desktop, be a Wayland program even where X11 programs
    /// run too (Xwayland). Where they do not, and on COSMIC, Popamp
    /// always is one.
    wayland: bool = false,
    /// The main window is shown as a bar, in a skin that describes it both
    /// as a window and as a bar.
    main_bar: bool = false,
    /// Where a bar skin's bar is; the skin's own edge when unset.
    bar_edge: Option<BarEdge> = None,
    /// How big a bar skin's bar is, in percent, whatever size the other
    /// windows are: 200 makes it as thick as jetAudio's bar.
    bar_zoom: i32 = 200,
    /// A bar spans its monitor's whole width, under the desktop's side
    /// panels: Ubuntu's dock gives the corner up to a bar, but tells only of
    /// the area beside its full height.
    bar_under_side_panels: bool = false,
    dim_inactive: bool = true,
    // Main window.
    timeleftmode: bool = false,
    autoscrollname: bool = true,
    /// Classic visualizer: 0 = off, 1 = spectrum, 2 = oscilloscope.
    sa: i32 = 1,
    sa_peaks: bool = true,
    /// Peak falloff 0 (slow) ..= 4 (fast).
    sa_peak_falloff: i32 = 1,
    /// Bar falloff 0 (slow) ..= 4 (fast).
    safalloff: i32 = 2,
    /// 0 = normal, 1 = fire, 2 = line.
    sa_style: i32 = 0,
    sa_thick: bool = true,
    /// 0 = dots, 1 = lines, 2 = solid, 3 = lines with an afterglow.
    osc_style: i32 = 1,
    vis_fps: u32 = 30,
    // Equalizer.
    use_eq: bool = false,
    autoload_eq: bool = false,
    eq_limiter: bool = true,
    /// 0 = Winamp bands (60Hz..16kHz), 1 = ISO bands (31Hz..16kHz).
    eq_frequencies: i32 = 0,
    /// Ten comma separated band values, 0..=63 where 0 = +12 dB.
    eq_data: String = "31,31,31,31,31,31,31,31,31,31".to_string(),
    /// Preamp, 0..=63 where 0 = +12 dB.
    preamp: i32 = 31,
    /// The user's "Default" equalizer preset (Presets > Load/Save > Default).
    eq_default_data: String = "31,31,31,31,31,31,31,31,31,31".to_string(),
    eq_default_preamp: i32 = 31,
    // Playlist.
    pe_fontsize: i32 = 10,
    shownumsinpl: bool = true,
    zeropadplnum: bool = false,
    titlefmt: String = DEFAULT_TITLE_FORMAT.to_string(),
    // Skins.
    skin: String = String::new(),
    /// The colour set wanted of a skin that has several, by name; a skin
    /// without a set of this name shows its first.
    skin_colors: String = String::new(),
    usecursors: bool = true,
    /// What a right or middle click, or a wheel notch, over a window's title
    /// bar does, as `window:button:action` rules joined by `;`
    /// (Preferences > Shortcuts).
    title_shortcuts: String = String::new(),
    // ReplayGain.
    replaygain: bool = false,
    /// 0 = track, 1 = album.
    replaygain_mode: i32 = 0,
    replaygain_preamp: f32 = 0.0,
    replaygain_non_rg_gain: f32 = -6.0,
    /// The scan window stays open until OK when the scan ends.
    rg_scan_keep_open: bool = true,
    // Desktop.
    /// An icon in the system tray (StatusNotifierItem on Linux).
    tray_icon: bool = true,
    /// Minimizing hides the windows; the tray icon brings them back.
    minimize_to_tray: bool = false,
    /// A desktop notification when the track changes.
    notify_tracks: bool = false,
    /// Ctrl+Alt+Insert/Home/End/PgUp/PgDn and arrows from any program.
    global_hotkeys: bool = false,
    /// The language of menus and windows by its code (`ru`), empty for
    /// the system's.
    language: String = String::new(),
    // Network.
    proxy: String = String::new(),
    /// Where recorded streams go, `~` for the home; empty for a
    /// `Popamp` folder in the music folder.
    record_folder: String = String::new(),
    /// Ask popamp.app at start, at most once a day, whether a newer
    /// Popamp is out.
    update_check: bool = true,
    /// The day (since 1970, UTC) of the last answer from popamp.app.
    update_day: u32 = 0,
    /// The newer version the user chose not to hear of.
    update_skip: String = String::new(),
    // MIDI.
    /// The SoundFont that plays MIDI files, empty for the system's.
    soundfont: String = String::new(),
}

impl Settings {
    /// Brings every value into its allowed range.
    pub fn sanitize(&mut self) {
        self.volume = self.volume.clamp(0, 255);
        self.balance = self.balance.clamp(-127, 127);
        self.preamp = self.preamp.clamp(0, 63);
        self.pe_width = self.pe_width.max(275);
        self.pe_height = self.pe_height.max(116);
        self.ml_width = self.ml_width.max(275);
        self.ml_height = self.ml_height.max(116);
        self.ml_left = self.ml_left.max(0);
        self.ml_panes = self.ml_panes.max(0);
        self.pe_fontsize = self.pe_fontsize.clamp(6, 40);
        self.snaplen = self.snaplen.clamp(0, 100);
        self.zoom = self.zoom.clamp(125, 300);
        self.bar_zoom = self.bar_zoom.clamp(100, 300);
        self.vis_fps = self.vis_fps.clamp(1, 70);
        self.sa = self.sa.clamp(0, 2);
        self.buffer_ms = self.buffer_ms.clamp(40, 2000);
        self.read_ahead_mb = self.read_ahead_mb.clamp(1, MAX_READ_AHEAD_MB);
        self.stream_buffer_s = self.stream_buffer_s.clamp(1, MAX_STREAM_BUFFER_S);
        self.crossfade_ms = self.crossfade_ms.min(10_000);
        self.listen_percent = self.listen_percent.clamp(50, 100) / 5 * 5;
        self.ml_rescan_minutes = self.ml_rescan_minutes.clamp(1, MAX_RESCAN_MINUTES);
        if self.output_device.trim().is_empty() {
            self.output_device = "default".to_string();
        }
    }

    /// The ten EQ bands as 0..=63 values (missing entries are flat).
    pub fn eq_bands(&self) -> [u8; 10] {
        parse_bands(&self.eq_data)
    }

    pub fn set_eq_bands(&mut self, bands: &[u8; 10]) {
        self.eq_data = format_bands(bands);
    }

    /// The user's "Default" equalizer preset; flat until one is saved.
    pub fn eq_default(&self) -> Preset {
        Preset { name: "Default".into(), bands: parse_bands(&self.eq_default_data), preamp: self.eq_default_preamp.clamp(0, 63) as u8 }
    }

    pub fn set_eq_default(&mut self, p: &Preset) {
        self.eq_default_data = format_bands(&p.bands);
        self.eq_default_preamp = p.preamp as i32;
    }
}

/// Ten comma-separated band values (0..=63); missing or bad ones are flat.
fn parse_bands(s: &str) -> [u8; 10] {
    let mut bands = [31u8; 10];
    for (slot, part) in bands.iter_mut().zip(s.split(',')) {
        if let Ok(v) = part.trim().parse::<u8>() {
            *slot = v.min(63);
        }
    }
    bands
}

fn format_bands(bands: &[u8; 10]) -> String {
    bands.iter().map(u8::to_string).collect::<Vec<_>>().join(",")
}

/// Where Popamp keeps its files.
#[derive(Clone, Debug)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    /// Read-only folders that packages install skins and plug-ins into,
    /// after `data_dir` in precedence; none on Windows or in portable mode.
    pub share_dirs: Vec<PathBuf>,
}

impl Paths {
    /// Resolves the system's directories; a `popamp.ini` next to the executable selects
    /// portable mode, and `override_dir` (from `/INIDIR=`) wins over both.
    pub fn resolve(override_dir: Option<PathBuf>) -> Self {
        if let Some(dir) = override_dir {
            return Self { config_dir: dir.clone(), data_dir: dir, share_dirs: Vec::new() };
        }
        if let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
            if exe_dir.join("popamp.ini").is_file() {
                return Self { config_dir: exe_dir.clone(), data_dir: exe_dir, share_dirs: Vec::new() };
            }
        }
        Self::system()
    }

    /// Everything in `%APPDATA%\popamp`, as Winamp keeps it.
    #[cfg(windows)]
    fn system() -> Self {
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let dir = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData").join("Roaming")).join("popamp");
        Self { config_dir: dir.clone(), data_dir: dir, share_dirs: Vec::new() }
    }

    /// `~/Library/Application Support/popamp`, and the app bundle's
    /// resources for what comes with it.
    #[cfg(target_os = "macos")]
    fn system() -> Self {
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
        macos_paths(&home, std::env::current_exe().ok().as_deref())
    }

    /// The XDG directories.
    #[cfg(all(not(windows), not(target_os = "macos")))]
    fn system() -> Self {
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let xdg = |var: &str, fallback: &str| {
            std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(fallback))
        };
        Self {
            config_dir: xdg("XDG_CONFIG_HOME", ".config").join("popamp"),
            data_dir: xdg("XDG_DATA_HOME", ".local/share").join("popamp"),
            share_dirs: share_dirs(std::env::var_os("XDG_DATA_DIRS")),
        }
    }

    pub fn ini_file(&self) -> PathBuf {
        self.config_dir.join("popamp.ini")
    }
    pub fn playlist_file(&self) -> PathBuf {
        self.config_dir.join("popamp.m3u8")
    }
    pub fn bookmarks_file(&self) -> PathBuf {
        self.config_dir.join("bookmarks.m3u8")
    }
    pub fn history_file(&self) -> PathBuf {
        self.config_dir.join("history.txt")
    }
    pub fn smart_file(&self) -> PathBuf {
        self.config_dir.join("smart.toml")
    }
    /// The library's own playlists, a file each.
    pub fn playlists_dir(&self) -> PathBuf {
        self.config_dir.join("playlists")
    }
    pub fn stats_file(&self) -> PathBuf {
        self.config_dir.join("stats.txt")
    }
    pub fn replaygain_file(&self) -> PathBuf {
        self.config_dir.join("replaygain.txt")
    }
    pub fn library_file(&self) -> PathBuf {
        self.config_dir.join("library.jsonl")
    }
    /// The tags of the playlist's files the library does not have, in the
    /// library's format: read again only when a file changed.
    pub fn tags_file(&self) -> PathBuf {
        self.config_dir.join("tags.jsonl")
    }
    /// What the library knows of catalog `id`'s tree.
    pub fn catalog_file(&self, id: &str) -> PathBuf {
        self.config_dir.join("catalogs").join(format!("{id}.jsonl"))
    }
    /// The covers catalogs' tracks name, fetched once.
    pub fn catalog_covers(&self) -> PathBuf {
        self.config_dir.join("catalogs").join("covers")
    }
    pub fn eq_library(&self) -> PathBuf {
        self.config_dir.join("popamp.q1")
    }
    pub fn eq_auto_library(&self) -> PathBuf {
        self.config_dir.join("popamp_auto.q1")
    }
    /// The user's skins folder, where skins are installed to.
    pub fn skins_dir(&self) -> PathBuf {
        self.data_dir.join("skins")
    }
    /// The user's plug-ins folder.
    pub fn plugins_dir(&self) -> PathBuf {
        self.data_dir.join("plugins")
    }
    /// Every folder skins are read from, the user's first: of two with the
    /// same name, the first one wins.
    pub fn skins_dirs(&self) -> Vec<PathBuf> {
        self.with_shared("skins")
    }
    /// Every folder plug-ins are read from, the user's first, as for skins.
    pub fn plugins_dirs(&self) -> Vec<PathBuf> {
        self.with_shared("plugins")
    }
    fn with_shared(&self, sub: &str) -> Vec<PathBuf> {
        std::iter::once(&self.data_dir).chain(&self.share_dirs).map(|d| d.join(sub)).collect()
    }
}

/// The folders on macOS for the home folder `home` and the program `exe`:
/// settings and data in one folder, as on Windows; what a `Popamp.app`
/// carries in its `Resources`, but only for a program inside a bundle.
#[cfg(any(target_os = "macos", test))]
fn macos_paths(home: &Path, exe: Option<&Path>) -> Paths {
    let dir = home.join("Library").join("Application Support").join("popamp");
    let named = |p: &Path, n: &str| p.file_name().is_some_and(|f| f == n);
    let contents = exe.and_then(Path::parent).filter(|d| named(d, "MacOS")).and_then(Path::parent).filter(|d| named(d, "Contents"));
    let share_dirs = contents.map(|c| c.join("Resources").join("popamp")).into_iter().collect();
    Paths { config_dir: dir.clone(), data_dir: dir, share_dirs }
}

/// `popamp` in each of `$XDG_DATA_DIRS`, where packages put what they
/// install. As the XDG spec says, relative entries are ignored, and unset
/// or empty means `/usr/local/share:/usr/share`.
#[cfg(all(not(windows), any(not(target_os = "macos"), test)))]
fn share_dirs(var: Option<std::ffi::OsString>) -> Vec<PathBuf> {
    let var = var.filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in std::env::split_paths(&var).filter(|p| p.is_absolute()) {
        let dir = PathBuf::from_iter(dir.components()).join("popamp");
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// How long a slider or a window keeps still before it is written.
impl Settings {
    /// These settings with `other`'s sliders and window places: what a
    /// mouse drags, many changes a second.
    fn with_sliders_of(&self, other: &Settings) -> Settings {
        let mut s = self.clone();
        (s.volume, s.balance, s.preamp) = (other.volume, other.balance, other.preamp);
        s.eq_data.clone_from(&other.eq_data);
        (s.wx, s.wy, s.eq_wx, s.eq_wy, s.pe_wx, s.pe_wy, s.ml_wx, s.ml_wy) =
            (other.wx, other.wy, other.eq_wx, other.eq_wy, other.pe_wx, other.pe_wy, other.ml_wx, other.ml_wy);
        (s.pe_width, s.pe_height, s.ml_width, s.ml_height, s.ml_left) =
            (other.pe_width, other.pe_height, other.ml_width, other.ml_height, other.ml_left);
        s
    }
}

pub const SLIDER_REST: Duration = Duration::from_secs(3);

/// Settings plus the parsed file they came from, so unknown keys survive a save.
pub struct Config {
    pub settings: Settings,
    ini: Ini,
    path: PathBuf,
    plugins: PluginStore,
    /// True when there was no file: the player's first start.
    new: bool,
    /// The settings as last written, and as [`Config::save_when_due`] last
    /// saw them, with when they last changed.
    saved: Settings,
    seen: Settings,
    changed: Instant,
}

impl Config {
    pub fn load(path: PathBuf) -> Self {
        let new = matches!(std::fs::metadata(&path), Err(e) if e.kind() == io::ErrorKind::NotFound);
        let mut ini = match std::fs::read(&path) {
            Ok(bytes) => Ini::parse_bytes(&bytes),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ini::new(),
            Err(e) => {
                log::warn!("config: cannot read {}: {e}", path.display());
                Ini::new()
            }
        };
        move_youtube_settings(&mut ini);
        let mut plugins = PluginStore::load(path.with_file_name("plugin-settings"));
        plugins.adopt(&mut ini);
        let settings = Settings::from_ini(&ini);
        Self { saved: settings.clone(), seen: settings.clone(), changed: Instant::now(), settings, ini, path, plugins, new }
    }

    /// True when the player starts for the first time here.
    pub fn is_new(&self) -> bool {
        self.new
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A copy of the plug-ins' settings and grants, for a loading thread.
    pub fn plugins(&self) -> PluginConfig {
        self.plugins.snapshot()
    }

    pub fn set_plugin_value(&mut self, id: &str, key: &str, value: &str) {
        self.plugins.set_value(id, key, value);
    }

    /// Stores what the player keeps for plug-in `id`; see
    /// [`PluginConfig::player_value`].
    pub fn set_plugin_player_value(&mut self, id: &str, key: &str, value: &str) {
        self.plugins.set_player_value(id, key, value);
    }

    /// Keeps the plug-ins' passwords in `keyring`; see
    /// [`PluginStore::use_keyring`].
    pub fn use_keyring(&mut self, keyring: crate::keyring::Keyring) {
        self.plugins.use_keyring(keyring);
    }

    /// Keeps a setting of type password in the keyring, apart from the
    /// others; the error says why it could not.
    pub fn set_plugin_secret(&mut self, id: &str, key: &str, value: &str) -> Result<(), String> {
        self.plugins.set_secret(id, key, value)
    }

    /// Stores how far the user narrowed what plug-in `id` may do.
    pub fn set_plugin_limit(&mut self, id: &str, key: &str, value: &str) {
        self.plugins.set_limit(id, key, value);
    }

    pub fn set_plugin_grant(&mut self, id: &str, grant: &str) {
        self.plugins.set_grant(id, grant);
    }

    /// Deletes plug-in `id`'s settings, grant and limits.
    pub fn forget_plugin(&mut self, id: &str) -> io::Result<()> {
        self.plugins.forget(id)
    }

    /// What the player keeps for a skin's own window `id` under `key`, in
    /// the file's section `[window.<id>]`.
    pub fn window_value(&self, id: &str, key: &str) -> Option<&str> {
        self.ini.get(&format!("window.{id}"), key)
    }

    pub fn set_window_value(&mut self, id: &str, key: &str, value: &str) {
        self.ini.set(&format!("window.{id}"), key, value);
    }

    /// Writes atomically (temp file + rename), the plug-ins' folders too.
    pub fn save(&mut self) -> io::Result<()> {
        self.saved = self.settings.clone();
        let plugins = self.plugins.save();
        self.settings.write_ini(&mut self.ini);
        write_atomic(&self.path, self.ini.to_string_pretty().as_bytes()).and(plugins)
    }

    /// Called now and then: writes changed settings at once, except while
    /// only sliders and window places have moved: those once they have
    /// kept still for [`SLIDER_REST`], so that a dragged volume is written
    /// once, not at each step. A shutdown or a crash, which never reach the
    /// save at quitting, keeps them. Plug-ins' settings and grants are
    /// written at once.
    pub fn save_when_due(&mut self, now: Instant) -> io::Result<()> {
        let plugins = self.plugins.save();
        self.save_settings_when_due(now).and(plugins)
    }

    fn save_settings_when_due(&mut self, now: Instant) -> io::Result<()> {
        if self.settings == self.saved {
            return Ok(());
        }
        if self.settings != self.seen {
            (self.seen, self.changed) = (self.settings.clone(), now);
        }
        if self.settings.with_sliders_of(&self.saved) == self.saved && now.duration_since(self.changed) < SLIDER_REST {
            return Ok(());
        }
        self.save()
    }
}

/// YouTube left the core for the `youtube` plug-in: its old settings
/// (key, default, plug-in key) become the plug-in's, unless they were
/// left at their default or the plug-in has its own already.
const MOVED_TO_YOUTUBE: [(&str, &str, &str); 3] =
    [("ytdlp_path", "yt-dlp", "yt-dlp"), ("ffmpeg_path", "ffmpeg", "ffmpeg"), ("ytdlp_format", "bestaudio[ext=m4a]/bestaudio", "format")];

fn move_youtube_settings(ini: &mut Ini) {
    for (old, default, new) in MOVED_TO_YOUTUBE {
        let Some(value) = ini.remove(SECTION, old) else { continue };
        if value != default && ini.get("plugin.youtube", new).is_none() {
            ini.set("plugin.youtube", new, value);
        }
    }
}

pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp~");
    // On disk before the rename: else a power cut can keep the rename and
    // lose the bytes, and the file comes back as zeros (seen on Windows).
    let mut file = std::fs::File::create(&tmp)?;
    io::Write::write_all(&mut file, data)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyring::Keyring;

    #[test]
    fn a_mac_keeps_settings_in_application_support() {
        let home = Path::new("/Users/u");
        let p = macos_paths(home, Some(Path::new("/Users/u/bin/popamp")));
        let support = PathBuf::from("/Users/u/Library/Application Support/popamp");
        assert_eq!((p.config_dir.clone(), p.data_dir.clone()), (support.clone(), support));
        assert!(p.share_dirs.is_empty());
    }

    #[test]
    fn an_app_bundle_shares_its_resources() {
        let p = macos_paths(Path::new("/Users/u"), Some(Path::new("/Applications/Popamp.app/Contents/MacOS/popamp")));
        assert_eq!(p.share_dirs, [PathBuf::from("/Applications/Popamp.app/Contents/Resources/popamp")]);
    }

    #[test]
    fn defaults_and_round_trip() {
        let mut s = Settings {
            volume: 123,
            titlefmt: "%title%".into(),
            zoom: 150,
            wsz_scaling: Scaling::Nearest,
            bar_edge: Some(BarEdge::Top),
            bar_zoom: 150,
            ml_tree: "b:smart\tf:/music/A b\\tc".into(),
            ..Default::default()
        };
        s.set_eq_bands(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 63]);
        let mut ini = Ini::new();
        s.write_ini(&mut ini);
        let back = Settings::from_ini(&Ini::parse(&ini.to_string_pretty()));
        assert_eq!(back, s);
        assert_eq!(back.eq_bands()[9], 63);
    }

    #[test]
    fn eq_default_preset_is_flat_until_saved() {
        let mut s = Settings::default();
        let flat = s.eq_default();
        assert_eq!((flat.name.as_str(), flat.bands, flat.preamp), ("Default", [31; 10], 31));
        let mine = Preset { name: "x".into(), bands: [0, 1, 2, 3, 4, 5, 6, 7, 8, 63], preamp: 20 };
        s.set_eq_default(&mine);
        let mut ini = Ini::new();
        s.write_ini(&mut ini);
        let back = Settings::from_ini(&Ini::parse(&ini.to_string_pretty())).eq_default();
        assert_eq!((back.bands, back.preamp), (mine.bands, mine.preamp));
    }

    #[test]
    fn bad_values_fall_back() {
        let ini = Ini::parse("[Popamp]\nvolume=999\nbalance=abc\nshuffle=1\n");
        let s = Settings::from_ini(&ini);
        assert_eq!(s.volume, 255);
        assert_eq!(s.balance, 0);
        assert!(s.shuffle);
    }

    #[cfg(not(windows))]
    #[test]
    fn packages_install_into_the_xdg_data_dirs() {
        let dirs = |v: Option<&str>| share_dirs(v.map(Into::into));
        let usr = [PathBuf::from("/usr/local/share/popamp"), PathBuf::from("/usr/share/popamp")];
        assert_eq!(dirs(None), usr);
        assert_eq!(dirs(Some("")), usr);
        assert_eq!(
            dirs(Some("/opt/x:relative:/usr/share/:/usr/share")),
            [PathBuf::from("/opt/x/popamp"), PathBuf::from("/usr/share/popamp")]
        );
        let p = Paths { config_dir: "/c".into(), data_dir: "/d".into(), share_dirs: vec!["/usr/share/popamp".into()] };
        assert_eq!(p.skins_dirs(), [PathBuf::from("/d/skins"), PathBuf::from("/usr/share/popamp/skins")]);
        assert_eq!(p.plugins_dirs(), [PathBuf::from("/d/plugins"), PathBuf::from("/usr/share/popamp/plugins")]);
    }

    #[test]
    fn a_portable_or_ini_dir_setup_ignores_the_system_folders() {
        let p = Paths::resolve(Some("/x".into()));
        assert_eq!(p.skins_dirs(), [PathBuf::from("/x/skins")]);
    }

    #[test]
    fn a_skins_own_window_keeps_its_values_in_a_section_of_its_id() {
        let dir = std::env::temp_dir().join(format!("popamp-own-window-{}", std::process::id()));
        let path = dir.join("popamp.ini");
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = Config::load(path.clone());
        cfg.set_window_value("lyrics", "open", "1");
        cfg.save().unwrap();
        let cfg = Config::load(path.clone());
        assert_eq!((cfg.window_value("lyrics", "open"), cfg.window_value("vis", "open")), (Some("1"), None));
        assert!(std::fs::read_to_string(&path).unwrap().contains("[window.lyrics]"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_preserves_unknown_keys() {
        let dir = std::env::temp_dir().join(format!("popamp-cfg-{}", std::process::id()));
        let path = dir.join("popamp.ini");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "[Popamp]\nfuture_key=7\n[Other]\nx=1\n").unwrap();
        let mut cfg = Config::load(path.clone());
        cfg.settings.repeat = true;
        cfg.save().unwrap();
        let ini = Ini::parse(&std::fs::read_to_string(&path).unwrap());
        assert_eq!(ini.get("Popamp", "future_key"), Some("7"));
        assert_eq!(ini.get("Other", "x"), Some("1"));
        assert_eq!(ini.get("Popamp", "repeat"), Some("1"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_setting_is_written_at_once_a_slider_once_it_rests() {
        let (dir, path) = temp_ini("due", "[Popamp]\nvolume=50\n");
        let mut cfg = Config::load(path.clone());
        let on_disk = || Settings::from_ini(&Ini::parse(&std::fs::read_to_string(&path).unwrap()));
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        cfg.settings.zoom = 150;
        cfg.save_when_due(at(0)).unwrap();
        assert_eq!(on_disk().zoom, 150, "a size: at once");
        cfg.settings.volume = 80;
        cfg.save_when_due(at(500)).unwrap();
        cfg.settings.volume = 100;
        cfg.save_when_due(at(2000)).unwrap();
        cfg.save_when_due(at(4500)).unwrap();
        assert_eq!(on_disk().volume, 50, "the volume moved 2.5 s ago: not yet");
        cfg.save_when_due(at(5000)).unwrap();
        assert_eq!(on_disk().volume, 100, "3 s at rest: written");
        cfg.settings.wx = 300;
        cfg.save_when_due(at(5500)).unwrap();
        cfg.settings.repeat = true;
        cfg.save_when_due(at(6000)).unwrap();
        assert_eq!((on_disk().wx, on_disk().repeat), (300, true), "a setting takes a moving window along");
        std::fs::write(&path, "[Popamp]\nvolume=7\n").unwrap();
        cfg.save_when_due(at(9000)).unwrap();
        assert_eq!(on_disk().volume, 7, "written already: not again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_plugin_allowed_is_written_at_once_like_a_setting() {
        let (dir, path) = temp_ini("due-plugin", "[Popamp]\nvolume=50\n");
        let mut cfg = Config::load(path.clone());
        cfg.set_plugin_grant("youtube", "exec=yt-dlp;net=");
        cfg.save_when_due(Instant::now()).unwrap();
        assert_eq!(Config::load(path).plugins().grant("youtube"), "exec=yt-dlp;net=", "a crash next keeps it");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_config_with_no_file_is_new() {
        let (dir, path) = temp_ini("new", "[Popamp]\nvolume=50\n");
        assert!(!Config::load(path.clone()).is_new());
        assert!(Config::load(dir.join("none.ini")).is_new());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plugin_settings_and_grants_survive_a_save() {
        let dir = std::env::temp_dir().join(format!("popamp-cfg-pl-{}", std::process::id()));
        let path = dir.join("popamp.ini");
        let mut cfg = Config::load(path.clone());
        assert_eq!((cfg.plugins().grant("youtube"), cfg.plugins().value("youtube", "format")), ("", None));
        cfg.set_plugin_grant("youtube", "exec=yt-dlp;net=");
        cfg.set_plugin_value("youtube", "format", "bestaudio");
        cfg.save().unwrap();
        let plugins = Config::load(path.clone()).plugins();
        assert_eq!(plugins.grant("youtube"), "exec=yt-dlp;net=");
        assert_eq!(plugins.value("youtube", "format"), Some("bestaudio"));
        let folder = dir.join("plugin-settings").join("youtube");
        assert!(std::fs::read_to_string(folder.join("settings.ini")).unwrap().contains("format=bestaudio"));
        assert!(std::fs::read_to_string(folder.join("access.ini")).unwrap().contains("exec=yt-dlp;net="));
        let ini = std::fs::read_to_string(&path).unwrap();
        assert!(!ini.contains("youtube"), "{ini}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_password_is_kept_in_the_keyring_and_never_in_a_file() {
        let (dir, path) = temp_ini("secret", "");
        let keyring = Keyring::in_memory();
        let mut cfg = Config::load(path.clone());
        cfg.use_keyring(keyring.clone());
        cfg.set_plugin_value("radio", "server", "radio.example:8000");
        cfg.set_plugin_secret("radio", "password", "hackme").unwrap();
        cfg.save().unwrap();
        let folder = dir.join("plugin-settings/radio");
        let files: Vec<String> = std::fs::read_dir(&folder).unwrap().map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap()).collect();
        assert!(files.iter().all(|f| !f.contains("hackme")), "{files:?}");
        let mut again = Config::load(path.clone());
        again.use_keyring(keyring.clone());
        let p = again.plugins();
        assert_eq!((p.secret("radio", "password").as_deref(), p.value("radio", "password")), (Some("hackme"), None));
        cfg.set_plugin_secret("radio", "password", "").unwrap();
        assert_eq!((cfg.plugins().secret("radio", "password"), keyring.get("radio", "password")), (None, Ok(None)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_a_keyring_a_password_is_not_kept_and_it_says_so() {
        let (dir, path) = temp_ini("nokeyring", "");
        let mut cfg = Config::load(path);
        assert!(cfg.set_plugin_secret("radio", "password", "hackme").is_err());
        assert_eq!(cfg.plugins().secret("radio", "password"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn passwords_of_the_old_file_move_into_the_keyring_once_it_takes_them() {
        let (dir, path) = temp_ini("oldsecret", "");
        let folder = dir.join("plugin-settings/radio");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("secrets.ini"), "[secrets]\npassword=hackme\n").unwrap();
        let mut cfg = Config::load(path.clone());
        cfg.use_keyring(Keyring::default());
        assert_eq!(cfg.plugins().secret("radio", "password").as_deref(), Some("hackme"), "read from it meanwhile");
        assert!(folder.join("secrets.ini").exists());
        let keyring = Keyring::in_memory();
        let mut cfg = Config::load(path);
        cfg.use_keyring(keyring.clone());
        assert!(!folder.join("secrets.ini").exists());
        assert_eq!(keyring.get("radio", "password"), Ok(Some("hackme".into())));
        assert_eq!(cfg.plugins().secret("radio", "password").as_deref(), Some("hackme"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn forgetting_a_plugin_deletes_its_passwords() {
        let (dir, path) = temp_ini("forgetsecret", "");
        let keyring = Keyring::in_memory();
        let mut cfg = Config::load(path);
        cfg.use_keyring(keyring.clone());
        cfg.set_plugin_secret("radio", "password", "hackme").unwrap();
        cfg.save().unwrap();
        cfg.forget_plugin("radio").unwrap();
        assert_eq!(keyring.get("radio", "password"), Ok(None));
        assert!(!dir.join("plugin-settings/radio").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_the_player_keeps_for_a_plugin_is_not_among_its_settings() {
        let (dir, path) = temp_ini("player", "");
        let mut cfg = Config::load(path.clone());
        cfg.set_plugin_player_value("lyrics", "window", "1,20,30,275,232");
        cfg.save().unwrap();
        let p = Config::load(path).plugins();
        assert_eq!(p.player_value("lyrics", "window"), Some("1,20,30,275,232"));
        assert_eq!(p.value("lyrics", "window"), None, "the plug-in does not get it");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_plugin_without_passwords_has_no_secrets_file() {
        let (dir, path) = temp_ini("nosecret", "");
        let mut cfg = Config::load(path);
        cfg.set_plugin_value("yt", "format", "best");
        cfg.save().unwrap();
        assert!(!dir.join("plugin-settings/yt/secrets.ini").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn temp_ini(name: &str, text: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("popamp-cfg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("popamp.ini"), text).unwrap();
        (dir.clone(), dir.join("popamp.ini"))
    }

    const OLD: &str = "[Popamp]\nvolume=100\n[plugins]\nyt=exec=yt-dlp;net=\n[plugin.yt]\nformat=best\n[limits.yt]\nhosts_off=a.invalid\n";

    #[test]
    fn old_plugin_sections_move_to_folders() {
        let (dir, path) = temp_ini("move", OLD);
        let mut cfg = Config::load(path.clone());
        // Written at once, before popamp.ini loses them.
        assert!(dir.join("plugin-settings/yt/access.ini").is_file());
        cfg.save().unwrap();
        let ini = std::fs::read_to_string(&path).unwrap();
        assert!(!ini.contains("yt") && !ini.contains("[plugins]") && ini.contains("volume=100"), "{ini}");
        let p = Config::load(path).plugins();
        assert_eq!(
            (p.grant("yt"), p.value("yt", "format"), p.limit("yt", "hosts_off")),
            ("exec=yt-dlp;net=", Some("best"), Some("a.invalid"))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_already_there_wins_over_old_sections() {
        let (dir, path) = temp_ini("there", OLD);
        std::fs::create_dir_all(dir.join("plugin-settings/yt")).unwrap();
        std::fs::write(dir.join("plugin-settings/yt/settings.ini"), "[settings]\nformat=worst\n").unwrap();
        let mut cfg = Config::load(path.clone());
        let p = cfg.plugins();
        assert_eq!((p.grant("yt"), p.value("yt", "format")), ("", Some("worst")));
        cfg.save().unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("yt"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_strange_id_is_left_where_it_is() {
        let (dir, path) = temp_ini("strange", "[plugin.../x]\nk=v\n");
        let mut cfg = Config::load(path.clone());
        cfg.save().unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("[plugin.../x]"));
        assert!(!dir.join("x").exists() && !dir.join("plugin-settings").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn forgetting_a_plugin_deletes_its_folder() {
        let (dir, path) = temp_ini("forget", OLD);
        let mut cfg = Config::load(path.clone());
        cfg.forget_plugin("yt").unwrap();
        assert!(!dir.join("plugin-settings/yt").exists());
        cfg.save().unwrap();
        let p = Config::load(path).plugins();
        assert_eq!((p.grant("yt"), p.value("yt", "format")), ("", None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn old_youtube_settings_move_to_the_plugin() {
        let dir = std::env::temp_dir().join(format!("popamp-cfg-yt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("popamp.ini");
        let old = "[Popamp]\nytdlp_path=/opt/yt-dlp\nffmpeg_path=ffmpeg\nytdlp_format=best\n[plugin.youtube]\nformat=worst\n";
        std::fs::write(&path, old).unwrap();
        let mut cfg = Config::load(path.clone());
        let plugins = cfg.plugins();
        // A changed value moves; a default one is left to the plug-in's own
        // default; a value already set for the plug-in wins.
        assert_eq!(plugins.value("youtube", "yt-dlp"), Some("/opt/yt-dlp"));
        assert_eq!(plugins.value("youtube", "ffmpeg"), None);
        assert_eq!(plugins.value("youtube", "format"), Some("worst"));
        cfg.save().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("ytdlp") && !text.contains("ffmpeg_path"), "{text}");
        let again = Config::load(path).plugins();
        assert_eq!((again.value("youtube", "yt-dlp"), again.value("youtube", "format")), (Some("/opt/yt-dlp"), Some("worst")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
