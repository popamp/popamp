//! The media library window's content, laid out as Winamp's: the views on
//! the left; on the right a search field, the artists and the albums side
//! by side, and the track table under them. Picking an
//! artist narrows the albums and the table, picking an album narrows the
//! table further. A skin gives the window's frame and the rectangle for
//! all this; the player lays it out there and draws it in the playlist's
//! font and colours, so it fits any skin.
//!
//! Terms:
//! - *view*: a row of the left list: all music, a smart playlist, or one
//!   folder of the library.
//! - *pane*: the list of artists or the list of albums; its first row is
//!   all of them.
//! - *shown*: the tracks in the table, after view, panes and search.
//! - *picked*: the selected tracks, or all the shown ones when none is.
//! - *albums view*: the row under all music; a grid of the albums
//!   (`crate::albums`) stands in for the panes and the table, and the
//!   shown tracks are the picked album's, or all the albums' when none is.

use crate::albums::{Album, Covers, Grid};
use crate::canvas::Canvas;
use crate::dialogs::DialogKind;
use crate::font::Font;
use crate::model::{AddMode, AppEvent, Model, Source, UiReq};
use crate::panels::PanelKind;
use crate::widgets::{bytes, Key};
use popamp_audio::source::{Context, Sources};
use popamp_audio::PlayState;
use popamp_core::library::{is_under, Filter, Group, GroupRow, Library, Sort, Track};
use popamp_core::plain::{self, PlainList};
use popamp_core::playlist::Entry;
use popamp_core::replaygain::Stamp;
use popamp_core::smart::{Field, Op, Rule, SmartList, Test};
use popamp_core::stats::Rating;
use popamp_core::text::{escape_field, format_duration_ms, unescape_field};
use popamp_core::Command;
use popamp_skin::bitmap::mix;
use popamp_skin::Bitmap;
use popamp_skin::{PlColors, Rect};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) mod catalog_covers;
mod catalogs;
#[cfg(feature = "plugins")]
pub use catalogs::WHOLE;

/// The spinner's clock.
static SPINNER_START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
pub use catalogs::Browsed;
use catalogs::Catalog;

/// What a row of the views tree shows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum View {
    All,
    /// The albums as a grid of covers.
    Albums,
    /// A node holding the rows of one kind: a branch. It is no view.
    Branch(Branch),
    /// A smart playlist, by its place in the lists; in its own order and
    /// without the panes.
    Smart(usize),
    /// A playlist of tracks put there by hand, by its place in the lists;
    /// in its own order and without the panes.
    Plain(usize),
    /// A folder of the library, or a folder somewhere in one.
    Folder(String),
    /// A folder of a catalog: its id, and the folder's node, empty for
    /// its top, the catalog's root row.
    Catalog(String, String),
}

/// The branches of the views tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Branch {
    Playlists,
    Smart,
    Folders,
}

impl Branch {
    const ALL: [Branch; 3] = [Branch::Playlists, Branch::Smart, Branch::Folders];

    /// Its name in the settings.
    fn key(self) -> &'static str {
        match self {
            Branch::Playlists => "playlists",
            Branch::Smart => "smart",
            Branch::Folders => "folders",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Branch::Playlists => tr!("library.playlists"),
            Branch::Smart => tr!("library.smartPlaylists"),
            Branch::Folders => tr!("library.folders"),
        }
    }
}

/// A row of the views tree: what it shows, how deep it is, and whether
/// it is open, for a node with rows under it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    view: View,
    depth: u8,
    fold: Option<bool>,
}

/// A node of the views tree that opens: a branch, or a folder.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Node {
    Branch(Branch),
    Folder(String),
    Catalog(String, String),
}

impl Node {
    fn of(view: &View) -> Option<Node> {
        match view {
            View::Branch(b) => Some(Node::Branch(*b)),
            View::Folder(f) => Some(Node::Folder(f.clone())),
            View::Catalog(id, node) => Some(Node::Catalog(id.clone(), node.clone())),
            _ => None,
        }
    }
}

/// The lists of the window, in the order Tab goes through them; also
/// where each keeps its scroll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum List {
    Views,
    Artists,
    Albums,
    Tracks,
}

const LISTS: [List; 4] = [List::Views, List::Artists, List::Albums, List::Tracks];

/// Whose menu the right button opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Menu {
    /// The playlists' and the folders', over the views.
    Lists,
    /// The picked tracks'.
    Tracks,
    /// Which columns the table shows, over its header.
    Columns,
}

/// How near a border between two columns of the header a press takes
/// hold of it.
const BORDER_SLACK: i32 = 2;

/// A column of the track table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Artist,
    Title,
    Album,
    Time,
    Genre,
    Year,
    Rating,
    Number,
    File,
    Comment,
    Bitrate,
    Plays,
    LastPlayed,
    Added,
    AlbumArtist,
    Disc,
    Composer,
    OriginalDate,
    Bpm,
    Label,
    Grouping,
    MusicBrainz,
    Codec,
    SampleRate,
    Channels,
    BitDepth,
    TrackGain,
    AlbumGain,
    Size,
    Modified,
    Published,
    Popularity,
    Description,
    Country,
    Language,
    Homepage,
}

/// How a column shows its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Show {
    Text,
    /// A number of bytes, as `4.2 MB`.
    Bytes,
    /// Seconds since 1970, as a date.
    Date,
}

/// Where the menu of columns lists a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shelf {
    /// In the menu itself.
    Main,
    Tags,
    File,
    Internet,
}

impl Shelf {
    const SUBMENUS: [Shelf; 3] = [Shelf::Tags, Shelf::File, Shelf::Internet];

    fn label(self) -> &'static str {
        match self {
            Shelf::Main => "",
            Shelf::Tags => tr!("library.column.moreTags"),
            Shelf::File => tr!("library.column.fileAndSound"),
            Shelf::Internet => tr!("library.column.internet"),
        }
    }
}

/// What sets a column apart.
struct About {
    /// Its name in the settings.
    key: &'static str,
    /// Its name over the table and in the menu of columns.
    header: &'static str,
    menu: &'static str,
    sort: Sort,
    /// Numbers sit at the right of their cell.
    right: bool,
    /// How wide it starts, in tenths of the text height.
    width: u16,
    /// How long it stays in a table too narrow for all: the lowest goes
    /// first.
    keep: u8,
    /// The menu command that shows or hides it.
    toggle: Command,
    /// The key of the track's record it shows, see `Track::field`; none
    /// for a column with its own way.
    tag: Option<&'static str>,
    show: Show,
    shelf: Shelf,
}

const fn about(key: &'static str, header: &'static str, menu: &'static str, sort: Sort, right: bool) -> About {
    About {
        key,
        header,
        menu,
        sort,
        right,
        width: 60,
        keep: 0,
        toggle: Command::LibraryColumnsReset,
        tag: None,
        show: Show::Text,
        shelf: Shelf::Main,
    }
}

/// A column showing the value of `key`, sorted by it; its name in the
/// settings is the key too.
const fn tag(key: &'static str, name: &'static str, right: bool, width: u16, toggle: Command, show: Show, shelf: Shelf) -> About {
    About { width, toggle, tag: Some(key), show, shelf, ..about(key, name, name, Sort::Tag(key), right) }
}

/// By `Column`, in its order.
const ABOUT: [About; 36] = [
    About {
        width: 70,
        keep: 8,
        toggle: Command::LibraryColumnArtist,
        ..about("artist", tr_const!("library.column.artist"), tr_const!("library.column.artist"), Sort::Artist, false)
    },
    About {
        width: 90,
        keep: 9,
        toggle: Command::LibraryColumnTitle,
        ..about("title", tr_const!("library.column.title"), tr_const!("library.column.title"), Sort::Title, false)
    },
    About {
        width: 70,
        keep: 5,
        toggle: Command::LibraryColumnAlbum,
        ..about("album", tr_const!("library.column.album"), tr_const!("library.column.album"), Sort::Album, false)
    },
    About {
        width: 40,
        keep: 7,
        toggle: Command::LibraryColumnTime,
        ..about("time", tr_const!("library.column.time"), tr_const!("library.column.time"), Sort::Length, true)
    },
    About {
        width: 60,
        keep: 1,
        toggle: Command::LibraryColumnGenre,
        tag: Some("genre"),
        ..about("genre", tr_const!("library.column.genre"), tr_const!("library.column.genre"), Sort::Tag("genre"), false)
    },
    About {
        width: 40,
        keep: 3,
        toggle: Command::LibraryColumnYear,
        tag: Some("date"),
        ..about("year", tr_const!("library.column.year"), tr_const!("library.column.year"), Sort::Tag("date"), true)
    },
    About {
        width: 60,
        keep: 2,
        toggle: Command::LibraryColumnRating,
        ..about("rating", tr_const!("library.column.rating"), tr_const!("library.column.rating"), Sort::Rating, false)
    },
    About {
        width: 30,
        keep: 4,
        toggle: Command::LibraryColumnNumber,
        ..about("track", "#", tr_const!("library.column.trackNumber"), Sort::Number, true)
    },
    About {
        width: 100,
        keep: 1,
        toggle: Command::LibraryColumnFile,
        ..about("file", tr_const!("library.column.fileName"), tr_const!("library.column.fileName"), Sort::File, false)
    },
    About {
        width: 90,
        toggle: Command::LibraryColumnComment,
        tag: Some("comment"),
        ..about("comment", tr_const!("library.column.comment"), tr_const!("library.column.comment"), Sort::Tag("comment"), false)
    },
    About {
        width: 50,
        toggle: Command::LibraryColumnBitrate,
        ..about("bitrate", tr_const!("library.column.kbps"), tr_const!("library.column.bitRate"), Sort::Bitrate, true)
    },
    About {
        width: 40,
        toggle: Command::LibraryColumnPlays,
        ..about("plays", tr_const!("library.column.plays"), tr_const!("library.column.plays"), Sort::Plays, true)
    },
    About {
        width: 80,
        toggle: Command::LibraryColumnLastPlayed,
        ..about("played", tr_const!("library.column.lastPlayed"), tr_const!("library.column.lastPlayed"), Sort::LastPlayed, false)
    },
    About {
        width: 80,
        toggle: Command::LibraryColumnAdded,
        ..about("added", tr_const!("library.column.added"), tr_const!("library.column.added"), Sort::Added, false)
    },
    tag("albumartist", tr_const!("library.column.albumArtist"), false, 70, Command::LibraryColumnAlbumArtist, Show::Text, Shelf::Tags),
    tag("discnumber", tr_const!("library.column.disc"), true, 30, Command::LibraryColumnDisc, Show::Text, Shelf::Tags),
    tag("composer", tr_const!("library.column.composer"), false, 70, Command::LibraryColumnComposer, Show::Text, Shelf::Tags),
    tag("originaldate", tr_const!("library.column.originalDate"), true, 50, Command::LibraryColumnOriginalDate, Show::Text, Shelf::Tags),
    tag("bpm", tr_const!("library.column.bpm"), true, 30, Command::LibraryColumnBpm, Show::Text, Shelf::Tags),
    tag("label", tr_const!("library.column.label"), false, 70, Command::LibraryColumnLabel, Show::Text, Shelf::Tags),
    tag("grouping", tr_const!("library.column.grouping"), false, 70, Command::LibraryColumnGrouping, Show::Text, Shelf::Tags),
    tag(
        "musicbrainz_trackid",
        tr_const!("library.column.musicBrainz"),
        false,
        100,
        Command::LibraryColumnMusicBrainz,
        Show::Text,
        Shelf::Tags,
    ),
    tag("codec", tr_const!("library.column.codec"), false, 50, Command::LibraryColumnCodec, Show::Text, Shelf::File),
    tag("samplerate", tr_const!("library.column.sampleRate"), true, 50, Command::LibraryColumnSampleRate, Show::Text, Shelf::File),
    tag("channels", tr_const!("library.column.channels"), true, 40, Command::LibraryColumnChannels, Show::Text, Shelf::File),
    tag("bitspersample", tr_const!("library.column.bitDepth"), true, 40, Command::LibraryColumnBitDepth, Show::Text, Shelf::File),
    tag("replaygain_track_gain", tr_const!("library.column.trackGain"), true, 50, Command::LibraryColumnTrackGain, Show::Text, Shelf::File),
    tag("replaygain_album_gain", tr_const!("library.column.albumGain"), true, 50, Command::LibraryColumnAlbumGain, Show::Text, Shelf::File),
    tag("filesize", tr_const!("library.column.size"), true, 50, Command::LibraryColumnSize, Show::Bytes, Shelf::File),
    tag("modified", tr_const!("library.column.modified"), false, 80, Command::LibraryColumnModified, Show::Date, Shelf::File),
    tag("published", tr_const!("library.column.published"), false, 80, Command::LibraryColumnPublished, Show::Text, Shelf::Internet),
    tag("popularity", tr_const!("library.column.popularity"), true, 50, Command::LibraryColumnPopularity, Show::Text, Shelf::Internet),
    tag("description", tr_const!("library.column.description"), false, 100, Command::LibraryColumnDescription, Show::Text, Shelf::Internet),
    tag("country", tr_const!("library.column.country"), false, 50, Command::LibraryColumnCountry, Show::Text, Shelf::Internet),
    tag("language", tr_const!("library.column.language"), false, 50, Command::LibraryColumnLanguage, Show::Text, Shelf::Internet),
    tag("homepage", tr_const!("library.column.homepage"), false, 100, Command::LibraryColumnHomepage, Show::Text, Shelf::Internet),
];

impl Column {
    const ALL: [Column; 36] = [
        Column::Artist,
        Column::Title,
        Column::Album,
        Column::Time,
        Column::Genre,
        Column::Year,
        Column::Rating,
        Column::Number,
        Column::File,
        Column::Comment,
        Column::Bitrate,
        Column::Plays,
        Column::LastPlayed,
        Column::Added,
        Column::AlbumArtist,
        Column::Disc,
        Column::Composer,
        Column::OriginalDate,
        Column::Bpm,
        Column::Label,
        Column::Grouping,
        Column::MusicBrainz,
        Column::Codec,
        Column::SampleRate,
        Column::Channels,
        Column::BitDepth,
        Column::TrackGain,
        Column::AlbumGain,
        Column::Size,
        Column::Modified,
        Column::Published,
        Column::Popularity,
        Column::Description,
        Column::Country,
        Column::Language,
        Column::Homepage,
    ];

    fn about(self) -> &'static About {
        &ABOUT[self as usize]
    }

    fn label(self) -> &'static str {
        crate::i18n::tr(self.about().header)
    }

    fn sort(self) -> Sort {
        self.about().sort
    }

    fn right(self) -> bool {
        self.about().right
    }

    /// The column a menu command shows or hides.
    fn toggled_by(c: Command) -> Option<Column> {
        Column::ALL.into_iter().find(|col| col.about().toggle == c)
    }
}

/// How wide a column is: a share of what the fixed ones leave, or a
/// number of times the text height.
#[derive(Debug, Clone, Copy)]
enum Width {
    Share(i32),
    Px(i32),
}

/// The track table's columns as the user set them: which show, left to
/// right, each with its width in tenths of the text height. Never empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Columns(Vec<(Column, u16)>);

/// The columns a new library has.
const FIRST: [Column; 7] = [Column::Artist, Column::Title, Column::Album, Column::Time, Column::Genre, Column::Year, Column::Rating];

impl Default for Columns {
    fn default() -> Self {
        Columns(FIRST.iter().map(|&c| (c, c.about().width)).collect())
    }
}

impl Columns {
    /// The columns of the setting `artist:70,title:90`; a column it does
    /// not name, names twice or gives no width keeps out. None that is
    /// good is the first columns.
    pub fn parse(text: &str) -> Columns {
        let mut cols: Vec<(Column, u16)> = Vec::new();
        for (key, width) in text.split(',').filter_map(|part| part.trim().split_once(':')) {
            let col = Column::ALL.into_iter().find(|c| c.about().key == key.trim());
            if let (Some(col), Ok(w @ 1..)) = (col, width.trim().parse::<u16>()) {
                if !cols.iter().any(|c| c.0 == col) {
                    cols.push((col, w));
                }
            }
        }
        if cols.is_empty() {
            Columns::default()
        } else {
            Columns(cols)
        }
    }

    /// The columns named by `keys` (see [`popamp_core::catalog::COLUMNS`]),
    /// at their usual widths; none names the title and the time.
    #[cfg(feature = "plugins")]
    pub fn of_keys(keys: &[String]) -> Columns {
        let named = keys.iter().filter_map(|k| Column::ALL.into_iter().find(|c| c.about().key == k));
        let cols: Vec<(Column, u16)> = named.map(|c| (c, c.about().width)).collect();
        match cols.is_empty() {
            true => Columns([Column::Title, Column::Time].map(|c| (c, c.about().width)).to_vec()),
            false => Columns(cols),
        }
    }

    pub fn to_setting(&self) -> String {
        self.0.iter().map(|(c, w)| format!("{}:{w}", c.about().key)).collect::<Vec<_>>().join(",")
    }

    fn has(&self, col: Column) -> bool {
        self.0.iter().any(|c| c.0 == col)
    }

    /// Hides a shown column, the last one aside; shows a hidden one at the
    /// right.
    fn toggle(&mut self, col: Column) {
        match self.0.iter().position(|c| c.0 == col) {
            Some(i) if self.0.len() > 1 => _ = self.0.remove(i),
            Some(_) => {}
            None => self.0.push((col, col.about().width)),
        }
    }

    /// The columns across `rows`, edge to edge, each as wide as its share
    /// of the widths. A table too narrow for all of them at their widths
    /// leaves out the ones least kept, rightmost first.
    fn lay(&self, rows: Rect, px: i32) -> Vec<(Column, i32, i32)> {
        let mut kept = self.0.clone();
        while kept.len() > 1 && kept.iter().map(|c| c.1 as i32).sum::<i32>() * px > rows.w * 10 {
            let least = (0..kept.len()).rev().min_by_key(|&i| kept[i].0.about().keep).unwrap_or(0);
            kept.remove(least);
        }
        let shares: Vec<(Column, Width)> = kept.iter().map(|&(c, w)| (c, Width::Share(w as i32))).collect();
        lay(&shares, rows, px)
    }

    /// Moves the border right of the column `left` of `shown` (as `lay`
    /// put them) to `x`. Only it and the column right of it change; each
    /// stays at least twice the text height when there is room for that.
    fn resize(&mut self, shown: &[(Column, i32, i32)], left: usize, x: i32, px: i32) {
        let (Some(&(a, ax, aw)), Some(&(b, _, bw))) = (shown.get(left), shown.get(left + 1)) else { return };
        let (Some(ia), Some(ib)) = (self.0.iter().position(|c| c.0 == a), self.0.iter().position(|c| c.0 == b)) else { return };
        let room = aw + bw;
        let least = (2 * px).min(room / 2);
        let to = (x - ax).clamp(least, room - least);
        let pair = (self.0[ia].1 + self.0[ib].1) as i64;
        let wa = (pair * to as i64 / room.max(1) as i64).clamp(1, pair - 1);
        (self.0[ia].1, self.0[ib].1) = (wa as u16, (pair - wa) as u16);
    }
}

impl Columns {
    /// Puts the column `col` before the one at `i` of `shown` (as `lay`
    /// put them), or after the last when `i` is their number; the hidden
    /// ones keep their places, the widths go with the columns.
    fn move_to(&mut self, col: Column, shown: &[(Column, i32, i32)], i: usize) {
        let Some(from) = self.0.iter().position(|c| c.0 == col) else { return };
        let carried = self.0.remove(from);
        let place = |c: Column| self.0.iter().position(|k| k.0 == c);
        let at = match shown.get(i) {
            Some(&(before, ..)) => place(before),
            None => shown.last().and_then(|&(last, ..)| place(last)).map(|p| p + 1),
        };
        self.0.insert(at.unwrap_or(from), carried);
    }
}

/// Where a column carried to `x` goes among `shown`: before the first one
/// whose middle is right of `x`.
fn drop_place(shown: &[(Column, i32, i32)], x: i32) -> usize {
    shown.iter().filter(|&&(_, cx, cw)| cx + cw / 2 < x).count()
}

/// Where the 5 pixels wide sort arrow of a column at `x`, `w` wide, starts:
/// after its name `name` wide, or before it when the name is on the right.
fn sort_arrow_x(right: bool, (x, w): (i32, i32), name: i32) -> i32 {
    if right {
        (x + w - 2 - name - 7).max(x + 1)
    } else {
        (x + 4 + name).min(x + w - 6)
    }
}

/// Places `cols` across `area`, left to right.
fn lay<T: Copy>(cols: &[(T, Width)], area: Rect, px: i32) -> Vec<(T, i32, i32)> {
    let fixed: i32 = cols.iter().map(|c| if let Width::Px(n) = c.1 { n * px } else { 0 }).sum();
    let shares: i32 = cols.iter().map(|c| if let Width::Share(n) = c.1 { n } else { 0 }).sum::<i32>().max(1);
    let room = (area.w - fixed).max(0);
    let (mut x, mut used, mut out) = (area.x, 0, Vec::new());
    for &(col, width) in cols {
        let end = match width {
            Width::Share(n) => {
                used += n;
                // Rounded as a running total, so the shares add up to `room`.
                x + room * used / shares - room * (used - n) / shares
            }
            Width::Px(n) => x + n * px,
        }
        .min(area.x + area.w);
        out.push((col, x, end - x));
        x = end;
    }
    out
}

/// Where the library is drawn: the skin's rectangle, the text height, and
/// the size of the skin's scroll thumb, when it gives one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub r: Rect,
    pub px: i32,
    pub thumb: Option<(i32, i32)>,
}

/// How wide a list's scroll bar is when the skin gives no thumb.
const OWN_BAR: i32 = 6;

/// A column name held by the mouse: where it was pressed, and where it
/// is carried once it moved far enough.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Holding {
    col: Column,
    from: i32,
    to: Option<i32>,
}

/// A list with a header row above its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Table {
    header: Rect,
    rows: Rect,
}

/// Where the parts are in the skin's rectangle, in skin pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Parts {
    views: Rect,
    /// The cover of the track at the cursor and what is known of it,
    /// under the views, when the window is tall enough.
    cover: Option<Rect>,
    about: Option<Rect>,
    search: Rect,
    /// The artists and the albums, when the view has them.
    panes: Option<[Table; 2]>,
    table: Table,
    /// The albums view's tiles, in the table's rows; the table then has
    /// no header.
    grid: Option<Grid>,
    /// The gaps that drag: right of the left panel, and under the artists
    /// and the albums when they show.
    splitter: Option<Rect>,
    panes_splitter: Option<Rect>,
    /// Where the artists, the albums and the table share the height.
    lists: Rect,
    row_h: i32,
    /// The width of each list's scroll bar, right of its rows, and the
    /// length of the skin's thumb.
    bar_w: i32,
    thumb_h: Option<i32>,
}

const fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect { x, y, w, h }
}

impl Parts {
    /// Lays the parts out for `at`; `panes` leaves room for the artists and
    /// the albums above the table; `left` is the left panel's width and
    /// `panes_h` their height as the user dragged them, 0 for ones that
    /// follow the window; `grid` puts the albums where the table is. Each
    /// list keeps the right of its room for its scroll bar.
    fn new(at: Place, panes: bool, grid: bool, left: i32, panes_h: i32) -> Parts {
        let Place { r, px, .. } = at;
        let bar_w = at.thumb.map_or(OWN_BAR, |t| t.0);
        let row_h = px + 3;
        let body_h = r.h.max(0);
        let views_w = left_width(r.w, left);
        let about_h = ABOUT_LINES as i32 * row_h;
        // The cover is square, as wide as the panel up to the widest the
        // window gives it, in the panel's middle; the views keep six rows.
        let side = views_w.min(LEFT_AUTO_MAX);
        let panel = body_h - (3 + side + 1 + about_h) >= 6 * row_h;
        let views_h = if panel { body_h - (3 + side + 1 + about_h) } else { body_h };
        let cover_y = r.y + views_h + 3;
        let (x, w) = (r.x + views_w + 3, (r.w - views_w - 3).max(0));
        let search_h = row_h + 3;
        let (list_y, list_h) = (r.y + search_h + 2, (body_h - search_h - 2).max(0));
        let table = |x: i32, y: i32, w: i32, h: i32| {
            let head = if grid { 0 } else { row_h.min(h.max(0)) };
            Table { header: rect(x, y, w, head), rows: rect(x, y + head, (w - bar_w).max(0), (h - head).max(0)) }
        };
        let panes_h = if panes { panes_height(list_h, row_h, panes_h) } else { 0 };
        let half = ((w - 3) / 2).max(0);
        let ty = list_y + if panes { panes_h + 3 } else { 0 };
        let main = table(x, ty, w, list_y + list_h - ty);
        Parts {
            views: rect(r.x, r.y, (views_w - bar_w).max(0), views_h),
            cover: panel.then(|| rect(r.x + (views_w - side) / 2, cover_y, side, side)),
            about: panel.then(|| rect(r.x, cover_y + side + 1, views_w, about_h)),
            search: rect(x, r.y, w, search_h),
            panes: panes.then(|| [table(x, list_y, half, panes_h), table(x + half + 3, list_y, (w - half - 3).max(0), panes_h)]),
            table: main,
            grid: grid.then(|| Grid::new(main.rows, px)),
            splitter: (w > 0).then(|| rect(r.x + views_w, r.y, 3, body_h)),
            panes_splitter: (panes && w > 0).then(|| rect(x, list_y + panes_h, w, 3)),
            lists: rect(x, list_y, w, list_h),
            row_h,
            bar_w,
            thumb_h: at.thumb.map(|t| t.1),
        }
    }

    /// The gap at `x`, `y` that drags, and where it is.
    fn split_at(&self, x: i32, y: i32) -> Option<(Split, Rect)> {
        [(Split::Left, self.splitter), (Split::Panes, self.panes_splitter)]
            .into_iter()
            .find_map(|(split, r)| r.filter(|r| r.contains(x, y)).map(|r| (split, r)))
    }

    /// The scroll bar of a list, right of its rows.
    fn bar(&self, list: List) -> Option<Rect> {
        self.rows(list).map(|r| rect(r.x + r.w, r.y, self.bar_w, r.h))
    }

    /// The rows of a list.
    fn rows(&self, list: List) -> Option<Rect> {
        match list {
            List::Views => Some(self.views),
            List::Artists => self.panes.map(|p| p[0].rows),
            List::Albums => self.panes.map(|p| p[1].rows),
            List::Tracks => Some(self.table.rows),
        }
    }

    /// How high a row of `list` is: a line of tiles in the albums view.
    fn line_h(&self, list: List) -> i32 {
        match (list, self.grid) {
            (List::Tracks, Some(g)) => g.line_h,
            _ => self.row_h,
        }
    }

    /// How many whole rows `list` shows; at least one.
    fn page(&self, list: List) -> usize {
        self.rows(list).map_or(1, |r| (r.h / self.line_h(list)).max(1) as usize)
    }

    /// The row of `list` at height `y`, before scrolling.
    fn row(&self, list: List, y: i32) -> usize {
        self.rows(list).map_or(0, |r| ((y - r.y).max(0) / self.line_h(list)) as usize)
    }
}

/// How many lines tell of the track under its cover.
const ABOUT_LINES: usize = 4;
/// The left panel's narrowest width, its widest when it follows the
/// window, and the least room it leaves the table at its right.
const LEFT_MIN: i32 = 60;
const LEFT_AUTO_MAX: i32 = 120;
const RIGHT_MIN: i32 = 150;

/// Drops a pick of a pane that no longer has its row.
fn keep_pick(pick: &mut Option<String>, rows: &[GroupRow]) {
    if pick.as_ref().is_some_and(|p| !rows.iter().any(|g| &g.name == p)) {
        *pick = None;
    }
}

/// How high the artists and the albums are over a table, all three
/// sharing `list_h`: `panes_h` as dragged, each part keeping four rows,
/// or with 0 two fifths of it.
fn panes_height(list_h: i32, row_h: i32, panes_h: i32) -> i32 {
    let auto = list_h * 2 / 5;
    if panes_h <= 0 {
        return auto;
    }
    let least = 4 * row_h;
    let most = (list_h - 3 - least).max(least);
    panes_h.clamp(least, most).min(list_h.max(0))
}

/// A gap that drags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Split {
    /// Right of the left panel.
    Left,
    /// Under the artists and the albums.
    Panes,
}

/// Which way a border under the mouse drags, for the cursor to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resize {
    Across,
    Down,
}

/// How wide the left panel is in a library `w` wide: `left` as dragged,
/// kept clear of both edges, or with 0 three tenths of it, up to 120.
fn left_width(w: i32, left: i32) -> i32 {
    let w = w.max(0);
    let auto = (w * 3 / 10).clamp(LEFT_MIN, LEFT_AUTO_MAX);
    let most = (w - 3 - RIGHT_MIN).max(LEFT_MIN);
    (if left > 0 { left.clamp(LEFT_MIN, most) } else { auto }).min(w)
}

/// A scan of the folders under way.
#[derive(Debug)]
pub struct Scan {
    id: u64,
    /// Files looked at so far.
    done: usize,
    /// Set to stop it.
    cancel: Arc<AtomicBool>,
    /// The tracks the library had when it began, to find the files that
    /// were renamed or moved meanwhile.
    before: Vec<Track>,
    /// Which files it reads again, for a scan that takes its place.
    reread: Reread,
}

/// What a scan running on its own thread reports; the number names the scan.
#[derive(Debug)]
pub enum LibEvent {
    Progress(u64, usize),
    /// What one folder holds now.
    Folder(u64, String, Vec<Track>),
    Done(u64),
    /// Tracks a scan read, new or changed, before their folder is done:
    /// the library fills as the scan goes, and keeps them if it stops.
    Found(u64, Vec<Track>),
    /// A cover was written into these files; into so many more it could
    /// not be.
    Covers(Vec<String>, usize),
    /// An album's cover was read for its tile; none when it has none.
    Cover(crate::albums::Ask, Option<Bitmap>),
    /// Organize Files ended; whether it copied.
    Organized(popamp_core::organize::Outcome, bool),
    /// What a catalog gave for a folder.
    Browsed(Browsed),
    /// The cover of a catalog's track came, or could not.
    CatalogCover(String, bool),
}

/// A plain press on a table row: it carries the picked tracks once the
/// mouse moves far enough, else it is a click on `row`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Carry {
    Pressed { x: i32, y: i32, row: usize },
    Moving,
}

/// How far the mouse goes before a press carries.
const CARRY_SLACK: i32 = 4;

/// What the window layer has to do after an input.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reaction {
    /// Keep sending the mouse here until the button goes up.
    pub capture: bool,
    pub run: Option<Command>,
}

impl Reaction {
    fn run(c: Command) -> Reaction {
        Reaction { capture: false, run: Some(c) }
    }
}

/// A smart playlist being edited: a copy of the one at `index`, or a
/// new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editing {
    pub index: Option<usize>,
    pub list: SmartList,
}

pub struct LibraryPane {
    pub lib: Library,
    /// The smart playlists, from `smart.toml`.
    pub smart: Vec<SmartList>,
    /// The list the smart playlist editor opens with.
    pub editing: Option<Editing>,
    /// The playlists of tracks put there by hand, from the `playlists`
    /// folder.
    pub plain: Vec<PlainList>,
    /// How many tracks each smart and each plain playlist has, by place.
    counts: (Vec<usize>, Vec<usize>),
    /// The plain playlist carried tracks are over, which they go into
    /// when let go.
    drop_on: Option<usize>,
    view: View,
    /// The rows of the views tree as they show, made again when the
    /// library, a playlist or an open node changes.
    tree: Vec<Row>,
    /// The nodes of the tree that are open.
    open: HashSet<Node>,
    /// The shuffle a randomly ordered list is shown in, drawn anew each
    /// time a list is opened.
    seed: u64,
    /// The artist and the album picked in the panes; all when none.
    artist: Option<String>,
    album: Option<String>,
    query: String,
    sort: (Sort, bool),
    /// What the panes list.
    artists: Vec<GroupRow>,
    albums: Vec<GroupRow>,
    /// The albums view's albums, and the one picked there by its key.
    tiles: Vec<Album>,
    tile: Option<(String, String)>,
    /// The covers of its tiles, read away from the window.
    pub covers: Covers,
    /// The table's tracks, as places in `lib.tracks`.
    shown: Vec<usize>,
    /// What the table showed them for, at the last refresh.
    showing: Option<Showing>,
    /// A playlist's table sorted from its header instead of the list's
    /// own order, until the view changes.
    list_sort: Option<(Sort, bool)>,
    selected: Vec<bool>,
    /// The table row the keys move from, and where a Shift range starts.
    cursor: usize,
    anchor: usize,
    /// First visible row of each list, by `List`.
    scroll: [usize; 4],
    /// The list the arrow keys move in.
    focus: List,
    /// Where the right button last went down, which picks the menu.
    menu_for: Menu,
    pub columns: Columns,
    /// The border of the header the mouse holds: the column left of it,
    /// by its place among the shown ones.
    resizing: Option<usize>,
    /// The column whose name the mouse holds in the header: let go, it
    /// sorts by it; carried, it moves.
    holding: Option<Holding>,
    /// The left panel's width as the user dragged it, 0 for one that
    /// follows the window's; kept in `ml_left`.
    pub left: i32,
    /// The height of the artists and the albums as dragged, 0 for two
    /// fifths of the lists; kept in `ml_panes`.
    pub panes_h: i32,
    /// Playlists show their artists and albums too, as All Music does;
    /// the preference `ml_list_panes`.
    list_panes: bool,
    /// The gap held, and how far right of its left edge or below its top.
    splitting: Option<(Split, i32)>,
    /// The time zone the dates show in.
    tz: jiff::tz::TimeZone,
    /// Read when first drawn, kept while the same track is at the cursor.
    pub(crate) shown_cover: crate::fileinfo::OneCover,
    pub(crate) catalog_covers: catalog_covers::CatalogCovers,
    /// The list whose thumb the mouse holds, and how far below the
    /// thumb's top it does.
    dragging: Option<(List, i32)>,
    /// The picked tracks held by the mouse, to be let go over the playlist.
    carry: Option<Carry>,
    pub scan: Option<Scan>,
    /// The catalogs of the plug-ins, roots of the tree after the folders.
    pub catalogs: Vec<Catalog>,
    /// The folders of catalogs to ask for: id and node.
    wanted: Vec<(String, String)>,
    /// The catalog's folder the settings had on screen, shown once the
    /// plug-ins have loaded.
    awaited: Option<View>,
    scans: u64,
    /// When the last scan ended, or the library was opened: the timer of
    /// `ml_rescan_minutes` runs from it.
    scanned_at: Instant,
    /// When the scan `ml_scan_at_start` asks for is due: a little after
    /// the start, so the track opened with the player plays first (#112).
    pub start_scan_at: Option<Instant>,
    /// When the library was last written; a long scan writes what it
    /// found from time to time.
    saved_at: Instant,
}

/// How often a scan's finds are written while it goes on.
const SAVE_WHILE_SCANNING: Duration = Duration::from_secs(10);

/// How long after the start its scan waits.
pub const START_SCAN_DELAY: Duration = Duration::from_secs(5);

/// The last part of a folder's path, which names it in the views.
fn folder_label(folder: &str) -> String {
    std::path::Path::new(folder).file_name().map_or_else(|| folder.to_string(), |n| n.to_string_lossy().into_owned())
}

impl LibraryPane {
    pub fn new(lib: Library) -> LibraryPane {
        let mut p = LibraryPane {
            lib,
            smart: Vec::new(),
            editing: None,
            plain: Vec::new(),
            counts: (Vec::new(), Vec::new()),
            drop_on: None,
            view: View::All,
            tree: Vec::new(),
            open: Branch::ALL.map(Node::Branch).into(),
            seed: fastrand::u64(..),
            artist: None,
            album: None,
            query: String::new(),
            sort: (Sort::Artist, false),
            artists: Vec::new(),
            albums: Vec::new(),
            tiles: Vec::new(),
            tile: None,
            covers: Covers::default(),
            shown: Vec::new(),
            selected: Vec::new(),
            cursor: 0,
            anchor: 0,
            scroll: [0; 4],
            showing: None,
            list_sort: None,
            focus: List::Tracks,
            menu_for: Menu::Tracks,
            columns: Columns::default(),
            resizing: None,
            holding: None,
            left: 0,
            panes_h: 0,
            list_panes: false,
            splitting: None,
            tz: jiff::tz::TimeZone::system(),
            shown_cover: crate::fileinfo::OneCover::default(),
            catalog_covers: catalog_covers::CatalogCovers::default(),
            dragging: None,
            carry: None,
            scan: None,
            catalogs: Vec::new(),
            wanted: Vec::new(),
            awaited: None,
            scans: 0,
            scanned_at: Instant::now(),
            start_scan_at: None,
            saved_at: Instant::now(),
        };
        p.changed();
        p
    }

    /// Makes the rows of the views tree again.
    fn grow_tree(&mut self) {
        let mut rows = vec![Row { view: View::All, depth: 0, fold: None }, Row { view: View::Albums, depth: 0, fold: None }];
        // The user's own playlists and folders have a place even before
        // there are any, so it is plain where a new one goes.
        if self.grow_branch(&mut rows, Branch::Playlists, true) {
            rows.extend((0..self.plain.len()).map(|n| Row { view: View::Plain(n), depth: 1, fold: None }));
        }
        if self.grow_branch(&mut rows, Branch::Smart, !self.smart.is_empty()) {
            rows.extend((0..self.smart.len()).map(|n| Row { view: View::Smart(n), depth: 1, fold: None }));
        }
        if self.grow_branch(&mut rows, Branch::Folders, true) {
            let inside = self.folders_inside();
            for f in &self.lib.folders {
                self.grow_folder(&mut rows, &inside, f, 1);
            }
        }
        for c in &self.catalogs {
            self.grow_catalog(&mut rows, c, "", 0);
        }
        self.tree = rows;
    }

    /// Adds the row of `branch` when it is `shown`. True when it is shown
    /// open, for the rows under it to follow.
    fn grow_branch(&self, rows: &mut Vec<Row>, branch: Branch, shown: bool) -> bool {
        let open = self.open.contains(&Node::Branch(branch));
        if shown {
            rows.push(Row { view: View::Branch(branch), depth: 0, fold: Some(open) });
        }
        shown && open
    }

    /// Adds the row of `folder` at `depth`, and when it is open, the rows
    /// of the folders in it.
    fn grow_folder(&self, rows: &mut Vec<Row>, inside: &FoldersInside, folder: &str, depth: u8) {
        let within = folders_in(inside, folder);
        let open = self.open.contains(&Node::Folder(folder.to_string()));
        let fold = (!within.is_empty()).then_some(open);
        rows.push(Row { view: View::Folder(folder.to_string()), depth, fold });
        if fold == Some(true) {
            for f in within {
                self.grow_folder(rows, inside, &f, depth + 1);
            }
        }
    }

    /// The folders right inside `folder` that hold tracks, at any depth,
    /// in natural order.
    /// Every folder that holds tracks of the library, at any depth, with
    /// the names of the folders right inside it that do: one pass over
    /// the tracks for the whole tree (a CUE sheet's track is in its
    /// sheet's folder).
    fn folders_inside(&self) -> FoldersInside {
        let mut inside = FoldersInside::new();
        for t in &self.lib.tracks {
            let file = popamp_core::cue::split_location(&t.path).map_or(t.path.as_str(), |(sheet, _)| sheet);
            let Some(dir) = Path::new(file).parent() else { continue };
            let mut above = PathBuf::new();
            for part in dir.components() {
                if !above.as_os_str().is_empty() {
                    inside.entry(above.clone()).or_default().insert(part.as_os_str().to_os_string());
                }
                above.push(part);
            }
        }
        inside
    }

    /// Whether `v` is still there to show: a playlist, or a folder that
    /// holds tracks of the library, may have gone.
    fn exists(&self, v: &View) -> bool {
        match v {
            View::All | View::Albums => true,
            View::Branch(_) => false,
            View::Smart(n) => *n < self.smart.len(),
            View::Plain(n) => *n < self.plain.len(),
            View::Folder(f) => {
                self.lib.folders.contains(f)
                    || self.lib.folders.iter().any(|r| is_under(f, r)) && self.lib.tracks.iter().any(|t| is_under(&t.path, f))
            }
            View::Catalog(id, node) => self.catalog_has(id, node),
        }
    }

    /// The tree as the settings keep it: the open nodes, then the view.
    /// Nodes are `b:` and a branch, or `f:` and a folder, split by tabs; a
    /// playlist's view goes by its name, so it is found again when its
    /// place changed.
    pub fn tree_state(&self) -> (String, String) {
        let mut open: Vec<String> = self
            .open
            .iter()
            .map(|n| match n {
                Node::Branch(b) => format!("b:{}", b.key()),
                Node::Folder(f) => format!("f:{}", escape_field(f)),
                Node::Catalog(id, node) => format!("c:{id}:{}", escape_field(node)),
            })
            .collect();
        open.sort();
        let view = match self.awaited.as_ref().unwrap_or(&self.view) {
            View::All | View::Branch(_) => "all".to_string(),
            View::Albums => "albums".to_string(),
            View::Smart(n) => format!("smart:{}", escape_field(&self.smart[*n].name)),
            View::Plain(n) => format!("plain:{}", escape_field(&self.plain[*n].name)),
            View::Folder(f) => format!("folder:{}", escape_field(f)),
            View::Catalog(id, node) => format!("catalog:{id}:{}", escape_field(node)),
        };
        (open.join("\t"), view)
    }

    /// Opens the nodes and shows the view `tree_state` gave; what is no
    /// longer there is left out, a view that is gone is all music.
    pub fn restore_tree_state(&mut self, open: &str, view: &str) {
        self.open = open
            .split('\t')
            .filter_map(|item| match item.split_once(':')? {
                ("b", key) => Branch::ALL.into_iter().find(|b| b.key() == key).map(Node::Branch),
                ("f", folder) => Some(Node::Folder(unescape_field(folder))),
                ("c", rest) => rest.split_once(':').map(|(id, node)| Node::Catalog(id.into(), unescape_field(node))),
                _ => None,
            })
            .collect();
        let named = |names: Vec<&String>, want: &str| names.iter().position(|n| **n == unescape_field(want));
        let v = match view.split_once(':') {
            Some(("smart", name)) => named(self.smart.iter().map(|l| &l.name).collect(), name).map(View::Smart),
            Some(("plain", name)) => named(self.plain.iter().map(|l| &l.name).collect(), name).map(View::Plain),
            Some(("folder", f)) => Some(View::Folder(unescape_field(f))),
            Some(("catalog", rest)) => rest.split_once(':').map(|(id, node)| View::Catalog(id.into(), unescape_field(node))),
            _ => (view == "albums").then_some(View::Albums),
        };
        self.view = View::All;
        self.grow_tree();
        let (shown, awaited) = match v {
            Some(v) if self.exists(&v) => (v, None),
            Some(v @ View::Catalog(..)) => (View::All, Some(v)),
            _ => (View::All, None),
        };
        self.open_view(shown);
        self.awaited = awaited;
    }

    /// Opens a node of the tree that is shut, shuts one that is open.
    fn fold(&mut self, node: Node) {
        if !self.open.remove(&node) {
            if let Node::Catalog(id, folder) = &node {
                self.want(id, folder);
            }
            self.open.insert(node);
        }
        self.grow_tree();
    }

    fn view_label(&self, v: &View) -> String {
        match v {
            View::All => tr!("library.allMusic").into(),
            View::Albums => tr!("library.albums").into(),
            View::Branch(b) => b.label().into(),
            View::Smart(n) => format!("{} ({})", smart_name(&self.smart[*n].name), self.counts.0.get(*n).unwrap_or(&0)),
            View::Plain(n) => format!("{} ({})", self.plain[*n].name, self.counts.1.get(*n).unwrap_or(&0)),
            View::Folder(f) => folder_label(f),
            View::Catalog(id, node) => self.catalog_label(id, node),
        }
    }

    fn smart_view(&self) -> Option<&SmartList> {
        self.smart_index().and_then(|n| self.smart.get(n))
    }

    /// The smart playlist on screen, by its place in the lists.
    pub fn smart_index(&self) -> Option<usize> {
        match self.view {
            View::Smart(n) => Some(n),
            _ => None,
        }
    }

    fn has_panes(&self) -> bool {
        match self.view {
            View::Smart(_) | View::Plain(_) | View::Catalog(..) => self.list_panes,
            View::Albums => false,
            _ => true,
        }
    }

    /// Turns the playlists' artists and albums on or off; a pick in them
    /// goes, and the keys leave them when they go.
    pub fn set_list_panes(&mut self, on: bool) {
        if self.list_panes == on {
            return;
        }
        (self.list_panes, self.artist, self.album) = (on, None, None);
        if !self.has_panes() && matches!(self.focus, List::Artists | List::Albums) {
            self.focus = List::Tracks;
        }
        self.refresh();
    }

    fn has_grid(&self) -> bool {
        self.view == View::Albums
    }

    /// The plain playlist on screen, by its place in the lists.
    pub fn plain_index(&self) -> Option<usize> {
        match self.view {
            View::Plain(n) => Some(n),
            _ => None,
        }
    }

    /// The library or a playlist changed: what each list has is counted
    /// again, and what is on screen found again.
    pub(crate) fn changed(&mut self) {
        self.recount();
        self.refresh();
    }

    /// Counts the tracks of each playlist again, after the library, a
    /// list, a rating or a play changed.
    pub fn recount(&mut self) {
        let now = popamp_core::history::now();
        self.counts.0 = self.smart.iter().map(|l| l.tracks(&self.lib, "", now, self.seed).len()).collect();
        self.counts.1 = self.plain.iter().map(|l| l.tracks(&self.lib, "").len()).collect();
    }

    fn parts(&self, at: Place) -> Parts {
        Parts::new(at, self.has_panes(), self.has_grid(), self.left, self.panes_h)
    }

    /// Finds the panes' rows and the table's tracks again, after the
    /// library, the view, a pick, the search or the order changed. A pick
    /// that is no longer there goes. So does the selection, unless the
    /// table has the same rows: else they are other tracks now.
    fn refresh(&mut self) {
        self.grow_tree();
        if !self.exists(&self.view) {
            self.view = View::All;
        }
        let before = std::mem::take(&mut self.shown);
        if self.has_grid() {
            self.find_tiles();
        } else {
            self.tiles.clear();
            match self.own_tracks() {
                Some(own) if self.list_panes => self.find_in_list(own),
                Some(own) => {
                    self.shown = own;
                    if let Some((sort, reverse)) = self.list_sort {
                        self.lib.sort_tracks(&mut self.shown, sort, reverse);
                    }
                    self.clear_panes();
                }
                None => self.find_in_library(),
            }
        }
        let showing = Some(self.now_showing());
        let same = showing == self.showing;
        self.showing = showing;
        if self.shown == before {
            return;
        }
        self.selected = vec![false; self.shown.len()];
        if same {
            // The library changed under the same view, as by a delete or
            // a scan: the table stays where it was.
            let last = self.shown.len().saturating_sub(1);
            (self.cursor, self.anchor) = (self.cursor.min(last), self.anchor.min(last));
        } else {
            (self.cursor, self.anchor) = (0, 0);
            self.scroll[List::Tracks as usize] = 0;
        }
    }

    /// What the table shows its tracks for.
    fn now_showing(&self) -> Showing {
        Showing {
            view: self.view.clone(),
            query: self.query.clone(),
            sort: self.sort,
            list_sort: self.list_sort,
            artist: self.artist.clone(),
            album: self.album.clone(),
            tile: self.tile.clone(),
        }
    }

    /// A playlist's tracks in its own order, after the search; none for a
    /// view of the library itself.
    fn own_tracks(&self) -> Option<Vec<usize>> {
        match self.view {
            View::Smart(n) => Some(self.smart[n].tracks(&self.lib, &self.query, popamp_core::history::now(), self.seed)),
            View::Plain(n) => Some(self.plain[n].tracks(&self.lib, &self.query)),
            View::Catalog(ref id, ref node) => Some(self.catalog_tracks(id, node)),
            _ => None,
        }
    }

    fn clear_panes(&mut self) {
        (self.artists, self.albums, self.artist, self.album) = (Vec::new(), Vec::new(), None, None);
    }

    /// The albums as tiles, and the picked one's tracks or all of theirs.
    fn find_tiles(&mut self) {
        self.tiles = crate::albums::albums(&self.lib, &self.query);
        let picked = self.tile.as_ref().and_then(|(f, n)| self.tiles.iter().find(|a| a.key() == (f.as_str(), n.as_str())));
        self.shown = match picked {
            Some(a) => a.tracks.clone(),
            None => self.tiles.iter().flat_map(|a| a.tracks.iter().copied()).collect(),
        };
        if picked.is_none() {
            self.tile = None;
        }
        self.clear_panes();
    }

    /// A playlist's artists and albums among `own`, and its tracks the
    /// picks leave, in its order.
    fn find_in_list(&mut self, own: Vec<usize>) {
        self.artists = self.lib.groups_among(Group::Artist, &own);
        keep_pick(&mut self.artist, &self.artists);
        let of_artist = self.of(own, |t| self.artist.as_ref().is_none_or(|a| t.artist() == a));
        self.albums = self.lib.groups_among(Group::Album, &of_artist);
        keep_pick(&mut self.album, &self.albums);
        self.shown = self.of(of_artist, |t| self.album.as_ref().is_none_or(|a| t.album() == a));
    }

    /// All music's or a folder's artists and albums, and its tracks the
    /// picks leave, in the table's order.
    fn find_in_library(&mut self) {
        let folder = match &self.view {
            View::Folder(f) => Some(f.as_str()),
            _ => None,
        };
        let within = Filter { folder, query: &self.query, ..Filter::default() };
        self.artists = self.lib.groups(Group::Artist, &within);
        keep_pick(&mut self.artist, &self.artists);
        self.albums = self.lib.groups(Group::Album, &Filter { artist: self.artist.as_deref(), ..within.clone() });
        keep_pick(&mut self.album, &self.albums);
        let filter = Filter { artist: self.artist.as_deref(), album: self.album.as_deref(), ..within };
        self.shown = self.lib.find(&filter, self.sort.0, self.sort.1);
    }

    /// The tracks of `tracks` that `wanted` takes, in their order.
    fn of(&self, mut tracks: Vec<usize>, wanted: impl Fn(&Track) -> bool) -> Vec<usize> {
        tracks.retain(|&i| wanted(&self.lib.tracks[i]));
        tracks
    }

    /// The tracks selected in the table; none when no row is.
    pub fn selected_paths(&self) -> Vec<String> {
        let rows = self.shown.iter().zip(&self.selected).filter(|(_, &on)| on);
        rows.map(|(&i, _)| self.lib.tracks[i].path.clone()).collect()
    }

    /// The picked tracks with the tags the library has of them.
    pub fn picked_tracks(&self) -> Vec<(String, Option<Arc<popamp_core::meta::TrackMeta>>)> {
        let rows = self.shown.iter().zip(&self.selected).filter(|(_, &on)| on);
        rows.map(|(&i, _)| (self.lib.tracks[i].path.clone(), Some(Arc::new(self.lib.tracks[i].meta.clone())))).collect()
    }

    /// The paths of the picked tracks, in table order.
    pub fn picked(&self) -> Vec<String> {
        let all = !self.selected.contains(&true);
        let rows = self.shown.iter().zip(&self.selected).filter(|(_, &on)| all || on);
        rows.map(|(&i, _)| self.lib.tracks[i].path.clone()).collect()
    }

    /// The folder of the library the view on screen shows, when it shows
    /// one; not a folder inside it.
    pub fn folder(&self) -> Option<&str> {
        match &self.view {
            View::Folder(f) if self.lib.folders.contains(f) => Some(f),
            _ => None,
        }
    }

    /// What the window's small display says: the shown tracks and how
    /// long they play.
    pub fn status(&self) -> String {
        if let Some(s) = &self.scan {
            return tr!("library.scanningDone", done = s.done);
        }
        let n = self.shown.len();
        let ms: u64 = self.shown.iter().filter_map(|&i| self.lib.tracks[i].length_ms()).sum();
        let tracks = trn!(n, "library.nTracks");
        if ms == 0 {
            tracks
        } else {
            format!("{tracks} [{}]", format_duration_ms(ms))
        }
    }

    // --- the cover ------------------------------------------------------------

    /// The track at the cursor, when it is picked.
    pub(crate) fn focused(&self) -> Option<&Track> {
        self.selected.get(self.cursor).filter(|&&on| on).map(|_| &self.lib.tracks[self.shown[self.cursor]])
    }

    /// The tracks a picture let go at `x`, `y` is the cover of: those
    /// picked, when it falls on the cover or on a picked row; the one
    /// row it falls on else, which is then picked.
    pub fn cover_drop_targets(&mut self, at: Place, x: i32, y: i32) -> Vec<String> {
        let p = self.parts(at);
        if let Some(n) = self.tile_at(&p, x, y) {
            self.pick_tile(Some(n));
            return self.picked();
        }
        if let Some(n) = self.row_at(&p, List::Tracks, x, y) {
            if !self.selected[n] {
                self.select_only(n);
            }
            return self.selected_paths();
        }
        if p.cover.is_some_and(|c| c.contains(x, y)) {
            return self.selected_paths();
        }
        Vec::new()
    }

    /// What the cover panel says of the track at the cursor: its title,
    /// artist, album and year, and its format and bit rate.
    fn about_lines(&self) -> Option<[String; ABOUT_LINES]> {
        let t = self.focused()?;
        let album = match (t.album(), t.year()) {
            (album, "") => album.to_string(),
            ("", year) => year.to_string(),
            (album, year) => format!("{album} ({year})"),
        };
        let file = popamp_core::cue::split_location(&t.path).map_or(t.path.as_str(), |(sheet, _)| sheet);
        let kind = Path::new(file).extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
        let format = if t.bitrate_kbps() == 0 { kind } else { tr!("library.column.kindBitrate", kind, b = t.bitrate_kbps()) };
        Some([t.title().to_string(), t.artist().to_string(), album, format])
    }

    /// The cover of the track at the cursor at `size`, as drawn.
    #[cfg(test)]
    fn cover_sized(&self, size: (i32, i32)) -> Option<Bitmap> {
        self.shown_cover.with(&self.focused()?.path, size, |art| art.cloned())
    }

    /// The cover in its frame and what is known of the track under it.
    fn draw_cover(&self, pen: &mut Pen, p: &Parts, c: &PlColors) {
        let (Some(cover), Some(about)) = (p.cover, p.about) else { return };
        pen.b.fill(about.x, cover.y - 2, about.w + 1, 1, pen.line);
        let frame = rect(cover.x + 2, cover.y + 2, cover.w - 4, cover.h - 4);
        let size = pen.b.screen_size(frame);
        let drawn = self.focused().and_then(|t| self.shown_cover.with(&t.path, size, |art| art.map(|a| pen.b.picture(a, frame))));
        match (drawn, self.focused()) {
            (Some(()), _) => {}
            (None, Some(_)) => pen.no_cover(frame, c.normal_bg),
            (None, None) => pen.outline(frame),
        }
        let Some(lines) = self.about_lines() else { return };
        for (i, text) in lines.iter().enumerate() {
            let row = rect(about.x, about.y + i as i32 * p.row_h, about.w, p.row_h);
            pen.left(row, text, if i == 0 { c.normal } else { pen.dim });
        }
    }

    // --- the panes ------------------------------------------------------------

    fn pane(&self, list: List) -> (&[GroupRow], Option<&String>) {
        match list {
            List::Artists => (&self.artists, self.artist.as_ref()),
            _ => (&self.albums, self.album.as_ref()),
        }
    }

    /// The row of a pane its pick is on; 0 is all of them.
    fn picked_row(&self, list: List) -> usize {
        let (rows, pick) = self.pane(list);
        pick.and_then(|name| rows.iter().position(|g| &g.name == name)).map_or(0, |i| i + 1)
    }

    /// Picks row `n` of a pane; row 0 is all of them. A new artist shows
    /// all their albums.
    fn pick(&mut self, list: List, n: usize) {
        self.focus = list;
        let name = n.checked_sub(1).and_then(|i| self.pane(list).0.get(i)).map(|g| g.name.clone());
        if list == List::Artists {
            if self.artist != name {
                self.album = None;
                self.scroll[List::Albums as usize] = 0;
            }
            self.artist = name;
        } else {
            self.album = name;
        }
        self.refresh();
    }

    /// The rows a list has; the albums view's are lines of tiles.
    fn len(&self, p: &Parts, list: List) -> usize {
        match list {
            List::Views => self.tree.len(),
            List::Artists => self.artists.len() + 1,
            List::Albums => self.albums.len() + 1,
            List::Tracks => p.grid.map_or(self.shown.len(), |g| g.lines(self.tiles.len())),
        }
    }

    // --- scrolling ----------------------------------------------------------

    /// The first visible row of `list` and how many it shows.
    fn window(&self, p: &Parts, list: List) -> (usize, usize) {
        let page = p.page(list);
        (self.scroll[list as usize].min(self.len(p, list).saturating_sub(page)), page)
    }

    /// Where the thumb of `list`'s bar is: the skin's thumb always, at
    /// the top when all rows show; the player's own, as long as the share
    /// of the rows in sight, only when some are out of it.
    fn thumb(&self, p: &Parts, list: List) -> Option<Rect> {
        let bar = p.bar(list)?;
        let (scroll, page) = self.window(p, list);
        let len = self.len(p, list);
        let h = match p.thumb_h {
            Some(h) => h,
            None if len > page => (bar.h * page as i32 / len as i32).max(8),
            None => return None,
        }
        .min(bar.h);
        let y = bar.y + if len > page { (bar.h - h) * scroll as i32 / (len - page) as i32 } else { 0 };
        Some(rect(bar.x, y, bar.w, h))
    }

    /// Scrolls `list` so its thumb's top is at `top`.
    fn scroll_thumb_to(&mut self, p: &Parts, list: List, top: i32) {
        let (Some(bar), Some(thumb)) = (p.bar(list), self.thumb(p, list)) else { return };
        let max = self.len(p, list).saturating_sub(self.window(p, list).1);
        let track = (bar.h - thumb.h).max(1);
        let t = (top - bar.y).clamp(0, track) as usize;
        self.scroll[list as usize] = (2 * t * max + track as usize) / (2 * track as usize);
    }

    /// The thumbs the skin draws, each with whether the mouse holds it.
    pub fn thumbs(&self, at: Place) -> Vec<(Rect, bool)> {
        if at.thumb.is_none() {
            return Vec::new();
        }
        let p = self.parts(at);
        LISTS.into_iter().filter_map(|l| Some((self.thumb(&p, l)?, self.dragging.is_some_and(|d| d.0 == l)))).collect()
    }

    fn show_row(&mut self, p: &Parts, list: List, row: usize) {
        let (scroll, page) = self.window(p, list);
        self.scroll[list as usize] = if row < scroll {
            row
        } else if row >= scroll + page {
            row + 1 - page
        } else {
            scroll
        };
    }

    /// The row of `list` under `x`, `y`, if there is one; the albums
    /// view's tiles are no rows of tracks (see `tile_at`).
    fn row_at(&self, p: &Parts, list: List, x: i32, y: i32) -> Option<usize> {
        if list == List::Tracks && p.grid.is_some() {
            return None;
        }
        p.rows(list).filter(|r| r.contains(x, y))?;
        let n = self.window(p, list).0 + p.row(list, y);
        (n < self.len(p, list)).then_some(n)
    }

    /// The album whose tile is under `x`, `y`, by its place in the grid.
    fn tile_at(&self, p: &Parts, x: i32, y: i32) -> Option<usize> {
        let top = self.window(p, List::Tracks).0;
        p.grid?.at(x, y, top).filter(|&n| n < self.tiles.len())
    }

    // --- columns --------------------------------------------------------------

    fn cell(&self, t: &Track, col: Column) -> String {
        let known = |n: u64| if n == 0 { String::new() } else { n.to_string() };
        let date = |secs: u64| match jiff::Timestamp::from_second(secs as i64) {
            Ok(at) if secs > 0 => at.to_zoned(self.tz.clone()).strftime("%Y-%m-%d").to_string(),
            _ => String::new(),
        };
        let about = col.about();
        if let Some(key) = about.tag {
            let value = t.field(key).unwrap_or_default();
            return match about.show {
                Show::Text => value,
                Show::Bytes => value.parse().map(bytes).unwrap_or_default(),
                Show::Date => date(value.parse().unwrap_or(0)),
            };
        }
        match col {
            Column::Artist => t.artist().to_string(),
            Column::Title => t.title().to_string(),
            Column::Album => t.album().to_string(),
            Column::Time => t.length_ms().map(format_duration_ms).unwrap_or_default(),
            Column::Rating => stars(self.lib.stats.get(&t.path).rating),
            Column::Number => known(t.number().into()),
            Column::File => popamp_core::library::file_name(&t.path).to_string(),
            Column::Bitrate => known(t.bitrate_kbps().into()),
            Column::Plays => known(self.lib.stats.get(&t.path).plays.into()),
            Column::LastPlayed => date(self.lib.stats.get(&t.path).last_played),
            Column::Added => date(t.added),
            _ => unreachable!("{col:?} shows its tag"),
        }
    }

    /// A pane's columns: the name, then two numbers when there is room.
    fn pane_columns(list: List, rows: Rect, px: i32) -> Vec<(&'static str, i32, i32)> {
        let (name, second) = if list == List::Artists {
            (tr_const!("library.column.artist"), tr_const!("library.column.albums"))
        } else {
            (tr_const!("library.column.album"), tr_const!("library.column.year"))
        };
        let cols = [(name, Width::Share(1)), (second, Width::Px(4)), (tr_const!("library.column.tracks"), Width::Px(4))];
        lay(&cols[..if rows.w >= px * 14 { 3 } else { 1 }], rows, px)
    }

    /// The text of a pane's row `n` in each column.
    fn pane_row(&self, list: List, n: usize) -> [String; 3] {
        let rows = self.pane(list).0;
        let Some(g) = n.checked_sub(1).map(|i| &rows[i]) else {
            let (all, albums) = if list == List::Artists {
                (trn!(rows.len(), "library.allNArtists"), rows.iter().map(|g| g.albums).sum::<usize>().to_string())
            } else {
                (trn!(rows.len(), "library.allNAlbums"), String::new())
            };
            return [all, albums, rows.iter().map(|g| g.tracks).sum::<usize>().to_string()];
        };
        let name = match (g.name.is_empty(), list) {
            (false, _) => g.name.clone(),
            (true, List::Artists) => tr!("library.noArtist").into(),
            (true, _) => tr!("library.noAlbum").into(),
        };
        let second = if list == List::Artists { g.albums.to_string() } else { g.year.clone() };
        [name, second, g.tracks.to_string()]
    }

    // --- drawing --------------------------------------------------------------

    /// Draws the pane at `at`. `playing` is the location of the track
    /// that plays. The thumbs of the bars are left to the skin when it
    /// gives one (see `thumbs`).
    pub fn draw(&self, b: &mut Canvas, font: &mut Font, at: Place, c: &PlColors, active: bool, playing: Option<&str>) {
        let (r, px) = (at.r, at.px);
        let p = self.parts(at);
        let (dim, line) = (mix(c.normal, c.normal_bg, 0.45), mix(c.normal, c.normal_bg, 0.7));
        let mut pen = Pen { b, font, px: px as u32, dim, line };
        pen.b.fill(r.x, r.y, r.w, r.h, c.normal_bg);
        // The left panel's right edge, past the views' scroll bar and down
        // by the cover, which makes one block of the two.
        pen.b.fill(p.views.x + p.views.w + p.bar_w + 1, p.views.y, 1, r.h.max(0), line);

        self.draw_tree(&mut pen, &p, c);

        self.draw_cover(&mut pen, &p, c);
        self.draw_search(&mut pen, p.search, c, active);
        if let Some(panes) = p.panes {
            for (list, t) in [(List::Artists, panes[0]), (List::Albums, panes[1])] {
                self.draw_pane(&mut pen, &p, list, t, c, active);
            }
        }
        if p.grid.is_some() {
            self.draw_grid(&mut pen, &p, c, playing);
        } else {
            self.draw_table(&mut pen, &p, c, active, playing);
        }
        for list in LISTS {
            self.draw_bar(&mut pen, &p, list, c, at.thumb.is_none());
        }
    }

    /// The rows of the views tree, each indented by its depth, a node
    /// after the mark that opens and shuts it.
    fn draw_tree(&self, pen: &mut Pen, p: &Parts, c: &PlColors) {
        let (scroll, page) = self.window(p, List::Views);
        for (n, r) in self.tree.iter().enumerate().skip(scroll).take(page) {
            let row = rect(p.views.x, p.views.y + (n - scroll) as i32 * p.row_h, p.views.w, p.row_h);
            let target = matches!(r.view, View::Plain(i) if self.dropping() && self.drop_on == Some(i));
            if r.view == self.view || target {
                pen.b.fill(row.x, row.y, row.w, row.h, c.selected_bg);
            }
            let color = match r.view {
                View::Branch(_) => pen.dim,
                _ if r.view == self.view => c.current,
                _ => c.normal,
            };
            let mark = Self::mark(p, row, r.depth);
            if let Some(open) = r.fold {
                Self::draw_mark(pen, mark, open, color);
            }
            let spinner = self.asking_row(r).then(|| rect(row.x + row.w - row.h, row.y, row.h, row.h));
            let end = spinner.map_or(row.x + row.w, |s| s.x);
            let text = rect(mark.x + mark.w - 2, row.y, (end - mark.x - mark.w + 2).max(0), row.h);
            pen.left(text, &self.view_label(&r.view), color);
            if let Some(at) = spinner {
                Self::draw_spinner(pen, at, color);
            }
        }
    }

    /// Eight dots in a ring, the brightest going round: something is being
    /// fetched.
    fn draw_spinner(pen: &mut Pen, at: Rect, color: u32) {
        let step = (SPINNER_START.elapsed().as_millis() / 125 % 8) as i32;
        let (cx, cy, r) = (at.x + at.w / 2, at.y + at.h / 2, (at.h / 2 - 3).max(2) as f32);
        for k in 0..8 {
            let angle = k as f32 * std::f32::consts::FRAC_PI_4;
            let (x, y) = (cx + (r * angle.cos()).round() as i32, cy + (r * angle.sin()).round() as i32);
            let size = if (k - step).rem_euclid(8) < 2 { 2 } else { 1 };
            let c = if size == 2 { color } else { pen.dim };
            pen.b.fill(x - size / 2, y - size / 2, size, size, c);
        }
    }

    /// Where the mark of a tree row at `depth` is; the label follows it.
    fn mark(p: &Parts, row: Rect, depth: u8) -> Rect {
        let w = p.row_h - 3;
        rect(row.x + 2 + depth as i32 * w, row.y, w, row.h)
    }

    /// A small triangle: pointing right for a node that is shut, down for
    /// an open one.
    fn draw_mark(pen: &mut Pen, at: Rect, open: bool, color: u32) {
        let (cx, cy) = (at.x + at.w / 2, at.y + at.h / 2);
        for k in 0..3 {
            if open {
                pen.b.fill(cx - 2 + k, cy - 1 + k, 5 - 2 * k, 1, color);
            } else {
                pen.b.fill(cx - 1 + k, cy - 2 + k, 1, 5 - 2 * k, color);
            }
        }
    }

    fn draw_search(&self, pen: &mut Pen, s: Rect, c: &PlColors, active: bool) {
        pen.b.fill(s.x, s.y, s.w, s.h, if active { c.normal } else { pen.line });
        pen.b.fill(s.x + 1, s.y + 1, s.w - 2, s.h - 2, c.normal_bg);
        let inner = rect(s.x + 1, s.y + 1, s.w - 2, s.h - 2);
        if self.query.is_empty() {
            pen.left(inner, tr!("library.searchTypeHere"), pen.dim);
        } else {
            pen.left(inner, &self.query, c.normal);
        }
        if active {
            let caret = inner.x + 2 + pen.width(&self.query).min(inner.w - 4);
            pen.b.fill(caret, inner.y + 1, 1, inner.h - 2, c.normal);
        }
    }

    /// Draws the header row of a list: the names of `cols`, grey, and a
    /// line under them.
    fn draw_header<T>(pen: &mut Pen, header: Rect, cols: &[(T, i32, i32)], label: impl Fn(&T) -> (&'static str, bool)) {
        for (col, x, w) in cols {
            let (text, right) = label(col);
            let cell = rect(*x, header.y, *w, header.h);
            if right {
                pen.right(cell, text, pen.dim);
            } else {
                pen.left(cell, text, pen.dim);
            }
        }
        pen.b.fill(header.x, header.y + header.h - 1, header.w, 1, pen.line);
    }

    fn draw_pane(&self, pen: &mut Pen, p: &Parts, list: List, t: Table, c: &PlColors, active: bool) {
        let cols = Self::pane_columns(list, t.rows, pen.px as i32);
        Self::draw_header(pen, t.header, &cols, |name| {
            (crate::i18n::tr(name), *name != "library.column.artist" && *name != "library.column.album")
        });
        let (scroll, page) = self.window(p, list);
        let picked = self.picked_row(list);
        for n in scroll..self.len(p, list).min(scroll + page) {
            let row = rect(t.rows.x, t.rows.y + (n - scroll) as i32 * p.row_h, t.rows.w, p.row_h);
            if n == picked {
                let shade = if active && self.focus == list { c.selected_bg } else { mix(c.selected_bg, c.normal_bg, 0.5) };
                pen.b.fill(row.x, row.y, row.w, row.h, shade);
            }
            for (i, (text, &(_, x, w))) in self.pane_row(list, n).iter().zip(&cols).enumerate() {
                let cell = rect(x, row.y, w, row.h);
                if i == 0 {
                    pen.left(cell, text, c.normal);
                } else {
                    pen.right(cell, text, pen.dim);
                }
            }
        }
        pen.b.fill(t.rows.x + t.rows.w + p.bar_w + 1, t.header.y, 1, t.header.h + t.rows.h, pen.line);
    }

    /// A line where each column of the header meets the next, which the
    /// mouse takes to make them wider or narrower.
    fn draw_borders(pen: &mut Pen, header: Rect, cols: &[(Column, i32, i32)]) {
        let inner = cols.len().saturating_sub(1);
        for &(_, x, w) in &cols[..inner] {
            pen.b.fill(x + w - 1, header.y + 2, 1, header.h - 4, pen.line);
        }
    }

    /// Where a column carried to `x` would go: a bar between two columns.
    fn draw_drop_place(pen: &mut Pen, header: Rect, cols: &[(Column, i32, i32)], x: i32, color: u32) {
        let i = drop_place(cols, x);
        let edge = cols.get(i).map(|c| c.1).or_else(|| cols.last().map(|c| c.1 + c.2 - 2)).unwrap_or(header.x);
        pen.b.fill(edge.max(header.x), header.y, 2, header.h - 1, color);
    }

    /// A small arrow after the name of the column the table is sorted by:
    /// up for A to Z.
    fn draw_sort_arrow(pen: &mut Pen, header: Rect, (col, x, w): (Column, i32, i32), reverse: bool) {
        let ax = sort_arrow_x(col.right(), (x, w), pen.width(col.label()));
        let mid = header.y + header.h / 2;
        for k in 0..3 {
            let y = if reverse { mid + 1 - k } else { mid - 1 + k };
            pen.b.fill(ax + 2 - k, y, 1 + 2 * k, 1, pen.dim);
        }
    }

    /// The groove of a list's scroll bar, and the player's own thumb in it
    /// when `own_thumb`.
    fn draw_bar(&self, pen: &mut Pen, p: &Parts, list: List, c: &PlColors, own_thumb: bool) {
        let Some(bar) = p.bar(list).filter(|b| b.h > 0) else { return };
        pen.b.fill(bar.x, bar.y, bar.w, bar.h, mix(c.normal, c.normal_bg, 0.88));
        if let Some(t) = self.thumb(p, list).filter(|_| own_thumb) {
            let held = self.dragging.is_some_and(|d| d.0 == list);
            pen.b.fill(t.x + 1, t.y, t.w - 2, t.h, if held { pen.dim } else { pen.line });
        }
    }

    fn draw_table(&self, pen: &mut Pen, p: &Parts, c: &PlColors, active: bool, playing: Option<&str>) {
        let t = p.table;
        let columns = self.table_columns().lay(t.rows, pen.px as i32);
        Self::draw_header(pen, t.header, &columns, |col| (col.label(), col.right()));
        Self::draw_borders(pen, t.header, &columns);
        if let Some(Holding { to: Some(x), .. }) = self.holding {
            Self::draw_drop_place(pen, t.header, &columns, x, c.current);
        }
        if p.panes.is_some() {
            // The artists and the albums above end on it.
            pen.b.fill(t.header.x, t.header.y - 2, t.header.w, 1, pen.line);
        }
        if let Some((sort, reverse)) = self.table_sort() {
            if let Some(&(col, x, w)) = columns.iter().find(|c| c.0.sort() == sort) {
                Self::draw_sort_arrow(pen, t.header, (col, x, w), reverse);
            }
        }
        if self.lib.folders.is_empty() && self.catalog_view().is_none() {
            return Self::draw_empty(pen, p);
        }
        let (scroll, page) = self.window(p, List::Tracks);
        for n in scroll..self.shown.len().min(scroll + page) {
            let track = &self.lib.tracks[self.shown[n]];
            let row = rect(t.rows.x, t.rows.y + (n - scroll) as i32 * p.row_h, t.rows.w, p.row_h);
            if self.selected[n] {
                pen.b.fill(row.x, row.y, row.w, row.h, c.selected_bg);
            }
            let color = if playing == Some(track.path.as_str()) { c.current } else { c.normal };
            for &(col, x, w) in &columns {
                let cell = rect(x, row.y, w, row.h);
                if col.right() {
                    pen.right(cell, &self.cell(track, col), color);
                } else {
                    pen.left(cell, &self.cell(track, col), color);
                }
            }
            if n == self.cursor && active && self.focus == List::Tracks {
                for x in (row.x..row.x + row.w).step_by(2) {
                    pen.b.set(x, row.y, color);
                    pen.b.set(x, row.y + row.h - 1, color);
                }
            }
        }
    }

    /// What the table or the grid says while the library has no folder.
    fn draw_empty(pen: &mut Pen, p: &Parts) {
        let rows = p.table.rows;
        pen.centre(rect(rows.x, rows.y + p.row_h, rows.w, p.row_h), tr!("library.libraryIsEmpty"), pen.dim);
        pen.centre(rect(rows.x, rows.y + 2 * p.row_h, rows.w, p.row_h), tr!("library.addFolderWithMusic"), pen.dim);
    }

    /// The albums view: the lines of tiles in sight, each album's cover
    /// over its title and artist; the picked album is shaded, the one
    /// that plays has its title in the current colour.
    fn draw_grid(&self, pen: &mut Pen, p: &Parts, c: &PlColors, playing: Option<&str>) {
        let Some(g) = p.grid else { return };
        if self.lib.folders.is_empty() {
            return Self::draw_empty(pen, p);
        }
        let (top, page) = self.window(p, List::Tracks);
        let tiles = self.tiles.iter().enumerate().skip(top * g.cols).take(page * g.cols);
        for (i, album) in tiles {
            let (cover, title, artist) = g.cell(i, top);
            if self.tile.as_ref().is_some_and(|(f, n)| album.key() == (f.as_str(), n.as_str())) {
                pen.b.fill(title.x, cover.y - 3, title.w, artist.y + artist.h + 3 - (cover.y - 3), c.selected_bg);
            }
            let first = &self.lib.tracks[album.tracks[0]].path;
            match self.covers.with(first, pen.b.screen_size(cover), |art| art.map(|a| a.map(|a| pen.b.picture(a, cover)))) {
                Some(Some(())) => {}
                Some(None) => pen.no_cover(cover, c.normal_bg),
                None => pen.outline(cover),
            }
            let plays = playing.is_some_and(|now| album.tracks.iter().any(|&t| self.lib.tracks[t].path == now));
            pen.centre(title, album.title(), if plays { c.current } else { c.normal });
            let by = if album.artist.is_empty() { tr!("library.variousArtists") } else { album.artist.as_str() };
            pen.centre(artist, by, pen.dim);
        }
    }

    // --- mouse ----------------------------------------------------------------

    /// The right button went down: the menu is for the row under it.
    pub fn press_right(&mut self, at: Place, x: i32, y: i32) {
        let p = self.parts(at);
        self.menu_for = match () {
            _ if p.views.contains(x, y) => Menu::Lists,
            _ if p.table.header.contains(x, y) => Menu::Columns,
            _ => Menu::Tracks,
        };
        if let Some(n) = self.row_at(&p, List::Views, x, y) {
            self.open_view(self.tree[n].view.clone());
        }
        if let Some(n) = self.row_at(&p, List::Tracks, x, y).filter(|&n| !self.selected[n]) {
            self.select_only(n);
        }
        if let Some(n) = self.tile_at(&p, x, y) {
            self.pick_tile(Some(n));
        }
    }

    /// Shows view `v`; a heading is no view.
    fn open_view(&mut self, v: View) {
        if matches!(v, View::Branch(_)) || v == self.view {
            return;
        }
        self.awaited = None;
        if let View::Catalog(id, node) = &v {
            self.want(id, node);
        }
        (self.view, self.artist, self.album, self.tile) = (v, None, None, None);
        self.list_sort = None;
        self.seed = fastrand::u64(..);
        self.scroll = [self.scroll[List::Views as usize], 0, 0, 0];
        self.focus = if self.has_panes() { List::Artists } else { List::Tracks };
        self.refresh();
    }

    /// Picks the album at `n` in the grid, or none: the shown tracks are
    /// then its own, or all the albums'.
    fn pick_tile(&mut self, n: Option<usize>) {
        self.focus = List::Tracks;
        self.tile = n.and_then(|i| self.tiles.get(i)).map(|a| (a.folder.clone(), a.name.clone()));
        self.refresh();
    }

    /// The picked album's place in the grid.
    fn picked_tile(&self) -> Option<usize> {
        let (f, n) = self.tile.as_ref()?;
        self.tiles.iter().position(|a| a.key() == (f.as_str(), n.as_str()))
    }

    /// The folder of the album picked in the grid.
    pub fn picked_album_folder(&self) -> Option<&str> {
        self.picked_tile().map(|i| self.tiles[i].folder.as_str())
    }

    fn select_only(&mut self, n: usize) {
        self.selected.fill(false);
        self.selected[n] = true;
        (self.cursor, self.anchor) = (n, n);
    }

    fn select_range(&mut self, to: usize) {
        let (a, b) = (self.anchor.min(to), self.anchor.max(to));
        for (i, on) in self.selected.iter_mut().enumerate() {
            *on = i >= a && i <= b;
        }
        self.cursor = to;
    }

    /// The left button went down at `x`, `y`.
    #[allow(clippy::too_many_arguments)]
    pub fn press(&mut self, at: Place, x: i32, y: i32, shift: bool, ctrl: bool, double: bool) -> Reaction {
        self.carry = None;
        let p = self.parts(at);
        if let Some((split, s)) = p.split_at(x, y) {
            // A double click gives the size back to the window.
            if double {
                *self.split_size(split) = 0;
                return Reaction::default();
            }
            self.splitting = Some((split, if split == Split::Left { x - s.x } else { y - s.y }));
            return Reaction { capture: true, run: None };
        }
        if let Some(list) = LISTS.into_iter().find(|&l| p.bar(l).is_some_and(|b| b.contains(x, y))) {
            return self.press_bar(&p, list, y);
        }
        if let Some(n) = self.row_at(&p, List::Views, x, y) {
            self.press_tree(&p, n, x, double);
            return Reaction::default();
        }
        for list in [List::Artists, List::Albums] {
            if let Some(n) = self.row_at(&p, list, x, y) {
                self.pick(list, n);
                return if double { Reaction::run(Command::LibraryPlay) } else { Reaction::default() };
            }
        }
        if p.grid.is_some() {
            let n = self.tile_at(&p, x, y);
            if p.table.rows.contains(x, y) {
                self.pick_tile(n);
            }
            return if double && n.is_some() { Reaction::run(Command::LibraryPlay) } else { Reaction::default() };
        }
        self.press_table(&p, at.px, (x, y), shift, ctrl, double)
    }

    /// A press on row `n` of the views tree at `x`: a branch, the mark of a
    /// node or a double click opens or shuts it; any other row is shown.
    fn press_tree(&mut self, p: &Parts, n: usize, x: i32, double: bool) {
        let r = self.tree[n].clone();
        let rows = p.rows(List::Views).unwrap_or(p.views);
        let mark = Self::mark(p, rows, r.depth);
        let on_mark = x >= mark.x && x < mark.x + mark.w;
        if !matches!(r.view, View::Branch(_)) && !(on_mark && r.fold.is_some()) {
            self.open_view(r.view.clone());
        }
        if r.fold.is_some() && (matches!(r.view, View::Branch(_)) || on_mark || double) {
            self.fold(Node::of(&r.view).expect("a node that folds"));
        }
    }

    /// A press on a list's scroll bar takes hold of its thumb, which comes
    /// under the mouse when it was not.
    fn press_bar(&mut self, p: &Parts, list: List, y: i32) -> Reaction {
        let Some(t) = self.thumb(p, list) else { return Reaction::default() };
        let grab = if y >= t.y && y < t.y + t.h { y - t.y } else { t.h / 2 };
        self.dragging = Some((list, grab));
        self.scroll_thumb_to(p, list, y - grab);
        Reaction { capture: true, run: None }
    }

    /// The mouse moved to `x`, `y` with the button down: a held thumb
    /// follows it, held rows start being carried. True when that changed
    /// what the window shows.
    pub fn drag(&mut self, at: Place, x: i32, y: i32) -> bool {
        if let Some((split, grab)) = self.splitting {
            let p = self.parts(at);
            *self.split_size(split) = match split {
                Split::Left => left_width(at.r.w, x - grab - at.r.x),
                Split::Panes => panes_height(p.lists.h, p.row_h, y - grab - p.lists.y),
            };
            return true;
        }
        if let Some(i) = self.resizing {
            let p = self.parts(at);
            let shown = self.table_columns().lay(p.table.rows, at.px);
            self.table_columns_mut().resize(&shown, i, x, at.px);
            return true;
        }
        if let Some((list, grab)) = self.dragging {
            self.scroll_thumb_to(&self.parts(at), list, y - grab);
            return true;
        }
        if self.holding.is_some() {
            return self.carry_header(x);
        }
        match self.carry {
            Some(Carry::Pressed { x: px, y: py, .. }) => {
                let moved = (x - px).abs().max((y - py).abs()) >= CARRY_SLACK;
                if moved {
                    self.carry = Some(Carry::Moving);
                    self.drop_on = self.plain_at(at, x, y);
                }
                moved
            }
            Some(Carry::Moving) => {
                let now = self.plain_at(at, x, y);
                std::mem::replace(&mut self.drop_on, now) != now
            }
            None => false,
        }
    }

    /// The held column name follows the mouse to `x` once it moved
    /// farther than a click would; true while it is carried.
    fn carry_header(&mut self, x: i32) -> bool {
        let Some(h) = &mut self.holding else { return false };
        let carried = h.to.is_some() || (x - h.from).abs() > CARRY_SLACK;
        if carried {
            h.to = Some(x);
        }
        carried
    }

    /// The plain playlist whose row is at `x`, `y`.
    fn plain_at(&self, at: Place, x: i32, y: i32) -> Option<usize> {
        let n = self.row_at(&self.parts(at), List::Views, x, y)?;
        match self.tree[n].view {
            View::Plain(i) => Some(i),
            _ => None,
        }
    }

    /// Whether letting go of the carried tracks puts them into a playlist.
    pub fn dropping(&self) -> bool {
        self.carrying() && self.drop_on.is_some()
    }

    /// The plain playlist the carried tracks were let go on, once.
    pub fn take_drop(&mut self) -> Option<usize> {
        self.drop_on.take()
    }

    /// Whether the picked tracks are being carried by the mouse.
    pub fn carrying(&self) -> bool {
        self.carry == Some(Carry::Moving)
    }

    /// True once after the picked tracks were carried out by the mouse,
    /// for the window layer to put them where they were let go.
    pub fn take_carried(&mut self) -> bool {
        let moving = self.carry == Some(Carry::Moving);
        if moving {
            (self.carry, self.drop_on) = (None, None);
        }
        moving
    }

    /// The size a gap sets, as dragged.
    fn split_size(&mut self, split: Split) -> &mut i32 {
        match split {
            Split::Left => &mut self.left,
            Split::Panes => &mut self.panes_h,
        }
    }

    /// Which way a press at `x`, `y` resizes something: a gap or a border
    /// of the header; or the one held now, wherever the mouse is.
    pub fn resizes_at(&self, at: Place, x: i32, y: i32) -> Option<Resize> {
        let down = |split| if split == Split::Panes { Resize::Down } else { Resize::Across };
        if let Some((split, _)) = self.splitting {
            return Some(down(split));
        }
        if self.resizing.is_some() {
            return Some(Resize::Across);
        }
        let p = self.parts(at);
        if let Some((split, _)) = p.split_at(x, y) {
            return Some(down(split));
        }
        let border = p.table.header.contains(x, y) && Self::border_at(&self.table_columns().lay(p.table.rows, at.px), x).is_some();
        border.then_some(Resize::Across)
    }

    /// The border of the header at `x`: the column left of it, by its
    /// place among the shown ones. The table's own edges are none.
    fn border_at(shown: &[(Column, i32, i32)], x: i32) -> Option<usize> {
        let inner = shown.len().saturating_sub(1);
        shown[..inner].iter().position(|&(_, cx, cw)| (x - (cx + cw)).abs() <= BORDER_SLACK)
    }

    /// The order the table's header shows, if any: the library's, or a
    /// playlist's own order sorted from the header.
    fn table_sort(&self) -> Option<(Sort, bool)> {
        match self.view {
            View::Albums => None,
            _ if self.has_panes() => Some(self.sort),
            _ => self.list_sort,
        }
    }

    /// A press on the table's header: a border between two columns or the
    /// name of one takes hold.
    fn press_header(&mut self, p: &Parts, px: i32, x: i32) -> Reaction {
        let shown = self.table_columns().lay(p.table.rows, px);
        if let Some(i) = Self::border_at(&shown, x) {
            self.resizing = Some(i);
            return Reaction { capture: true, run: None };
        }
        let Some(&(col, ..)) = shown.iter().find(|&&(_, cx, cw)| x >= cx && x < cx + cw) else {
            return Reaction::default();
        };
        self.holding = Some(Holding { col, from: x, to: None });
        Reaction { capture: true, run: None }
    }

    /// A click on the name of `col` sorts by it. A playlist shown in its
    /// own order goes back to it at the third click.
    fn sort_by_header(&mut self, col: Column) {
        if self.has_panes() {
            self.sort = if self.sort.0 == col.sort() { (self.sort.0, !self.sort.1) } else { (col.sort(), false) };
        } else if self.view != View::Albums {
            self.list_sort = match self.list_sort {
                Some((by, false)) if by == col.sort() => Some((by, true)),
                Some((by, true)) if by == col.sort() => None,
                _ => Some((col.sort(), false)),
            };
        } else {
            return;
        }
        self.refresh();
    }

    /// The held column name let go at `x`: carried, the column moves
    /// there; else it was a click.
    fn let_go_header(&mut self, at: Place, x: i32) {
        let Some(h) = self.holding.take() else { return };
        if h.to.is_none() {
            return self.sort_by_header(h.col);
        }
        let shown = self.table_columns().lay(self.parts(at).table.rows, at.px);
        self.table_columns_mut().move_to(h.col, &shown, drop_place(&shown, x));
    }

    /// A press in the table: on its header, or on its rows, which select.
    fn press_table(&mut self, p: &Parts, px: i32, (x, y): (i32, i32), shift: bool, ctrl: bool, double: bool) -> Reaction {
        if p.table.header.contains(x, y) {
            return self.press_header(p, px, x);
        }
        let Some(n) = self.row_at(p, List::Tracks, x, y) else {
            if p.table.rows.contains(x, y) {
                self.selected.fill(false);
            }
            return Reaction::default();
        };
        self.focus = List::Tracks;
        match (double, shift, ctrl) {
            (true, ..) => {
                self.select_only(n);
                return Reaction::run(Command::LibraryPlay);
            }
            (_, true, _) => self.select_range(n),
            (_, _, true) => {
                self.selected[n] = !self.selected[n];
                (self.cursor, self.anchor) = (n, n);
            }
            _ => {
                // A row already picked keeps the others until the button
                // goes up without carrying them.
                if !self.selected[n] {
                    self.select_only(n);
                }
                self.carry = Some(Carry::Pressed { x, y, row: n });
                return Reaction { capture: true, run: None };
            }
        }
        Reaction::default()
    }

    /// The middle button went down at `x`, `y`: the track under it, or the
    /// picked ones when it is one of them, go to the playlist.
    pub fn press_middle(&mut self, at: Place, x: i32, y: i32) -> Option<Command> {
        let p = self.parts(at);
        if let Some(n) = self.tile_at(&p, x, y) {
            self.pick_tile(Some(n));
            return Some(Command::LibraryEnqueue);
        }
        let n = self.row_at(&p, List::Tracks, x, y)?;
        if !self.selected[n] {
            self.select_only(n);
        }
        Some(Command::LibraryEnqueue)
    }

    /// What Play plays: the picked tracks from the first when there are
    /// several, else all the shown ones from the picked one; as indices
    /// into the library, with where to start.
    pub fn to_play(&self) -> (Vec<usize>, usize) {
        let picked: Vec<usize> = self.shown.iter().zip(&self.selected).filter(|(_, &on)| on).map(|(&i, _)| i).collect();
        if picked.len() > 1 {
            return (picked, 0);
        }
        let at = self.selected.iter().position(|&on| on).unwrap_or(self.cursor);
        (self.shown.clone(), at.min(self.shown.len().saturating_sub(1)))
    }

    /// The left button went up: a row clicked without carrying is the
    /// only one picked.
    pub fn release(&mut self, at: Place, x: i32, y: i32) -> Option<Command> {
        (self.dragging, self.resizing, self.splitting) = (None, None, None);
        self.let_go_header(at, x);
        match self.carry.take() {
            Some(Carry::Pressed { row, .. }) => {
                self.select_only(row);
                return Some(Command::LibraryAudition);
            }
            Some(Carry::Moving) => {
                self.drop_on = self.plain_at(at, x, y);
                return self.drop_on.map(|_| Command::LibraryDropOnPlaylist);
            }
            None => {}
        }
        None
    }

    /// Scrolls the list under the mouse by `steps` wheel notches (up is
    /// positive); the table when it is over none.
    pub fn wheel(&mut self, at: Place, x: i32, y: i32, steps: i32) {
        let p = self.parts(at);
        let over = |l: List| [p.rows(l), p.bar(l)].into_iter().flatten().any(|r| r.contains(x, y));
        let under = [List::Views, List::Artists, List::Albums].into_iter().find(|&l| over(l));
        let list = under.unwrap_or(List::Tracks);
        let (scroll, page) = self.window(&p, list);
        let max = self.len(&p, list).saturating_sub(page);
        let notch = if list == List::Tracks && p.grid.is_some() { 1 } else { 3 };
        self.scroll[list as usize] = scroll.saturating_add_signed(-steps as isize * notch).min(max);
    }

    // --- keys -----------------------------------------------------------------

    /// A key while the window has the keyboard: letters go to the search,
    /// Tab goes to the next list (`shift`: the one before), the arrows move
    /// in the list with the focus, Enter plays (`shift`: enqueues). False
    /// for a key the pane has no use for.
    pub fn key(&mut self, at: Place, key: Key, shift: bool) -> (bool, Option<Command>) {
        let p = self.parts(at);
        match key {
            Key::Char(c) if !c.is_control() => {
                self.query.push(c);
                self.refresh();
            }
            Key::Backspace if !self.query.is_empty() => {
                self.query.pop();
                self.refresh();
            }
            Key::Escape if !self.query.is_empty() => {
                self.query.clear();
                self.refresh();
            }
            Key::Enter => return (true, Some(if shift { Command::LibraryEnqueue } else { Command::LibraryPlay })),
            Key::Tab if self.has_panes() => {
                let order = [List::Artists, List::Albums, List::Tracks];
                let at = order.iter().position(|&l| l == self.focus).unwrap_or(2);
                self.focus = order[(at + if shift { 2 } else { 1 }) % 3];
            }
            Key::Up | Key::Down | Key::Left | Key::Right | Key::PageUp | Key::PageDown | Key::Home | Key::End if p.grid.is_some() => {
                self.navigate_grid(&p, key);
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End => self.navigate(&p, key, shift),
            _ => return (false, None),
        }
        (true, None)
    }

    fn navigate(&mut self, p: &Parts, key: Key, shift: bool) {
        let list = if self.has_panes() { self.focus } else { List::Tracks };
        let (len, page) = (self.len(p, list), self.window(p, list).1);
        if len == 0 {
            return;
        }
        let cur = if list == List::Tracks { self.cursor } else { self.picked_row(list) };
        let to = match key {
            Key::Up => cur.saturating_sub(1),
            Key::Down => cur + 1,
            Key::PageUp => cur.saturating_sub(page),
            Key::PageDown => cur + page,
            Key::Home => 0,
            _ => len - 1,
        }
        .min(len - 1);
        match list {
            List::Tracks if shift => self.select_range(to),
            List::Tracks => self.select_only(to),
            _ => self.pick(list, to),
        }
        self.show_row(p, list, to);
    }

    /// The arrows in the grid: across a tile, up and down a line; the
    /// first press picks the first album.
    fn navigate_grid(&mut self, p: &Parts, key: Key) {
        let (Some(g), len) = (p.grid, self.tiles.len()) else { return };
        if len == 0 {
            return;
        }
        let page = self.window(p, List::Tracks).1 * g.cols;
        let to = match (self.picked_tile(), key) {
            (None, Key::End) => len - 1,
            (None, _) => 0,
            (Some(i), Key::Left) => i.saturating_sub(1),
            (Some(i), Key::Right) => i + 1,
            (Some(i), Key::Up) => i.saturating_sub(g.cols),
            (Some(i), Key::Down) => i + g.cols,
            (Some(i), Key::PageUp) => i.saturating_sub(page),
            (Some(i), Key::PageDown) => i + page,
            (Some(_), Key::Home) => 0,
            (Some(_), _) => len - 1,
        }
        .min(len - 1);
        self.pick_tile(Some(to));
        self.show_row(p, List::Tracks, to / g.cols);
    }

    pub fn select_all(&mut self) {
        self.selected.fill(true);
    }

    /// Shows the smart playlist at `n`.
    #[cfg(test)]
    pub fn open_view_for_tests(&mut self, n: usize) {
        self.open_view(View::Smart(n));
    }

    #[cfg(test)]
    pub fn set_query_for_tests(&mut self, query: &str) {
        self.query = query.into();
        self.refresh();
    }
}

/// The ratings to pick from, best first, each giving its command.
pub fn rate_menu(commands: &[(u8, Command); 6]) -> Vec<crate::menu::MenuItem> {
    commands.iter().rev().map(|&(n, c)| crate::menu::MenuItem::cmd(&rate_label(n), "", c)).collect()
}

/// The commands that rate, by their stars.
pub const RATE: [(u8, Command); 6] = [
    (0, Command::LibraryRate0),
    (1, Command::LibraryRate1),
    (2, Command::LibraryRate2),
    (3, Command::LibraryRate3),
    (4, Command::LibraryRate4),
    (5, Command::LibraryRate5),
];

/// The names popamp-core gives the built-in smart playlists, and the keys
/// of their texts.
const BUILT_IN_SMART: [(&str, &str); 6] = [
    ("Recently added", tr_const!("library.smartRecentlyAdded")),
    ("Last played", tr_const!("library.smartLastPlayed")),
    ("Most played", tr_const!("library.smartMostPlayed")),
    ("Never played", tr_const!("library.smartNeverPlayed")),
    ("Random 50", tr_const!("library.smartRandom50")),
    ("Favourites", tr_const!("library.smartFavourites")),
];

/// A smart playlist's name as shown: a built-in one's in the user's
/// language. The file keeps the English, which views are saved by.
pub fn smart_name(name: &str) -> &str {
    BUILT_IN_SMART.iter().find(|(n, _)| *n == name).map_or(name, |(_, key)| crate::i18n::tr(key))
}

fn rate_label(n: u8) -> String {
    Rating::new(n).map(stars).filter(|s| !s.is_empty()).unwrap_or_else(|| tr!("library.noRating").into())
}

/// A rating as filled and hollow stars out of five; nothing unrated.
fn stars(r: Rating) -> String {
    if r == Rating::NONE {
        return String::new();
    }
    let n = r.stars() as usize;
    "★".repeat(n) + &"☆".repeat(Rating::MAX as usize - n)
}

/// Text drawing for the pane: one font and size, fitted to its cell.
struct Pen<'a, 'b> {
    b: &'a mut Canvas<'b>,
    font: &'a mut Font,
    px: u32,
    /// Grey text and lines.
    dim: u32,
    line: u32,
}

impl Pen<'_, '_> {
    fn width(&mut self, text: &str) -> i32 {
        self.b.text_width(self.font, text, self.px)
    }

    fn fitted(&mut self, text: &str, w: i32) -> String {
        let s = self.b.scale;
        self.font.fit(text, s.px(self.px as i32) as u32, s.px(w.max(0)))
    }

    fn at(&mut self, cell: Rect, x: i32, text: &str, color: u32) {
        let y = cell.y + (cell.h - self.px as i32 - 1) / 2;
        self.b.text(self.font, x, y, text, self.px, color, cell);
    }

    fn left(&mut self, cell: Rect, text: &str, color: u32) {
        let t = self.fitted(text, cell.w - 4);
        self.at(cell, cell.x + 2, &t, color);
    }

    fn right(&mut self, cell: Rect, text: &str, color: u32) {
        let t = self.fitted(text, cell.w - 4);
        let w = self.width(&t);
        self.at(cell, cell.x + cell.w - 2 - w, &t, color);
    }

    /// A one-pixel frame around `r`, where a cover is missing.
    fn outline(&mut self, r: Rect) {
        let (x, y, w, h) = (r.x, r.y, r.w, r.h);
        for (lx, ly, lw, lh) in [(x, y, w, 1), (x, y + h - 1, w, 1), (x, y, 1, h), (x + w - 1, y, 1, h)] {
            self.b.fill(lx, ly, lw, lh, self.line);
        }
    }

    /// The grey logo and "No cover", in place of a cover `r` the track
    /// has none of.
    fn no_cover(&mut self, r: Rect, bg: u32) {
        let (logo, caption) = crate::fileinfo::no_cover_parts(r, self.px as i32 + 3);
        let side = self.b.screen_size(logo).0;
        crate::fileinfo::with_no_cover(side, bg, |b| self.b.picture(b, logo));
        self.centre(caption, tr!("library.noCover"), self.dim);
    }

    fn centre(&mut self, cell: Rect, text: &str, color: u32) {
        let t = self.fitted(text, cell.w - 2);
        let w = self.width(&t);
        self.at(cell, cell.x + (cell.w - w) / 2, &t, color);
    }
}

/// A library track as an entry of the library's queue: its tags' name and
/// length until the player reads them again as it plays.
fn queue_entry(t: &Track) -> Entry {
    let mut e = Entry::new(t.path.clone());
    let name = if t.artist().is_empty() { t.title().to_string() } else { format!("{} - {}", t.artist(), t.title()) };
    e.file_title = Some(name.clone());
    e.display = name;
    e.length_ms = t.length_ms();
    // The catalog gave its tags already, and the user's title wins.
    if popamp_core::library::catalog_of(&t.path).is_some() {
        e.meta = Some(Arc::new(popamp_core::meta::TrackMeta { title: Some(t.title().to_string()), ..t.meta.clone() }));
    }
    e
}

/// Writes `picture` into each of `paths` as its front cover, in place of
/// the old one. Returns the files written and how many could not be.
fn write_covers(picture: &popamp_audio::cover::Picture, paths: &[String]) -> (Vec<String>, usize) {
    let changes = popamp_audio::tags::Changes { fields: Vec::new(), cover: popamp_audio::tags::CoverChange::Set(picture.clone()) };
    let (mut done, mut failed) = (Vec::new(), 0);
    for path in paths {
        match popamp_audio::tags::write(Path::new(path), &changes) {
            Ok(()) => done.push(path.clone()),
            Err(e) => {
                log::warn!("cannot write a cover into {path}: {e}");
                failed += 1;
            }
        }
    }
    (done, failed)
}

// --- the library in the player ------------------------------------------------

/// Which files a scan reads the tags of again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Reread {
    /// Those whose size or change time is not as the library has it, for
    /// the scans that come by themselves.
    #[default]
    Changed,
    /// Every one, for a scan the user asks for.
    Every,
}

/// The tracks the library had before a scan, by path.
#[derive(Debug, Default)]
struct Known {
    tracks: HashMap<String, Track>,
    reread: Reread,
}

impl Known {
    /// What was read from `path` before, when it can stand for its file now.
    fn kept(&self, path: &str, stamp: Stamp) -> Option<&Track> {
        self.tracks.get(path).filter(|old| self.reread == Reread::Changed && old.stamp == stamp)
    }
}

/// What the library's album files listed when they were read: the
/// tracks of the sheet inside each, or none, with the file's stamp then.
fn album_files(tracks: &[Track]) -> popamp_audio::source::Listed {
    let mut listed = popamp_audio::source::Listed::new();
    for t in tracks {
        match popamp_core::cue::split_location(&t.path) {
            Some((file, _)) if !popamp_core::cue::is_cue(file) => {
                listed.entry(file.to_string()).or_insert_with(|| (t.stamp, Vec::new())).1.push(t.path.clone());
            }
            Some(_) => {}
            None if popamp_core::cue::may_carry_sheet(&t.path) => {
                listed.insert(t.path.clone(), (t.stamp, Vec::new()));
            }
            None => {}
        }
    }
    listed
}

/// How many tracks read again a scan reports at a time.
const FOUND_BATCH: usize = 200;

/// Looks through `folders` for audio files. A file that `known` keeps
/// keeps what was read from it before; the tags of the others are read.
/// A track keeps the time the library first saw it.
fn scan(
    id: u64,
    folders: Vec<String>,
    known: Known,
    sources: &Sources,
    cx: &Context,
    stop: &AtomicBool,
    report: &dyn Fn(LibEvent) -> bool,
) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (started, mut done, mut read) = (Instant::now(), 0, 0);
    for folder in folders {
        let files = match sources.of(&folder).expand(&folder, cx) {
            Ok(Some(items)) => items,
            Ok(None) => Vec::new(),
            Err(e) => {
                log::warn!("library: cannot read {folder}: {e}");
                // What the library had there stays until the folder reads again.
                continue;
            }
        };
        let mut found = Vec::with_capacity(files.len());
        let mut fresh = Vec::new();
        for item in files {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let path = item.location;
            // A track of a CUE sheet changes with its sheet.
            let file = popamp_core::cue::split_location(&path).map_or(path.as_str(), |(sheet, _)| sheet);
            let Some(stamp) = Stamp::of(std::path::Path::new(file)) else { continue };
            let track = match known.kept(&path, stamp) {
                Some(old) => old.clone(),
                None => {
                    let meta = sources.of(&path).describe(&path).and_then(Result::ok).unwrap_or_default();
                    let added = known.tracks.get(&path).map_or(now, |o| o.added);
                    let track = Track::new(path, stamp, added, &meta);
                    read += 1;
                    fresh.push(track.clone());
                    if fresh.len() >= FOUND_BATCH && !report(LibEvent::Found(id, std::mem::take(&mut fresh))) {
                        return;
                    }
                    track
                }
            };
            found.push(track);
            done += 1;
            if done % 20 == 0 && !report(LibEvent::Progress(id, done)) {
                return;
            }
        }
        if !report(LibEvent::Folder(id, folder, found)) {
            return;
        }
    }
    log::info!("library scan: {done} tracks, {read} read again, {:.1} s", started.elapsed().as_secs_f32());
    report(LibEvent::Done(id));
}

impl Model {
    /// Looks through the library's folders again, in the background; a
    /// scan under way is given up for the new one, which then rereads
    /// every file when that one did.
    pub fn library_rescan(&mut self, mut reread: Reread) {
        let pane = &mut self.library;
        if let Some(old) = pane.scan.take() {
            old.cancel.store(true, Ordering::Relaxed);
            reread = reread.max(old.reread);
        }
        if pane.lib.folders.is_empty() {
            return;
        }
        pane.scans += 1;
        let (id, cancel) = (pane.scans, Arc::new(AtomicBool::new(false)));
        let folders = pane.lib.folders.clone();
        let known = Known { tracks: pane.lib.tracks.iter().map(|t| (t.path.clone(), t.clone())).collect(), reread };
        let mut cx = self.source_context();
        if reread == Reread::Changed {
            cx.listed = Arc::new(album_files(&self.library.lib.tracks));
        }
        let (events, sources, stop) = (self.events.clone(), self.sources.clone(), cancel.clone());
        let spawned = std::thread::Builder::new().name("popamp-library".into()).spawn(move || {
            crate::background::yield_to_playback();
            scan(id, folders, known, &sources, &cx, &stop, &|ev| events.send(AppEvent::Library(ev)))
        });
        match spawned {
            Ok(_) => self.library.scan = Some(Scan { id, done: 0, cancel, before: self.library.lib.tracks.clone(), reread }),
            Err(e) => log::warn!("cannot start a library scan: {e}"),
        }
    }

    /// With `ml_rescan` on, scans the folders again once `ml_rescan_minutes`
    /// have gone since the last scan ended; called from time to time.
    pub fn library_rescan_if_due(&mut self, now: Instant) {
        if self.library.start_scan_at.is_some_and(|at| now >= at) {
            self.library.start_scan_at = None;
            if self.library.scan.is_none() {
                self.library_rescan(Reread::Changed);
            }
            return;
        }
        let (on, minutes) = (self.settings().ml_rescan, self.settings().ml_rescan_minutes);
        let pane = &self.library;
        if on && pane.scan.is_none() && now.duration_since(pane.scanned_at).as_secs() >= u64::from(minutes) * 60 {
            self.library_rescan(Reread::Changed);
        }
    }

    pub fn on_library(&mut self, ev: LibEvent) {
        let ev = match ev {
            LibEvent::Cover(ask, art) => return self.library.covers.put(ask, art),
            LibEvent::Browsed(b) => return self.on_browsed(b),
            LibEvent::CatalogCover(location, here) => return self.catalog_cover_came(location, here),
            ev => ev,
        };
        let pane = &mut self.library;
        let id = match &ev {
            LibEvent::Progress(id, _) | LibEvent::Folder(id, ..) | LibEvent::Found(id, _) | LibEvent::Done(id) => *id,
            LibEvent::Covers(done, failed) => return self.covers_written(done, *failed),
            LibEvent::Organized(out, copy) => return self.organized(out, *copy),
            LibEvent::Cover(..) | LibEvent::Browsed(_) | LibEvent::CatalogCover(..) => unreachable!("handled above"),
        };
        if pane.scan.as_ref().is_none_or(|s| s.id != id) {
            return;
        }
        match ev {
            LibEvent::Progress(_, done) => pane.scan.as_mut().unwrap().done = done,
            LibEvent::Found(_, tracks) => {
                pane.lib.upsert(tracks);
                pane.changed();
                self.playlist_follows_library();
                if self.library.saved_at.elapsed() >= SAVE_WHILE_SCANNING {
                    self.save_library();
                }
            }
            LibEvent::Folder(_, folder, found) => {
                if pane.lib.folders.contains(&folder)
                    && pane.lib.tracks.iter().filter(|t| popamp_core::library::is_under(&t.path, &folder)).ne(&found)
                {
                    pane.lib.replace_folder(&folder, found);
                    pane.changed();
                    self.playlist_follows_library();
                    self.save_library();
                }
            }
            LibEvent::Done(_) => {
                pane.scanned_at = Instant::now();
                let before = pane.scan.take().map(|s| s.before).unwrap_or_default();
                self.save_library();
                self.follow_moves(&before);
            }
            LibEvent::Covers(..) | LibEvent::Organized(..) | LibEvent::Cover(..) | LibEvent::Browsed(_) | LibEvent::CatalogCover(..) => {}
        }
    }

    /// A picture was let go on the library over `targets`: asks before it
    /// goes into their files as their cover. Only the formats Popamp
    /// writes tags into take it; a CUE sheet's tracks do not.
    pub fn library_cover_dropped(&mut self, image: &str, targets: Vec<String>) {
        if std::fs::read(image).ok().and_then(popamp_audio::tags::picture).is_none() {
            return self.flash(tr!("library.notAPicture"));
        }
        let writable = |p: &String| popamp_core::cue::split_location(p).is_none() && popamp_audio::tags::named_editable(Path::new(p));
        let paths: Vec<String> = targets.into_iter().filter(writable).collect();
        if paths.is_empty() {
            return self.flash(tr!("library.noCoverFits"));
        }
        self.request_dialog(DialogKind::WriteCover { image: image.to_string(), paths });
    }

    /// Writes the picture at `image` into `paths` as their cover, away
    /// from the window; `LibEvent::Covers` tells when it is done.
    pub fn library_write_cover(&mut self, image: &str, paths: Vec<String>) {
        let Some(picture) = std::fs::read(image).ok().and_then(popamp_audio::tags::picture) else {
            return self.flash(tr!("library.notAPicture"));
        };
        let events = self.events.clone();
        let spawned = std::thread::Builder::new().name("popamp-cover".into()).spawn(move || {
            let (done, failed) = write_covers(&picture, &paths);
            events.send(AppEvent::Library(LibEvent::Covers(done, failed)));
        });
        if let Err(e) = spawned {
            log::warn!("cannot start writing covers: {e}");
        }
    }

    /// The files that took a new cover are read again; says how it went.
    fn covers_written(&mut self, done: &[String], failed: usize) {
        for path in done {
            self.library.covers.forget(path);
            self.tags_changed(path);
        }
        let text = match failed {
            0 => trn!(done.len(), "library.coverWrittenToNFiles"),
            _ => trn!(done.len(), "library.coverWrittenSomeFailed", failed),
        };
        self.flash(text);
    }

    /// Hands the plays and ratings of the files gone since `before` to
    /// the same files found under new names, and ages those of the rest.
    fn follow_moves(&mut self, before: &[Track]) {
        let now: std::collections::HashSet<&str> = self.library.lib.tracks.iter().map(|t| t.path.as_str()).collect();
        let was: std::collections::HashSet<&str> = before.iter().map(|t| t.path.as_str()).collect();
        let gone: Vec<Track> = before.iter().filter(|t| !now.contains(t.path.as_str())).cloned().collect();
        let arrived: Vec<Track> = self.library.lib.tracks.iter().filter(|t| !was.contains(t.path.as_str())).cloned().collect();
        let moved = popamp_core::library::moves(&gone, &arrived);
        self.tidy_stats(&moved, popamp_core::stats::KEEP_MISSING);
    }

    /// Brings the plays and ratings up to date with the files on disk;
    /// see [`popamp_core::stats::Stats::tidy`].
    fn tidy_stats(&mut self, moved: &[(String, String)], keep: u64) {
        let on_disk = |p: &str| std::path::Path::new(popamp_core::cue::split_location(p).map_or(p, |(file, _)| file)).exists();
        let stats = &mut self.library.lib.stats;
        stats.tidy(moved, on_disk, popamp_core::history::now(), keep);
        if let Err(e) = stats.save(&self.paths.stats_file()) {
            log::warn!("cannot save the play counts: {e}");
        }
    }

    /// Forgets the plays and ratings of every file not there now; how many.
    pub fn forget_missing_stats(&mut self) -> usize {
        let before = self.library.lib.stats.len();
        self.tidy_stats(&[], 0);
        before - self.library.lib.stats.len()
    }

    pub(crate) fn save_library(&mut self) {
        self.library.saved_at = Instant::now();
        if let Err(e) = self.library.lib.save(&self.paths.library_file()) {
            log::warn!("cannot save the library: {e}");
        }
    }

    /// Where the folder dialog opens: in the folder that holds the one
    /// added last, so its neighbours are a click away.
    pub(crate) fn library_start(&self) -> Option<PathBuf> {
        let last = Path::new(self.library.lib.folders.last()?);
        last.parent().filter(|p| p.is_dir()).map(Path::to_path_buf)
    }

    /// Takes the picked folders into the library and reads them.
    pub fn library_add_folders(&mut self, picked: &[String]) {
        let picked: Vec<&str> = picked.iter().map(|f| f.trim()).filter(|f| !f.is_empty()).collect();
        if picked.is_empty() {
            return;
        }
        let mut added = false;
        for folder in &picked {
            added |= self.library.lib.add_folder(folder);
        }
        if !added {
            return self.flash(if picked.len() == 1 { tr!("library.folderIsThereAlready") } else { tr!("library.foldersAreThereAlready") });
        }
        self.library.changed();
        self.save_library();
        self.library_rescan(Reread::Changed);
    }

    /// Takes the folder on screen out of the library; its files stay.
    pub fn library_remove_folder(&mut self) {
        let Some(folder) = self.library.folder().map(str::to_string) else { return };
        self.library_remove_folder_at(&folder);
    }

    /// Takes `folder` out of the library with its tracks.
    pub fn library_remove_folder_at(&mut self, folder: &str) {
        self.library.lib.remove_folder(folder);
        self.library.changed();
        self.save_library();
        // A scan under way would bring the folder's tracks back.
        if self.library.scan.is_some() {
            self.library_rescan(Reread::Changed);
        }
    }

    /// Plays the picked tracks in place of the playlist, or adds them to it.
    /// Adds the picked tracks to the playlist.
    pub fn library_add(&mut self, mode: AddMode) {
        let picked = self.library.picked();
        let n = picked.len();
        if n == 0 {
            return;
        }
        let local = self.library.catalog_view().is_none() && !picked.iter().any(|p| popamp_core::playlist::is_url(p));
        if local {
            // The library's scan found these files and their CUE sheets
            // already: a look at the disk for each again took seconds.
            let items = picked.into_iter().map(|location| popamp_core::plformats::Item { location, ..Default::default() });
            self.on_expanded(items.collect(), mode);
        } else {
            self.add(picked, mode);
        }
        self.flash(if mode == AddMode::PlayNext { trn!(n, "library.nTracksPlayNext") } else { trn!(n, "library.nTracksToPlaylist") });
    }

    /// Plays in the library itself, apart from the playlist: the picked
    /// tracks, or the shown ones from the picked one on. The track that is
    /// paused goes on instead.
    pub fn library_play(&mut self) {
        let (tracks, at) = self.library.to_play();
        let Some(&first) = tracks.get(at) else { return };
        let path = &self.library.lib.tracks[first].path;
        let paused_here = self.state() == PlayState::Paused && self.source == Source::Library;
        if paused_here && self.playing_entry().is_some_and(|e| &e.location == path) {
            self.play();
            return;
        }
        let entries = tracks.iter().map(|&i| queue_entry(&self.library.lib.tracks[i]));
        self.lib_queue.clear();
        self.lib_queue.extend(entries);
        self.play_in(Source::Library, at);
    }

    /// A click on a track while the library plays plays that track.
    pub fn library_audition(&mut self) {
        if self.source == Source::Library && self.state() == PlayState::Playing {
            self.library_play();
        }
    }

    /// The menu of where the right button went down: the views', or the
    /// tracks'.
    pub fn library_menu(&self) -> Vec<crate::menu::MenuItem> {
        match self.library.menu_for {
            Menu::Lists => self.lists_menu(),
            Menu::Tracks => self.tracks_menu(),
            Menu::Columns => self.columns_menu(),
        }
    }

    /// Every column, ticked when the table shows it.
    fn columns_menu(&self) -> Vec<crate::menu::MenuItem> {
        use crate::menu::MenuItem;
        let cols = self.library.table_columns();
        let on = |shelf: Shelf| -> Vec<MenuItem> {
            let of = Column::ALL.into_iter().filter(|c| c.about().shelf == shelf);
            of.map(|c| MenuItem::cmd(crate::i18n::tr(c.about().menu), "", c.about().toggle).checked(cols.has(c))).collect()
        };
        let mut items = on(Shelf::Main);
        items.push(MenuItem::sep());
        items.extend(Shelf::SUBMENUS.map(|s| MenuItem::sub(s.label(), on(s))));
        items.extend([MenuItem::sep(), MenuItem::cmd(tr!("library.menu.resetColumns"), "", Command::LibraryColumnsReset)]);
        items
    }

    /// Runs a command of the menu of columns; false for any other.
    pub fn library_column_command(&mut self, c: Command) -> bool {
        match (c, Column::toggled_by(c)) {
            (Command::LibraryColumnsReset, _) => *self.library.table_columns_mut() = self.library.first_columns(),
            (_, Some(col)) => self.library.table_columns_mut().toggle(col),
            _ => return false,
        }
        self.keep_library_layout();
        true
    }

    /// Keeps the table's columns, the first ones as none, and the left
    /// panel's width in the settings, once they changed.
    pub fn keep_library_layout(&mut self) {
        // A catalog's columns are kept in its plug-in's settings.
        if let Some(c) = self.library.catalog_view().and_then(|(id, _)| self.library.catalog(id)) {
            let setting = if c.columns == c.first { String::new() } else { c.columns.to_setting() };
            let id = c.id.clone();
            if self.config.plugins().limit(&id, catalogs::COLUMNS).unwrap_or("") != setting {
                self.config.set_plugin_limit(&id, catalogs::COLUMNS, &setting);
            }
        }
        let cols = &self.library.columns;
        let setting = if *cols == Columns::default() { String::new() } else { cols.to_setting() };
        if self.settings().ml_columns != setting {
            self.settings_mut().ml_columns = setting;
        }
        let (left, panes_h) = (self.library.left, self.library.panes_h);
        if self.settings().ml_left != left {
            self.settings_mut().ml_left = left;
        }
        if self.settings().ml_panes != panes_h {
            self.settings_mut().ml_panes = panes_h;
        }
    }

    /// What is done with the picked tracks.
    fn tracks_menu(&self) -> Vec<crate::menu::MenuItem> {
        use crate::menu::MenuItem;
        let mut items = vec![
            MenuItem::cmd(tr!("library.menu.play"), "Enter", Command::LibraryPlay),
            MenuItem::cmd(tr!("library.menu.enqueue"), "Shift+Enter", Command::LibraryEnqueue),
            MenuItem::cmd(tr!("library.menu.playNext"), "", Command::LibraryPlayNext),
        ];
        if !self.library.selected_paths().is_empty() {
            items.extend([
                MenuItem::sep(),
                MenuItem::sub(tr!("library.menu.rate"), rate_menu(&RATE)),
                MenuItem::cmd(tr!("library.menu.fileInfo"), "", Command::LibraryFileInfo),
                MenuItem::cmd(tr!("menu.playlist.editTags"), "", Command::LibraryEditTags),
            ]);
            if let Some(n) = self.library.plain_index() {
                let name = &self.library.plain[n].name;
                items.push(MenuItem::cmd(&tr!("library.menu.removeFromName", name), "", Command::LibraryPlaylistRemoveTracks));
            }
            if self.library.renamable().is_some() {
                items.push(MenuItem::cmd(tr!("library.menu.rename"), "", Command::LibraryRenameTrack));
            }
            if self.library.selected_paths().iter().any(|p| popamp_core::playlist::is_file(p)) {
                items.push(MenuItem::cmd(tr!("menu.playlist.organizeFiles"), "", Command::LibraryOrganizeFiles));
                items.push(MenuItem::cmd(tr!("menu.buttons.deleteSelectedFiles"), "", Command::LibraryDeleteFiles));
            }
        }
        if self.library.picked_album_folder().is_some() {
            items.extend([MenuItem::sep(), MenuItem::cmd(tr!("library.menu.openFolder"), "", Command::LibraryOpenFolder)]);
        }
        items
    }

    /// Shows the picked album's folder in the desktop's file manager.
    pub fn library_open_folder(&mut self) {
        let Some(folder) = self.library.picked_album_folder().map(str::to_string) else { return };
        if let Err(e) = crate::update::open_page(&folder) {
            log::warn!("cannot open {folder}: {e}");
            self.flash(tr!("library.cannotOpenFolder"));
        }
    }

    /// The folders and the smart playlists.
    fn lists_menu(&self) -> Vec<crate::menu::MenuItem> {
        use crate::menu::MenuItem;
        let mut items = vec![MenuItem::cmd(tr!("library.menu.newPlaylist"), "", Command::LibraryPlaylistNew)];
        if let Some(n) = self.library.plain_index() {
            let name = &self.library.plain[n].name;
            items.push(MenuItem::cmd(&tr!("library.menu.renameName", name), "", Command::LibraryPlaylistRename));
            items.push(MenuItem::cmd(&tr!("library.menu.deleteName", name), "", Command::LibraryPlaylistDelete));
            items.push(MenuItem::cmd(tr!("menu.playlist.removeDuplicates"), "", Command::LibraryPlaylistRemoveDuplicates));
            items.push(MenuItem::cmd(tr!("menu.buttons.removeMissingFiles"), "", Command::LibraryPlaylistRemoveMissing));
        }
        items.extend([MenuItem::sep(), MenuItem::cmd(tr!("library.menu.newSmartPlaylist"), "", Command::LibrarySmartNew)]);
        if !self.library.query.trim().is_empty() {
            items.push(MenuItem::cmd(tr!("library.menu.saveSearchAsSmartPlaylist"), "", Command::LibrarySmartFromSearch));
        }
        if let Some(list) = self.library.smart_view() {
            items.push(MenuItem::cmd(&tr!("library.menu.editName", name = smart_name(&list.name)), "", Command::LibrarySmartEdit));
            items.push(MenuItem::cmd(&tr!("library.menu.deleteName", name = smart_name(&list.name)), "", Command::LibrarySmartDelete));
        }
        items.extend([
            MenuItem::sep(),
            MenuItem::cmd(tr!("library.menu.addFolder"), "", Command::LibraryAddFolder),
            MenuItem::cmd(tr!("library.menu.rescanFolders"), "", Command::LibraryRescan),
        ]);
        if let Some(folder) = self.library.folder() {
            items.push(MenuItem::cmd(
                &tr!("library.menu.removeNameFromLibrary", name = folder_label(folder)),
                "",
                Command::LibraryRemoveFolder,
            ));
        }
        if let Some((id, node)) = self.library.catalog_view() {
            let name = self.library.catalog_label(id, node);
            items.extend([MenuItem::sep(), MenuItem::cmd(&tr!("library.menu.refreshName", name), "", Command::LibraryCatalogRefresh)]);
        }
        let maximized = MenuItem::cmd(tr!("library.menu.maximized"), "", Command::ToggleLibraryMaximize).checked(self.settings().ml_max);
        items.extend([MenuItem::sep(), maximized]);
        items
    }

    /// Opens File info on the first selected track.
    pub fn library_file_info(&mut self) {
        let Some(path) = self.library.selected_paths().into_iter().next() else { return };
        let mut entry = popamp_core::playlist::Entry::new(path.clone());
        entry.meta = self.sources.of(&path).describe(&path).and_then(Result::ok).map(Arc::new);
        self.info_file = Some(entry);
        self.tag_files.clear();
        self.ui.push(UiReq::Panel(PanelKind::FileInfo));
    }

    /// Popamp changed the tags of the file at `path`: a library track of
    /// it reads them again, keeping when it was added.
    pub(crate) fn library_retag(&mut self, path: &str) {
        let Some(i) = self.library.lib.tracks.iter().position(|t| t.path == path) else { return };
        let Some(stamp) = Stamp::of(std::path::Path::new(path)) else { return };
        let meta = self.sources.of(path).describe(path).and_then(Result::ok).unwrap_or_default();
        let added = self.library.lib.tracks[i].added;
        self.library.lib.tracks[i] = Track::new(path.to_string(), stamp, added, &meta);
        // Its cover may be another now.
        self.library.shown_cover.forget();
        self.library.changed();
        self.save_library();
    }

    /// Opens the smart playlist editor on `editing`.
    fn edit_smart(&mut self, editing: Editing) {
        self.library.editing = Some(editing);
        self.ui.push(UiReq::Panel(PanelKind::SmartPlaylist));
    }

    pub fn library_smart_new(&mut self) {
        self.edit_smart(Editing { index: None, list: SmartList { name: tr!("library.newSmartPlaylist").into(), ..SmartList::default() } });
    }

    /// A new smart playlist of the tracks the search finds.
    pub fn library_smart_from_search(&mut self) {
        let query = self.library.query.trim().to_string();
        let Ok(test) = Test::from_text(Field::Any, Op::Has, &query) else { return };
        let list = SmartList { name: query, rules: vec![Rule::Test(test)], ..SmartList::default() };
        self.edit_smart(Editing { index: None, list });
    }

    pub fn library_smart_edit(&mut self) {
        let Some(n) = self.library.smart_index() else { return };
        self.edit_smart(Editing { index: Some(n), list: self.library.smart[n].clone() });
    }

    pub fn library_smart_delete(&mut self) {
        if let Some(index) = self.library.smart_index() {
            self.request_dialog(DialogKind::DeleteSmart { index });
        }
    }

    /// Puts `list` in place of the smart playlist at `index`, or after the
    /// others, writes them and shows it.
    pub fn save_smart(&mut self, index: Option<usize>, list: SmartList) {
        let smart = &mut self.library.smart;
        let n = match index.filter(|&n| n < smart.len()) {
            Some(n) => {
                smart[n] = list;
                n
            }
            None => {
                smart.push(list);
                smart.len() - 1
            }
        };
        self.write_smart();
        self.library.view = View::Smart(n);
        self.library.changed();
    }

    pub fn library_smart_remove(&mut self, index: usize) {
        if index < self.library.smart.len() {
            self.library.smart.remove(index);
            self.write_smart();
            // The lists after it moved up a place.
            self.library.view = View::All;
            self.library.changed();
        }
    }

    fn write_smart(&self) {
        let file = self.paths.smart_file();
        if let Err(e) = popamp_core::smart::save(&file, &self.library.smart) {
            log::warn!("cannot write {}: {e}", file.display());
        }
    }

    /// Rates the tracks selected in the library. The rows stay where
    /// they are, even in rating order, so the selection holds.
    pub fn library_rate(&mut self, stars: u8) {
        self.rate(&self.library.selected_paths(), stars);
    }

    /// Gives the files at `paths` `stars`, kept with their play counts.
    pub fn rate(&mut self, paths: &[String], stars: u8) {
        let Some(rating) = Rating::new(stars) else { return };
        let file = self.paths.stats_file();
        for path in paths {
            self.library.lib.stats.rate(&file, path, rating);
        }
        self.library.recount();
    }

    // --- plain playlists ---------------------------------------------------------

    /// Makes an empty playlist called `name` and shows it; none when the
    /// name is no file name or another list has it.
    pub fn library_playlist_new(&mut self, name: &str) {
        let Some(name) = self.free_name(name, None) else { return };
        let list = PlainList { name, tracks: Vec::new() };
        self.write_plain(&list);
        self.library.plain.push(list);
        self.sort_plain(self.library.plain.len() - 1);
    }

    /// The list at `index` is called `name` from now on.
    pub fn library_playlist_rename(&mut self, index: usize, name: &str) {
        let Some(name) = self.free_name(name, Some(index)) else { return };
        let Some(list) = self.library.plain.get_mut(index) else { return };
        let old = list.file(&self.paths.playlists_dir());
        list.name = name;
        let list = list.clone();
        self.write_plain(&list);
        if old != list.file(&self.paths.playlists_dir()) {
            let _ = std::fs::remove_file(old);
        }
        self.sort_plain(index);
    }

    /// `name` cleaned for a file, unless a list other than `index` has it.
    fn free_name(&mut self, name: &str, index: Option<usize>) -> Option<String> {
        let name = plain::clean_name(name)?;
        let taken = self.library.plain.iter().enumerate().any(|(i, l)| Some(i) != index && l.name.eq_ignore_ascii_case(&name));
        if taken {
            self.flash(tr!("library.playlistNameTaken", name));
            return None;
        }
        Some(name)
    }

    /// Puts the list at `index` in its place by name and shows it.
    fn sort_plain(&mut self, index: usize) {
        let name = self.library.plain[index].name.clone();
        self.library.plain.sort_by_key(|l| l.name.to_lowercase());
        let n = self.library.plain.iter().position(|l| l.name == name).unwrap_or(0);
        self.library.view = View::Plain(n);
        self.library.changed();
    }

    pub fn library_playlist_remove(&mut self, index: usize) {
        if index >= self.library.plain.len() {
            return;
        }
        let list = self.library.plain.remove(index);
        if let Err(e) = std::fs::remove_file(list.file(&self.paths.playlists_dir())) {
            log::warn!("cannot delete the playlist {}: {e}", list.name);
        }
        self.library.view = View::All;
        self.library.changed();
    }

    /// The picked tracks go at the end of the list they were let go on.
    pub fn library_drop_on_playlist(&mut self) {
        let Some(n) = self.library.take_drop() else { return };
        let picked = self.library.picked();
        let Some(list) = self.library.plain.get_mut(n) else { return };
        if list.add(picked) > 0 {
            let list = list.clone();
            self.write_plain(&list);
            // The tracks on screen keep their selection unless they are the list's.
            if self.library.plain_index() == Some(n) {
                self.library.changed();
            } else {
                self.library.recount();
            }
        }
    }

    /// The selected tracks leave the plain playlist on screen; the
    /// library keeps them.
    pub fn library_playlist_remove_tracks(&mut self) {
        let gone = self.library.selected_paths();
        self.edit_plain(|list, _| list.remove(&gone));
    }

    /// Changes the plain playlist on screen with `edit`, which may read
    /// the library, and keeps it.
    pub fn edit_plain(&mut self, edit: impl FnOnce(&mut PlainList, &Library)) {
        let Some(n) = self.library.plain_index() else { return };
        let mut list = self.library.plain[n].clone();
        edit(&mut list, &self.library.lib);
        self.write_plain(&list);
        self.library.plain[n] = list;
        self.library.changed();
    }

    fn write_plain(&self, list: &PlainList) {
        if let Err(e) = list.save(&self.paths.playlists_dir()) {
            log::warn!("cannot write the playlist {}: {e}", list.name);
        }
    }
}

/// What the library's table shows its tracks for: when it changes, the
/// table starts at its top; when only the library changes, it stays.
#[derive(Debug, Clone, PartialEq)]
struct Showing {
    view: View,
    query: String,
    sort: (Sort, bool),
    list_sort: Option<(Sort, bool)>,
    artist: Option<String>,
    album: Option<String>,
    tile: Option<(String, String)>,
}

/// Folders and the names of the folders right inside them, as
/// `LibraryPane::folders_inside` finds them.
type FoldersInside = HashMap<PathBuf, BTreeSet<std::ffi::OsString>>;

/// The folders right inside `folder` that hold tracks, in natural order.
fn folders_in(inside: &FoldersInside, folder: &str) -> Vec<String> {
    let base = Path::new(folder);
    let mut out: Vec<String> = inside.get(base).into_iter().flatten().map(|name| base.join(name).to_string_lossy().into_owned()).collect();
    out.sort_by(|a, b| popamp_core::text::natural_cmp(a, b));
    out
}

#[cfg(test)]
mod tests {

    use super::*;
    use popamp_core::meta::TrackMeta;

    const R: Rect = rect(0, 0, 400, 300);
    const PX: i32 = 10;
    /// With the classic skin's thumb, 8 by 18.
    const AT: Place = Place { r: R, px: PX, thumb: Some((8, 18)) };

    fn track(path: &str, artist: &str, album: &str, title: &str) -> Track {
        let meta = TrackMeta { artist: Some(artist.into()), album: Some(album.into()), title: Some(title.into()), ..TrackMeta::default() };
        Track { path: path.into(), meta, ..Track::default() }
    }

    /// The pane showing its albums: Alpha's First and Beta's Second from
    /// /music, Gamma's Third from /more, two tiles a line.
    fn albums_pane() -> LibraryPane {
        let mut p = pane();
        p.open_view(View::Albums);
        p
    }

    /// The middle of the cover of tile `i` at `AT`.
    fn tile_point(p: &LibraryPane, i: usize) -> (i32, i32) {
        let (cover, ..) = p.parts(AT).grid.expect("a grid").cell(i, 0);
        (cover.x + cover.w / 2, cover.y + cover.h / 2)
    }

    #[test]
    fn the_albums_row_follows_all_music_and_shows_every_album_as_a_tile() {
        let p = albums_pane();
        assert_eq!(p.tree[..2].iter().map(|r| r.view.clone()).collect::<Vec<_>>(), [View::All, View::Albums]);
        let titles: Vec<&str> = p.tiles.iter().map(Album::title).collect();
        assert_eq!(titles, ["First", "Second", "Third"]);
        assert_eq!((p.shown.len(), p.parts(AT).panes), (4, None), "all the tracks, and no artists or albums panes");
    }

    #[test]
    fn a_click_on_a_tile_picks_its_album_and_a_double_click_plays_it() {
        let mut p = albums_pane();
        let (x, y) = tile_point(&p, 0);
        assert_eq!(p.press(AT, x, y, false, false, false), Reaction::default());
        assert_eq!(p.picked(), ["/music/1.mp3", "/music/2.mp3"]);
        assert_eq!(p.press(AT, x, y, false, false, true).run, Some(Command::LibraryPlay));
        assert_eq!(p.to_play(), (vec![0, 1], 0), "the album from its first track");
        let (x, y) = tile_point(&p, 3);
        p.press(AT, x, y, false, false, false);
        assert_eq!((p.tile.as_ref(), p.picked().len()), (None, 4), "a click past the last album picks none");
    }

    #[test]
    fn the_middle_button_enqueues_the_album_under_it_and_the_right_one_picks_it() {
        let mut p = albums_pane();
        let (x, y) = tile_point(&p, 2);
        assert_eq!(p.press_middle(AT, x, y), Some(Command::LibraryEnqueue));
        assert_eq!(p.picked(), ["/more/4.mp3"]);
        let (x, y) = tile_point(&p, 1);
        p.press_right(AT, x, y);
        assert_eq!((p.picked_album_folder(), p.menu_for), (Some("/music"), Menu::Tracks));
    }

    #[test]
    fn with_the_option_a_playlist_shows_its_artists_and_albums_in_its_own_order() {
        let mut p = pane();
        let tracks = vec!["/more/4.mp3".into(), "/music/2.mp3".into(), "/music/1.mp3".into()];
        p.plain = vec![PlainList { name: "Mine".into(), tracks }];
        p.recount();
        p.open_view(View::Plain(0));
        assert_eq!(p.parts(AT).panes, None, "off unless asked for");
        p.set_list_panes(true);
        assert!(p.parts(AT).panes.is_some());
        let names = |rows: &[GroupRow]| rows.iter().map(|g| g.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&p.artists), ["Alpha", "Gamma"], "only the playlist's artists");
        p.pick(List::Artists, 1);
        assert_eq!(titles(&p), ["Two", "One"], "Alpha's tracks, as the playlist has them");
        assert_eq!(names(&p.albums), ["First"]);
        p.set_list_panes(false);
        assert_eq!((p.parts(AT).panes, titles(&p)), (None, vec!["Four", "Two", "One"]), "off again: the whole playlist");
    }

    #[test]
    fn the_search_leaves_the_albums_with_a_track_that_matches() {
        let mut p = albums_pane();
        p.set_query_for_tests("three");
        assert_eq!(p.tiles.iter().map(Album::title).collect::<Vec<_>>(), ["Second"]);
    }

    #[test]
    fn the_arrows_go_across_the_tiles_and_down_a_line() {
        let mut p = albums_pane();
        let press = |p: &mut LibraryPane, k| {
            p.key(AT, k, false);
            p.picked_tile()
        };
        assert_eq!(press(&mut p, Key::Down), Some(0), "the first press picks the first album");
        assert_eq!(press(&mut p, Key::Right), Some(1));
        assert_eq!(press(&mut p, Key::Down), Some(2), "a line down, held at the last album");
        assert_eq!(press(&mut p, Key::Up), Some(0));
        assert_eq!(p.key(AT, Key::Enter, false), (true, Some(Command::LibraryPlay)));
    }

    #[test]
    fn the_wheel_scrolls_the_grid_a_line_a_notch() {
        let mut p = pane();
        p.lib.tracks = (0..12).map(|i| track(&format!("/music/{i}/1.mp3"), "A", &format!("Album {i}"), "x")).collect();
        p.open_view(View::Albums);
        p.refresh();
        let (x, y) = tile_point(&p, 0);
        p.wheel(AT, x, y, -1);
        assert_eq!(p.window(&p.parts(AT), List::Tracks).0, 1);
    }

    #[test]
    fn the_albums_view_comes_back_after_a_restart() {
        let p = albums_pane();
        let (open, view) = p.tree_state();
        assert_eq!(view, "albums");
        let mut again = pane();
        again.restore_tree_state(&open, &view);
        assert_eq!(again.view, View::Albums);
    }

    #[test]
    fn a_picture_let_go_on_a_tile_is_for_every_track_of_its_album() {
        let mut p = albums_pane();
        let (x, y) = tile_point(&p, 0);
        assert_eq!(p.cover_drop_targets(AT, x, y), ["/music/1.mp3", "/music/2.mp3"]);
    }

    fn pane() -> LibraryPane {
        LibraryPane::new(Library {
            folders: vec!["/music".into(), "/more".into()],
            tracks: vec![
                track("/music/1.mp3", "Alpha", "First", "One"),
                track("/music/2.mp3", "Alpha", "First", "Two"),
                track("/music/3.mp3", "Beta", "Second", "Three"),
                track("/more/4.mp3", "Gamma", "Third", "Four"),
            ],
            ..Library::default()
        })
    }

    fn titles(p: &LibraryPane) -> Vec<&str> {
        p.shown.iter().map(|&i| p.lib.tracks[i].title()).collect()
    }

    fn click(p: &mut LibraryPane, at: Rect, row: i32) -> Reaction {
        p.press(AT, at.x + 5, at.y + row * (PX + 3) + 2, false, false, false)
    }

    fn type_text(p: &mut LibraryPane, text: &str) {
        for c in text.chars() {
            p.key(AT, Key::Char(c), false);
        }
    }

    #[test]
    fn the_parts_fill_the_rectangle_without_overlap() {
        let p = Parts::new(AT, true, false, 0, 0);
        let [artists, albums] = p.panes.unwrap();
        assert!(p.views.x + p.views.w < p.search.x && p.search.y + p.search.h < artists.header.y);
        assert!(artists.rows.x + artists.rows.w < albums.rows.x && albums.rows.y == artists.rows.y, "side by side");
        assert!(artists.rows.y + artists.rows.h < p.table.header.y, "the table under them");
        for list in [List::Views, List::Artists, List::Albums, List::Tracks] {
            let (rows, bar) = (p.rows(list).unwrap(), p.bar(list).unwrap());
            assert_eq!((bar.x, bar.y, bar.w, bar.h), (rows.x + rows.w, rows.y, 8, rows.h), "{list:?}: a bar of its own at its right");
        }
        let bar = |list| p.bar(list).map(|b| b.x + b.w);
        assert_eq!((bar(List::Albums), bar(List::Tracks)), (Some(R.w), Some(R.w)));
        assert!(bar(List::Views).unwrap() < p.search.x && bar(List::Artists).unwrap() < albums.rows.x);
        assert_eq!(p.table.rows.y + p.table.rows.h, R.y + R.h, "the table down to the bottom");
        assert_eq!(Parts::new(AT, false, false, 0, 0).table.header.y, artists.header.y, "without the panes the table takes their room");
        let small = Parts::new(Place { r: rect(0, 0, 20, 10), ..AT }, true, false, 0, 0);
        assert!(small.table.rows.w >= 0 && small.table.rows.h >= 0 && small.views.h >= 0, "too small a window draws nothing wrong");
    }

    #[test]
    fn a_tall_window_has_the_cover_under_the_views_and_a_short_one_none() {
        let p = Parts::new(AT, true, false, 0, 0);
        let (cover, about) = (p.cover.unwrap(), p.about.unwrap());
        assert_eq!((cover.x, cover.w, cover.h), (R.x, p.views.w + p.bar_w, p.views.w + p.bar_w), "square, as wide as the views");
        assert!(p.views.y + p.views.h < cover.y && cover.y + cover.h <= about.y, "the views, the cover, what is known of the track");
        assert!(about.y + about.h <= R.y + R.h && about.h >= 4 * p.row_h);
        assert!(p.views.h >= 6 * p.row_h, "the views keep some rows");
        let short = Parts::new(Place { r: rect(0, 0, 400, 200), ..AT }, true, false, 0, 0);
        assert_eq!((short.cover, short.about), (None, None));
        assert_eq!(short.views.h, short.table.rows.y + short.table.rows.h - short.views.y, "the views take its room");
    }

    #[test]
    fn the_cover_panel_tells_of_the_track_at_the_cursor_once_picked() {
        let mut p = pane();
        assert_eq!(p.about_lines(), None, "no track is picked");
        let t = &mut p.lib.tracks[0];
        (t.meta.year, t.meta.bitrate_kbps) = (Some("1999".into()), Some(320));
        let rows = p.parts(AT).table.rows;
        click(&mut p, rows, 0);
        p.release(AT, rows.x + 5, rows.y + 2);
        assert_eq!(p.about_lines(), Some(["One".into(), "Alpha".into(), "First (1999)".into(), "MP3, 320 kbps".into()]));
        click(&mut p, rows, 2);
        p.release(AT, rows.x + 5, rows.y + 2 * (PX + 3) + 2);
        assert_eq!(p.about_lines().map(|l| l[3].clone()), Some("MP3".into()), "a bit rate not known is left out");
    }

    #[test]
    fn columns_share_the_width_and_the_narrow_table_drops_some() {
        let wide = Columns::default().lay(rect(10, 0, 500, 100), PX);
        assert_eq!(wide.iter().map(|c| c.0).collect::<Vec<_>>(), FIRST);
        assert_eq!((wide[0].1, wide.last().map(|c| c.1 + c.2)), (10, Some(510)), "edge to edge");
        assert!(wide.windows(2).all(|w| w[0].1 + w[0].2 == w[1].1), "no gaps");
        let narrow = Columns::default().lay(rect(0, 0, 200, 100), PX);
        assert_eq!(narrow.iter().map(|c| c.0).collect::<Vec<_>>(), [Column::Artist, Column::Title, Column::Time]);
    }

    #[test]
    fn the_column_setting_reads_back_and_what_is_wrong_in_it_keeps_out() {
        let cols = Columns::parse("title:90, plays:45,nonsense:3,title:20,year:0,added");
        assert_eq!(cols.0, [(Column::Title, 90), (Column::Plays, 45)]);
        assert_eq!(Columns::parse(&cols.to_setting()), cols);
        assert_eq!(Columns::parse(""), Columns::default());
        assert_eq!(Columns::parse("year:0"), Columns::default(), "none good is the first columns");
    }

    #[test]
    fn a_catalog_may_name_every_column_and_only_those() {
        let keys: Vec<&str> = Column::ALL.iter().map(|c| c.about().key).collect();
        assert_eq!(keys, popamp_core::catalog::COLUMNS);
    }

    #[test]
    fn a_column_shows_and_hides_but_the_last_one_stays() {
        let mut cols = Columns::parse("title:90");
        cols.toggle(Column::Bitrate);
        assert_eq!(cols.0, [(Column::Title, 90), (Column::Bitrate, 50)], "a new column comes at the right");
        cols.toggle(Column::Title);
        cols.toggle(Column::Bitrate);
        assert_eq!(cols.0, [(Column::Bitrate, 50)]);
    }

    /// The left edge of each column of the table and its right end.
    fn edges(p: &LibraryPane) -> Vec<(Column, i32, i32)> {
        p.columns.lay(p.parts(AT).table.rows, PX)
    }

    #[test]
    fn a_border_in_the_header_moves_with_the_mouse_and_only_its_two_columns_change() {
        let mut p = pane();
        p.columns = Columns::parse("artist:70,title:90,time:40");
        let header = p.parts(AT).table.header;
        let before = edges(&p);
        let border = before[0].1 + before[0].2;
        let re = p.press(AT, border, header.y + 2, false, false, false);
        assert!(re.capture, "the mouse holds the border");
        assert!(p.drag(AT, border + 30, header.y + 2));
        assert_eq!(p.release(AT, border + 30, header.y + 2), None);
        let after = edges(&p);
        assert!((after[0].2 - before[0].2 - 30).abs() <= 1, "{before:?} → {after:?}");
        assert_eq!(after[1].1 + after[1].2, before[1].1 + before[1].2, "the column on its right gave the room");
        assert_eq!(after[2], before[2]);
        assert_eq!(titles(&p), ["One", "Two", "Three", "Four"], "a press on a border does not sort");
        p.press(AT, border + 30, header.y + 2, false, false, false);
        p.drag(AT, header.x + header.w, header.y + 2);
        assert!(edges(&p)[1].2 >= 2 * PX, "a column keeps some width");
    }

    #[test]
    fn a_tag_column_shows_its_key_of_the_record_sizes_and_dates_as_people_read_them() {
        let mut p = pane();
        p.tz = jiff::tz::TimeZone::UTC;
        let t = &mut p.lib.tracks[0];
        t.meta.album_artist = Some("Various".into());
        t.meta.sample_rate = Some(44_100);
        t.meta.extra.insert("country".into(), "US".into());
        t.stamp = Stamp { size: 4_404_019, modified: 1_794_144_449 };
        let t = p.lib.tracks[0].clone();
        let cell = |c| p.cell(&t, c);
        assert_eq!(
            (cell(Column::AlbumArtist), cell(Column::SampleRate), cell(Column::Country)),
            ("Various".into(), "44100".into(), "US".into())
        );
        assert_eq!((cell(Column::Size), cell(Column::Modified)), ("4.2 MB".into(), "2026-11-08".into()));
        assert_eq!((bytes(830), bytes(2048)), ("830 B".into(), "2.0 KB".into()));
        assert_eq!(cell(Column::Bpm), "", "no value shows nothing");
    }

    #[test]
    fn the_menu_of_columns_keeps_the_first_ones_and_shelves_the_rest_in_submenus() {
        let m = Model::for_tests();
        let menu = m.columns_menu();
        let subs: Vec<(&str, usize)> = menu.iter().filter(|i| !i.sub.is_empty()).map(|i| (i.label.as_str(), i.sub.len())).collect();
        assert_eq!(
            subs,
            [(tr!("library.column.moreTags"), 8), (tr!("library.column.fileAndSound"), 8), (tr!("library.column.internet"), 6)]
        );
        let shelved = Column::ALL.iter().filter(|c| c.about().shelf != Shelf::Main).count();
        assert_eq!(shelved, 22);
    }

    #[test]
    fn the_new_columns_show_the_number_file_bit_rate_and_plays() {
        let mut p = pane();
        let t = &mut p.lib.tracks[0];
        (t.meta.track, t.meta.bitrate_kbps, t.meta.comment, t.added) = (Some("7".into()), Some(320), Some("live".into()), 1_794_144_449);
        p.lib.stats = popamp_core::stats::Stats::parse("P\t1794144449\t/music/1.mp3\nP\t1794144449\t/music/1.mp3\n");
        p.tz = jiff::tz::TimeZone::UTC;
        let t = p.lib.tracks[0].clone();
        let cells: Vec<String> = Column::ALL[7..14].iter().map(|&c| p.cell(&t, c)).collect();
        assert_eq!(cells, ["7", "1.mp3", "live", "320", "2", "2026-11-08", "2026-11-08"]);
        let none = p.lib.tracks[1].clone();
        let empty: Vec<String> = Column::ALL[7..14].iter().map(|&c| p.cell(&none, c)).collect();
        assert_eq!(empty, ["", "2.mp3", "", "", "", "", ""], "nothing known shows nothing");
    }

    #[test]
    fn the_library_tracks_go_into_the_playlist_at_once_with_their_tags() {
        let mut m = Model::for_tests();
        m.library = pane();
        m.library_add(AddMode::Append);
        let got: Vec<(&str, Option<&str>)> =
            m.playlist.entries().iter().map(|e| (e.location.as_str(), e.meta.as_deref().and_then(|t| t.title.as_deref()))).collect();
        assert_eq!(
            got,
            [("/music/1.mp3", Some("One")), ("/music/2.mp3", Some("Two")), ("/music/3.mp3", Some("Three")), ("/more/4.mp3", Some("Four"))],
            "no files are looked at again: the library has them"
        );
        m.library_add(AddMode::Insert(1));
        assert_eq!(m.playlist.len(), 8);
        assert_eq!(m.playlist.entries()[1].location, "/music/1.mp3", "dropped at a row");
    }

    #[test]
    fn a_column_carried_by_its_name_goes_where_it_is_let_go() {
        let mut p = pane();
        p.columns = Columns::parse("artist:70,title:90,time:40");
        let header = p.parts(AT).table.header;
        let order = |p: &LibraryPane| edges(p).iter().map(|c| c.0).collect::<Vec<_>>();
        let mid = |p: &LibraryPane, i: usize| edges(p)[i].1 + edges(p)[i].2 / 2;
        let y = header.y + 2;
        let (from, to) = (mid(&p, 0), header.x + header.w - 3);
        assert!(p.press(AT, from, y, false, false, false).capture, "the mouse holds the name");
        assert!(p.drag(AT, to, y), "it is carried");
        assert_eq!(p.release(AT, to, y), None);
        assert_eq!(order(&p), [Column::Title, Column::Time, Column::Artist], "let go past the last");
        assert_eq!(titles(&p), ["One", "Two", "Three", "Four"], "carrying does not sort");
        let (from, to) = (mid(&p, 1), header.x + 2);
        p.press(AT, from, y, false, false, false);
        p.drag(AT, to, y);
        p.release(AT, to, y);
        assert_eq!(order(&p), [Column::Time, Column::Title, Column::Artist], "let go before the first");
        let from = mid(&p, 1);
        p.press(AT, from, y, false, false, false);
        p.drag(AT, from + 2 * CARRY_SLACK, y);
        p.release(AT, from + 2 * CARRY_SLACK, y);
        assert_eq!(order(&p), [Column::Time, Column::Title, Column::Artist], "let go on its own place");
        assert_eq!(p.columns.to_setting(), "time:40,title:90,artist:70", "the widths go with them");
    }

    #[test]
    fn a_column_name_sorts_when_let_go_not_when_pressed() {
        let mut p = pane();
        let t = p.parts(AT).table;
        let title_x = edges(&p).iter().find(|c| c.0 == Column::Title).unwrap().1;
        p.press(AT, title_x + 3, t.header.y + 2, false, false, false);
        assert_eq!(titles(&p), ["One", "Two", "Three", "Four"], "not yet");
        p.drag(AT, title_x + 4, t.header.y + 2);
        p.release(AT, title_x + 4, t.header.y + 2);
        assert_eq!(titles(&p), ["Four", "One", "Three", "Two"], "a press and a let go a pixel aside is a click");
    }

    #[test]
    fn the_header_shows_where_its_columns_meet() {
        let mut p = pane();
        p.columns = Columns::parse("artist:70,title:90,time:40");
        let mut b = Bitmap::new(R.w, R.h, 0);
        let mut canvas = Canvas::new(&mut b, crate::scale::Scale::new(100, popamp_core::config::Scaling::Sharp));
        let c = PlColors::default();
        p.draw(&mut canvas, &mut Font::load("sans-serif"), AT, &c, true, None);
        let h = p.parts(AT).table.header;
        let line = mix(c.normal, c.normal_bg, 0.7);
        let cols = edges(&p);
        let mid_y = h.y + h.h / 2;
        for &(_, x, w) in &cols[..cols.len() - 1] {
            assert_eq!(b.get(x + w - 1, mid_y), Some(line), "a line where a column ends at {}", x + w);
        }
        assert_ne!(b.get(cols[0].1 + cols[0].2 / 2, h.y + 1), Some(line), "not across a name's top");
    }

    #[test]
    fn a_new_column_sorts_from_its_header() {
        let mut p = pane();
        p.columns = Columns::parse("title:90,plays:40");
        p.lib.stats = popamp_core::stats::Stats::parse("P\t5\t/music/3.mp3\n");
        let header = p.parts(AT).table.header;
        let plays = edges(&p)[1];
        p.press(AT, plays.1 + plays.2 / 2, header.y + 2, false, false, false);
        p.release(AT, plays.1 + plays.2 / 2, header.y + 2);
        assert_eq!(titles(&p)[0], "Three", "the most played first");
    }

    #[test]
    fn the_header_has_a_menu_of_the_columns_that_shows_and_hides_them() {
        let mut m = Model::for_tests();
        m.library = pane();
        let header = m.library.parts(AT).table.header;
        m.library.press_right(AT, header.x + 5, header.y + 2);
        let menu = m.library_menu();
        let shown: Vec<&str> = menu.iter().filter(|i| i.checked).map(|i| i.label.as_str()).collect();
        assert_eq!(shown, ["Artist", "Title", "Album", "Time", "Genre", "Year", "Rating"]);
        assert!(menu.iter().any(|i| i.label == "Bit rate" && !i.checked));
        m.exec(Command::LibraryColumnBitrate);
        assert!(m.library.columns.has(Column::Bitrate));
        assert!(m.settings().ml_columns.ends_with(",bitrate:50"), "{}", m.settings().ml_columns);
        m.exec(Command::LibraryColumnsReset);
        assert_eq!((m.library.columns.clone(), m.settings().ml_columns.as_str()), (Columns::default(), ""));
    }

    #[test]
    fn the_left_panel_is_as_wide_as_dragged_and_kept() {
        let mut m = Model::for_tests();
        m.library = pane();
        let p = m.library.parts(AT);
        let (s, table_x) = (p.splitter.unwrap(), p.search.x);
        assert_eq!(s.x + s.w, table_x, "the splitter is the gap left of the table");
        assert_eq!((m.library.resizes_at(AT, s.x + 1, 100), m.library.resizes_at(AT, s.x - 5, 100)), (Some(Resize::Across), None));
        m.library.press(AT, s.x + 1, 100, false, false, false);
        assert_eq!(m.library.resizes_at(AT, 300, 100), Some(Resize::Across), "held, wherever the mouse is");
        m.library.drag(AT, s.x + 61, 100);
        m.library.release(AT, s.x + 61, 100);
        m.keep_library_layout();
        let p = m.library.parts(AT);
        assert_eq!((p.search.x, m.settings().ml_left), (table_x + 60, m.library.left));
        assert_eq!(p.about.unwrap().w, m.library.left, "the cover's lines go across the panel");
        let kept = m.library.left;
        m.library.drag(AT, 10_000, 100);
        assert_eq!(m.library.left, kept, "let go, the splitter stays");
        m.library.press(AT, p.splitter.unwrap().x, 100, false, false, false);
        m.library.drag(AT, 10_000, 100);
        assert_eq!(m.library.parts(AT).search.w, RIGHT_MIN, "the table keeps its least room");
        m.library.release(AT, 10_000, 100);
        let s = m.library.parts(AT).splitter.unwrap();
        m.library.press(AT, s.x, 100, false, false, true);
        assert_eq!(m.library.left, 0, "a double click hands the width back to the window");
    }

    #[test]
    fn the_artists_and_albums_are_as_high_as_dragged_and_kept() {
        let mut m = Model::for_tests();
        m.library = pane();
        let p = m.library.parts(AT);
        let (s, table_y, row_h) = (p.panes_splitter.unwrap(), p.table.header.y, p.row_h);
        assert_eq!(s.y + s.h, table_y, "the gap over the table's header");
        assert_eq!(m.library.resizes_at(AT, s.x + 50, s.y + 1), Some(Resize::Down));
        m.library.press(AT, s.x + 50, s.y + 1, false, false, false);
        m.library.drag(AT, s.x + 50, s.y + 1 + 30);
        m.library.release(AT, s.x + 50, s.y + 1 + 30);
        m.keep_library_layout();
        let p = m.library.parts(AT);
        assert_eq!((p.table.header.y, m.settings().ml_panes), (table_y + 30, m.library.panes_h));
        let s = p.panes_splitter.unwrap();
        m.library.press(AT, s.x, s.y, false, false, false);
        m.library.drag(AT, s.x, 10_000);
        m.library.release(AT, s.x, 10_000);
        let t = m.library.parts(AT).table;
        assert_eq!(t.header.h + t.rows.h, 4 * row_h, "the table keeps four rows");
        m.library.press(AT, s.x, m.library.parts(AT).panes_splitter.unwrap().y, false, false, true);
        assert_eq!((m.library.panes_h, m.library.parts(AT).table.header.y), (0, table_y), "a double click: two fifths again");
        assert!(Parts::new(AT, false, false, 0, 120).panes_splitter.is_none(), "a playlist on screen has none");
    }

    #[test]
    fn a_wide_left_panel_has_its_cover_no_larger_in_its_middle() {
        let p = Parts::new(AT, true, false, 200, 0);
        let (cover, about) = (p.cover.unwrap(), p.about.unwrap());
        assert_eq!((cover.w, cover.h, cover.x * 2 + cover.w, about.w), (LEFT_AUTO_MAX, LEFT_AUTO_MAX, 200, 200));
    }

    #[test]
    fn a_moved_border_is_kept_in_the_settings_once_let_go() {
        let mut m = Model::for_tests();
        m.library = pane();
        let header = m.library.parts(AT).table.header;
        let first = edges(&m.library)[0];
        let border = first.1 + first.2;
        m.library.press(AT, border, header.y + 2, false, false, false);
        m.library.drag(AT, border - 20, header.y + 2);
        m.library.release(AT, border - 20, header.y + 2);
        m.keep_library_layout();
        assert_eq!(Columns::parse(&m.settings().ml_columns), m.library.columns);
        assert_ne!(m.library.columns, Columns::default());
    }

    #[test]
    fn typing_searches_and_escape_clears() {
        let mut p = pane();
        type_text(&mut p, "alpha");
        assert_eq!((titles(&p), p.artists.len()), (vec!["One", "Two"], 1), "the panes follow the search");
        p.key(AT, Key::Backspace, false);
        assert_eq!(p.query, "alph");
        p.key(AT, Key::Escape, false);
        assert_eq!(titles(&p).len(), 4);
        assert_eq!(p.key(AT, Key::Escape, false), (false, None), "Escape is left to the window when there is no search");
    }

    #[test]
    fn an_artist_narrows_the_albums_and_an_album_the_tracks() {
        let mut p = pane();
        p.lib.tracks.push(track("/music/5.mp3", "Alpha", "Other", "Five"));
        p.refresh();
        let [artists, albums] = p.parts(AT).panes.unwrap();
        assert_eq!(p.pane_row(List::Artists, 0)[0], "All (3 artists)");
        assert_eq!(p.pane_row(List::Albums, 0)[0], "All (4 albums)");
        click(&mut p, artists.rows, 1);
        assert_eq!(p.pane_row(List::Albums, 0)[0], "All (2 albums)", "Alpha's albums only");
        assert_eq!(p.pane_row(List::Artists, 1), ["Alpha", "2", "3"]);
        assert_eq!(titles(&p), ["One", "Two", "Five"]);
        click(&mut p, albums.rows, 1);
        assert_eq!(titles(&p), ["One", "Two"]);
        click(&mut p, artists.rows, 2);
        assert_eq!((p.album.as_deref(), titles(&p)), (None, vec!["Three"]), "a new artist shows all their albums");
        click(&mut p, artists.rows, 0);
        assert_eq!(titles(&p).len(), 5, "the first row is all of them");
        let play = p.press(AT, albums.rows.x + 5, albums.rows.y + 2 * (PX + 3) + 2, false, false, true);
        assert_eq!((play.run, p.picked().len()), (Some(Command::LibraryPlay), 1), "a double click plays the album");
    }

    #[test]
    fn tab_goes_through_the_lists_and_the_arrows_pick_in_a_pane() {
        let mut p = pane();
        p.key(AT, Key::Tab, false);
        assert_eq!(p.focus, List::Artists);
        p.key(AT, Key::Down, false);
        p.key(AT, Key::Down, false);
        assert_eq!((p.artist.as_deref(), titles(&p)), (Some("Beta"), vec!["Three"]));
        p.key(AT, Key::Tab, false);
        p.key(AT, Key::Down, false);
        assert_eq!(p.album.as_deref(), Some("Second"));
        p.key(AT, Key::Tab, true);
        assert_eq!(p.focus, List::Artists, "Shift+Tab goes back");
    }

    /// The views as the tree shows them: each label indented two spaces a
    /// level, after `+` for a closed node and `-` for an open one.
    fn tree(p: &LibraryPane) -> Vec<String> {
        let mark = |r: &Row| match r.fold {
            Some(true) => "- ",
            Some(false) => "+ ",
            None => "",
        };
        p.tree.iter().map(|r| format!("{}{}{}", "  ".repeat(r.depth as usize), mark(r), p.view_label(&r.view))).collect()
    }

    /// A pane whose first folder has folders in it, two levels deep.
    fn nested() -> LibraryPane {
        let mut p = pane();
        p.lib.tracks.extend([
            track("/music/Rock/Old/5.mp3", "Delta", "Fourth", "Five"),
            track("/music/Rock/6.mp3", "Delta", "Fourth", "Six"),
            track("/music/Jazz/7.mp3", "Epsilon", "Fifth", "Seven"),
            track("/music/Jazz/Live.cue#2", "Epsilon", "Live", "Eight"),
        ]);
        p.changed();
        p
    }

    #[test]
    fn a_new_library_shows_where_folders_go() {
        let p = LibraryPane::new(Library::default());
        assert_eq!(tree(&p), ["All music", "Albums", "- Playlists", "- Folders"]);
    }

    #[test]
    fn the_views_are_a_tree_whose_groups_fold() {
        let mut p = pane();
        assert_eq!(tree(&p), ["All music", "Albums", "- Playlists", "- Folders", "  music", "  more"]);
        let (x, y) = view_row(&p, "Folders");
        p.press(AT, x, y, false, false, false);
        assert_eq!(tree(&p), ["All music", "Albums", "- Playlists", "+ Folders"], "a branch folds and is no view");
        assert_eq!(p.view, View::All);
        p.press(AT, x, y, false, false, false);
        assert_eq!(tree(&p).len(), 6, "and opens again");
    }

    #[test]
    fn a_folder_opens_into_the_folders_in_it_and_each_shows_only_its_own_tracks() {
        let mut p = nested();
        assert_eq!(tree(&p)[4..], ["  + music", "  more"], "a folder without folders in it does not open");
        let (x, y) = view_row(&p, "music");
        p.press(AT, x, y, false, false, true);
        assert_eq!(tree(&p)[4..], ["  - music", "    Jazz", "    + Rock", "  more"], "in order, a CUE sheet's folder too");
        let (x, y) = view_row(&p, "Rock");
        p.press(AT, x, y, false, false, false);
        assert_eq!((p.view.clone(), titles(&p)), (View::Folder(sub("/music", &["Rock"])), vec!["Five", "Six"]), "with what is under it");
        assert_eq!(p.folder(), None, "no folder of the library itself");
        let parts = p.parts(AT);
        p.press(AT, parts.views.x + 2 * PX + 2, y, false, false, false);
        assert_eq!(tree(&p)[6..8], ["    - Rock", "      Old"], "its mark opens it without a double click");
        p.lib.replace_folder("/music", vec![track("/music/1.mp3", "Alpha", "First", "One")]);
        p.changed();
        assert_eq!((p.view.clone(), tree(&p)[4].as_str()), (View::All, "  music"), "a folder that is gone takes its view along");
    }

    #[test]
    fn the_tree_keeps_what_is_open_and_shown_and_comes_back_so() {
        let mut p = nested();
        p.fold(Node::Folder("/music".into()));
        p.fold(Node::Folder(sub("/music", &["Rock"])));
        p.fold(Node::Branch(Branch::Playlists));
        let (x, y) = view_row(&p, "Old");
        p.press(AT, x, y, false, false, false);
        let (open, view) = p.tree_state();
        let mut back = nested();
        back.restore_tree_state(&open, &view);
        assert_eq!((tree(&back), back.view.clone(), titles(&back)), (tree(&p), p.view.clone(), titles(&p)));
        assert_eq!(back.view, View::Folder(sub("/music", &["Rock", "Old"])));
    }

    #[test]
    fn a_playlist_comes_back_by_its_name_and_one_that_is_gone_is_all_music() {
        let mut p = pane();
        p.smart = popamp_core::smart::parse("[[smart]]\nname = \"A\"\n[[smart]]\nname = \"B\"\n").0;
        p.plain = vec![PlainList { name: "Mine".into(), tracks: vec![] }];
        p.changed();
        let state = |p: &mut LibraryPane, v: View| {
            p.open_view(v);
            p.tree_state()
        };
        let (open, smart) = state(&mut p, View::Smart(1));
        let (_, plain) = state(&mut p, View::Plain(0));
        let mut back = pane();
        back.smart = popamp_core::smart::parse("[[smart]]\nname = \"B\"\n").0;
        back.plain = vec![PlainList { name: "Mine".into(), tracks: vec![] }];
        back.changed();
        back.restore_tree_state(&open, &smart);
        assert_eq!(back.view, View::Smart(0), "B, though it moved up");
        back.restore_tree_state(&open, &plain);
        assert_eq!(back.view, View::Plain(0));
        back.restore_tree_state(&open, "smart:A");
        assert_eq!(back.view, View::All, "A is gone");
        back.restore_tree_state("", "nonsense");
        assert_eq!((tree(&back)[2].as_str(), back.view.clone()), ("+ Playlists", View::All), "nothing open, a view not known");
    }

    #[test]
    fn the_session_keeps_the_tree_in_the_settings() {
        let mut m = Model::for_tests();
        m.library = nested();
        m.library.fold(Node::Folder("/music".into()));
        m.library.open_view(View::Folder("/music/Jazz".into()));
        m.save_session();
        let s = m.settings();
        let mut back = nested();
        back.restore_tree_state(&s.ml_tree, &s.ml_view);
        assert_eq!((tree(&back), back.view.clone()), (tree(&m.library), View::Folder("/music/Jazz".into())));
    }

    #[test]
    fn a_folder_is_a_view_of_its_tracks() {
        let mut p = pane();
        let (x, y) = view_row(&p, "more");
        p.press(AT, x, y, false, false, false);
        assert_eq!((p.folder(), titles(&p), p.artists.len()), (Some("/more"), vec!["Four"], 1));
        p.lib.remove_folder("/more");
        p.refresh();
        assert_eq!(p.view, View::All, "the folder's view goes with it");
    }

    #[test]
    fn a_smart_playlist_is_a_view_of_its_tracks_in_its_order() {
        let mut p = pane();
        let text = "[[smart]]\nname = \"Alpha\"\nsort = [{ by = \"title\", desc = true }]\nrule = [{ field = \"artist\", op = \"is\", value = \"alpha\" }]\n";
        p.smart = popamp_core::smart::parse(text).0;
        p.changed();
        let parts = p.parts(AT);
        let labels = view_rows(&p);
        assert_eq!(labels, ["All music", "Albums", "Playlists", "Smart playlists", "Alpha (2)", "Folders", "music", "more"]);
        click(&mut p, parts.views, 4);
        assert_eq!((titles(&p), p.parts(AT).panes), (vec!["Two", "One"], None), "its own order, without the panes");
        type_text(&mut p, "one");
        assert_eq!(titles(&p), ["One"], "the search looks within the list");
        p.smart.clear();
        p.refresh();
        assert_eq!(p.view, View::All, "a list that is gone takes its view with it");
    }

    #[test]
    fn rows_select_as_in_the_playlist_and_what_is_picked_plays() {
        let mut p = pane();
        let rows = p.parts(AT).table.rows;
        let at = |row: i32| (rows.x + 5, rows.y + row * (PX + 3) + 2);
        assert_eq!(p.picked().len(), 4, "nothing selected: all the shown");
        click(&mut p, rows, 0);
        assert_eq!(p.picked(), ["/music/1.mp3"]);
        p.press(AT, at(2).0, at(2).1, true, false, false);
        assert_eq!(p.picked().len(), 3, "Shift takes the range");
        p.press(AT, at(1).0, at(1).1, false, true, false);
        assert_eq!(p.picked().len(), 2, "Ctrl takes one out");
        let double = p.press(AT, at(3).0, at(3).1, false, false, true);
        assert_eq!((double.run, p.picked()), (Some(Command::LibraryPlay), vec!["/more/4.mp3".to_string()]));
        assert_eq!(p.key(AT, Key::Enter, false), (true, Some(Command::LibraryPlay)));
        assert_eq!(p.key(AT, Key::Enter, true), (true, Some(Command::LibraryEnqueue)));
    }

    #[test]
    fn picked_rows_are_carried_once_the_mouse_moves_with_them() {
        let mut p = pane();
        let rows = p.parts(AT).table.rows;
        let (x, y) = (rows.x + 5, rows.y + 2);
        click(&mut p, rows, 0);
        p.press(AT, x, y + PX + 3, true, false, false);
        assert!(p.press(AT, x, y, false, false, false).capture, "a press on a row keeps the mouse");
        assert!(!p.drag(AT, x + 2, y + 2), "a shaky click carries nothing");
        assert!(!p.carrying());
        assert!(p.drag(AT, x, y + 40));
        assert!(p.carrying());
        assert!(p.take_carried() && !p.take_carried() && !p.carrying(), "taken once");
        p.release(AT, x, y + 40);
        assert_eq!(p.picked().len(), 2, "the selection goes along whole");
        p.press(AT, x, y, false, false, false);
        p.release(AT, x, y);
        assert!(!p.take_carried());
        assert_eq!(p.picked(), ["/music/1.mp3"], "a click without moving picks the one row");
    }

    #[test]
    fn the_header_sorts_and_a_second_click_turns_the_order() {
        let mut p = pane();
        let t = p.parts(AT).table;
        let title_x = p.columns.lay(t.rows, PX).iter().find(|c| c.0 == Column::Title).unwrap().1;
        p.press(AT, title_x + 3, t.header.y + 2, false, false, false);
        p.release(AT, title_x + 3, t.header.y + 2);
        assert_eq!(titles(&p), ["Four", "One", "Three", "Two"]);
        p.press(AT, title_x + 3, t.header.y + 2, false, false, false);
        p.release(AT, title_x + 3, t.header.y + 2);
        assert_eq!(titles(&p), ["Two", "Three", "One", "Four"]);
    }

    #[test]
    fn a_playlist_sorts_from_the_header_and_a_third_click_gives_back_its_own_order() {
        let mut p = pane();
        let text = "[[smart]]\nname = \"Alpha\"\nsort = [{ by = \"title\", desc = true }]\nrule = [{ field = \"artist\", op = \"is\", value = \"alpha\" }]\n";
        p.smart = popamp_core::smart::parse(text).0;
        p.changed();
        p.open_view(View::Smart(0));
        assert_eq!(titles(&p), ["Two", "One"], "its own order");
        let t = p.parts(AT).table;
        let title_x = p.columns.lay(t.rows, PX).iter().find(|c| c.0 == Column::Title).unwrap().1;
        let click = |p: &mut LibraryPane| -> Vec<String> {
            p.press(AT, title_x + 3, t.header.y + 2, false, false, false);
            p.release(AT, title_x + 3, t.header.y + 2);
            titles(p).iter().map(|s| s.to_string()).collect()
        };
        assert_eq!(click(&mut p), ["One", "Two"], "by the column");
        assert_eq!(click(&mut p), ["Two", "One"], "turned");
        assert_eq!(p.list_sort, Some((Sort::Title, true)));
        assert_eq!((click(&mut p), p.list_sort), (vec!["Two".to_string(), "One".into()], None), "its own order again");
        click(&mut p);
        p.open_view(View::All);
        p.open_view(View::Smart(0));
        assert_eq!(p.list_sort, None, "another visit starts in the list's own order");
    }

    #[test]
    fn the_sort_arrow_stands_by_its_own_column_name() {
        let (x, w, name) = (100, 60, 20);
        let after = sort_arrow_x(false, (x, w), name);
        assert!(after >= x + 2 + name && after + 5 <= x + w, "after a name on the left: {after}");
        let before = sort_arrow_x(true, (x, w), name);
        let name_x = x + w - 2 - name;
        assert!(before >= x && before + 5 <= name_x && name_x - before <= 8, "before a name on the right: {before}");
        assert!(sort_arrow_x(true, (x, 10), name) >= x, "a narrow column keeps it inside");
    }

    #[test]
    fn the_table_has_a_line_over_its_header_under_the_panes_only() {
        let line_over_header = |p: &LibraryPane| {
            let mut b = Bitmap::new(R.w, R.h, 0);
            let mut canvas = Canvas::new(&mut b, crate::scale::Scale::new(100, popamp_core::config::Scaling::Sharp));
            let c = PlColors::default();
            p.draw(&mut canvas, &mut Font::load("sans-serif"), AT, &c, true, None);
            let h = p.parts(AT).table.header;
            let line = mix(c.normal, c.normal_bg, 0.7);
            [h.x + 2, h.x + h.w / 2, h.x + h.w - 2].iter().all(|&x| b.get(x, h.y - 2) == Some(line))
        };
        let mut p = pane();
        assert!(line_over_header(&p), "the artists and the albums end on it");
        p.view = View::Smart(0);
        assert!(!line_over_header(&p), "a table on its own needs none");
    }

    #[test]
    fn the_lists_and_the_cover_reach_the_bottom() {
        let bottom = R.y + R.h;
        let tall = Parts::new(AT, true, false, 0, 0);
        let about = tall.about.unwrap();
        assert_eq!((tall.table.rows.y + tall.table.rows.h, about.y + about.h), (bottom, bottom), "the table and the cover's text");
        let short = Parts::new(Place { r: rect(0, 0, 400, 200), ..AT }, true, false, 0, 0);
        assert_eq!(short.views.y + short.views.h, 200, "the views without the cover");
    }

    #[test]
    fn the_arrows_move_and_keep_the_row_in_sight() {
        let mut p = pane();
        p.lib.tracks = (0..100).map(|i| track(&format!("/music/{i:03}.mp3"), "A", "B", &format!("{i:03}"))).collect();
        p.refresh();
        p.key(AT, Key::End, false);
        let parts = p.parts(AT);
        let (scroll, page) = p.window(&parts, List::Tracks);
        assert_eq!((p.cursor, scroll), (99, 100 - page));
        p.key(AT, Key::Home, true);
        assert_eq!(p.picked().len(), 100, "Shift+Home takes all above");
        let rows = p.parts(AT).table.rows;
        p.wheel(AT, rows.x + 5, rows.y + 5, -2);
        assert_eq!(p.window(&parts, List::Tracks).0, 6, "three rows a notch");
    }

    #[test]
    fn each_list_scrolls_by_its_own_bar() {
        let mut p = pane();
        p.lib.tracks = (0..100).map(|i| track(&format!("/music/{i:03}.mp3"), &format!("Artist {i:03}"), "B", "T")).collect();
        p.refresh();
        let parts = p.parts(AT);
        let bar = parts.bar(List::Artists).unwrap();
        let thumb = p.thumb(&parts, List::Artists).unwrap();
        assert_eq!((thumb.y, thumb.h), (bar.y, 18), "at the top, as long as the skin's thumb");
        assert!(p.press(AT, bar.x + 2, thumb.y + 5, false, false, false).capture, "the thumb is held");
        assert!(p.drag(AT, bar.x, bar.y + bar.h + 50), "dragged past the end");
        let (scroll, page) = p.window(&parts, List::Artists);
        assert_eq!(scroll, 101 - page, "the last artist in sight");
        assert_eq!((p.scroll[List::Tracks as usize], p.scroll[List::Views as usize]), (0, 0), "the other lists stay");
        assert_eq!(p.artist, None, "scrolling picks nothing");
        p.release(AT, 0, 0);
        assert!(!p.drag(AT, bar.x, bar.y), "let go");

        let table = parts.bar(List::Tracks).unwrap();
        p.press(AT, table.x + 2, table.y + table.h / 2, false, false, false);
        let (scroll, page) = p.window(&parts, List::Tracks);
        assert!((scroll as i32 - (100 - page as i32) / 2).abs() <= 1, "a press on the bar brings the thumb there: {scroll}");
        let own = Place { thumb: None, ..AT };
        let thumb = p.thumb(&p.parts(own), List::Tracks).unwrap();
        assert_eq!(thumb.h, table.h * page as i32 / 100, "the player's own thumb is as long as the share in sight");
        p.lib.tracks.truncate(3);
        p.refresh();
        assert_eq!(p.thumb(&p.parts(own), List::Tracks), None, "and is gone when all rows show");
    }

    #[test]
    fn the_status_counts_the_tracks_and_their_time() {
        let mut p = pane();
        assert_eq!(p.status(), "4 tracks", "no lengths known");
        p.lib.tracks[0].meta.length_ms = Some(3_600_000);
        p.lib.tracks[3].meta.length_ms = Some(61_000);
        p.refresh();
        assert_eq!(p.status(), "4 tracks [1:01:01]");
    }

    #[test]
    fn a_scan_keeps_unchanged_files_and_reads_the_new() {
        let dir = std::env::temp_dir().join(format!("popamp-libscan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["old.mp3", "new.mp3", "notes.txt"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let folder = dir.to_string_lossy().into_owned();
        let old_path = dir.join("old.mp3").to_string_lossy().into_owned();
        let stamp = Stamp::of(&dir.join("old.mp3")).unwrap();
        let old = Track { stamp, added: 7, ..track(&old_path, "Kept", "", "As it was") };
        let m = Model::for_tests();
        let found = |reread| {
            let known = Known { tracks: HashMap::from([(old_path.clone(), old.clone())]), reread };
            let events = std::cell::RefCell::new(Vec::new());
            scan(1, vec![folder.clone()], known, &m.sources, &m.source_context(), &AtomicBool::new(false), &|ev| {
                events.borrow_mut().push(ev);
                true
            });
            let events = events.into_inner();
            let [LibEvent::Folder(1, f, found), LibEvent::Done(1)] = events.as_slice() else { panic!("{events:?}") };
            assert_eq!(f, &folder);
            let mut names: Vec<(String, String, u64)> =
                found.iter().map(|t| (t.title().to_string(), t.artist().to_string(), t.added.min(7))).collect();
            names.sort();
            names
        };
        let name = |title: &str, artist: &str, added| (title.to_string(), artist.to_string(), added);
        assert_eq!(
            found(Reread::Changed),
            [name("As it was", "Kept", 7), name("new", "", 7)],
            "the text file is no track; the new one shows its name"
        );
        assert_eq!(found(Reread::Every), [name("new", "", 7), name("old", "", 7)], "asked for, every file is read again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rescan_folders_reads_every_file_again_even_when_a_scan_restarts() {
        let mut m = Model::for_tests();
        m.library = pane();
        let reread = |m: &Model| m.library.scan.as_ref().map(|s| s.reread);
        m.library_rescan(Reread::Changed);
        assert_eq!(reread(&m), Some(Reread::Changed), "a scan that comes by itself");
        m.exec(Command::LibraryRescan);
        assert_eq!(reread(&m), Some(Reread::Every));
        m.library_rescan(Reread::Changed);
        assert_eq!(reread(&m), Some(Reread::Every), "a folder added meanwhile does not cut it short");
    }

    #[test]
    fn a_long_scan_hands_over_what_it_read_as_it_goes_and_the_library_keeps_it() {
        let dir = std::env::temp_dir().join(format!("popamp-libbatch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-audio/tests/fixtures/silence.wav");
        for i in 0..FOUND_BATCH + 1 {
            std::fs::copy(&fixture, dir.join(format!("{i:03}.wav"))).unwrap();
        }
        let folder = dir.to_string_lossy().into_owned();
        let mut m = Model::for_tests();
        let events = std::cell::RefCell::new(Vec::new());
        scan(1, vec![folder.clone()], Known::default(), &m.sources, &m.source_context(), &AtomicBool::new(false), &|ev| {
            events.borrow_mut().push(ev);
            true
        });
        let events: Vec<LibEvent> = events.into_inner().into_iter().filter(|e| !matches!(e, LibEvent::Progress(..))).collect();
        let [LibEvent::Found(1, first), LibEvent::Folder(1, _, all), LibEvent::Done(1)] = events.as_slice() else { panic!("{events:?}") };
        assert_eq!((first.len(), all.len()), (FOUND_BATCH, FOUND_BATCH + 1));
        // The library has them before the folder is done, and on the disk.
        m.library.lib.add_folder(&folder);
        m.library.scan =
            Some(Scan { id: 1, done: 0, cancel: Arc::new(AtomicBool::new(false)), before: Vec::new(), reread: Reread::Changed });
        m.library.saved_at = Instant::now() - SAVE_WHILE_SCANNING;
        m.on_library(LibEvent::Found(1, first.clone()));
        assert_eq!(m.library.lib.tracks.len(), FOUND_BATCH);
        assert_eq!(Library::load(&m.paths.library_file()).tracks.len(), FOUND_BATCH, "a scan cut short keeps them");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unchanged_album_file_is_listed_as_before_without_being_opened() {
        let dir = std::env::temp_dir().join(format!("popamp-libalbum-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-audio/tests/fixtures/silence.flac");
        let file = dir.join("album.flac");
        std::fs::copy(fixture, &file).unwrap();
        let path = file.to_string_lossy().into_owned();
        let stamp = Stamp::of(&file).unwrap();
        let m = Model::for_tests();
        let listed = |stamp: Stamp| {
            // As if a sheet inside had two tracks when it was last read.
            let tracks = [1, 2].map(|n| Track { path: popamp_core::cue::track_location(&path, n), stamp, ..Track::default() });
            let mut cx = m.source_context();
            cx.listed = Arc::new(album_files(&tracks));
            let items = m.sources.of(&path).expand(&dir.to_string_lossy(), &cx).unwrap().unwrap();
            items.into_iter().map(|i| i.location).collect::<Vec<_>>()
        };
        let tracks = [1, 2].map(|n| popamp_core::cue::track_location(&path, n));
        assert_eq!(listed(stamp), tracks, "unchanged: taken as listed before, the file not read");
        assert_eq!(listed(Stamp { size: 1, modified: 1 }), std::slice::from_ref(&path), "changed: read, and it has no sheet");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_scan_lists_the_tracks_of_a_cue_sheet() {
        let dir = std::env::temp_dir().join(format!("popamp-libcue-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-audio/tests/fixtures/silence.wav");
        std::fs::copy(fixture, dir.join("album.wav")).unwrap();
        let sheet = "FILE \"album.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"One\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Two\"\n    INDEX 01 00:00:15\n";
        std::fs::write(dir.join("album.cue"), sheet).unwrap();
        let m = Model::for_tests();
        let events = std::cell::RefCell::new(Vec::new());
        scan(
            1,
            vec![dir.to_string_lossy().into_owned()],
            Known::default(),
            &m.sources,
            &m.source_context(),
            &AtomicBool::new(false),
            &|ev| {
                events.borrow_mut().push(ev);
                true
            },
        );
        let events = events.into_inner();
        let [LibEvent::Folder(1, _, found), LibEvent::Done(1)] = events.as_slice() else { panic!("{events:?}") };
        assert_eq!(found.iter().map(|t| t.title()).collect::<Vec<_>>(), ["One", "Two"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_playlist_takes_the_librarys_tags_without_reading_the_files_and_follows_a_scan() {
        let mut m = Model::for_tests();
        m.library.lib.add_folder("/music");
        m.library.lib.tracks.push(track("/music/a.mp3", "Queen", "Opera", "Love"));
        let item = |loc: &str| popamp_core::plformats::Item { location: loc.into(), ..Default::default() };
        m.on_expanded(vec![item("/music/a.mp3"), item("/elsewhere/b.mp3")], crate::model::AddMode::Append);
        let meta = |m: &Model, i: usize| m.playlist.entry(i).unwrap().meta.as_ref().and_then(|t| t.title.clone());
        assert_eq!(meta(&m, 0).as_deref(), Some("Love"), "at once, from the library (#112)");
        assert_eq!(meta(&m, 1), None, "a file the library lacks waits for its tags to be read");
        m.library.scan =
            Some(Scan { id: 4, done: 0, cancel: Arc::new(AtomicBool::new(false)), before: Vec::new(), reread: Reread::Changed });
        m.on_library(LibEvent::Folder(4, "/music".into(), vec![track("/music/a.mp3", "Queen", "Opera", "Love of My Life")]));
        assert_eq!(meta(&m, 0).as_deref(), Some("Love of My Life"), "the scan found it retagged");
    }

    #[test]
    fn the_scan_at_start_waits_a_little_for_the_track_opened_with_the_player() {
        let mut m = Model::for_tests();
        m.library.lib.add_folder("/music");
        let start = Instant::now();
        m.library.start_scan_at = Some(start + START_SCAN_DELAY);
        m.library_rescan_if_due(start);
        assert!(m.library.scan.is_none());
        m.library_rescan_if_due(start + START_SCAN_DELAY);
        assert!(m.library.scan.is_some() && m.library.start_scan_at.is_none(), "once, when due");
    }

    #[test]
    fn a_scan_result_fills_the_library_and_is_saved() {
        let mut m = Model::for_tests();
        m.library.lib.add_folder("/music");
        m.library.scan =
            Some(Scan { id: 3, done: 0, cancel: Arc::new(AtomicBool::new(false)), before: Vec::new(), reread: Reread::Changed });
        m.on_library(LibEvent::Folder(2, "/music".into(), vec![track("/music/x.mp3", "", "", "Stale")]));
        assert!(m.library.lib.tracks.is_empty(), "an older scan's news is dropped");
        m.on_library(LibEvent::Progress(3, 40));
        assert_eq!(m.library.status(), "Scanning: 40");
        m.on_library(LibEvent::Folder(3, "/music".into(), vec![track("/music/a.mp3", "A", "", "Song")]));
        m.on_library(LibEvent::Done(3));
        assert_eq!((m.library.status().as_str(), titles(&m.library)), ("1 track", vec!["Song"]));
        assert_eq!(Library::load(&m.paths.library_file()), m.library.lib);
        m.library.view = View::Folder("/music".into());
        let parts = m.library.parts(AT);
        m.library.show_row(&parts, List::Views, view_rows(&m.library).len() - 1);
        let (x, y) = view_row(&m.library, "music");
        m.library.press_right(AT, x, y);
        assert!(labels(&m).iter().any(|l| l.starts_with("Remove")), "a folder's view offers to remove it");
        m.library_remove_folder();
        assert!(m.library.lib.folders.is_empty() && m.library.lib.tracks.is_empty());
    }

    #[test]
    fn selected_tracks_are_rated_from_the_menu_and_keep_their_stars() {
        let mut m = Model::for_tests();
        m.library = pane();
        let has_rate = |m: &Model| m.library_menu().iter().any(|i| i.label == "Rate");
        assert!(!has_rate(&m), "nothing selected, nothing to rate");
        m.library.select_only(1);
        let rate = m.library_menu().into_iter().find(|i| i.label == "Rate").expect("offered for a selection");
        let labels: Vec<&str> = rate.sub.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, ["★★★★★", "★★★★☆", "★★★☆☆", "★★☆☆☆", "★☆☆☆☆", "No rating"]);
        let picked = m.library.selected_paths();
        m.exec(Command::LibraryRate4);
        assert_eq!(m.library.cell(&m.library.lib.tracks[m.library.shown[1]], Column::Rating), "★★★★☆");
        let kept = popamp_core::stats::Stats::load(&m.paths.stats_file());
        assert_eq!((picked.len(), kept.get(&picked[0]).rating.stars()), (1, 4));
        m.exec(Command::LibraryRate0);
        assert_eq!(m.library.cell(&m.library.lib.tracks[m.library.shown[1]], Column::Rating), "", "unrated shows nothing");
    }

    fn labels(m: &Model) -> Vec<String> {
        m.library_menu().into_iter().map(|i| i.label).filter(|l| !l.is_empty()).collect()
    }

    /// The right button goes down at the bottom of `r`, below the rows a
    /// short list has.
    fn right_click(m: &mut Model, r: Rect) {
        m.library.press_right(AT, r.x + r.w / 2, r.y + r.h - 2);
    }

    #[test]
    fn a_track_has_a_menu_of_its_own_and_the_lists_have_theirs() {
        let mut m = Model::for_tests();
        m.library = pane();
        m.library.view = View::Folder("/music".into());
        m.library.changed();
        let parts = m.library.parts(AT);
        let first = Rect { h: parts.row_h, ..parts.table.rows };
        right_click(&mut m, first);
        let track = labels(&m);
        assert_eq!(m.library.selected_paths(), ["/music/1.mp3"], "the row under the mouse");
        let want = ["Play", "Add to playlist", "Play next", "Rate", "File info…", "Edit metadata for selection…", "Organize files…"];
        assert_eq!(track, [&want[..], &["Physically remove selected file(s)…"]].concat());
        right_click(&mut m, parts.views);
        let lists = labels(&m);
        assert!(lists.iter().all(|l| !track.contains(l)), "{lists:?}");
        for want in ["New smart playlist…", "Add folder…", "Rescan folders", "Remove “music” from the library"] {
            assert!(lists.iter().any(|l| l == want), "{want} in {lists:?}");
        }
    }

    #[test]
    fn the_lists_menu_maximizes_the_window() {
        let mut m = Model::for_tests();
        m.library.menu_for = Menu::Lists;
        let maximized = |m: &Model| m.library_menu().into_iter().find(|i| i.label == "Maximized").map(|i| i.checked);
        assert_eq!(maximized(&m), Some(false));
        m.exec(Command::ToggleLibraryMaximize);
        assert_eq!(maximized(&m), Some(true));
    }

    #[test]
    fn file_info_shows_the_library_track_and_its_new_tags_reach_the_library() {
        let dir = std::env::temp_dir().join(format!("popamp-lib-info-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("song.flac");
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-audio/tests/fixtures/silence.flac");
        std::fs::copy(fixture, &path).unwrap();
        let file = path.to_string_lossy().into_owned();
        let mut m = Model::for_tests();
        m.library = LibraryPane::new(Library { tracks: vec![Track { added: 7, ..track(&file, "", "", "Old") }], ..Library::default() });
        assert!(m.info_entry().is_none(), "nothing in the playlist");
        m.library.select_only(0);
        m.exec(Command::LibraryFileInfo);
        assert!(matches!(m.ui.last(), Some(UiReq::Panel(PanelKind::FileInfo))));
        assert_eq!(m.info_entry().map(|e| e.location.as_str()), Some(file.as_str()), "the library's track, not the playlist's");
        let changes = popamp_audio::tags::Changes {
            fields: vec![(popamp_audio::tags::Field::Title, "New".into())],
            cover: popamp_audio::tags::CoverChange::Keep,
        };
        popamp_audio::tags::write(&path, &changes).unwrap();
        m.tags_changed(&file);
        assert_eq!((titles(&m.library), m.library.lib.tracks[0].added), (vec!["New"], 7), "read again, still added then");
        assert_eq!(Library::load(&m.paths.library_file()).tracks[0].title(), "New", "and saved");
        m.exec(Command::FileInfo);
        assert!(m.info_entry().is_none(), "File info from the player is about the playlist again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A folder of its own for a test, with a copy of the silent FLAC in
    /// it under each of `names`.
    fn flacs(test: &str, names: &[&str]) -> (PathBuf, Vec<String>) {
        let dir = std::env::temp_dir().join(format!("popamp-lib-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-audio/tests/fixtures/silence.flac");
        let files = names.iter().map(|n| {
            std::fs::copy(&fixture, dir.join(n)).unwrap();
            dir.join(n).to_string_lossy().into_owned()
        });
        let files = files.collect();
        (dir, files)
    }

    /// A small PNG picture in `dir`.
    fn png(dir: &Path) -> String {
        let path = dir.join("art.png");
        Bitmap::new(4, 4, 0xff20_4060).save_png(&path).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn a_picture_dropped_on_a_row_is_for_that_track_or_for_all_the_picked_ones() {
        let mut p = pane();
        let rows = p.parts(AT).table.rows;
        let row = |n: i32| (rows.x + 5, rows.y + n * (PX + 3) + 2);
        let (x, y) = row(2);
        assert_eq!(p.cover_drop_targets(AT, x, y), ["/music/3.mp3"]);
        assert_eq!(p.selected_paths(), ["/music/3.mp3"], "the row it fell on is picked");
        p.selected[0] = true;
        assert_eq!(p.cover_drop_targets(AT, x, y), ["/music/1.mp3", "/music/3.mp3"], "on a picked row: all picked");
        let (x, y) = row(1);
        assert_eq!(p.cover_drop_targets(AT, x, y), ["/music/2.mp3"], "on another row: that one");
        let cover = p.parts(AT).cover.unwrap();
        assert_eq!(p.cover_drop_targets(AT, cover.x + 5, cover.y + 5), ["/music/2.mp3"], "on the cover: the picked tracks");
        let search = p.parts(AT).search;
        assert!(p.cover_drop_targets(AT, search.x + 5, search.y + 2).is_empty());
    }

    #[test]
    fn a_dropped_picture_asks_before_it_is_written_into_the_files() {
        let (dir, files) = flacs("drop-ask", &["a.flac", "b.flac"]);
        let mut m = Model::for_tests();
        let mut targets = files.clone();
        targets.push(dir.join("disc.cue#2").to_string_lossy().into_owned());
        m.library_cover_dropped(&png(&dir), targets);
        let Some(UiReq::Dialog(DialogKind::WriteCover { paths, .. }, crate::dialogs::Request::Question { text, .. })) = m.ui.last() else {
            panic!("asks: {:?}", m.ui.last())
        };
        assert_eq!(paths, &files, "not a track of a CUE sheet");
        assert!(text.contains("2 tracks"), "{text}");
        let ui = m.ui.len();
        m.library_cover_dropped(&dir.join("a.flac").to_string_lossy(), files.clone());
        assert_eq!((m.ui.len(), m.transient.as_ref().map(|t| t.0.as_str())), (ui, Some("LIBRARY: NOT A JPEG, PNG, GIF OR BMP PICTURE")));
        m.library_cover_dropped(&png(&dir), vec!["/m/x.wav".into()]);
        assert_eq!((m.ui.len(), m.transient.as_ref().map(|t| t.0.as_str())), (ui, Some("LIBRARY: NO COVER CAN GO INTO THESE FILES")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_written_cover_is_in_the_files_and_shows_in_the_library() {
        let (dir, files) = flacs("drop-write", &["a.flac", "b.flac"]);
        let mut m = Model::for_tests();
        m.library = LibraryPane::new(Library { tracks: files.iter().map(|f| track(f, "A", "B", "C")).collect(), ..Library::default() });
        m.library.select_only(1);
        assert!(m.library.cover_sized((10, 10)).is_none(), "no cover yet");
        let picture = popamp_audio::tags::picture(std::fs::read(png(&dir)).unwrap()).unwrap();
        let mut targets = files.clone();
        targets.push(dir.join("gone.flac").to_string_lossy().into_owned());
        let (done, failed) = write_covers(&picture, &targets);
        assert_eq!((done.as_slice(), failed), (files.as_slice(), 1));
        for f in &files {
            assert_eq!(popamp_audio::cover::tagged(Path::new(f)).map(|c| c.data), Some(picture.data.clone()));
        }
        m.on_library(LibEvent::Covers(done, failed));
        assert_eq!(m.library.selected_paths(), [files[1].clone()], "the pick stays");
        assert!(m.library.cover_sized((10, 10)).is_some_and(|c| c.px[0] & 0xff_ffff == 0x20_4060), "the new cover shows");
        assert_eq!(m.transient.as_ref().map(|t| t.0.as_str()), Some("LIBRARY: COVER WRITTEN TO 2 FILES, 1 FAILED"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_preference_gives_playlists_their_artists_and_albums() {
        let mut m = Model::for_tests();
        m.library.plain = vec![PlainList { name: "Mine".into(), tracks: vec![] }];
        m.library.open_view(View::Plain(0));
        assert!(!m.library.has_panes());
        crate::panels::Flag::ListPanes.set(&mut m, true);
        assert!(m.settings().ml_list_panes && m.library.has_panes(), "kept and shown at once");
    }

    #[test]
    fn deleting_a_track_keeps_the_place_in_a_long_list_and_another_view_starts_at_the_top() {
        let mut p = pane();
        p.lib.tracks = (0..100).map(|i| track(&format!("/music/{i:03}.mp3"), "A", "B", &format!("T{i:03}"))).collect();
        p.refresh();
        p.select_only(50);
        p.scroll[List::Tracks as usize] = 45;
        p.lib.forget_files(&["/music/050.mp3".to_string()]);
        p.changed();
        assert_eq!((p.scroll[List::Tracks as usize], p.cursor), (45, 50), "where it was, the cursor on the track after");
        assert!(p.selected_paths().is_empty(), "the picked track is gone");
        p.open_view(View::Folder("/more".into()));
        assert_eq!((p.scroll[List::Tracks as usize], p.cursor), (0, 0), "another view starts at the top");
    }

    #[test]
    fn a_change_that_leaves_the_same_rows_keeps_them_picked() {
        let mut p = pane();
        p.select_only(2);
        p.scroll[List::Tracks as usize] = 1;
        p.changed();
        assert_eq!((p.selected_paths(), p.cursor, p.scroll[List::Tracks as usize]), (vec!["/music/3.mp3".to_string()], 2, 1));
        type_text(&mut p, "alpha");
        assert!(p.selected_paths().is_empty(), "other rows: none picked");
    }

    /// The folder `names` deep under the library folder `root`, joined
    /// the way the system joins paths, as the views tree does.
    fn sub(root: &str, names: &[&str]) -> String {
        names.iter().fold(std::path::PathBuf::from(root), |p, n| p.join(n)).to_string_lossy().into_owned()
    }

    /// What the views list says, row by row.
    fn view_rows(p: &LibraryPane) -> Vec<String> {
        p.tree.iter().map(|r| p.view_label(&r.view)).collect()
    }

    /// The middle of the views row that says `label`, as scrolled.
    fn view_row(p: &LibraryPane, label: &str) -> (i32, i32) {
        let parts = p.parts(AT);
        let n = view_rows(p).iter().position(|l| l == label).unwrap_or_else(|| panic!("{label} in {:?}", view_rows(p)));
        let n = n - p.window(&parts, List::Views).0;
        (parts.views.x + 5, parts.views.y + n as i32 * parts.row_h + parts.row_h / 2)
    }

    fn answer(m: &mut Model, kind: DialogKind, value: &str) {
        m.on_dialog(crate::dialogs::DialogResult { kind, values: vec![value.into()] });
    }

    #[test]
    fn every_playlist_says_how_many_tracks_it_has() {
        let mut m = Model::for_tests();
        m.library = pane();
        m.library.smart = vec![SmartList { name: "Everything".into(), ..SmartList::default() }];
        m.library.plain = vec![PlainList { name: "Mine".into(), tracks: vec!["/music/2.mp3".into(), "/gone.mp3".into()] }];
        m.library.changed();
        let rows = view_rows(&m.library);
        assert_eq!(rows[..6], ["All music", "Albums", "Playlists", "Mine (1)", "Smart playlists", "Everything (4)"], "{rows:?}");
    }

    #[test]
    fn the_playlists_heading_is_there_before_the_first_playlist() {
        let mut m = Model::for_tests();
        m.library = pane();
        m.library.smart = vec![SmartList { name: "Everything".into(), ..SmartList::default() }];
        m.library.plain.clear();
        m.library.changed();
        let rows = view_rows(&m.library);
        assert_eq!(rows[..4], ["All music", "Albums", "Playlists", "Smart playlists"], "{rows:?}");
    }

    #[test]
    fn tracks_carried_onto_a_playlist_go_into_it_and_stay_there() {
        let mut m = Model::for_tests();
        m.library = pane();
        m.exec(Command::LibraryPlaylistNew);
        assert!(matches!(m.ui.last(), Some(UiReq::Dialog(DialogKind::NewPlaylist, _))), "asks for a name");
        answer(&mut m, DialogKind::NewPlaylist, " Road/trip ");
        assert_eq!(popamp_core::plain::load(&m.paths.playlists_dir())[0].name, "Road_trip", "kept as a file of that name");
        // Back to all music, then two tracks are carried onto the list.
        let (x, y) = view_row(&m.library, "All music");
        m.library.press(AT, x, y, false, false, false);
        let rows = m.library.parts(AT).table.rows;
        let (tx, ty) = (rows.x + 5, rows.y + 2);
        m.library.press(AT, tx, ty, false, false, false);
        m.library.press(AT, tx, ty + PX + 3, true, false, false);
        m.library.release(AT, tx, ty + PX + 3);
        m.library.press(AT, tx, ty, false, false, false);
        let (x, y) = view_row(&m.library, "Road_trip (0)");
        assert!(m.library.drag(AT, x, y));
        assert!(m.library.dropping(), "the cursor can say it goes in");
        let run = m.library.release(AT, x, y).expect("drops");
        m.exec(run);
        assert!(!m.library.carrying());
        // Read back, a path without a drive gets one on Windows: the names tell.
        let kept = popamp_core::plain::load(&m.paths.playlists_dir()).remove(0).tracks;
        let names: Vec<_> = kept.iter().filter_map(|t| std::path::Path::new(t).file_name()).collect();
        assert_eq!(names, ["1.mp3", "2.mp3"]);
        let (x, y) = view_row(&m.library, "Road_trip (2)");
        m.library.press(AT, x, y, false, false, false);
        assert_eq!(titles(&m.library), ["One", "Two"], "in the order put");
        // Removed from the list, the track stays in the library.
        m.library.select_only(0);
        m.library.menu_for = Menu::Tracks;
        assert!(labels(&m).contains(&"Remove from “Road_trip”".to_string()));
        m.exec(Command::LibraryPlaylistRemoveTracks);
        assert_eq!((titles(&m.library), m.library.lib.tracks.len()), (vec!["Two"], 4));
        m.exec(Command::LibraryPlaylistRename);
        answer(&mut m, DialogKind::RenamePlaylist { index: 0 }, "Trip");
        assert_eq!(
            popamp_core::plain::load(&m.paths.playlists_dir()).iter().map(|l| (l.name.as_str(), l.tracks.len())).collect::<Vec<_>>(),
            [("Trip", 1)]
        );
        assert!(view_rows(&m.library).contains(&"Trip (1)".to_string()));
        // As the main playlist, it loses its repeats and missing files.
        m.library.menu_for = Menu::Lists;
        let menu = labels(&m);
        assert!(menu.contains(&"Remove duplicates from playlist".to_string()) && menu.contains(&"Remove missing files".to_string()));
        m.exec(Command::LibraryPlaylistRemoveDuplicates);
        assert_eq!(popamp_core::plain::load(&m.paths.playlists_dir())[0].tracks.len(), 1, "one track repeats none");
        m.exec(Command::LibraryPlaylistRemoveMissing);
        assert!(popamp_core::plain::load(&m.paths.playlists_dir())[0].tracks.is_empty(), "the test's tracks are not on the disk");
        m.exec(Command::LibraryPlaylistDelete);
        assert!(matches!(m.ui.last(), Some(UiReq::Dialog(DialogKind::DeletePlaylist { index: 0 }, _))), "asks first");
        answer(&mut m, DialogKind::DeletePlaylist { index: 0 }, "yes");
        assert!(popamp_core::plain::load(&m.paths.playlists_dir()).is_empty() && m.library.plain.is_empty());
    }

    #[test]
    fn a_new_playlist_does_not_take_the_name_of_another() {
        let mut m = Model::for_tests();
        m.library = pane();
        answer(&mut m, DialogKind::NewPlaylist, "Mine");
        answer(&mut m, DialogKind::NewPlaylist, "mine");
        answer(&mut m, DialogKind::NewPlaylist, " .. ");
        assert_eq!(m.library.plain.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["Mine"]);
    }

    #[test]
    fn the_folders_are_scanned_again_once_the_set_minutes_have_gone() {
        let mut m = Model::for_tests();
        m.library.lib.add_folder("/music");
        let start = m.library.scanned_at;
        let after = |secs| start + std::time::Duration::from_secs(secs);
        m.library_rescan_if_due(after(86_400));
        assert!(m.library.scan.is_none(), "not unless asked for");
        m.settings_mut().ml_rescan = true;
        m.settings_mut().ml_rescan_minutes = 10;
        m.library_rescan_if_due(after(599));
        assert!(m.library.scan.is_none());
        m.library_rescan_if_due(after(600));
        let id = m.library.scan.as_ref().map(|s| s.id);
        assert!(id.is_some());
        m.library_rescan_if_due(after(1200));
        assert_eq!(m.library.scan.as_ref().map(|s| s.id), id, "a scan under way is let finish");
        m.on_library(LibEvent::Done(id.unwrap()));
        assert!(m.library.scanned_at > start, "the next wait runs from the end of this scan");
    }

    #[test]
    fn a_rescan_hands_the_rating_to_the_file_under_its_new_name() {
        let mut m = Model::for_tests();
        let file = |path: &str| {
            let mut t = Track { stamp: Stamp { size: 1234, modified: 1 }, ..track(path, "A", "", "Song") };
            t.meta.length_ms = Some(5000);
            t
        };
        m.library.lib.add_folder("/music");
        m.library.lib.tracks = vec![file("/music/a.mp3")];
        m.library.lib.stats.rate(&m.paths.stats_file(), "/music/a.mp3", Rating::new(4).unwrap());
        m.library.scan = Some(Scan {
            id: 3,
            done: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            before: m.library.lib.tracks.clone(),
            reread: Reread::Changed,
        });
        m.on_library(LibEvent::Folder(3, "/music".into(), vec![file("/music/sorted/01 Song.mp3")]));
        m.on_library(LibEvent::Done(3));
        let kept = popamp_core::stats::Stats::load(&m.paths.stats_file());
        assert_eq!((kept.get("/music/a.mp3").rating.stars(), kept.get("/music/sorted/01 Song.mp3").rating.stars()), (0, 4));
    }

    #[test]
    fn enter_plays_and_shift_enter_enqueues() {
        let m = Model::for_tests();
        let keys = |m: &Model| m.library_menu().into_iter().take(2).map(|i| (i.label, i.accel)).collect::<Vec<_>>();
        // As the menu shows the keys: ⇧Enter on a Mac.
        let shown = |k: &str| if cfg!(target_os = "macos") { crate::mac_keys::label(k) } else { k.to_string() };
        assert_eq!(keys(&m), vec![("Play".to_string(), shown("Enter")), ("Add to playlist".to_string(), shown("Shift+Enter"))]);
    }

    /// A model with the test library on screen and one file in its playlist.
    fn library_model() -> Model {
        let mut m = Model::for_tests();
        m.library = pane();
        m.playlist.extend([popamp_core::playlist::Entry::new("/elsewhere.mp3")]);
        m
    }

    fn playing(m: &Model) -> Option<&str> {
        m.playing_entry().map(|e| e.location.as_str())
    }

    fn pretend_playing(m: &Model) {
        let info = popamp_audio::StreamInfo {
            sample_rate: 44_100,
            channels: 2,
            length_ms: Some(1000),
            bitrate_kbps: None,
            codec: "mp3".into(),
            seekable: true,
        };
        m.engine.simulate(popamp_audio::PlayState::Playing, 0, &info);
    }

    /// A plain click on row `row` of the table: down, then up.
    fn tap(m: &mut Model, row: i32) {
        let rows = m.library.parts(AT).table.rows;
        let (x, y) = (rows.x + 5, rows.y + row * (PX + 3) + 2);
        m.library.press(AT, x, y, false, false, false);
        if let Some(c) = m.library.release(AT, x, y) {
            m.exec(c);
        }
    }

    #[test]
    fn a_double_click_plays_from_the_library_and_leaves_the_playlist_alone() {
        let mut m = library_model();
        let rows = m.library.parts(AT).table.rows;
        let r = m.library.press(AT, rows.x + 5, rows.y + 2 * (PX + 3) + 2, false, false, true);
        m.exec(r.run.unwrap());
        assert_eq!((m.source, playing(&m)), (Source::Library, Some("/music/3.mp3")));
        assert_eq!(m.lib_queue.len(), 4, "the library goes on through the tracks it shows");
        assert_eq!(m.playlist.len(), 1, "the playlist is as it was");
        m.next();
        assert_eq!(playing(&m), Some("/more/4.mp3"), "Next goes on in the library");
    }

    #[test]
    fn play_takes_the_track_picked_or_only_the_tracks_picked() {
        let mut m = library_model();
        tap(&mut m, 1);
        m.exec(Command::LibraryPlay);
        assert_eq!((playing(&m), m.lib_queue.len()), (Some("/music/2.mp3"), 4));
        let rows = m.library.parts(AT).table.rows;
        m.library.press(AT, rows.x + 5, rows.y + 3 * (PX + 3) + 2, false, true, false);
        m.exec(Command::LibraryPlay);
        let queue: Vec<&str> = m.lib_queue.entries().iter().map(|e| e.location.as_str()).collect();
        assert_eq!((playing(&m), queue), (Some("/music/2.mp3"), vec!["/music/2.mp3", "/more/4.mp3"]), "two picked: those two");
    }

    #[test]
    fn while_the_library_plays_a_click_on_a_track_plays_it() {
        let mut m = library_model();
        tap(&mut m, 0);
        assert_eq!((m.source, m.lib_queue.len()), (Source::Playlist, 0), "nothing plays: a click only picks");
        m.exec(Command::LibraryPlay);
        pretend_playing(&m);
        tap(&mut m, 2);
        assert_eq!(playing(&m), Some("/music/3.mp3"));
        m.play_index(0);
        tap(&mut m, 3);
        assert_eq!(playing(&m), Some("/elsewhere.mp3"), "the playlist plays: a click does not take it over");
    }

    #[test]
    fn enqueued_tracks_are_told() {
        let mut m = library_model();
        tap(&mut m, 1);
        m.exec(Command::LibraryEnqueue);
        assert_eq!(m.transient.as_ref().map(|t| t.0.as_str()), Some("LIBRARY: 1 TRACK TO THE PLAYLIST"));
    }

    #[test]
    fn play_next_from_the_library_is_told() {
        let mut m = library_model();
        tap(&mut m, 1);
        m.exec(Command::LibraryPlayNext);
        assert_eq!(m.transient.as_ref().map(|t| t.0.as_str()), Some("LIBRARY: 1 TRACK PLAYS NEXT"));
    }

    #[test]
    fn the_middle_button_enqueues_the_track_under_it() {
        let mut p = pane();
        let rows = p.parts(AT).table.rows;
        assert_eq!(p.press_middle(AT, rows.x + 5, rows.y + 3 * (PX + 3) + 2), Some(Command::LibraryEnqueue));
        assert_eq!(p.picked(), ["/more/4.mp3"]);
        assert_eq!(p.press_middle(AT, rows.x + 5, rows.y + 30 * (PX + 3)), None, "below the rows");
    }

    #[test]
    fn delete_from_disk_takes_the_picked_files_off_the_disk_the_library_and_the_playlist() {
        use crate::dialogs::{DialogResult, Request};
        let mut m = Model::for_tests();
        let music = m.paths.config_dir.join("music");
        std::fs::create_dir_all(&music).unwrap();
        let [a, b] = ["a.mp3", "b.mp3"].map(|n| {
            std::fs::write(music.join(n), b"not music").unwrap();
            music.join(n).to_string_lossy().into_owned()
        });
        m.library.lib.tracks = vec![track(&a, "A", "", "Song A"), track(&b, "B", "", "Song B")];
        m.library.changed();
        m.on_expanded(vec![popamp_core::plformats::Item { location: a.clone(), meta: TrackMeta::default() }], AddMode::Append);
        let row = m.library.shown.iter().position(|&i| m.library.lib.tracks[i].path == a).unwrap();
        m.library.select_only(row);
        assert!(labels(&m).iter().any(|l| l.starts_with("Physically remove")), "{:?}", labels(&m));
        m.settings_mut().delete_skip_trash = true;
        m.exec(Command::LibraryDeleteFiles);
        let Some(UiReq::Dialog(kind, Request::Question { text, .. })) = m.ui.pop() else { panic!("no question") };
        assert!(text.starts_with("Permanently delete 1 file"), "{text}");
        m.on_dialog(DialogResult { kind, values: vec!["yes".into()] });
        assert!(!Path::new(&a).exists() && Path::new(&b).exists());
        assert_eq!(titles(&m.library), ["Song B"]);
        assert!(m.playlist.is_empty(), "the playlist had it too");
        assert_eq!(Library::load(&m.paths.library_file()).tracks.len(), 1, "kept so");
    }

    #[test]
    fn several_folders_go_in_at_once_and_the_next_pick_starts_beside_them() {
        use crate::dialogs::{DialogResult, Request};
        let music = std::env::temp_dir().join(format!("popamp-lib-folders-{}", std::process::id()));
        let at = |name: &str| music.join(name).to_string_lossy().into_owned();
        for name in ["A", "B", "C"] {
            std::fs::create_dir_all(music.join(name)).unwrap();
        }
        let mut m = Model::for_tests();
        let pick = |m: &mut Model| {
            m.exec(Command::LibraryAddFolder);
            let Some(UiReq::Dialog(DialogKind::LibraryFolder, Request::Folder { multiple, start, .. })) = m.ui.last() else {
                panic!("asks for folders: {:?}", m.ui.last())
            };
            assert!(*multiple, "several at once");
            start.clone()
        };
        pick(&mut m);
        m.on_dialog(DialogResult { kind: DialogKind::LibraryFolder, values: vec![at("A"), at("B"), " ".into()] });
        assert_eq!(m.library.lib.folders, [at("A"), at("B")]);
        assert_eq!(pick(&mut m), Some(music.clone()), "where the last ones were picked");
        m.on_dialog(DialogResult { kind: DialogKind::LibraryFolder, values: vec![at("B"), at("C")] });
        assert_eq!(m.library.lib.folders, [at("A"), at("B"), at("C")], "one that is there already is left alone");
        m.on_dialog(DialogResult { kind: DialogKind::LibraryFolder, values: vec![at("C")] });
        assert!(m.transient.as_ref().is_some_and(|(t, _)| t.contains("THERE ALREADY")));
        assert_eq!(Library::load(&m.paths.library_file()).folders, m.library.lib.folders, "kept");
        std::fs::remove_dir_all(&music).unwrap();
        assert_ne!(pick(&mut m), Some(music), "not a folder that is gone");
    }
}
