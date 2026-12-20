//! Skin layout: the windows a skin shows and the elements inside them,
//! independent of the skin's file format. The player draws and runs any
//! layout the same way; a skin format only has to build one.
//!
//! Terms:
//! - *window*: one top-level window of a skin (main, equalizer, playlist,
//!   media library; or a bar along a screen edge). It has a normal mode and may have a shade
//!   mode, each with its own size and elements.
//! - *element*: a rectangle in a window that draws something and may react
//!   to the mouse: an image, button, toggle, slider, text...
//! - *binding*: what an element shows or changes in the player: a
//!   [`Command`] it runs, a [`Flag`] it shows, a [`Value`] it edits, a
//!   [`Text`] it prints. The player resolves them; the skin only names them.
//! - *anchor*: which window edge an element edge follows when the window
//!   is resized ([`Pos`]).
//! - *paint*: how an element looks in one state ([`Paint`]).
//! - *picture*: where a paint's pixels come from: a classic skin bitmap
//!   or an SVG file of a vector skin ([`Picture`]).

use crate::cursors::CursorKind;
use crate::sprites::{Rect, Sheet};
use popamp_core::config::BarEdge;
use popamp_core::Command;

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub windows: Vec<WindowDef>,
    /// The windows of the skin's own, by number: [`WindowKey::Own`].
    pub own: Vec<OwnWindow>,
}

/// A window a skin has besides the player's.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnWindow {
    pub id: String,
    /// What the player calls it in its menu and on the taskbar.
    pub title: String,
    /// The keys that open and close it.
    pub hotkey: Option<Hotkey>,
}

/// A key with Ctrl or Alt, and maybe Shift: `Ctrl+Alt+Y`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: HotkeyKey,
}

/// The key of a hotkey without its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyKey {
    /// `A` to `Z`.
    Letter(char),
    /// `0` to `9`.
    Digit(u8),
    /// `F1` to `F12`.
    F(u8),
}

impl Hotkey {
    /// Reads `Ctrl+Alt+Y`: modifiers in any order, then the key; Ctrl or
    /// Alt is needed, so the key is never one that types.
    pub fn parse(text: &str) -> Result<Hotkey, String> {
        let bad = || format!("`{text}`: a hotkey is Ctrl or Alt, maybe Shift, and a letter, a digit or F1 to F12, as \"Ctrl+Alt+Y\"");
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let key = parts.pop().ok_or_else(bad)?;
        let mut hotkey = Hotkey { ctrl: false, alt: false, shift: false, key: HotkeyKey::parse(key).ok_or_else(bad)? };
        for part in parts {
            let flag = match part.to_ascii_lowercase().as_str() {
                "ctrl" => &mut hotkey.ctrl,
                "alt" => &mut hotkey.alt,
                "shift" => &mut hotkey.shift,
                _ => return Err(bad()),
            };
            if std::mem::replace(flag, true) {
                return Err(bad());
            }
        }
        if !hotkey.ctrl && !hotkey.alt {
            return Err(bad());
        }
        Ok(hotkey)
    }
}

impl HotkeyKey {
    fn parse(key: &str) -> Option<HotkeyKey> {
        let mut chars = key.chars();
        match (chars.next(), chars.as_str()) {
            (Some(c), "") if c.is_ascii_alphabetic() => Some(HotkeyKey::Letter(c.to_ascii_uppercase())),
            (Some(c), "") if c.is_ascii_digit() => Some(HotkeyKey::Digit(c as u8 - b'0')),
            (Some('F' | 'f'), n) => n.parse().ok().filter(|n| (1..=12).contains(n)).map(HotkeyKey::F),
            _ => None,
        }
    }
}

/// As menus write it: `Ctrl+Alt+Shift+Y`.
impl std::fmt::Display for Hotkey {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                f.write_str(name)?;
            }
        }
        match self.key {
            HotkeyKey::Letter(c) => write!(f, "{c}"),
            HotkeyKey::Digit(d) => write!(f, "{d}"),
            HotkeyKey::F(n) => write!(f, "F{n}"),
        }
    }
}

impl Layout {
    pub fn window(&self, key: WindowKey) -> Option<&WindowDef> {
        self.windows.iter().find(|w| w.key == key)
    }
}

/// Which of the player's windows a skin window is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowKey {
    Main,
    Eq,
    Playlist,
    /// The media library.
    Library,
    /// The frame of every plug-in window, a panel's or a visualizer's;
    /// there may be many such windows, and none of them is in [`ALL`].
    ///
    /// [`ALL`]: WindowKey::ALL
    Plugin,
    /// A window of the skin's own, the n-th of them in the skin; there are
    /// at most [`WindowKey::OWN`].
    Own(u8),
}

impl WindowKey {
    /// The player's own windows, one of each.
    pub const ALL: [WindowKey; 4] = [WindowKey::Main, WindowKey::Eq, WindowKey::Playlist, WindowKey::Library];
    /// Every window a skin describes.
    pub const DESCRIBED: [WindowKey; 5] = [WindowKey::Main, WindowKey::Eq, WindowKey::Playlist, WindowKey::Library, WindowKey::Plugin];

    /// How many windows a skin may have besides the player's.
    pub const OWN: usize = 8;

    /// The key's place in [`WindowKey::ALL`], the skin's own windows
    /// after those, then the plug-in windows' frame.
    pub fn index(self) -> usize {
        match self {
            WindowKey::Main => 0,
            WindowKey::Eq => 1,
            WindowKey::Playlist => 2,
            WindowKey::Library => 3,
            WindowKey::Own(n) => 4 + n as usize,
            WindowKey::Plugin => 4 + WindowKey::OWN,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WindowDef {
    pub key: WindowKey,
    pub placement: Placement,
    pub normal: Mode,
    pub shade: Option<Mode>,
    /// The main window as a bar, in a skin that describes it both ways.
    pub bar: Option<Bar>,
    /// What a press on a spot without an element does.
    pub empty_press: EmptyPress,
    /// What the mouse wheel does over elements that do not use it.
    pub wheel: Wheel,
}

impl WindowDef {
    /// A window that is a plug-in's panel and nothing else, of the panel's
    /// `size`, resizable in `step` when it has one. It docks; it moves
    /// only by the panel's own elements, as nothing else is in it.
    pub fn bare(size: (i32, i32), step: Option<(i32, i32)>) -> WindowDef {
        let dim = |min, step: Option<i32>| step.map_or(Dim::Fixed(min), |step| Dim::Free { min, step });
        let whole = Place { left: Pos::start(0), top: Pos::start(0), right: Pos::end(0), bottom: Pos::end(0) };
        let normal = Mode {
            width: dim(size.0, step.map(|s| s.0)),
            height: dim(size.1, step.map(|s| s.1)),
            cursor: CursorKind::Normal,
            elements: vec![Element::new(whole, Kind::Content)],
            shape: None,
        };
        WindowDef {
            key: WindowKey::Plugin,
            placement: Placement::Docked,
            normal,
            shade: None,
            bar: None,
            empty_press: EmptyPress::Nothing,
            wheel: Wheel::Volume(8),
        }
    }

    pub fn mode(&self, view: View) -> &Mode {
        match (view, &self.shade, &self.bar) {
            (View::Shade, Some(s), _) => s,
            (View::Bar, _, Some(b)) => &b.mode,
            _ => &self.normal,
        }
    }

    /// The view on screen: the bar when the user wants one and the skin
    /// describes it, else the shade mode or the normal one.
    pub fn view(&self, as_bar: bool, shade: bool) -> View {
        match (as_bar && self.bar.is_some(), shade) {
            (true, _) => View::Bar,
            (false, true) => View::Shade,
            (false, false) => View::Normal,
        }
    }

    /// Where the window goes while it shows `view`.
    pub fn placement_in(&self, view: View) -> Placement {
        match (view, &self.bar) {
            (View::Bar, Some(b)) => Placement::Bar(b.edge),
            _ => self.placement,
        }
    }
}

/// Which of a window's looks is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Normal,
    Shade,
    Bar,
}

/// A main window's bar view, beside its normal one.
#[derive(Debug, Clone)]
pub struct Bar {
    /// The screen edge it is at by default.
    pub edge: BarEdge,
    pub mode: Mode,
}

/// Where a window goes on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// Placed by the user; windows that touch it move along with it.
    Free,
    /// Placed by the user; joins the group of the window it touches.
    Docked,
    /// A strip across the screen at this edge, by default; other windows
    /// keep out of it, like a taskbar's. Equalizer and playlist sit
    /// against it.
    Bar(BarEdge),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmptyPress {
    Nothing,
    Move,
    /// Moves the window when the "easy move" option is on.
    MoveIfEasy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wheel {
    /// Changes the volume by this much per step.
    Volume(i32),
    /// Scrolls the window's list.
    ScrollList,
}

/// One look of a window: its size, default cursor and elements. Elements
/// are drawn in order; the mouse goes to the last one under it.
#[derive(Debug, Clone)]
pub struct Mode {
    pub width: Dim,
    pub height: Dim,
    pub cursor: CursorKind,
    pub elements: Vec<Element>,
    /// The visible part of the window; all of it when `None`.
    pub shape: Option<Shape>,
}

impl Mode {
    /// This mode without the strip between its title bar and its media
    /// library, where a skin shows the track playing and a visualizer
    /// (#107): what lies wholly in the strip goes, and what is placed from
    /// the window's top below it moves up by the strip's height, so the
    /// library gets the room. A mode without a title bar or a library
    /// placed from the top stays as it is.
    pub fn without_top_strip(&self) -> Mode {
        let top_of = |e: &Element| (e.at.top.percent == 0).then_some(e.at.top.offset);
        let bottom_of = |e: &Element| (e.at.bottom.percent == 0).then_some(e.at.bottom.offset);
        let title = self.elements.iter().find(|e| matches!(e.kind, Kind::Title(_))).and_then(bottom_of);
        let list = self.elements.iter().find(|e| matches!(e.kind, Kind::Library { .. })).and_then(top_of);
        let (Some(from), Some(to)) = (title, list) else { return self.clone() };
        if to <= from {
            return self.clone();
        }
        let in_strip = |e: &Element| top_of(e).is_some_and(|t| t >= from) && bottom_of(e).is_some_and(|b| b <= to);
        let up = |p: Pos| if p.percent == 0 && p.offset >= to { Pos { offset: p.offset - (to - from), ..p } } else { p };
        let elements = self
            .elements
            .iter()
            .filter(|e| !in_strip(e))
            .map(|e| Element { at: Place { top: up(e.at.top), bottom: up(e.at.bottom), ..e.at }, ..e.clone() })
            .collect();
        Mode { elements, ..self.clone() }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// Classic `region.txt` polygons in skin pixels.
    Polygons(Vec<Vec<(i32, i32)>>),
    /// The opaque part of a picture stretched over the window.
    Picture(Paint),
    /// Where the mode's images are at least half opaque, at any size.
    Pictures,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dim {
    Fixed(i32),
    /// Resizable from `min` in steps of `step`.
    Free {
        min: i32,
        step: i32,
    },
}

impl Dim {
    /// The nearest allowed length to `want`.
    pub fn snap(self, want: i32) -> i32 {
        match self {
            Dim::Fixed(n) => n,
            Dim::Free { min, step } => {
                let steps = ((want - min) as f32 / step.max(1) as f32).round().max(0.0) as i32;
                min + steps * step
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Element {
    pub at: Place,
    pub kind: Kind,
    /// The element is drawn and takes the mouse only while this holds.
    pub show: Cond,
    /// Overrides the mode's cursor over this element.
    pub cursor: Option<CursorKind>,
    pub tip: Option<String>,
    /// Right-click menu; the window's main menu if none.
    pub menu: Option<MenuRef>,
    /// Takes the mouse only where this picture is opaque (a round
    /// button); the whole rectangle if none.
    pub hit: Option<Paint>,
}

impl Element {
    pub fn new(at: Place, kind: Kind) -> Element {
        Element { at, kind, show: Cond::Always, cursor: None, tip: None, menu: None, hit: None }
    }

    pub fn show(mut self, c: Cond) -> Element {
        self.show = c;
        self
    }

    pub fn cursor(mut self, c: CursorKind) -> Element {
        self.cursor = Some(c);
        self
    }

    pub fn tip(mut self, t: &str) -> Element {
        self.tip = Some(t.to_string());
        self
    }

    pub fn menu(mut self, m: MenuRef) -> Element {
        self.menu = Some(m);
        self
    }

    /// Takes part in mouse handling (the rest only draw).
    pub fn interactive(&self) -> bool {
        !matches!(self.kind, Kind::Image { .. } | Kind::Text { .. } | Kind::Clock { .. } | Kind::Vis | Kind::EqGraph(_))
    }
}

/// An element's rectangle, with each edge anchored to a window edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub left: Pos,
    pub top: Pos,
    pub right: Pos,
    pub bottom: Pos,
}

/// A coordinate: a share of the window's width or height, in percent,
/// and an offset from there in pixels. Its start is 0%, its middle 50%,
/// its end 100%.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pos {
    pub percent: i32,
    pub offset: i32,
}

impl Pos {
    pub const fn start(offset: i32) -> Pos {
        Pos { percent: 0, offset }
    }

    pub const fn center(offset: i32) -> Pos {
        Pos { percent: 50, offset }
    }

    pub const fn end(offset: i32) -> Pos {
        Pos { percent: 100, offset }
    }

    pub fn resolve(self, len: i32) -> i32 {
        len * self.percent / 100 + self.offset
    }
}

impl Place {
    /// A rectangle that keeps its place when the window is resized.
    pub const fn fixed(x: i32, y: i32, w: i32, h: i32) -> Place {
        Place { left: Pos::start(x), top: Pos::start(y), right: Pos::start(x + w), bottom: Pos::start(y + h) }
    }

    pub fn resolve(&self, w: i32, h: i32) -> Rect {
        let (x0, y0) = (self.left.resolve(w), self.top.resolve(h));
        Rect { x: x0, y: y0, w: self.right.resolve(w) - x0, h: self.bottom.resolve(h) - y0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Picture {
    Sheet(Sheet),
    /// A vector skin's SVG file, by its place in the skin's list.
    Svg(u16),
}

/// Area `src` of a picture, drawn at the element's top-left corner plus
/// `(dx, dy)`. For an SVG, `src` is in the SVG's own units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paint {
    pub picture: Picture,
    pub src: Rect,
    pub dx: i32,
    pub dy: i32,
}

impl Paint {
    pub const fn new(sheet: Sheet, src: Rect) -> Paint {
        Paint { picture: Picture::Sheet(sheet), src, dx: 0, dy: 0 }
    }

    pub const fn offset(self, dx: i32, dy: i32) -> Paint {
        Paint { dx, dy, ..self }
    }
}

/// The pictures of the equalizer's curve: its ground, a column whose
/// pixels colour the curve at each height from the top, and the line
/// across it where the preamp is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Graph {
    pub ground: Paint,
    pub line: Paint,
    pub preamp: Paint,
}

impl Graph {
    /// Where a classic skin has them, in its `eqmain` sheet.
    pub const CLASSIC: Graph = Graph {
        ground: Paint::new(Sheet::EqMain, crate::sprites::eq::GRAPH_BG),
        line: Paint::new(Sheet::EqMain, crate::sprites::eq::GRAPH_COLORS),
        preamp: Paint::new(Sheet::EqMain, crate::sprites::eq::PREAMP_LINE),
    };
}

/// An element's paints by state; a missing paint draws nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub normal: Option<Paint>,
    pub pressed: Option<Paint>,
    pub on: Option<Paint>,
    pub on_pressed: Option<Paint>,
    /// Used instead of `normal` while the window is not focused.
    pub inactive: Option<Paint>,
}

impl Look {
    pub fn plain(p: Paint) -> Look {
        Look { normal: Some(p), ..Look::default() }
    }

    pub fn button(normal: Paint, pressed: Paint) -> Look {
        Look { normal: Some(normal), pressed: Some(pressed), ..Look::default() }
    }

    pub fn toggle(off: Paint, off_pressed: Paint, on: Paint, on_pressed: Paint) -> Look {
        Look { normal: Some(off), pressed: Some(off_pressed), on: Some(on), on_pressed: Some(on_pressed), inactive: None }
    }

    pub fn focus(active: Paint, inactive: Paint) -> Look {
        Look { normal: Some(active), inactive: Some(inactive), ..Look::default() }
    }

    pub fn pick(&self, on: bool, pressed: bool, active: bool) -> Option<Paint> {
        match (on, pressed) {
            (true, true) => self.on_pressed.or(self.on),
            (true, false) => self.on,
            (false, true) => self.pressed.or(self.normal),
            (false, false) if !active => self.inactive.or(self.normal),
            (false, false) => self.normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    Once,
    /// Repeats the paint across the element, clipped to it.
    Tile,
}

/// Where a text sits across its element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone)]
pub enum Kind {
    /// Decoration; `lit` switches to the `on` paint.
    Image {
        look: Look,
        fill: Fill,
        lit: Option<Flag>,
    },
    /// Moves the window; a double click runs `double`.
    Drag {
        double: Option<Command>,
    },
    Button {
        look: Look,
        action: Action,
    },
    /// A button that shows `flag` as its on state.
    Toggle {
        look: Look,
        flag: Flag,
        action: Action,
    },
    Slider(Slider),
    /// Text in the skin's bitmap font, clipped to the element.
    Text(Text),
    /// The song title, scrolling and draggable, drawn in `area` (relative
    /// to the element), or in all of it at any size.
    Marquee {
        area: Option<Rect>,
        double: Option<Command>,
    },
    /// The big `m:ss` play time in the skin's digits; `align` places a
    /// font's time across the element (the classic digits have fixed places).
    Clock {
        align: Align,
        /// The font's height here, where it is not the skin's `[clock]` size.
        font_size: Option<i32>,
    },
    Vis,
    /// The equalizer curve.
    EqGraph(Graph),
    /// The playlist's track list.
    List,
    /// The media library: its views, search field, panes, track table
    /// and buttons, which the player lays out and draws in the playlist's
    /// colours. Each of its lists has a scroll bar as wide as `thumb`,
    /// whose picture is the bar's thumb; without one the player draws a
    /// narrow bar of its own.
    Library {
        thumb: Look,
    },
    /// The vertical scroll bar of the playlist's list.
    ListScroll {
        thumb: Look,
    },
    /// A button that opens a strip of picture buttons stacked upward from
    /// its own top-left corner; `bar` is drawn beside them.
    Popup {
        items: Vec<PopupItem>,
        bar: Option<Paint>,
        /// The column starts above the button instead of covering it.
        above: bool,
    },
    /// Resizes the window.
    Resize,
    /// Where a plug-in window shows its panel or its visualizer.
    Content,
    /// The window's title bar with its name in the middle.
    Title(Box<Title>),
}

/// A window's title bar in nine pieces, left to right, each with an
/// inactive look; every piece is as wide as its picture. The corners
/// sit at the bar's ends and the title in its middle, between its two
/// edges; the fills are repeated across the rest. Where the buttons at a
/// corner reach past it, that end's button field is repeated under them.
/// The title is `letters`, a picture of the name, or else the name written
/// in the skin's title font, with `back` repeated under it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Title {
    pub left: Look,
    pub left_buttons: Look,
    pub left_fill: Look,
    pub title_left: Look,
    pub back: Look,
    pub title_right: Look,
    pub right_fill: Look,
    pub right_buttons: Look,
    pub right: Look,
    pub letters: Look,
    /// How far from the bar's left and right ends its buttons reach.
    pub reach: [i32; 2],
    /// Whether the bar has the window's name in its middle; a shade bar
    /// has none, and its left fill runs on up to its right buttons.
    pub named: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopupItem {
    /// `normal`, and `pressed` while the mouse is over it.
    pub look: Look,
    pub action: Action,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Runs on release over the element; Shift and Ctrl pick alternatives.
    Click { plain: Command, shift: Option<Command>, ctrl: Option<Command> },
    /// Runs as soon as the button goes down.
    Press(Command),
    /// Opens a menu as soon as the button goes down.
    MenuOnPress(MenuRef),
    /// Opens a menu on release over the element.
    MenuOnRelease(MenuRef),
    /// Opens the window, or closes it while it is open.
    ToggleWindow(WindowKey),
    /// Only shows the pressed look.
    Nothing,
}

impl Action {
    pub const fn click(c: Command) -> Action {
        Action::Click { plain: c, shift: None, ctrl: None }
    }
}

#[derive(Debug, Clone)]
pub struct Slider {
    pub value: Value,
    pub vertical: bool,
    /// Background that changes with the value.
    pub track: Option<Frames>,
    pub thumb: Look,
    /// Thumb length along the slider, also when the skin has no thumb.
    pub thumb_len: i32,
    /// Changes the value while dragging; otherwise only on release.
    pub live: bool,
    /// Value a double click sets.
    pub reset: Option<i64>,
    /// Value change per wheel step; 0 leaves the wheel to the window.
    pub wheel: i64,
    /// Values this close to the middle of the range snap to it.
    pub detent: i64,
    /// A thumb that looks different in the lower, middle and upper third
    /// of the range (the equalizer's windowshade sliders); replaces `thumb`.
    pub thumb_thirds: Option<[Paint; 3]>,
}

/// A grid of background pictures, one per step of the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frames {
    pub picture: Picture,
    pub first: Rect,
    pub step: (i32, i32),
    pub count: i32,
    pub per_row: i32,
    pub map: FrameMap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameMap {
    /// First frame at the minimum.
    Rising,
    /// First frame at the maximum.
    Falling,
    /// First frame in the middle, last at either end.
    FromMiddle,
}

impl Frames {
    /// The frame for `v` in `min..=max`, rounded to the nearest.
    pub fn frame(&self, v: i64, min: i64, max: i64) -> Rect {
        let (n, d) = match self.map {
            FrameMap::Rising => (v - min, max - min),
            FrameMap::Falling => (max - v, max - min),
            FrameMap::FromMiddle => ((2 * v - min - max).abs(), max - min),
        };
        let d = d.max(1);
        let last = (self.count - 1).max(0) as i64;
        let k = ((n.clamp(0, d) * last + d / 2) / d) as i32;
        let per_row = self.per_row.max(1);
        Rect {
            x: self.first.x + (k % per_row) * self.step.0,
            y: self.first.y + (k / per_row) * self.step.1,
            w: self.first.w,
            h: self.first.h,
        }
    }
}

/// When an element is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cond {
    Always,
    If(Flag),
    Unless(Flag),
    /// The window is at least this wide.
    MinWidth(i32),
}

/// A yes/no state of the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Flag {
    Playing,
    Paused,
    Stopped,
    /// Playing or paused a track of known length.
    Seekable,
    /// Playing or paused, with two or more channels.
    Stereo,
    /// Playing or paused, with one channel.
    Mono,
    Shuffle,
    Repeat,
    EqWindow,
    PlaylistWindow,
    LibraryWindow,
    AlwaysOnTop,
    DoubleSize,
    EqOn,
    EqAutoload,
    /// The window the element is in shows its shade view.
    Shaded,
    /// The window is open.
    WindowOpen(WindowKey),
}

/// A number the player shows and lets the user change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Value {
    Volume,
    Balance,
    /// Play position.
    Position,
    Preamp,
    EqBand(u8),
}

/// A text the player shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Text {
    Kbps,
    Khz,
    /// `m:ss` for the shaded main window.
    ShortTime,
    Title,
    /// Selected and total length of the playlist.
    PlaylistTime,
    /// Play time for the playlist's corner.
    PlaylistClock,
    /// The media library's name, for a title bar without one.
    LibraryTitle,
    /// How many tracks the media library shows, or how its scan goes.
    LibraryStatus,
    /// The name of a plug-in window: its panel's title or its visualizer's.
    WindowTitle,
}

/// A menu the player builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuRef {
    Main,
    Options,
    Vis,
    EqPresets,
    PlaylistRow,
    PlaylistMisc,
    PlaylistSort,
    PlaylistRemoveMisc,
    /// What can be done with the media library and the tracks picked in it.
    Library,
    Previous,
    Play,
    Pause,
    Stop,
    Next,
    Eject,
    Seek,
    Repeat,
    Shuffle,
    Time,
    SongTitle,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hotkey_reads_and_writes_as_menus_show_it() {
        let read = |t: &str| Hotkey::parse(t).map(|h| h.to_string());
        assert_eq!(read("Ctrl+Alt+Y"), Ok("Ctrl+Alt+Y".into()));
        assert_eq!(read("shift + alt + f5"), Ok("Alt+Shift+F5".into()), "any order and case");
        assert_eq!(read("Ctrl+7"), Ok("Ctrl+7".into()));
        for bad in ["Y", "Shift+Y", "Ctrl+Ctrl+Y", "Ctrl+", "Ctrl+F13", "Ctrl+YY", "Meta+Y", "Ctrl+Alt"] {
            assert!(read(bad).unwrap_err().contains("a hotkey is Ctrl or Alt"), "{bad}");
        }
    }

    #[test]
    fn places_follow_their_anchors() {
        let p = Place { left: Pos::start(12), top: Pos::start(20), right: Pos::end(-20), bottom: Pos::end(-38) };
        assert_eq!(p.resolve(275, 232), Rect { x: 12, y: 20, w: 243, h: 174 });
        assert_eq!(p.resolve(450, 116), Rect { x: 12, y: 20, w: 418, h: 58 });
        let title = Place { left: Pos::center(-50), top: Pos::start(0), right: Pos::center(50), bottom: Pos::start(20) };
        assert_eq!(title.resolve(275, 116).x, (275 - 100) / 2);
        assert_eq!(Place::fixed(3, 4, 5, 6).resolve(999, 999), Rect { x: 3, y: 4, w: 5, h: 6 });
    }

    #[test]
    fn a_library_without_its_top_strip_gives_the_room_to_its_list() {
        let title = Place { left: Pos::start(0), top: Pos::start(0), right: Pos::end(0), bottom: Pos::start(14) };
        let drag = Place { left: Pos::start(0), top: Pos::start(0), right: Pos::end(-22), bottom: Pos::start(16) };
        let list = Place { left: Pos::start(12), top: Pos::start(63), right: Pos::end(-7), bottom: Pos::end(-38) };
        let side = Place { left: Pos::start(0), top: Pos::start(63), right: Pos::start(12), bottom: Pos::end(-38) };
        let resize = Place { left: Pos::end(-20), top: Pos::end(-20), right: Pos::end(0), bottom: Pos::end(0) };
        let mode = Mode {
            width: Dim::Free { min: 400, step: 25 },
            height: Dim::Free { min: 232, step: 29 },
            cursor: CursorKind::Normal,
            elements: vec![
                Element::new(title, Kind::Title(Box::default())),
                Element::new(drag, Kind::Resize),
                Element::new(Place::fixed(0, 14, 220, 49), Kind::Vis),
                Element::new(Place::fixed(21, 20, 63, 13), Kind::Resize),
                Element::new(list, Kind::Library { thumb: Look::default() }),
                Element::new(side, Kind::Resize),
                Element::new(resize, Kind::Resize),
            ],
            shape: None,
        };
        let places = |m: &Mode| m.elements.iter().map(|e| e.at).collect::<Vec<_>>();
        let up = |p: Place| Place { top: Pos::start(14), ..p };
        assert_eq!(places(&mode.without_top_strip()), [title, drag, up(list), up(side), resize]);

        let no_list = Mode { elements: mode.elements[..4].to_vec(), ..mode.clone() };
        assert_eq!(places(&no_list.without_top_strip()), places(&no_list), "no list, so no strip above it");
    }

    #[test]
    fn free_dimensions_snap_to_steps() {
        let d = Dim::Free { min: 275, step: 25 };
        assert_eq!(d.snap(100), 275);
        assert_eq!(d.snap(287), 275);
        assert_eq!(d.snap(288), 300);
        assert_eq!(Dim::Fixed(14).snap(500), 14);
    }

    fn p(x: i32) -> Paint {
        Paint::new(Sheet::Main, Rect { x, y: 0, w: 1, h: 1 })
    }

    #[test]
    fn looks_fall_back_sensibly() {
        let t = Look::toggle(p(0), p(1), p(2), p(3));
        assert_eq!(
            [t.pick(false, false, true), t.pick(false, true, true), t.pick(true, false, true), t.pick(true, true, true)],
            [Some(p(0)), Some(p(1)), Some(p(2)), Some(p(3))]
        );
        let title = Look::focus(p(0), p(1));
        assert_eq!(title.pick(false, false, false), Some(p(1)));
        assert_eq!(title.pick(false, true, false), Some(p(0)), "pressed shows the normal paint");
        let overlay = Look { pressed: Some(p(5)), ..Look::default() };
        assert_eq!(overlay.pick(false, false, true), None);
        assert_eq!(overlay.pick(false, true, true), Some(p(5)));
        let b = Look::button(p(0), p(1));
        assert_eq!(b.pick(false, false, false), Some(p(0)), "no inactive paint: normal");
    }

    fn frames(map: FrameMap) -> Frames {
        Frames {
            picture: Picture::Sheet(Sheet::Volume),
            first: Rect { x: 0, y: 0, w: 68, h: 13 },
            step: (0, 15),
            count: 28,
            per_row: 1,
            map,
        }
    }

    #[test]
    fn frames_follow_the_value() {
        // The classic formulas: volume (v*27+127)/255, balance (|b|*27+63)/127,
        // equalizer ((63-v)*27+31)/63.
        for v in 0..=255 {
            assert_eq!(frames(FrameMap::Rising).frame(v, 0, 255).y, (v as i32 * 27 + 127) / 255 * 15);
        }
        for b in -127..=127i64 {
            assert_eq!(frames(FrameMap::FromMiddle).frame(b, -127, 127).y, (b.abs() as i32 * 27 + 63) / 127 * 15, "{b}");
        }
        let eq = Frames { first: Rect { x: 13, y: 164, w: 14, h: 63 }, step: (15, 65), per_row: 14, ..frames(FrameMap::Falling) };
        for v in 0..=63 {
            let k = ((63 - v as i32) * 27 + 31) / 63;
            let want = (13 + (k % 14) * 15, 164 + (k / 14) * 65);
            let got = eq.frame(v, 0, 63);
            assert_eq!((got.x, got.y), want, "{v}");
        }
    }
}
