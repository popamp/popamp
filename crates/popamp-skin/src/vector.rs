//! Vector skins: a folder or zip archive with `skin.toml` and SVG
//! pictures. The file describes the windows and elements of a [`Layout`];
//! docs/skin-format.md explains it for skin authors.

use crate::colors::{Palette, SetsFile};
use crate::cursors::CursorKind;
use crate::layout::*;
use crate::names::{Named, N};
use crate::sprites::{Rect, Sheet};
use crate::Skin;
use popamp_core::config::BarEdge;
use popamp_core::Command;
use serde::de::{self, Deserializer};
use serde::Deserialize;
use std::collections::HashMap;
use toml::Spanned;

pub const FILE: &str = "skin.toml";
const FORMAT_VERSION: u32 = 1;

/// Builds a skin from its files (path inside the skin -> bytes). Windows
/// the file leaves out come from the built-in skin.
/// `colors` is the colour set wanted, by name.
pub fn load(files: &HashMap<String, Vec<u8>>, colors: Option<&str>) -> Result<Skin, String> {
    load_onto(Skin::builtin_vector(None), files, colors)
}

/// Builds a skin over `base`, which gives what the file leaves out.
pub(crate) fn load_onto(base: Skin, files: &HashMap<String, Vec<u8>>, colors: Option<&str>) -> Result<Skin, String> {
    let text = files.get(FILE).ok_or(format!("no {FILE}"))?;
    let text = std::str::from_utf8(text).map_err(|e| format!("{FILE}: not UTF-8 text: {e}"))?;
    let own_windows = check_head(text)?;
    let mut file: SkinFile = toml::from_str(text).map_err(|e| at(text, e.span(), e.message()))?;
    let (ids, own) = which_windows(text, &mut file.windows, own_windows)?;
    let palette = Palette::read(&file.colors, colors).map_err(|(span, msg)| at(text, Some(span), &msg))?;
    let mut build = Builder {
        text,
        files,
        skin: base,
        svg_ids: HashMap::new(),
        bars: HashMap::new(),
        shade_bars: HashMap::new(),
        ids,
        css: palette.css(),
        palette,
    };
    build.skin.name = file.meta.name.clone();
    build.skin.color_sets = build.palette.sets.clone();
    build.skin.color_set = build.palette.chosen;
    build.skin.vector = true;
    build.skin.title = None;
    build.sheets(&file.sheets)?;
    if !own_windows {
        // A stopgap for skins before 1.4.0, on the classic layout: delete
        // this line and the `old` module to drop them.
        return old::build(build, &file);
    }
    if let Some(shape) = file.shapes.values().next() {
        return Err(at(text, Some(shape.span()), "`[shapes]` is for skins before Popamp 1.4.0; a view has its own `shape`"));
    }
    build.skin.layout.windows.clear();
    build.skin.layout.own = own;
    let skin = build.rest(&file, Builder::window)?;
    skin.layout.window(WindowKey::Main).ok_or(format!("{FILE}: a skin has a `main` window"))?;
    Ok(skin)
}

mod old;

/// The first Popamp whose skins describe all their windows: a skin that
/// needs it or a newer one has only the windows it describes, `main` among
/// them. Older skins get the classic layout's windows it leaves out.
const OWN_WINDOWS: &str = "1.4.0";

/// The player's windows a skin for 1.4.0 describes, by `id`; any other id
/// is a window of the skin's own.
const IDS: [(&str, WindowKey); 5] = [
    ("main", WindowKey::Main),
    ("equalizer", WindowKey::Eq),
    ("playlist", WindowKey::Playlist),
    ("library", WindowKey::Library),
    ("plugin", WindowKey::Plugin),
];

/// Which window each one of the file is: by `id` in a skin with all its
/// windows, by `key` in an older one. Gives the windows by name, for
/// elements to name them, and the skin's own windows.
fn which_windows(
    text: &str,
    windows: &mut [WindowFile],
    own_windows: bool,
) -> Result<(HashMap<String, WindowKey>, Vec<OwnWindow>), String> {
    let mut ids = HashMap::new();
    let mut own = Vec::new();
    for w in windows {
        let (key, name) = match (own_windows, &w.key, &w.id) {
            (true, None, Some(id)) => (own_key(text, id, &ids, &mut own)?, id.get_ref().clone()),
            (true, ..) => return Err(format!("{FILE}: each window has an `id` (`key` is for skins before Popamp 1.4.0)")),
            (false, Some(key), None) => (key.0, key.0.name().to_string()),
            (false, ..) => return Err(format!("{FILE}: each window has a `key` (`id` is for skins with min_popamp 1.4.0)")),
        };
        name_own(text, w, key, &mut own)?;
        ids.insert(name.clone(), key);
        w.which = Some((key, name));
    }
    Ok((ids, own))
}

/// The `title` and `hotkey` of a window of the skin's own; other windows
/// have neither.
fn name_own(text: &str, w: &WindowFile, key: WindowKey, own: &mut [OwnWindow]) -> Result<(), String> {
    let WindowKey::Own(n) = key else {
        return match (&w.title, &w.hotkey) {
            (Some(title), _) => Err(at(text, Some(title.span()), "`title` is for windows of the skin's own: the player names its windows")),
            (_, Some(hotkey)) => {
                Err(at(text, Some(hotkey.span()), "`hotkey` is for windows of the skin's own: the player's have their keys"))
            }
            (None, None) => Ok(()),
        };
    };
    if let Some(title) = &w.title {
        own[n as usize].title = title.get_ref().clone();
    }
    if let Some(hotkey) = &w.hotkey {
        let fail = |msg: &str| at(text, Some(hotkey.span()), msg);
        let read = Hotkey::parse(hotkey.get_ref()).map_err(|e| fail(&e))?;
        if own.iter().any(|o| o.hotkey == Some(read)) {
            return Err(fail(&format!("{read} opens another window already")));
        }
        own[n as usize].hotkey = Some(read);
    }
    Ok(())
}

/// The window an `id` names: one of the player's, or else the next of the
/// skin's own.
fn own_key(text: &str, id: &Spanned<String>, ids: &HashMap<String, WindowKey>, own: &mut Vec<OwnWindow>) -> Result<WindowKey, String> {
    let fail = |msg: &str| Err(at(text, Some(id.span()), msg));
    let name = id.get_ref();
    if ids.contains_key(name) {
        return fail(&format!("a skin describes each window once; `{name}` is here again"));
    }
    if let Some((_, key)) = IDS.iter().find(|(known, _)| known == name) {
        return Ok(*key);
    }
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        return fail("a window id is made of small letters, digits and `-`");
    }
    if own.len() == WindowKey::OWN {
        return fail(&format!("a skin has at most {} windows besides the player's", WindowKey::OWN));
    }
    own.push(OwnWindow { id: name.clone(), title: name.clone(), hotkey: None });
    Ok(WindowKey::Own(own.len() as u8 - 1))
}

impl WindowFile {
    fn key(&self) -> WindowKey {
        self.which.as_ref().expect("read by which_windows").0
    }

    /// The window's name in messages: its `id` or `key`.
    fn name(&self) -> &str {
        &self.which.as_ref().expect("read by which_windows").1
    }
}

/// Whether this player may read the file at all, from `min_popamp` and
/// `format_version`, read before the rest and leniently: a skin for a newer
/// Popamp is refused for that, not for a key this one does not know. A file
/// this cannot read gets its error from the full reading. Ok(true) for a
/// skin with all its windows, one for [`OWN_WINDOWS`] or newer.
fn check_head(text: &str) -> Result<bool, String> {
    let Ok(Head { meta: Some(meta) }) = toml::from_str::<Head>(text) else { return Ok(false) };
    if let Some(min) = &meta.min_popamp {
        popamp_core::version::check_min(min.get_ref()).map_err(|e| at(text, Some(min.span()), &e))?;
    }
    match meta.format_version {
        Some(v) if *v.get_ref() != FORMAT_VERSION => {
            Err(at(text, Some(v.span()), &format!("this player reads format_version {FORMAT_VERSION}")))
        }
        _ => Ok(meta.min_popamp.is_some_and(|m| popamp_core::version::at_least(m.get_ref(), OWN_WINDOWS))),
    }
}

#[derive(Deserialize)]
struct Head {
    meta: Option<HeadMeta>,
}

#[derive(Deserialize)]
struct HeadMeta {
    min_popamp: Option<Spanned<String>>,
    format_version: Option<Spanned<u32>>,
}

/// `skin.toml, line 12: message`.
fn at(text: &str, span: Option<std::ops::Range<usize>>, msg: &str) -> String {
    match span {
        Some(s) => format!("{FILE}, line {}: {msg}", text[..s.start.min(text.len())].matches('\n').count() + 1),
        None => format!("{FILE}: {msg}"),
    }
}

// --- the file -------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkinFile {
    meta: Meta,
    /// SVG drawings of classic skin sheets (`main = "main.svg"`), drawn
    /// with the classic layout wherever the sheet would be.
    #[serde(default)]
    sheets: HashMap<String, Spanned<String>>,
    /// Window shapes for the classic layout (`main`, `main_shade`, `eq`...).
    #[serde(default)]
    shapes: HashMap<String, Spanned<PaintFile>>,
    /// Colour sets: named colours for the pictures and the keys below.
    #[serde(default)]
    colors: SetsFile,
    text: Option<TextFile>,
    clock: Option<TextFile>,
    title: Option<TitleFile>,
    /// Title bars, by name, for the windows to show.
    #[serde(default)]
    bars: HashMap<String, Spanned<BarFile>>,
    /// The bars shaded windows are, by name.
    #[serde(default)]
    shade_bars: HashMap<String, Spanned<ShadeBarFile>>,
    playlist: Option<PlaylistFile>,
    vis: Option<VisFile>,
    #[serde(default, rename = "window")]
    windows: Vec<WindowFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Meta {
    name: String,
    #[serde(default)]
    #[allow(dead_code)] // Shown by the skin browser later.
    author: String,
    #[allow(dead_code)] // Checked by `check_head`.
    format_version: Spanned<u32>,
    #[serde(default)]
    #[allow(dead_code)] // Checked by `check_head`.
    min_popamp: Option<String>,
}

/// A text style; without `font` the system's sans-serif font is used.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextFile {
    font: Option<Spanned<String>>,
    size: i32,
    color: ColorFile,
}

/// How window names are written in their titles: a text style, or an SVG
/// of `letters` laid out as the `text` sheet, which brings its own size
/// and colour.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TitleFile {
    font: Option<Spanned<String>>,
    size: Option<i32>,
    color: Option<ColorFile>,
    letters: Option<Spanned<String>>,
    inactive_letters: Option<Spanned<String>>,
}

/// A title bar shared by windows, its pieces from left to right.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BarFile {
    height: i32,
    left: Option<PairFile>,
    left_buttons: Option<PairFile>,
    left_fill: Option<PairFile>,
    title_left: Option<PairFile>,
    title_back: Option<PairFile>,
    title_right: Option<PairFile>,
    right_fill: Option<PairFile>,
    right_buttons: Option<PairFile>,
    right: Option<PairFile>,
}

/// A shaded window's bar: its pieces from left to right, and what it shows.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShadeBarFile {
    height: i32,
    left: Option<PairFile>,
    left_buttons: Option<PairFile>,
    fill: Option<PairFile>,
    right_buttons: Option<PairFile>,
    right: Option<PairFile>,
    #[serde(default, rename = "element")]
    elements: Vec<Spanned<ElementFile>>,
}

/// The end of the title bar a button is placed from.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Corner {
    Left,
    Right,
}

/// A corner button's room beside it, left and right, that the button
/// field under it covers too: one number for both sides, or a pair.
#[derive(Deserialize, Clone, Copy)]
#[serde(untagged, expecting = "a number of pixels, or [left, right]")]
enum GapFile {
    Both(i32),
    Sides([i32; 2]),
}

impl GapFile {
    fn sides(self) -> [i32; 2] {
        match self {
            GapFile::Both(n) => [n, n],
            GapFile::Sides(s) => s,
        }
    }
}

/// A picture of an element part, by whether its window is focused.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairFile {
    normal: Option<Spanned<PaintFile>>,
    inactive: Option<Spanned<PaintFile>>,
}

/// Playlist colours; the classic ones stand in for those left out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaylistFile {
    font: Option<Spanned<String>>,
    normal: Option<ColorFile>,
    current: Option<ColorFile>,
    normal_bg: Option<ColorFile>,
    selected_bg: Option<ColorFile>,
}

/// The visualization colours in classic `viscolor.txt` order: background,
/// dots, 16 spectrum colours from the top, 5 scope colours, peaks.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VisFile {
    colors: [ColorFile; 24],
}

/// A colour written `#rrggbb` or by its name in the skin's colour sets.
type ColorFile = Spanned<String>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowFile {
    /// Which window it is, in a skin before 1.4.0.
    key: Option<N<WindowKey>>,
    /// Which window it is, in a skin for 1.4.0: one of [`IDS`], or one of
    /// the skin's own.
    id: Option<Spanned<String>>,
    /// What the player calls a window of the skin's own.
    title: Option<Spanned<String>>,
    /// The keys that open and close a window of the skin's own.
    hotkey: Option<Spanned<String>>,
    /// The two read as one by [`which_windows`]: the window and its name.
    #[serde(skip)]
    which: Option<(WindowKey, String)>,
    /// `free` when left out.
    placement: Option<N<Placement>>,
    /// `move` when left out.
    empty_press: Option<N<EmptyPress>>,
    /// Volume change per wheel step over the window; 8 when left out.
    wheel_volume: Option<i32>,
    /// The wheel scrolls the window's list instead.
    wheel_scrolls_list: Option<bool>,
    /// Without it, in a skin before 1.4.0, the window keeps the classic
    /// layout, and only `bar` can be given.
    normal: Option<ModeFile>,
    shade: Option<ModeFile>,
    /// The main window as a bar, which the user can switch to.
    bar: Option<Spanned<ModeFile>>,
    /// The buttons on the window's title bar and shade bar, placed from
    /// their corners.
    #[serde(default, rename = "bar_button")]
    bar_buttons: Vec<Spanned<ElementFile>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModeFile {
    /// The screen edge a bar is at by default; for `[window.bar]` only.
    edge: Option<Spanned<N<BarEdge>>>,
    size: [i32; 2],
    /// Makes the window resizable in these steps; a step of 0 keeps that
    /// side fixed.
    resize_step: Option<[i32; 2]>,
    cursor: Option<N<CursorKind>>,
    /// A picture whose opaque part is the visible window.
    shape: Option<Spanned<PaintFile>>,
    /// The window shows only where its images are opaque.
    #[serde(default)]
    see_through: bool,
    /// The title bar along the top, one of `[bars]`, by name.
    title_bar: Option<Spanned<String>>,
    /// The bar a shaded window is, one of `[shade_bars]`, by name.
    shade_bar: Option<Spanned<String>>,
    /// A picture of the window's name for its title bar.
    title_letters: Option<PairFile>,
    #[serde(default, rename = "element")]
    elements: Vec<Spanned<ElementFile>>,
}

/// Every field an element may have; which apply depends on its `type`.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ElementFile {
    #[serde(rename = "type")]
    kind: Option<String>,
    rect: Option<[i32; 4]>,
    edges: Option<[PosFile; 4]>,
    // Pictures by state.
    normal: Option<Spanned<PaintFile>>,
    pressed: Option<Spanned<PaintFile>>,
    on: Option<Spanned<PaintFile>>,
    on_pressed: Option<Spanned<PaintFile>>,
    inactive: Option<Spanned<PaintFile>>,
    fill: Option<N<Fill>>,
    lit: Option<N<Flag>>,
    // What it does.
    click: Option<N<Command>>,
    shift: Option<N<Command>>,
    ctrl: Option<N<Command>>,
    press: Option<N<Command>>,
    menu_press: Option<N<MenuRef>>,
    menu_release: Option<N<MenuRef>>,
    double: Option<N<Command>>,
    flag: Option<N<Flag>>,
    /// A window to open or close, and for a toggle to be lit while it is open.
    window: Option<Spanned<String>>,
    // Sliders.
    value: Option<N<Value>>,
    vertical: Option<bool>,
    track: Option<Spanned<FramesFile>>,
    thumb: Option<LookFile>,
    thumb_len: Option<i32>,
    /// Thumbs for the lower, middle and upper third of the range.
    thumb_thirds: Option<[Spanned<PaintFile>; 3]>,
    live: Option<bool>,
    reset: Option<i64>,
    wheel_step: Option<i64>,
    detent: Option<i64>,
    // Texts.
    text: Option<N<Text>>,
    area: Option<[i32; 4]>,
    align: Option<N<Align>>,
    font_size: Option<i32>,
    /// Places the `rect` from this end of the window's title bar.
    corner: Option<Corner>,
    /// The room a corner button keeps beside it.
    gap: Option<GapFile>,
    // Popups.
    #[serde(default, rename = "item")]
    items: Vec<ItemFile>,
    bar: Option<Spanned<PaintFile>>,
    #[serde(default)]
    above: bool,
    // The equalizer's graph.
    ground: Option<Spanned<PaintFile>>,
    line: Option<Spanned<PaintFile>>,
    preamp: Option<Spanned<PaintFile>>,
    // When and how it shows.
    show: Option<N<Flag>>,
    hide: Option<N<Flag>>,
    min_width: Option<i32>,
    cursor: Option<N<CursorKind>>,
    tip: Option<String>,
    menu: Option<N<MenuRef>>,
    hit: Option<Spanned<PaintFile>>,
}

impl ElementFile {
    /// The fields that are set, besides the ones every element may have.
    fn set_fields(&self) -> Vec<&'static str> {
        let fields = [
            ("normal", self.normal.is_some()),
            ("pressed", self.pressed.is_some()),
            ("on", self.on.is_some()),
            ("on_pressed", self.on_pressed.is_some()),
            ("inactive", self.inactive.is_some()),
            ("fill", self.fill.is_some()),
            ("lit", self.lit.is_some()),
            ("click", self.click.is_some()),
            ("shift", self.shift.is_some()),
            ("ctrl", self.ctrl.is_some()),
            ("press", self.press.is_some()),
            ("menu_press", self.menu_press.is_some()),
            ("menu_release", self.menu_release.is_some()),
            ("double", self.double.is_some()),
            ("flag", self.flag.is_some()),
            ("window", self.window.is_some()),
            ("value", self.value.is_some()),
            ("vertical", self.vertical.is_some()),
            ("track", self.track.is_some()),
            ("thumb", self.thumb.is_some()),
            ("thumb_len", self.thumb_len.is_some()),
            ("thumb_thirds", self.thumb_thirds.is_some()),
            ("live", self.live.is_some()),
            ("reset", self.reset.is_some()),
            ("wheel_step", self.wheel_step.is_some()),
            ("detent", self.detent.is_some()),
            ("text", self.text.is_some()),
            ("area", self.area.is_some()),
            ("align", self.align.is_some()),
            ("font_size", self.font_size.is_some()),
            ("corner", self.corner.is_some()),
            ("gap", self.gap.is_some()),
            ("item", !self.items.is_empty()),
            ("bar", self.bar.is_some()),
            ("ground", self.ground.is_some()),
            ("line", self.line.is_some()),
            ("preamp", self.preamp.is_some()),
        ];
        fields.into_iter().filter(|f| f.1).map(|f| f.0).collect()
    }
}

/// The fields each element type uses (besides rect, edges, show, hide,
/// min_width, cursor, tip, menu and hit).
const KINDS: &[(&str, &[&str])] = &[
    ("image", &["normal", "on", "inactive", "fill", "lit"]),
    ("drag", &["double"]),
    (
        "button",
        &["normal", "pressed", "inactive", "click", "shift", "ctrl", "press", "menu_press", "menu_release", "corner", "gap", "window"],
    ),
    (
        "toggle",
        &[
            "normal",
            "pressed",
            "on",
            "on_pressed",
            "flag",
            "click",
            "shift",
            "ctrl",
            "press",
            "menu_press",
            "menu_release",
            "corner",
            "gap",
            "window",
        ],
    ),
    ("slider", &["value", "vertical", "track", "thumb", "thumb_len", "thumb_thirds", "live", "reset", "wheel_step", "detent"]),
    ("text", &["text"]),
    ("marquee", &["area", "double"]),
    ("clock", &["align", "font_size"]),
    ("vis", &[]),
    ("eq-graph", &["ground", "line", "preamp"]),
    ("list", &[]),
    ("library", &["thumb"]),
    ("list-scroll", &["thumb"]),
    ("popup", &["item", "bar"]),
    ("resize", &[]),
    ("content", &[]),
];

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct LookFile {
    normal: Option<Spanned<PaintFile>>,
    pressed: Option<Spanned<PaintFile>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemFile {
    normal: Option<Spanned<PaintFile>>,
    pressed: Option<Spanned<PaintFile>>,
    click: Option<N<Command>>,
    shift: Option<N<Command>>,
    ctrl: Option<N<Command>>,
    press: Option<N<Command>>,
    menu_press: Option<N<MenuRef>>,
    menu_release: Option<N<MenuRef>>,
}

/// A whole SVG file, or an area of it shifted by `offset`.
#[derive(Deserialize)]
#[serde(untagged, expecting = "a file name, or a table with `file` and optional `area` and `offset`")]
enum PaintFile {
    Whole(String),
    Part { file: String, area: Option<[i32; 4]>, offset: Option<[i32; 2]> },
}

/// One picture per value step, laid out in a grid in one SVG file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FramesFile {
    file: String,
    first: [i32; 4],
    #[serde(default)]
    step: [i32; 2],
    #[serde(default = "one")]
    count: i32,
    #[serde(default = "one")]
    per_row: i32,
    #[serde(default = "rising")]
    map: N<FrameMap>,
}

fn one() -> i32 {
    1
}

fn rising() -> N<FrameMap> {
    N(FrameMap::Rising)
}

/// An edge: a number counts from the window's start, `"end-20"` from its
/// end, `"center+5"` from its middle.
pub(crate) struct PosFile(pub(crate) Pos);

impl<'de> Deserialize<'de> for PosFile {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl de::Visitor<'_> for V {
            type Value = PosFile;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a number, or \"end-N\", \"center+N\" or \"70%+N\"")
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<PosFile, E> {
                Ok(PosFile(Pos::start(v as i32)))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<PosFile, E> {
                let (from, rest) = v.split_at(v.find(['+', '-']).unwrap_or(v.len()));
                let percent = match from {
                    "end" => Some(100),
                    "center" => Some(50),
                    _ => from.strip_suffix('%').filter(|p| p.bytes().all(|b| b.is_ascii_digit())).and_then(|p| p.parse().ok()),
                };
                let offset = if rest.is_empty() { Ok(0) } else { rest.trim_start_matches('+').parse() };
                match (percent, offset) {
                    (Some(percent @ 0..=100), Ok(offset)) => Ok(PosFile(Pos { percent, offset })),
                    (Some(0..=100), Err(_)) => Err(E::custom(format!("bad offset in `{v}`"))),
                    _ => Err(E::custom(format!("`{v}`: an edge is a number, or \"end-N\", \"center+N\" or \"70%+N\""))),
                }
            }
        }
        d.deserialize_any(V)
    }
}

// --- from the file to the layout -------------------------------------------

/// A mistake in the file, and where it is when that is more exact than
/// the element it is in.
struct Fault {
    span: Option<std::ops::Range<usize>>,
    msg: String,
}

impl From<String> for Fault {
    fn from(msg: String) -> Fault {
        Fault { span: None, msg }
    }
}

impl From<&str> for Fault {
    fn from(msg: &str) -> Fault {
        msg.to_string().into()
    }
}

struct Builder<'a> {
    text: &'a str,
    files: &'a HashMap<String, Vec<u8>>,
    skin: Skin,
    svg_ids: HashMap<String, u16>,
    /// The file's title bars, by name, and their heights.
    bars: HashMap<String, (Title, i32)>,
    /// The file's shade bars, by name: the bar, its height and its elements.
    shade_bars: HashMap<String, (Title, i32, Vec<Element>)>,
    /// The file's windows by name, for elements that name one.
    ids: HashMap<String, WindowKey>,
    palette: Palette,
    /// The colour set as a style sheet for the pictures.
    css: Option<String>,
}

impl Builder<'_> {
    fn sheets(&mut self, sheets: &HashMap<String, Spanned<String>>) -> Result<(), String> {
        for (name, file) in sheets {
            let fail = |msg: String| at(self.text, Some(file.span()), &msg);
            let sheet = Sheet::all().into_iter().find(|s| s.name() == *name).ok_or_else(|| {
                let names: Vec<_> = Sheet::all().into_iter().map(Sheet::name).collect();
                fail(format!("unknown sheet `{name}`; it can be one of: {}", names.join(", ")))
            })?;
            let (id, (w, h)) = self.svg(file.get_ref()).map_err(fail)?;
            self.skin.sheet_svgs.insert(sheet, id);
            // The x1 picture too, for what reads sheet pixels directly.
            if let Some(r) = self.skin.svgs.raster(id, Rect { x: 0, y: 0, w, h }, w, h) {
                let mut b = crate::Bitmap::new(w, h, 0);
                b.overlay(&r, 0, 0, (0, 0, w, h));
                self.skin.sheets.insert(sheet, b);
            }
        }
        Ok(())
    }

    /// What follows the pictures: the fonts, the bars and the windows, each
    /// window added by `window`.
    fn rest(mut self, file: &SkinFile, window: impl Fn(&mut Self, &WindowFile) -> Result<(), String>) -> Result<Skin, String> {
        self.texts(file)?;
        self.bars(&file.bars)?;
        self.shade_bars(&file.shade_bars)?;
        for w in &file.windows {
            window(&mut self, w)?;
        }
        self.skin.layout.windows.sort_by_key(|w| w.key.index());
        Ok(self.skin)
    }

    fn texts(&mut self, file: &SkinFile) -> Result<(), String> {
        self.skin.text = file.text.as_ref().map(|t| self.style(t)).transpose()?;
        self.skin.clock = file.clock.as_ref().map(|t| self.style(t)).transpose()?;
        self.skin.title = file.title.as_ref().map(|t| self.title_font(t)).transpose()?;
        if let Some(pl) = &file.playlist {
            let classic = crate::PlColors::default();
            self.skin.pl_font = pl.font.as_ref().map(|f| self.font(f)).transpose()?;
            let pick = |c: &Option<ColorFile>, or: u32| c.as_ref().map_or(Ok(or), |c| self.color(c));
            self.skin.pl = crate::PlColors {
                normal: pick(&pl.normal, classic.normal)?,
                current: pick(&pl.current, classic.current)?,
                normal_bg: pick(&pl.normal_bg, classic.normal_bg)?,
                selected_bg: pick(&pl.selected_bg, classic.selected_bg)?,
                font: "sans-serif".into(),
            };
        }
        if let Some(vis) = &file.vis {
            for (i, c) in vis.colors.iter().enumerate() {
                self.skin.viscolor[i] = self.color(c)?;
            }
        }
        Ok(())
    }

    fn style(&self, t: &TextFile) -> Result<crate::TextStyle, String> {
        Ok(crate::TextStyle { font: t.font.as_ref().map(|f| self.font(f)).transpose()?, size: t.size, color: self.color(&t.color)? })
    }

    fn title_font(&mut self, t: &TitleFile) -> Result<crate::TitleFont, String> {
        if t.letters.is_none() && t.inactive_letters.is_some() {
            return Err(at(self.text, None, "[title] `inactive_letters` go with `letters`"));
        }
        if let Some(file) = &t.letters {
            if t.font.is_some() || t.size.is_some() || t.color.is_some() {
                return Err(at(
                    self.text,
                    Some(file.span()),
                    "title `letters` bring their own size and colour: no `font`, `size` or `color`",
                ));
            }
            let mut svg =
                |file: &Spanned<String>| self.svg(file.get_ref()).map(|(id, _)| id).map_err(|msg| at(self.text, Some(file.span()), &msg));
            let normal = svg(file)?;
            let inactive = t.inactive_letters.as_ref().map(&mut svg).transpose()?.unwrap_or(normal);
            return Ok(crate::TitleFont::Letters { normal, inactive });
        }
        let (Some(size), Some(color)) = (t.size, &t.color) else {
            return Err(at(self.text, None, "[title] needs `size` and `color`, or `letters`"));
        };
        Ok(crate::TitleFont::Style(crate::TextStyle {
            font: t.font.as_ref().map(|f| self.font(f)).transpose()?,
            size,
            color: self.color(color)?,
        }))
    }

    fn color(&self, c: &ColorFile) -> Result<u32, String> {
        self.palette.color(c.get_ref()).map_err(|msg| at(self.text, Some(c.span()), &msg))
    }

    /// The bytes of a font file in the skin, checked to be a font.
    fn font(&self, file: &Spanned<String>) -> Result<Vec<u8>, String> {
        let fail = |msg: String| at(self.text, Some(file.span()), &msg);
        let name = file.get_ref();
        let data = self.files.get(name).ok_or_else(|| fail(format!("no file `{name}` in the skin")))?;
        fontdue::Font::from_bytes(data.as_slice(), fontdue::FontSettings::default())
            .map_err(|e| fail(format!("{name}: not a font: {e}")))?;
        Ok(data.clone())
    }

    /// Puts the window into the layout: in place of the one it describes
    /// anew, or as a bar view added to the classic one.
    fn window(&mut self, w: &WindowFile) -> Result<(), String> {
        let name = w.name();
        let Some(normal) = &w.normal else { return Err(format!("{name}: a window needs `normal`")) };
        let bar = w.bar.as_ref().map(|b| self.bar(w, b)).transpose()?;
        self.check_bar_buttons(w)?;
        let buttons = &w.bar_buttons;
        let mut normal = self.mode(normal, ViewOf::Normal, buttons)?;
        let placement = w.placement.map_or(Placement::Free, |p| p.0);
        if let Placement::Bar(_) = placement {
            if w.key() != WindowKey::Main {
                return Err(format!("{name}: only the main window can be a bar"));
            }
            normal = spanning_the_screen(normal);
        }
        let mut def = WindowDef {
            key: w.key(),
            placement,
            normal,
            shade: w.shade.as_ref().map(|m| self.mode(m, ViewOf::Shade, buttons)).transpose()?,
            bar,
            empty_press: w.empty_press.map_or(EmptyPress::Move, |e| e.0),
            wheel: match w.wheel_scrolls_list {
                Some(true) => Wheel::ScrollList,
                _ => Wheel::Volume(w.wheel_volume.unwrap_or(8)),
            },
        };
        Self::check_content(&def, name)?;
        if def.key == WindowKey::Library {
            // Every skin's library maximizes on a double click on its
            // title bar, where the skin left that open.
            for e in &mut def.normal.elements {
                if let Kind::Drag { double } = &mut e.kind {
                    double.get_or_insert(Command::ToggleLibraryMaximize);
                }
            }
        }
        self.skin.layout.windows.push(def);
        Ok(())
    }

    /// Only the `plugin` window has a `content` element, one in its normal
    /// view, and it has neither a shade view nor a bar.
    fn check_content(def: &WindowDef, name: &str) -> Result<(), String> {
        let count = |m: &Mode| m.elements.iter().filter(|e| matches!(e.kind, Kind::Content)).count();
        let elsewhere = def.shade.as_ref().map_or(0, count) + def.bar.as_ref().map_or(0, |b| count(&b.mode));
        match (def.key, count(&def.normal)) {
            (WindowKey::Plugin, _) if def.shade.is_some() || def.bar.is_some() || matches!(def.placement, Placement::Bar(_)) => {
                Err(format!("{name}: a plug-in window has no shade view and is no bar"))
            }
            (WindowKey::Plugin, 1) => Ok(()),
            (WindowKey::Plugin, _) => Err(format!("{name}: a plug-in window has one `content` element, where the plug-in shows")),
            (_, 0) if elsewhere == 0 => Ok(()),
            _ => Err(format!("{name}: `content` is for the `plugin` window only")),
        }
    }

    /// The bar view of a window that is also described as a window.
    fn bar(&mut self, w: &WindowFile, b: &Spanned<ModeFile>) -> Result<Bar, String> {
        let fail = |msg: &str| Err(at(self.text, Some(b.span()), msg));
        if w.key() != WindowKey::Main {
            return fail("only the main window can be a bar");
        }
        if let Some(N(Placement::Bar(_))) = w.placement {
            return fail("this window is always a bar by its `placement`; describe the bar in `normal`");
        }
        let edge = b.get_ref().edge.as_ref().map_or(BarEdge::Bottom, |e| e.get_ref().0);
        Ok(Bar { edge, mode: spanning_the_screen(self.view(b.get_ref(), ViewOf::Bar, &[])?) })
    }

    /// Each bar button has a `corner`, and some view has a bar to show it.
    fn check_bar_buttons(&self, w: &WindowFile) -> Result<(), String> {
        let Some(first) = w.bar_buttons.first() else { return Ok(()) };
        if let Some(b) = w.bar_buttons.iter().find(|b| b.get_ref().corner.is_none()) {
            return Err(at(self.text, Some(b.span()), "a bar button needs a `corner`: the end of the bar it is placed from"));
        }
        let barred = |m: &Option<ModeFile>| m.as_ref().is_some_and(|m| m.title_bar.is_some() || m.shade_bar.is_some());
        if !barred(&w.normal) && !barred(&w.shade) {
            return Err(at(self.text, Some(first.span()), "bar buttons go on a `title_bar` or `shade_bar`, and the window has neither"));
        }
        Ok(())
    }

    /// A normal or shade mode, which has no screen edge.
    fn mode(&mut self, m: &ModeFile, of: ViewOf, buttons: &[Spanned<ElementFile>]) -> Result<Mode, String> {
        match &m.edge {
            Some(e) => Err(at(self.text, Some(e.span()), "`edge` is for `[window.bar]` only")),
            None => self.view(m, of, buttons),
        }
    }

    /// A view's elements: its bar and what the bar shows, the view's own,
    /// then the window's bar buttons on the bar.
    fn view(&mut self, m: &ModeFile, of: ViewOf, buttons: &[Spanned<ElementFile>]) -> Result<Mode, String> {
        // A step of 0 keeps that side as it is.
        let dim = |i: usize| match m.resize_step {
            Some(step) if step[i] > 0 => Dim::Free { min: m.size[i], step: step[i] },
            _ => Dim::Fixed(m.size[i]),
        };
        let bar = self.view_bar(m, of, buttons)?;
        let barred = bar.is_some();
        let mut elements = bar.unwrap_or_default();
        for e in &m.elements {
            if e.get_ref().corner.is_some() {
                return Err(at(self.text, Some(e.span()), "`corner` is for `[[window.bar_button]]`, the buttons on the window's bars"));
            }
            elements.push(self.element(e)?);
        }
        if barred {
            for b in buttons {
                elements.push(self.element(b)?);
            }
        }
        let shape = match (self.paint(m.shape.as_ref()).map_err(|e| at(self.text, e.span, &e.msg))?, m.see_through) {
            (Some(_), true) => return Err(at(self.text, m.shape.as_ref().map(|s| s.span()), "use `shape` or `see_through`, not both")),
            (Some(p), false) => Some(Shape::Picture(p)),
            (None, true) => Some(Shape::Pictures),
            (None, false) => None,
        };
        Ok(Mode { width: dim(0), height: dim(1), cursor: m.cursor.map_or(CursorKind::Normal, |c| c.0), elements, shape })
    }

    fn element(&mut self, e: &Spanned<ElementFile>) -> Result<Element, String> {
        let fail = |msg: String| at(self.text, Some(e.span()), &msg);
        let f = e.get_ref();
        let kind_name = check_fields(f).map_err(fail)?;
        let place = place(f).map_err(fail)?;
        let kind = self.kind(kind_name, f).map_err(|x| at(self.text, x.span.or(Some(e.span())), &x.msg))?;
        let show = show(f).map_err(fail)?;
        let hit = self.paint(f.hit.as_ref()).map_err(|x| at(self.text, x.span, &x.msg))?;
        Ok(Element { at: place, kind, show, cursor: f.cursor.map(|c| c.0), tip: f.tip.clone(), menu: f.menu.map(|m| m.0), hit })
    }

    fn kind(&mut self, name: &str, f: &ElementFile) -> Result<Kind, Fault> {
        Ok(match name {
            "image" | "button" | "toggle" => self.pictured(name, f)?,
            "slider" => Kind::Slider(self.slider(f)?),
            "text" => Kind::Text(f.text.ok_or("a text needs `text`: what it shows")?.0),
            "marquee" => Kind::Marquee { area: f.area.map(|[x, y, w, h]| Rect { x, y, w, h }), double: f.double.map(|x| x.0) },
            "list-scroll" => Kind::ListScroll { thumb: self.thumb(f)? },
            "popup" => {
                let items = f.items.iter().map(|i| self.item(i)).collect::<Result<_, _>>()?;
                Kind::Popup { items, bar: self.paint(f.bar.as_ref())?, above: f.above }
            }
            "drag" => Kind::Drag { double: f.double.map(|x| x.0) },
            "clock" => Kind::Clock { align: f.align.map_or(Align::Left, |a| a.0), font_size: f.font_size },
            "vis" => Kind::Vis,
            "eq-graph" => Kind::EqGraph(self.graph(f)?),
            "list" => Kind::List,
            "library" => Kind::Library { thumb: self.thumb(f)? },
            "content" => Kind::Content,
            _ => Kind::Resize,
        })
    }

    /// Images, buttons and toggles: elements drawn from pictures by state.
    fn pictured(&mut self, name: &str, f: &ElementFile) -> Result<Kind, Fault> {
        let look = self.look(f)?;
        if name == "image" {
            return Ok(Kind::Image { look, fill: f.fill.map_or(Fill::Once, |x| x.0), lit: f.lit.map(|x| x.0) });
        }
        let action = action(f.click, f.shift, f.ctrl, f.press, f.menu_press, f.menu_release)?;
        let window = f.window.as_ref().map(|w| self.window_named(w)).transpose()?;
        let action = match (window, action) {
            (Some(key), Action::Nothing) => Action::ToggleWindow(key),
            (Some(_), _) if name == "button" => {
                return Err("a button with `window` opens and closes it, with no `click`, `press` or menu".into())
            }
            (_, action) => action,
        };
        Ok(match (f.flag, window) {
            (Some(flag), _) => Kind::Toggle { look, flag: flag.0, action },
            (None, Some(key)) if name == "toggle" => Kind::Toggle { look, flag: Flag::WindowOpen(key), action },
            (None, _) if name == "toggle" => return Err("a toggle needs a `flag` or a `window` to show".into()),
            (None, _) => Kind::Button { look, action },
        })
    }

    /// The window an element names.
    fn window_named(&self, name: &Spanned<String>) -> Result<WindowKey, Fault> {
        let fault = || Fault { span: Some(name.span()), msg: format!("no window `{}` in this skin", name.get_ref()) };
        self.ids.get(name.get_ref()).copied().ok_or_else(fault)
    }

    /// The graph's pictures; each one it does not name is the classic sheet's.
    fn graph(&mut self, f: &ElementFile) -> Result<Graph, Fault> {
        let c = Graph::CLASSIC;
        Ok(Graph {
            ground: self.paint(f.ground.as_ref())?.unwrap_or(c.ground),
            line: self.paint(f.line.as_ref())?.unwrap_or(c.line),
            preamp: self.paint(f.preamp.as_ref())?.unwrap_or(c.preamp),
        })
    }

    fn look(&mut self, f: &ElementFile) -> Result<Look, Fault> {
        Ok(Look {
            normal: self.paint(f.normal.as_ref())?,
            pressed: self.paint(f.pressed.as_ref())?,
            on: self.paint(f.on.as_ref())?,
            on_pressed: self.paint(f.on_pressed.as_ref())?,
            inactive: self.paint(f.inactive.as_ref())?,
        })
    }

    fn slider(&mut self, f: &ElementFile) -> Result<Slider, Fault> {
        let value = f.value.ok_or("a slider needs a `value`")?.0;
        let vertical = f.vertical.unwrap_or(false);
        let thumb = self.thumb(f)?;
        let thumb_thirds = match &f.thumb_thirds {
            Some([a, b, c]) if f.thumb.is_none() => Some([self.paint_of(a)?, self.paint_of(b)?, self.paint_of(c)?]),
            Some(_) => return Err("give a slider `thumb` or `thumb_thirds`, not both".into()),
            None => None,
        };
        let sized = thumb.normal.or(thumb_thirds.map(|t| t[0]));
        let thumb_size = sized.map_or(0, |p| if vertical { p.src.h } else { p.src.w });
        let track = match &f.track {
            Some(t) => Some(self.frames(t)?),
            None => None,
        };
        Ok(Slider {
            value,
            vertical,
            track,
            thumb,
            thumb_len: f.thumb_len.unwrap_or(thumb_size),
            live: f.live.unwrap_or(true),
            reset: f.reset,
            wheel: f.wheel_step.unwrap_or(0),
            detent: f.detent.unwrap_or(0),
            thumb_thirds,
        })
    }

    fn bars(&mut self, bars: &HashMap<String, Spanned<BarFile>>) -> Result<(), String> {
        for (name, b) in bars {
            let f = b.get_ref();
            let fail = |x: Fault| at(self.text, x.span.or(Some(b.span())), &x.msg);
            if f.height <= 0 {
                return Err(fail("a bar's `height` is above 0".into()));
            }
            let mut pair = |p: &Option<PairFile>| self.pair(p.as_ref()).map_err(fail);
            let title = Title {
                left: pair(&f.left)?,
                left_buttons: pair(&f.left_buttons)?,
                left_fill: pair(&f.left_fill)?,
                title_left: pair(&f.title_left)?,
                back: pair(&f.title_back)?,
                title_right: pair(&f.title_right)?,
                right_fill: pair(&f.right_fill)?,
                right_buttons: pair(&f.right_buttons)?,
                right: pair(&f.right)?,
                named: true,
                ..Title::default()
            };
            self.bars.insert(name.clone(), (title, f.height));
        }
        Ok(())
    }

    fn shade_bars(&mut self, bars: &HashMap<String, Spanned<ShadeBarFile>>) -> Result<(), String> {
        for (name, b) in bars {
            let f = b.get_ref();
            let fail = |x: Fault| at(self.text, x.span.or(Some(b.span())), &x.msg);
            if f.height <= 0 {
                return Err(fail("a bar's `height` is above 0".into()));
            }
            let mut pair = |p: &Option<PairFile>| self.pair(p.as_ref()).map_err(fail);
            let bar = Title {
                left: pair(&f.left)?,
                left_buttons: pair(&f.left_buttons)?,
                left_fill: pair(&f.fill)?,
                right_buttons: pair(&f.right_buttons)?,
                right: pair(&f.right)?,
                ..Title::default()
            };
            let mut elements = Vec::new();
            for e in &f.elements {
                if e.get_ref().corner.is_some() {
                    return Err(at(self.text, Some(e.span()), "`corner` is for `[[window.bar_button]]`, the buttons on the window's bars"));
                }
                elements.push(self.element(e)?);
            }
            self.shade_bars.insert(name.clone(), (bar, f.height, elements));
        }
        Ok(())
    }

    /// The bar a view shows across its top, with what a shade bar shows on
    /// it, and as far from its ends as the window's bar buttons reach: a
    /// normal view's title bar with the window's name, or a shade view's
    /// shade bar.
    fn view_bar(&mut self, m: &ModeFile, of: ViewOf, buttons: &[Spanned<ElementFile>]) -> Result<Option<Vec<Element>>, String> {
        let fail = |span: Option<std::ops::Range<usize>>, msg: &str| Err(at(self.text, span, msg));
        if m.title_letters.is_some() && m.title_bar.is_none() {
            return fail(None, "`title_letters` go with a `title_bar`");
        }
        let (mut bar, height, shown) = match (of, &m.title_bar, &m.shade_bar) {
            (_, None, None) => return Ok(None),
            (ViewOf::Normal, Some(name), None) => {
                let Some(&(mut bar, height)) = self.bars.get(name.get_ref()) else {
                    return fail(Some(name.span()), &unknown("bar", "bars", name.get_ref(), self.bars.keys()));
                };
                bar.letters = self.pair(m.title_letters.as_ref()).map_err(|x| at(self.text, x.span, &x.msg))?;
                (bar, height, Vec::new())
            }
            (ViewOf::Shade, None, Some(name)) => {
                let Some((bar, height, shown)) = self.shade_bars.get(name.get_ref()).cloned() else {
                    return fail(Some(name.span()), &unknown("shade bar", "shade_bars", name.get_ref(), self.shade_bars.keys()));
                };
                (bar, height, shown)
            }
            (_, Some(name), None) => return fail(Some(name.span()), "`title_bar` is for `[window.normal]`"),
            (_, None, Some(name)) => return fail(Some(name.span()), "`shade_bar` is for `[window.shade]`"),
            (_, Some(name), Some(_)) => return fail(Some(name.span()), "a view shows a `title_bar` or a `shade_bar`, not both"),
        };
        for b in buttons {
            let f = b.get_ref();
            if let (Some(corner), Some([x, _, w, _])) = (f.corner, f.rect) {
                // The gap on the bar's inner side of the button: its right
                // one at the left corner, its left one at the right.
                let inner = f.gap.map_or(0, |g| g.sides()[1 - corner as usize]);
                let end = &mut bar.reach[corner as usize];
                *end = (*end).max(x + w + inner);
            }
        }
        let at = Place { left: Pos::start(0), top: Pos::start(0), right: Pos::end(0), bottom: Pos::start(height) };
        let bar = Element { at, kind: Kind::Title(Box::new(bar)), show: Cond::Always, cursor: None, tip: None, menu: None, hit: None };
        Ok(Some(std::iter::once(bar).chain(shown).collect()))
    }

    fn pair(&mut self, p: Option<&PairFile>) -> Result<Look, Fault> {
        let Some(p) = p else { return Ok(Look::default()) };
        Ok(Look { normal: self.paint(p.normal.as_ref())?, inactive: self.paint(p.inactive.as_ref())?, ..Look::default() })
    }

    fn thumb(&mut self, f: &ElementFile) -> Result<Look, Fault> {
        let Some(t) = &f.thumb else { return Ok(Look::default()) };
        Ok(Look { normal: self.paint(t.normal.as_ref())?, pressed: self.paint(t.pressed.as_ref())?, ..Look::default() })
    }

    fn item(&mut self, i: &ItemFile) -> Result<PopupItem, Fault> {
        let look = Look { normal: self.paint(i.normal.as_ref())?, pressed: self.paint(i.pressed.as_ref())?, ..Look::default() };
        let action = action(i.click, i.shift, i.ctrl, i.press, i.menu_press, i.menu_release)?;
        Ok(PopupItem { look, action })
    }

    fn frames(&mut self, t: &Spanned<FramesFile>) -> Result<Frames, Fault> {
        let f = t.get_ref();
        let (id, _) = self.svg(&f.file).map_err(|msg| Fault { span: Some(t.span()), msg })?;
        let [x, y, w, h] = f.first;
        Ok(Frames {
            picture: Picture::Svg(id),
            first: Rect { x, y, w, h },
            step: (f.step[0], f.step[1]),
            count: f.count,
            per_row: f.per_row,
            map: f.map.0,
        })
    }

    fn paint_of(&mut self, p: &Spanned<PaintFile>) -> Result<Paint, Fault> {
        Ok(self.paint(Some(p))?.expect("a picture"))
    }

    fn paint(&mut self, p: Option<&Spanned<PaintFile>>) -> Result<Option<Paint>, Fault> {
        let Some(p) = p else { return Ok(None) };
        let (file, area, offset) = match p.get_ref() {
            PaintFile::Whole(file) => (file, None, None),
            PaintFile::Part { file, area, offset } => (file, *area, *offset),
        };
        let (id, (w, h)) = self.svg(file).map_err(|msg| Fault { span: Some(p.span()), msg })?;
        let src = area.map_or(Rect { x: 0, y: 0, w, h }, |[x, y, w, h]| Rect { x, y, w, h });
        let [dx, dy] = offset.unwrap_or([0, 0]);
        Ok(Some(Paint { picture: Picture::Svg(id), src, dx, dy }))
    }

    /// Parses an SVG file once; returns its number and size in whole units.
    fn svg(&mut self, file: &str) -> Result<(u16, (i32, i32)), String> {
        let id = match self.svg_ids.get(file) {
            Some(&id) => id,
            None => {
                let data = self.files.get(file).ok_or_else(|| format!("no file `{file}` in the skin"))?;
                let id = self.skin.svgs.add(data, self.css.as_deref()).map_err(|e| format!("{file}: {e}"))?;
                self.svg_ids.insert(file.to_string(), id);
                id
            }
        };
        let (w, h) = self.skin.svgs.size(id).unwrap_or_default();
        Ok((id, (w.ceil() as i32, h.ceil() as i32)))
    }
}

/// Which view of its window a mode is: what bars it may show.
#[derive(Clone, Copy)]
enum ViewOf {
    Normal,
    Shade,
    Bar,
}

/// `unknown bar `x`; it can be one of: a, b`.
fn unknown<'a>(what: &str, table: &str, name: &str, known: impl Iterator<Item = &'a String>) -> String {
    let mut names: Vec<_> = known.map(String::as_str).collect();
    names.sort();
    match names.is_empty() {
        true => format!("unknown {what} `{name}`; the skin has no `[{table}]`"),
        false => format!("unknown {what} `{name}`; it can be one of: {}", names.join(", ")),
    }
}

/// A bar's mode: as wide as the screen; its `size` is the narrowest it gets.
fn spanning_the_screen(mode: Mode) -> Mode {
    let min = match mode.width {
        Dim::Fixed(min) | Dim::Free { min, .. } => min,
    };
    Mode { width: Dim::Free { min, step: 1 }, ..mode }
}

/// Checks the element's `type` and that its fields fit it; returns the type.
fn check_fields(f: &ElementFile) -> Result<&str, String> {
    let name = f.kind.as_deref().ok_or("an element needs a `type`")?;
    let Some((_, allowed)) = KINDS.iter().find(|k| k.0 == name) else {
        let names: Vec<_> = KINDS.iter().map(|k| k.0).collect();
        return Err(format!("unknown element type `{name}`; it can be one of: {}", names.join(", ")));
    };
    match f.set_fields().into_iter().find(|n| !allowed.contains(n)) {
        Some(extra) => Err(format!("`{extra}` does not apply to type `{name}`")),
        None => Ok(name),
    }
}

fn show(f: &ElementFile) -> Result<Cond, String> {
    match (f.show, f.hide, f.min_width) {
        (None, None, None) => Ok(Cond::Always),
        (Some(s), None, None) => Ok(Cond::If(s.0)),
        (None, Some(h), None) => Ok(Cond::Unless(h.0)),
        (None, None, Some(w)) => Ok(Cond::MinWidth(w)),
        _ => Err("use only one of `show`, `hide` and `min_width`".into()),
    }
}

fn place(f: &ElementFile) -> Result<Place, String> {
    let gap = f.gap.map_or([0, 0], GapFile::sides);
    if gap.iter().any(|&g| g < 0) {
        return Err("a `gap` is a number of pixels, not negative".into());
    }
    let Some(corner) = f.corner else {
        if f.gap.is_some() {
            return Err("a `gap` is the room a `corner` button keeps on the title bar".into());
        }
        return place_of(f.rect, f.edges.as_ref());
    };
    let (Some([x, y, w, h]), None) = (f.rect, &f.edges) else {
        return Err("a button with a `corner` has a `rect` from that end of the bar, and no `edges`".into());
    };
    if x < 0 || w < 0 || h < 0 {
        return Err("a `corner` button's `rect` is its distance from the bar's end, width and height; none of them is negative".into());
    }
    Ok(match corner {
        Corner::Left => Place::fixed(x, y, w, h),
        Corner::Right => Place { left: Pos::end(-x - w), top: Pos::start(y), right: Pos::end(-x), bottom: Pos::start(y + h) },
    })
}

/// Where an element is, from its `rect` or its `edges`.
pub(crate) fn place_of(rect: Option<[i32; 4]>, edges: Option<&[PosFile; 4]>) -> Result<Place, String> {
    match (rect, edges) {
        (Some([x, y, w, h]), None) if w >= 0 && h >= 0 => Ok(Place::fixed(x, y, w, h)),
        (Some(_), None) => Err("`rect` is x, y, width, height; width and height cannot be negative".into()),
        (None, Some([l, t, r, b])) => Ok(Place { left: l.0, top: t.0, right: r.0, bottom: b.0 }),
        (Some(_), Some(_)) => Err("give either `rect` or `edges`, not both".into()),
        (None, None) => Err("an element needs a `rect` (x, y, width, height) or `edges`".into()),
    }
}

fn action(
    click: Option<N<Command>>,
    shift: Option<N<Command>>,
    ctrl: Option<N<Command>>,
    press: Option<N<Command>>,
    menu_press: Option<N<MenuRef>>,
    menu_release: Option<N<MenuRef>>,
) -> Result<Action, String> {
    let get = |c: Option<N<Command>>| c.map(|c| c.0);
    match (click, press, menu_press, menu_release) {
        (Some(c), None, None, None) => Ok(Action::Click { plain: c.0, shift: get(shift), ctrl: get(ctrl) }),
        _ if shift.is_some() || ctrl.is_some() => Err("`shift` and `ctrl` go with `click`".into()),
        (None, Some(c), None, None) => Ok(Action::Press(c.0)),
        (None, None, Some(m), None) => Ok(Action::MenuOnPress(m.0)),
        (None, None, None, Some(m)) => Ok(Action::MenuOnRelease(m.0)),
        (None, None, None, None) => Ok(Action::Nothing),
        _ => Err("use only one of `click`, `press`, `menu_press` and `menu_release`".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: &[u8] =
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="23" height="18"><rect width="23" height="18" fill="#0f0"/></svg>"##;

    const DOT: &[u8] =
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><circle cx="10" cy="10" r="10" fill="#0f0"/></svg>"##;

    fn skin(toml: &str) -> Result<Skin, String> {
        let files = HashMap::from([
            (FILE.to_string(), toml.as_bytes().to_vec()),
            ("play.svg".to_string(), SQUARE.to_vec()),
            ("dot.svg".to_string(), DOT.to_vec()),
        ]);
        load(&files, None)
    }

    const HEAD: &str = "[meta]\nname = \"Test\"\nformat_version = 1\n";

    #[test]
    fn a_window_with_a_button() {
        let s = skin(&format!(
            "{HEAD}
[[window]]
key = \"main\"
normal.size = [275, 116]

[[window.normal.element]]
type = \"button\"
rect = [39, 88, 23, 18]
normal = \"play.svg\"
pressed = {{ file = \"play.svg\", area = [0, 0, 23, 9] }}
click = \"play\"
shift = \"stop\"
"
        ))
        .unwrap();
        assert_eq!(s.name, "Test");
        let main = s.layout.window(WindowKey::Main).unwrap();
        let el = &main.normal.elements[0];
        assert_eq!(el.at.resolve(275, 116), Rect { x: 39, y: 88, w: 23, h: 18 });
        let Kind::Button { look, action } = &el.kind else { panic!("{:?}", el.kind) };
        assert_eq!(look.normal.unwrap().src, Rect { x: 0, y: 0, w: 23, h: 18 });
        assert_eq!(look.pressed.unwrap().src, Rect { x: 0, y: 0, w: 23, h: 9 });
        assert_eq!(look.normal.unwrap().picture, look.pressed.unwrap().picture, "one file is parsed once");
        assert_eq!(*action, Action::Click { plain: Command::Play, shift: Some(Command::Stop), ctrl: None });
        assert!(s.layout.window(WindowKey::Eq).is_some(), "missing windows come from the built-in skin");
    }

    #[test]
    fn the_equalizer_graph_is_drawn_from_the_pictures_it_names() {
        let graph = |parts: &str| {
            let s = skin(&format!("{HEAD}[[window]]\nkey = \"eq\"\nnormal.size = [275, 116]\n[[window.normal.element]]\ntype = \"eq-graph\"\nrect = [86, 17, 113, 19]\n{parts}"))
                .unwrap();
            let Kind::EqGraph(g) = s.layout.window(WindowKey::Eq).unwrap().normal.elements[0].kind else { panic!() };
            (s, g)
        };
        let (s, g) = graph("ground = { file = \"play.svg\", area = [0, 0, 23, 18] }\nline = { file = \"play.svg\", area = [3, 0, 1, 18] }\npreamp = { file = \"play.svg\", area = [0, 5, 23, 1] }\n");
        assert_eq!((g.ground.src, g.preamp.src), (Rect { x: 0, y: 0, w: 23, h: 18 }, Rect { x: 0, y: 5, w: 23, h: 1 }));
        assert!(matches!(g.ground.picture, Picture::Svg(_)));
        assert_eq!(s.colors(g.line), vec![0x00ff00; 18], "the line's colour at each height, from the top");
        let (_, classic) = graph("");
        assert_eq!(classic, Graph::CLASSIC, "a skin that names none keeps the classic sheet's places");
    }

    #[test]
    fn a_clock_is_aligned_left_unless_the_skin_says_otherwise() {
        let clock = |extra: &str| {
            skin(&format!(
                "{HEAD}[[window]]
key = \"main\"
normal.size = [275, 116]
[[window.normal.element]]
type = \"clock\"
rect = [26, 21, 62, 18]
{extra}"
            ))
            .map(|s| s.layout.window(WindowKey::Main).unwrap().normal.elements[0].kind.clone())
        };
        assert!(matches!(clock(""), Ok(Kind::Clock { align: Align::Left, font_size: None })));
        assert!(matches!(
            clock(
                "align = \"right\"
"
            ),
            Ok(Kind::Clock { align: Align::Right, font_size: None })
        ));
        assert!(matches!(
            clock(
                "align = \"center\"
"
            ),
            Ok(Kind::Clock { align: Align::Center, font_size: None })
        ));
        assert!(matches!(clock("font_size = 10\n"), Ok(Kind::Clock { align: Align::Left, font_size: Some(10) })), "smaller in a bar");
        assert!(clock(
            "align = \"middle\"
"
        )
        .unwrap_err()
        .contains("unknown alignment `middle`; it can be one of: left, center, right"));
        let text = skin(&format!(
            "{HEAD}[[window]]
key = \"main\"
normal.size = [275, 116]
[[window.normal.element]]
type = \"text\"
rect = [0, 0, 9, 9]
text = \"kbps\"
align = \"right\"
"
        ));
        assert!(text.err().unwrap().contains("`align` does not apply to type `text`"));
    }

    #[test]
    fn only_a_skin_with_nums_ex_draws_its_clock_with_it() {
        assert!(!skin(&format!("{HEAD}[sheets]\nmain = \"play.svg\"\n")).unwrap().has_nums_ex());
        assert!(skin(&format!("{HEAD}[sheets]\nnums_ex = \"play.svg\"\n")).unwrap().has_nums_ex());
    }

    #[test]
    fn a_round_button_takes_the_mouse_on_its_shape_only() {
        let s = skin(&format!(
            "{HEAD}
[[window]]
key = \"main\"
normal.size = [275, 116]

[[window.normal.element]]
type = \"button\"
rect = [10, 10, 20, 20]
normal = \"dot.svg\"
hit = \"dot.svg\"
click = \"play\"
"
        ))
        .unwrap();
        let el = &s.layout.window(WindowKey::Main).unwrap().normal.elements[0];
        let hit = el.hit.as_ref().unwrap();
        assert!(s.opaque(hit, 10, 10), "the middle");
        assert!(!s.opaque(hit, 1, 1), "a corner");
        assert!(!s.opaque(hit, 25, 10), "beside the picture");
    }

    #[test]
    fn a_see_through_window_is_shaped_by_its_pictures() {
        let mode = |extra: &str| format!("{HEAD}[[window]]\nkey = \"playlist\"\n[window.normal]\nsize = [275, 116]\n{extra}");
        let s = skin(&mode("see_through = true\n")).unwrap();
        assert_eq!(s.layout.window(WindowKey::Playlist).unwrap().normal.shape, Some(Shape::Pictures));
        let e = skin(&mode("see_through = true\nshape = \"play.svg\"\n")).err().unwrap();
        assert!(e.contains("`shape` or `see_through`"), "{e}");
    }

    #[test]
    fn sheets_replace_classic_bitmaps() {
        let s = skin(&format!("{HEAD}[sheets]\nmain = \"play.svg\"\n[shapes]\nmain_shade = \"play.svg\"\n")).unwrap();
        assert!(s.vector);
        let builtin = Skin::builtin_vector(None);
        assert_ne!(s.sheet_svgs[&Sheet::Main], builtin.sheet_svgs[&Sheet::Main]);
        assert_eq!(s.sheet_svgs.len(), builtin.sheet_svgs.len(), "sheets left out are the built-in skin's drawings");
        assert_eq!((s.sheet(Sheet::Main).w, s.sheet(Sheet::Main).px[0]), (23, 0x00ff00), "an x1 copy for pixel reads");
        let main = s.layout.window(WindowKey::Main).unwrap();
        assert!(matches!(main.mode(View::Shade).shape, Some(Shape::Picture(_))));
        assert_eq!(main.normal.shape, None);
        let e = skin(&format!("{HEAD}[sheets]\nmian = \"play.svg\"\n")).err().unwrap();
        assert!(e.starts_with("skin.toml, line 5: unknown sheet `mian`; it can be one of: main, cbuttons"), "{e}");
        let e = skin(&format!("{HEAD}[shapes]\nlist = \"play.svg\"\n")).err().unwrap();
        assert!(e.starts_with("skin.toml, line 5: unknown window `list`"), "{e}");
    }

    #[test]
    fn shapes_come_from_pictures() {
        let s = skin(&format!("{HEAD}\n[[window]]\nkey = \"eq\"\nnormal.size = [275, 116]\nnormal.shape = \"play.svg\"\n")).unwrap();
        let eq = s.layout.window(WindowKey::Eq).unwrap();
        let Some(Shape::Picture(p)) = &eq.normal.shape else { panic!("{:?}", eq.normal.shape) };
        assert_eq!(p.src, Rect { x: 0, y: 0, w: 23, h: 18 });
    }

    #[test]
    fn edges_follow_the_window() {
        let s = skin(&format!(
            "{HEAD}
[[window]]
key = \"playlist\"
placement = \"docked\"
[window.normal]
size = [275, 116]
resize_step = [25, 29]
[[window.normal.element]]
type = \"list\"
edges = [12, 20, \"end-20\", \"end-38\"]
"
        ))
        .unwrap();
        let pl = s.layout.window(WindowKey::Playlist).unwrap();
        assert_eq!(pl.normal.width, Dim::Free { min: 275, step: 25 });
        assert_eq!(pl.normal.elements[0].at.resolve(300, 145), Rect { x: 12, y: 20, w: 268, h: 87 });
    }

    #[test]
    fn an_edge_can_be_a_share_of_the_window() {
        let edges = |e: &str| {
            skin(&format!("{OWN}{MAIN}[[window.normal.element]]\ntype = \"image\"\nnormal = \"play.svg\"\nedges = {e}\n"))
                .map(|s| s.layout.window(WindowKey::Main).unwrap().normal.elements[0].at.resolve(400, 200))
        };
        assert_eq!(edges("[0, 0, \"70%\", \"end\"]"), Ok(Rect { x: 0, y: 0, w: 280, h: 200 }));
        assert_eq!(edges("[\"70%+2\", \"50%-10\", \"100%\", \"center+10\"]"), Ok(Rect { x: 282, y: 90, w: 118, h: 20 }));
        for bad in ["\"170%\"", "\"x%\"", "\"70%2\"", "\"-5%\""] {
            let e = edges(&format!("[0, 0, {bad}, 10]")).err().unwrap();
            assert!(e.contains("an edge is a number, or \"end-N\", \"center+N\" or \"70%+N\""), "{bad}: {e}");
        }
    }

    #[test]
    fn a_bar_spans_the_screen_and_only_the_main_window_is_one() {
        let bar = |key: &str| skin(&format!("{HEAD}[[window]]\nkey = \"{key}\"\nplacement = \"bar-top\"\nnormal.size = [400, 28]\n"));
        let s = bar("main").unwrap();
        let main = s.layout.window(WindowKey::Main).unwrap();
        assert_eq!(main.placement, Placement::Bar(popamp_core::config::BarEdge::Top));
        assert_eq!(main.normal.width, Dim::Free { min: 400, step: 1 }, "as wide as the screen, at least 400");
        assert_eq!(main.normal.height, Dim::Fixed(28));
        let e = bar("eq").err().unwrap();
        assert!(e.contains("only the main window can be a bar"), "{e}");
    }

    const BOTH: &str = "[[window]]\nkey = \"main\"\nnormal.size = [275, 116]\n";

    #[test]
    fn a_main_window_can_be_a_window_and_a_bar() {
        let s = skin(&format!("{HEAD}{BOTH}[window.bar]\nedge = \"top\"\nsize = [400, 20]\n")).unwrap();
        let main = s.layout.window(WindowKey::Main).unwrap();
        assert_eq!(main.placement, Placement::Free, "a window until the user asks for the bar");
        assert_eq!(main.view(false, true), View::Shade);
        assert_eq!(main.view(true, true), View::Bar);
        assert_eq!(main.placement_in(View::Bar), Placement::Bar(BarEdge::Top));
        assert_eq!(main.mode(View::Bar).width, Dim::Free { min: 400, step: 1 });
        assert_eq!(main.mode(View::Normal).width, Dim::Fixed(275));
        let s = skin(&format!("{HEAD}{BOTH}bar.size = [400, 20]\n")).unwrap();
        assert_eq!(s.layout.window(WindowKey::Main).unwrap().placement_in(View::Bar), Placement::Bar(BarEdge::Bottom));
    }

    #[test]
    fn the_classic_window_can_get_a_bar_view() {
        let s = skin(&format!("{HEAD}[[window]]\nkey = \"main\"\nbar.size = [640, 20]\n")).unwrap();
        let main = s.layout.window(WindowKey::Main).unwrap();
        assert_eq!((main.normal.width, main.normal.elements.len() > 20), (Dim::Fixed(275), true), "the classic layout stays");
        assert!(main.shade.is_some());
        assert_eq!(main.mode(View::Bar).width, Dim::Free { min: 640, step: 1 });
        let e = |toml: &str| skin(&format!("{HEAD}[[window]]\nkey = \"main\"\n{toml}")).err().unwrap();
        assert!(e("").contains("main: a window needs `normal`"));
        assert!(e("bar.size = [640, 20]\nplacement = \"docked\"\n").contains("without it only `bar` can be given"));
    }

    #[test]
    fn a_skin_without_a_bar_view_stays_a_window() {
        let s = skin(&format!("{HEAD}{BOTH}")).unwrap();
        let main = s.layout.window(WindowKey::Main).unwrap();
        assert_eq!(main.view(true, false), View::Normal);
        assert_eq!(main.placement_in(View::Bar), Placement::Free);
    }

    #[test]
    fn a_bar_view_is_refused_where_it_makes_no_sense() {
        let bad = |toml: &str| skin(&format!("{HEAD}{toml}")).err().unwrap();
        let e = bad("[[window]]\nkey = \"eq\"\nnormal.size = [275, 116]\nbar.size = [400, 20]\n");
        assert_eq!(e, "skin.toml, line 7: only the main window can be a bar");
        let e = bad("[[window]]\nkey = \"main\"\nplacement = \"bar-top\"\nnormal.size = [400, 20]\nbar.size = [400, 20]\n");
        assert!(e.contains("always a bar"), "{e}");
        let e = bad("[[window]]\nkey = \"main\"\nnormal.size = [275, 116]\nnormal.edge = \"top\"\n");
        assert_eq!(e, "skin.toml, line 7: `edge` is for `[window.bar]` only");
        let e = bad(&format!("{BOTH}bar.size = [400, 20]\nbar.edge = \"left\"\n"));
        assert!(e.contains("unknown edge `left`; it can be one of: top, bottom"), "{e}");
    }

    fn error(body: &str) -> String {
        skin(&format!("{HEAD}\n[[window]]\nkey = \"main\"\nnormal.size = [275, 116]\n[[window.normal.element]]\n{body}")).err().unwrap()
    }

    #[test]
    fn mistakes_say_where_and_what() {
        assert_eq!(
            error("type = \"button\"\nrect = [0, 0, 1, 1]\nclick = \"plya\"").split(';').next().unwrap(),
            "skin.toml, line 11: unknown command `plya`"
        );
        assert_eq!(
            error("type = \"image\"\nrect = [0, 0, 1, 1]\nclick = \"play\""),
            "skin.toml, line 8: `click` does not apply to type `image`"
        );
        assert_eq!(
            error("type = \"image\"\nrect = [0, 0, 1, 1]\nnormal = \"none.svg\""),
            "skin.toml, line 11: no file `none.svg` in the skin"
        );
        assert_eq!(error("type = \"toggle\"\nrect = [0, 0, 1, 1]"), "skin.toml, line 8: a toggle needs a `flag` or a `window` to show");
        assert!(error("type = \"image\"\nrect = [0, 0, 1, 1]\ncolour = 1").starts_with("skin.toml, line 11: unknown field `colour`"));
    }

    #[test]
    fn text_styles_and_colours() {
        let s = skin(&format!(
            "{HEAD}
[text]
size = 7
color = \"#00e000\"
[playlist]
current = \"#ffffff\"
[vis]
colors = [{}]
",
            vec!["\"#010203\""; 24].join(", ")
        ))
        .unwrap();
        assert_eq!(s.text, Some(crate::TextStyle { font: None, size: 7, color: 0x00e000 }));
        assert_eq!(s.clock, None);
        assert_eq!((s.pl.current, s.pl.normal), (0xffffff, crate::PlColors::default().normal));
        assert_eq!(s.viscolor, [0x010203; 24]);
    }

    const TINTED: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2">
        <rect class="back" width="2" height="2" fill="#ff0000"/></svg>"##;

    fn tinted(colors: Option<&str>) -> Skin {
        let toml = format!(
            "{HEAD}[colors.day]\nback = \"#ffffff\"\nink = \"#000000\"\n[colors.night]\nback = \"#000020\"\n\
            [text]\nsize = 7\ncolor = \"ink\"\n[playlist]\nnormal_bg = \"back\"\n\
            [[window]]\nkey = \"main\"\nnormal.size = [2, 2]\n\
            [[window.normal.element]]\ntype = \"image\"\nrect = [0, 0, 2, 2]\nnormal = \"tinted.svg\"\n"
        );
        let files = HashMap::from([(FILE.to_string(), toml.into_bytes()), ("tinted.svg".to_string(), TINTED.to_vec())]);
        load(&files, colors).unwrap()
    }

    fn first_pixel(s: &Skin) -> u32 {
        let Kind::Image { look, .. } = &s.layout.window(WindowKey::Main).unwrap().normal.elements[0].kind else { panic!() };
        let Some(Paint { picture: Picture::Svg(id), src, .. }) = look.normal else { panic!() };
        s.svgs.raster(id, src, 2, 2).unwrap().px[0]
    }

    #[test]
    fn a_colour_set_paints_the_pictures_and_the_texts() {
        let day = tinted(None);
        assert_eq!((day.color_sets.as_slice(), day.color_set), (["day".to_string(), "night".to_string()].as_slice(), 0));
        assert_eq!((first_pixel(&day), day.pl.normal_bg, day.text.unwrap().color), (0xffffffff, 0xffffff, 0));
        let night = tinted(Some("night"));
        assert_eq!(night.color_set, 1);
        assert_eq!((first_pixel(&night), night.pl.normal_bg, night.text.unwrap().color), (0xff000020, 0x000020, 0));
    }

    #[test]
    fn a_skin_without_colour_sets_keeps_its_pictures_as_drawn() {
        let s = skin(HEAD).unwrap();
        assert!(s.color_sets.is_empty());
        let e = skin(&format!("{HEAD}[colors.a]\nink = \"black\"\n")).err().unwrap();
        assert_eq!(e, "skin.toml, line 5: `black` is not a colour; write it #rrggbb");
    }

    #[test]
    fn bad_colours_and_fonts_are_errors() {
        let e = skin(&format!("{HEAD}[text]\nsize = 7\ncolor = \"green\"\n")).err().unwrap();
        assert_eq!(e, "skin.toml, line 6: `green` is not a colour; write it #rrggbb");
        let e = skin(&format!("{HEAD}[clock]\nfont = \"play.svg\"\nsize = 13\ncolor = \"#00ff00\"\n")).err().unwrap();
        assert!(e.starts_with("skin.toml, line 5: play.svg: not a font"), "{e}");
    }

    #[test]
    fn a_skin_for_a_newer_popamp_says_so_before_anything_else() {
        // A key this Popamp does not know, in a skin that asks for a newer one.
        let e = skin(
            "[meta]
name = \"X\"
format_version = 1
min_popamp = \"99.0.0\"
[future]
key = 1
",
        )
        .err()
        .unwrap();
        assert_eq!(e, format!("skin.toml, line 4: needs Popamp 99.0.0 or newer; this is {}", popamp_core::version::POPAMP));
        assert!(skin(&format!(
            "[meta]
name = \"X\"
format_version = 1
min_popamp = \"{}\"
{MAIN}",
            popamp_core::version::POPAMP
        ))
        .is_ok());
        assert!(skin(
            "[meta]
name = \"X\"
format_version = 1
min_popamp = \"0.8\"
"
        )
        .err()
        .unwrap()
        .contains("is not a version"));
    }

    #[test]
    fn other_format_versions_are_refused() {
        let e = skin("[meta]\nname = \"X\"\nformat_version = 2\n").err().unwrap();
        assert_eq!(e, "skin.toml, line 3: this player reads format_version 1");
    }

    /// The head of a skin for Popamp 1.4.0, which has only the windows it describes.
    const OWN: &str = "[meta]\nname = \"Test\"\nformat_version = 1\nmin_popamp = \"1.4.0\"\n";
    /// Its main window.
    const MAIN: &str = "[[window]]\nid = \"main\"\nnormal.size = [275, 116]\n";

    #[test]
    fn a_skin_for_popamp_1_4_has_only_the_windows_it_describes() {
        let s = skin(&format!("{OWN}{MAIN}[[window]]\nid = \"playlist\"\nnormal.size = [275, 116]\n")).unwrap();
        let keys: Vec<_> = s.layout.windows.iter().map(|w| w.key).collect();
        assert_eq!(keys, [WindowKey::Main, WindowKey::Playlist], "no equalizer, no library, no plug-in frame");
        assert!(s.layout.window(WindowKey::Main).unwrap().bar.is_none(), "and no classic parts in the main window");
    }

    #[test]
    fn a_skin_for_popamp_1_4_needs_its_main_window_once_with_its_views() {
        let e = skin(&format!("{OWN}[[window]]\nid = \"equalizer\"\nnormal.size = [275, 116]\n")).err().unwrap();
        assert_eq!(e, "skin.toml: a skin has a `main` window");
        let e = skin(&format!("{OWN}{MAIN}{MAIN}")).err().unwrap();
        assert_eq!(e, "skin.toml, line 9: a skin describes each window once; `main` is here again");
        let e = skin(&format!("{OWN}[[window]]\nid = \"main\"\n[window.bar]\nedge = \"top\"\nsize = [400, 20]\n")).err().unwrap();
        assert_eq!(e, "main: a window needs `normal`");
        let e = skin(&format!("{OWN}[shapes]\nmain = \"play.svg\"\n{MAIN}")).err().unwrap();
        assert!(e.contains("`[shapes]` is for skins before Popamp 1.4.0; a view has its own `shape`"), "{e}");
    }

    #[test]
    fn a_window_is_named_by_id_for_popamp_1_4_and_by_key_before() {
        let e = skin(&format!("{OWN}{BOTH}")).err().unwrap();
        assert_eq!(e, "skin.toml: each window has an `id` (`key` is for skins before Popamp 1.4.0)");
        let e = skin(&format!("{HEAD}{MAIN}")).err().unwrap();
        assert_eq!(e, "skin.toml: each window has a `key` (`id` is for skins with min_popamp 1.4.0)");
        let e =
            skin(&format!("{OWN}{MAIN}[[window]]\nid = \"equalizer\"\nplacement = \"bar-top\"\nnormal.size = [275, 14]\n")).err().unwrap();
        assert_eq!(e, "equalizer: only the main window can be a bar", "messages name the window by its id");
    }

    /// A window of the skin's own, `id`, with a button that opens or closes `window`.
    fn own(id: &str, window: &str) -> String {
        format!(
            "[[window]]\nid = \"{id}\"\ntitle = \"Big {id}\"\nnormal.size = [200, 100]\n\
             [[window.normal.element]]\ntype = \"toggle\"\nrect = [0, 0, 10, 10]\nnormal = \"play.svg\"\nwindow = \"{window}\"\n"
        )
    }

    #[test]
    fn a_skin_for_popamp_1_4_has_windows_of_its_own_by_free_ids() {
        let s = skin(&format!("{OWN}{MAIN}{}{}", own("visualizer", "lyrics"), own("lyrics", "main"))).unwrap();
        let keys: Vec<_> = s.layout.windows.iter().map(|w| w.key).collect();
        assert_eq!(keys, [WindowKey::Main, WindowKey::Own(0), WindowKey::Own(1)], "in the order of the file");
        let names: Vec<_> = s.layout.own.iter().map(|o| (o.id.as_str(), o.title.as_str())).collect();
        assert_eq!(names, [("visualizer", "Big visualizer"), ("lyrics", "Big lyrics")]);
        let toggle = |key| s.layout.window(key).unwrap().normal.elements[0].kind.clone();
        let Kind::Toggle { flag, action, .. } = toggle(WindowKey::Own(0)) else { panic!() };
        assert_eq!((flag, action), (Flag::WindowOpen(WindowKey::Own(1)), Action::ToggleWindow(WindowKey::Own(1))));
        let Kind::Toggle { flag, .. } = toggle(WindowKey::Own(1)) else { panic!() };
        assert_eq!(flag, Flag::WindowOpen(WindowKey::Main), "the player's windows by their ids too");
    }

    #[test]
    fn windows_of_a_skins_own_are_unique_few_and_named() {
        let e = skin(&format!("{OWN}{MAIN}{}{}", own("vis", "main"), own("vis", "main"))).err().unwrap();
        assert_eq!(e, "skin.toml, line 18: a skin describes each window once; `vis` is here again");
        let nine: String = (0..9).map(|n| own(&format!("w{n}"), "main")).collect();
        let e = skin(&format!("{OWN}{MAIN}{nine}")).err().unwrap();
        assert!(e.ends_with("a skin has at most 8 windows besides the player's"), "{e}");
        let e = skin(&format!("{OWN}{MAIN}{}", own("Vis 2", "main"))).err().unwrap();
        assert!(e.ends_with("a window id is made of small letters, digits and `-`"), "{e}");
        let e = skin(&format!("{OWN}{MAIN}{}", own("vis", "nowhere"))).err().unwrap();
        assert!(e.ends_with("no window `nowhere` in this skin"), "{e}");
        let button =
            format!("{MAIN}[[window.normal.element]]\ntype = \"button\"\nrect = [0, 0, 9, 9]\nwindow = \"main\"\nclick = \"play\"\n");
        let e = skin(&format!("{OWN}{button}")).err().unwrap();
        assert!(e.ends_with("a button with `window` opens and closes it, with no `click`, `press` or menu"), "{e}");
        let e = skin(&format!("{OWN}{}", own("main", "main"))).err().unwrap();
        assert!(e.ends_with("`title` is for windows of the skin's own: the player names its windows"), "{e}");
        let hotkey = |id: &str| format!("[[window]]\nid = \"{id}\"\nnormal.size = [9, 9]\nhotkey = \"Ctrl+Alt+Y\"\n");
        let e = skin(&format!("{OWN}{MAIN}{}{}", hotkey("a"), hotkey("b"))).err().unwrap();
        assert!(e.ends_with("Ctrl+Alt+Y opens another window already"), "{e}");
        let e = skin(&format!("{OWN}{}", hotkey("main"))).err().unwrap();
        assert!(e.ends_with("`hotkey` is for windows of the skin's own: the player's have their keys"), "{e}");
        let e = skin(&format!("{OWN}{MAIN}{}", hotkey("a").replace("Ctrl+Alt+Y", "Y"))).err().unwrap();
        assert!(e.contains("a hotkey is Ctrl or Alt"), "{e}");
        let s = skin(&format!("{OWN}{MAIN}{}", hotkey("a"))).unwrap();
        assert_eq!(s.layout.own[0].hotkey.map(|h| h.to_string()), Some("Ctrl+Alt+Y".into()));
        let untitled = skin(&format!("{OWN}{MAIN}[[window]]\nid = \"vis\"\nnormal.size = [200, 100]\n")).unwrap();
        assert_eq!(untitled.layout.own[0].title, "vis", "named by its id when it has no title");
    }

    #[test]
    fn a_skin_can_draw_the_media_library_window() {
        let without = skin(HEAD).unwrap();
        let classic = without.layout.window(WindowKey::Library).unwrap();
        assert!(classic.normal.elements.iter().any(|e| matches!(e.kind, Kind::Library { .. })), "the built-in frame stands in");
        let s = skin(&format!(
            "{HEAD}
[[window]]
key = \"library\"
placement = \"docked\"
normal.size = [300, 200]
normal.resize_step = [10, 10]

[[window.normal.element]]
type = \"library\"
edges = [5, 20, \"end-5\", \"end-5\"]
menu = \"library\"

[[window.normal.element]]
type = \"button\"
rect = [280, 2, 23, 18]
normal = \"play.svg\"
click = \"toggle-library-window\"

[[window.normal.element]]
type = \"text\"
rect = [5, 2, 100, 8]
text = \"library-status\"
"
        ))
        .unwrap();
        let own = s.layout.window(WindowKey::Library).unwrap();
        assert_eq!(own.normal.elements.len(), 3);
        assert_eq!(own.normal.elements[0].menu, Some(MenuRef::Library));
        assert_eq!(s.layout.windows.len(), 4, "in place of the built-in one");
        let e = skin(&format!("{HEAD}\n[[window]]\nkey = \"library\"\nnormal.size = [9, 9]\n\n[[window.normal.element]]\ntype = \"library\"\nrect = [0, 0, 9, 9]\nthumb = {{ normal = \"play.svg\" }}\n"));
        let thumbed = e.unwrap().layout.window(WindowKey::Library).unwrap().normal.elements[0].kind.clone();
        assert!(matches!(thumbed, Kind::Library { thumb } if thumb.normal.is_some()), "its lists' scroll thumb");
    }

    const PLUGIN: &str = "
[[window]]
key = \"plugin\"
placement = \"docked\"
normal.size = [100, 60]
normal.resize_step = [10, 10]

[[window.normal.element]]
type = \"text\"
rect = [5, 2, 80, 8]
text = \"window-title\"

[[window.normal.element]]
type = \"button\"
rect = [80, 0, 23, 18]
normal = \"play.svg\"
click = \"close-window\"

[[window.normal.element]]
type = \"content\"
edges = [4, 14, \"end-4\", \"end-4\"]
";

    #[test]
    fn a_skin_can_draw_the_frame_of_plugin_windows_or_leaves_it_to_the_built_in_skin() {
        assert!(skin(HEAD).unwrap().layout.window(WindowKey::Plugin).is_none(), "not the built-in frame in this skin's pictures");
        let s = skin(&format!("{HEAD}{PLUGIN}")).unwrap();
        let own = s.layout.window(WindowKey::Plugin).unwrap();
        let kinds: Vec<_> = own.normal.elements.iter().map(|e| e.kind.clone()).collect();
        assert!(matches!(kinds[0], Kind::Text(Text::WindowTitle)));
        assert!(matches!(kinds[1], Kind::Button { action: Action::Click { plain: Command::CloseWindow, .. }, .. }));
        assert!(matches!(kinds[2], Kind::Content));
        assert_eq!(s.layout.windows.len(), 5, "in place of the built-in one");
    }

    #[test]
    fn content_is_once_in_the_plugin_window_and_nowhere_else() {
        let none = PLUGIN.replace("type = \"content\"", "type = \"drag\"");
        let one = "plugin: a plug-in window has one `content` element, where the plug-in shows";
        assert_eq!(skin(&format!("{HEAD}{none}")).err().unwrap(), one);
        let two = format!("{PLUGIN}\n[[window.normal.element]]\ntype = \"content\"\nrect = [0, 0, 9, 9]\n");
        assert_eq!(skin(&format!("{HEAD}{two}")).err().unwrap(), one);
        let shaded = format!("{PLUGIN}\n[window.shade]\nsize = [100, 14]\n");
        assert_eq!(skin(&format!("{HEAD}{shaded}")).err().unwrap(), "plugin: a plug-in window has no shade view and is no bar");
        let main =
            "\n[[window]]\nkey = \"main\"\nnormal.size = [9, 9]\n\n[[window.normal.element]]\ntype = \"content\"\nrect = [0, 0, 9, 9]\n";
        assert_eq!(skin(&format!("{HEAD}{main}")).err().unwrap(), "main: `content` is for the `plugin` window only");
    }

    /// A skin with one shared bar, `pieces` its keys, and a plug-in
    /// window that shows it, with `mode` added to its view.
    fn barred(pieces: &str, mode: &str) -> Result<Skin, String> {
        skin(&format!(
            "{HEAD}
[bars.thin]
height = 14
{pieces}

[[window]]
key = \"plugin\"
placement = \"docked\"

[window.normal]
size = [100, 60]
title_bar = \"thin\"
{mode}

[[window.normal.element]]
type = \"content\"
edges = [4, 14, \"end-4\", \"end-4\"]
"
        ))
    }

    fn plugin_title(s: &Skin) -> (Element, Title) {
        let e = s.layout.window(WindowKey::Plugin).unwrap().normal.elements[0].clone();
        let Kind::Title(t) = &e.kind else { panic!("the title bar first, under the rest") };
        let t = **t;
        (e, t)
    }

    #[test]
    fn a_shared_title_bar_has_nine_pieces_by_focus_each_as_wide_as_its_picture() {
        let piece = |name: &str, x: i32, w: i32| format!("{name} = {{ normal = {{ file = \"play.svg\", area = [{x}, 0, {w}, 14] }} }}\n");
        let names = ["left", "left_buttons", "left_fill", "title_left", "title_back", "title_right", "right_fill", "right_buttons"];
        let pieces = names.iter().enumerate().map(|(i, n)| piece(n, 2 * i as i32, i as i32 + 1)).collect::<String>()
            + "right = { normal = { file = \"play.svg\", area = [20, 0, 25, 14] }, inactive = { file = \"play.svg\", area = [20, 15, 25, 14] } }";
        let s = barred(&pieces, "").unwrap();
        let (e, t) = plugin_title(&s);
        assert_eq!(e.at.resolve(100, 60), Rect { x: 0, y: 0, w: 100, h: 14 }, "across the window's top, as high as the bar");
        let w = |l: Look| l.normal.map(|p| (p.src.x, p.src.w));
        assert_eq!(
            [t.left, t.left_buttons, t.left_fill, t.title_left, t.back, t.title_right, t.right_fill, t.right_buttons, t.right].map(w),
            [(0, 1), (2, 2), (4, 3), (6, 4), (8, 5), (10, 6), (12, 7), (14, 8), (20, 25)].map(Some)
        );
        assert_eq!(t.right.inactive.map(|p| p.src.y), Some(15));
        assert_eq!(t.left.inactive, None, "an inactive window then shows the normal piece");
        assert_eq!(t.letters, Look::default(), "no picture of the name: the player writes it");
        assert_eq!(t.reach, [0, 0], "no buttons at the corners");
        let lettered = barred(&pieces, "title_letters = { normal = \"play.svg\" }").unwrap();
        assert!(plugin_title(&lettered).1.letters.normal.is_some(), "each window brings its own name");
        let pressed = pieces.replace("left = { normal", "left = { pressed");
        assert!(barred(&pressed, "").is_err(), "a title bar has no pressed look");
    }

    #[test]
    fn bar_buttons_are_placed_from_a_corner_of_the_bar_and_widen_its_button_field() {
        let button = |corner: &str, rect: &str| {
            format!("\n[[window.bar_button]]\ntype = \"button\"\ncorner = \"{corner}\"\nrect = {rect}\nclick = \"close-window\"\n")
        };
        let buttons = [button("right", "[2, 3, 9, 9]"), button("right", "[12, 3, 9, 9]"), button("left", "[1, 2, 6, 10]")].concat();
        let s = barred("", &buttons).unwrap();
        let (_, t) = plugin_title(&s);
        assert_eq!(t.reach, [7, 21], "as far as the farthest button from each end");
        let gapped = buttons
            .replace("rect = [12, 3, 9, 9]", "rect = [12, 3, 9, 9]\ngap = [4, 1]")
            .replace("rect = [1, 2, 6, 10]", "rect = [1, 2, 6, 10]\ngap = 3");
        assert_eq!(plugin_title(&barred("", &gapped).unwrap()).1.reach, [10, 25], "with the gap on the bar's inner side of each");
        assert!(barred("", &gapped.replace("gap = 3", "gap = -3")).is_err());
        let elements = &s.layout.window(WindowKey::Plugin).unwrap().normal.elements;
        assert!(matches!(elements[1].kind, Kind::Content), "the view's own elements before the bar buttons");
        let places: Vec<_> = elements[2..5].iter().map(|e| e.at.resolve(100, 60)).collect();
        assert_eq!(
            places,
            [Rect { x: 89, y: 3, w: 9, h: 9 }, Rect { x: 79, y: 3, w: 9, h: 9 }, Rect { x: 1, y: 2, w: 6, h: 10 }],
            "the right corner's buttons counted from the window's right end, on top of the rest"
        );
        assert!(barred("", &button("right", "[-1, 3, 9, 9]")).is_err(), "no button past the bar's end");
        let edged = button("left", "[1, 2, 6, 10]").replace("rect = [1, 2, 6, 10]", "edges = [1, 2, 7, 12]");
        assert!(barred("", &edged).is_err(), "a bar button has a rect");
        let cornerless = button("left", "[1, 2, 6, 10]").replace("corner = \"left\"\n", "");
        assert!(barred("", &cornerless).err().unwrap().contains("needs a `corner`"));
        let in_view = "\n[[window.normal.element]]\ntype = \"button\"\ncorner = \"left\"\nrect = [1, 2, 6, 10]\nclick = \"close-window\"\n";
        assert!(barred("", in_view).err().unwrap().contains("`[[window.bar_button]]`"), "a corner only for a bar button");
        let loose = "\n[[window.normal.element]]\ntype = \"button\"\nrect = [1, 2, 6, 10]\ngap = 3\nclick = \"close-window\"\n";
        assert!(barred("", loose).err().unwrap().contains("`corner`"), "a gap only beside a corner button");
        let bare = skin(&format!("{HEAD}[[window]]\nkey = \"plugin\"\nnormal.size = [100, 60]\n{}", button("left", "[1, 2, 6, 10]")));
        assert!(bare.err().unwrap().contains("title_bar"), "bar buttons need a bar");
    }

    #[test]
    fn a_shade_view_may_keep_its_height_and_a_slider_may_have_a_thumb_by_third() {
        let thirds = "\n[[shade_bars.slim.element]]\ntype = \"slider\"\nvalue = \"volume\"\nrect = [60, 4, 97, 7]\n\
            thumb_thirds = [{ file = \"play.svg\", area = [0, 0, 3, 7] }, { file = \"play.svg\", area = [3, 0, 3, 7] }, \
            { file = \"play.svg\", area = [6, 0, 3, 7] }]\n";
        let text = shaded_text("").replacen("\n[[window]]", &format!("{thirds}\n[[window]]"), 1);
        let text = text.replacen("size = [275, 14]", "size = [275, 14]\nresize_step = [25, 0]", 1);
        let s = skin(&text).unwrap();
        let shade = s.layout.window(WindowKey::Main).unwrap().shade.clone().unwrap();
        assert_eq!((shade.width, shade.height), (Dim::Free { min: 275, step: 25 }, Dim::Fixed(14)), "a step of 0 keeps that side");
        let Some(Kind::Slider(slider)) = shade.elements.iter().map(|e| &e.kind).find(|k| matches!(k, Kind::Slider(_))) else {
            panic!("the slider")
        };
        assert_eq!(slider.thumb_thirds.map(|t| t.map(|p| p.src.x)), Some([0, 3, 6]));
        assert_eq!(slider.thumb_len, 3, "as long as its thumbs");
        let both = text.replacen("thumb_thirds", "thumb = { normal = \"play.svg\" }\nthumb_thirds", 1);
        assert!(skin(&both).err().unwrap().contains("not both"));
    }

    /// A main window with a title bar and a shade bar, and `extra` added.
    fn shaded_main(extra: &str) -> Result<Skin, String> {
        skin(&shaded_text(extra))
    }

    fn shaded_text(extra: &str) -> String {
        let pic = |x: i32| format!("{{ normal = {{ file = \"play.svg\", area = [{x}, 0, 4, 14] }} }}");
        format!(
            "{HEAD}
[bars.thin]
height = 14

[shade_bars.slim]
height = 14
left = {}
fill = {}
right = {}

[[shade_bars.slim.element]]
type = \"text\"
text = \"short-time\"
edges = [\"center-12\", 4, \"center+13\", 10]

[[window]]
key = \"main\"

[window.normal]
size = [275, 116]
title_bar = \"thin\"

[window.shade]
size = [275, 14]
shade_bar = \"slim\"

[[window.bar_button]]
type = \"toggle\"
corner = \"right\"
rect = [12, 3, 9, 9]
gap = [4, 0]
flag = \"shaded\"
normal = {{ file = \"play.svg\", area = [0, 0, 9, 9] }}
on = {{ file = \"play.svg\", area = [9, 0, 9, 9] }}
click = \"toggle-windowshade\"
{extra}",
            pic(0),
            pic(4),
            pic(8)
        )
    }

    #[test]
    fn a_shaded_window_is_its_shade_bar_with_the_same_bar_buttons() {
        let s = shaded_main("").unwrap();
        let main = s.layout.window(WindowKey::Main).unwrap();
        let shade = main.shade.as_ref().unwrap();
        let Kind::Title(bar) = &shade.elements[0].kind else { panic!("the shade bar first") };
        assert!(!bar.named, "a shade bar has no name in it");
        assert_eq!([bar.left, bar.left_fill, bar.right].map(|l| l.normal.map(|p| p.src.x)), [Some(0), Some(4), Some(8)]);
        assert_eq!(bar.reach, [0, 25], "the window's bar buttons widen its field too");
        assert!(matches!(shade.elements[1].kind, Kind::Text(Text::ShortTime)), "then what the shade bar shows");
        assert_eq!(shade.elements[1].at.resolve(275, 14), Rect { x: 125, y: 4, w: 25, h: 6 });
        let toggles = |m: &Mode| m.elements.iter().filter(|e| matches!(e.kind, Kind::Toggle { flag: Flag::Shaded, .. })).count();
        assert_eq!((toggles(&main.normal), toggles(shade)), (1, 1), "one button on both bars");
        let Kind::Title(title) = &main.normal.elements[0].kind else { panic!("the title bar first") };
        assert!(title.named && title.reach == [0, 25]);
        let fault = |from: &str, to: &str| skin(&shaded_text("").replacen(from, to, 1)).err().unwrap_or_default();
        assert!(fault("shade_bar = \"slim\"", "shade_bar = \"fat\"").contains("unknown shade bar `fat`; it can be one of: slim"));
        assert!(fault("title_bar = \"thin\"", "shade_bar = \"slim\"").contains("`shade_bar` is for `[window.shade]`"));
        assert!(fault("shade_bar = \"slim\"", "title_bar = \"thin\"").contains("`title_bar` is for `[window.normal]`"));
        assert!(fault("text = \"short-time\"", "text = \"short-time\"\ncorner = \"left\"").contains("`[[window.bar_button]]`"));
    }

    #[test]
    fn a_window_names_a_bar_the_skin_has() {
        let wide =
            format!("{HEAD}[bars.thin]\nheight = 14\n[[window]]\nkey = \"main\"\n[window.normal]\nsize = [9, 9]\ntitle_bar = \"wide\"\n");
        assert!(skin(&wide).err().unwrap().contains("unknown bar `wide`; it can be one of: thin"));
        assert!(skin(&format!("{HEAD}[bars.thin]\nheight = 0\n")).is_err(), "a bar has a height");
    }

    #[test]
    fn window_names_are_written_in_a_title_style_or_letters_or_neither() {
        assert_eq!(skin(HEAD).unwrap().title, None, "the playlist's font then");
        let style = skin(&format!("{HEAD}[title]\nsize = 9\ncolor = \"#102030\"\n")).unwrap();
        assert_eq!(style.title, Some(crate::TitleFont::Style(crate::TextStyle { font: None, size: 9, color: 0x102030 })));
        let letters = skin(&format!("{HEAD}[title]\nletters = \"play.svg\"\n")).unwrap();
        assert!(matches!(letters.title, Some(crate::TitleFont::Letters { normal, inactive }) if normal == inactive));
        let by_focus = skin(&format!("{HEAD}[title]\nletters = \"play.svg\"\ninactive_letters = \"dot.svg\"\n")).unwrap();
        assert!(matches!(by_focus.title, Some(crate::TitleFont::Letters { normal, inactive }) if normal != inactive));
        let alone = skin(&format!("{HEAD}[title]\ninactive_letters = \"play.svg\"\n")).err().unwrap();
        assert_eq!(alone, "skin.toml: [title] `inactive_letters` go with `letters`");
        let both = skin(&format!("{HEAD}[title]\nletters = \"play.svg\"\nsize = 9\n")).err().unwrap();
        assert!(both.ends_with("title `letters` bring their own size and colour: no `font`, `size` or `color`"), "{both}");
        let half = skin(&format!("{HEAD}[title]\nsize = 9\n")).err().unwrap();
        assert_eq!(half, "skin.toml: [title] needs `size` and `color`, or `letters`");
    }
}
