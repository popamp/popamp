//! The File info window, which changes the tags and the cover of a file,
//! and the Album art window, which shows the cover of the current track.

use crate::dialogs::DialogKind;
use crate::model::Model;
use crate::panels::{button, Act};
use crate::pen::largest;
use crate::widgets::{fit, Event, Form, Rect, Widget, BUTTON, ROW_H};
use popamp_audio::cover::{self, Cover};
use popamp_audio::tags::{self, Changes, CoverChange, Field};
use popamp_core::cue;
use popamp_core::playlist::{is_url, Entry};
use popamp_skin::Bitmap;
use std::path::{Path, PathBuf};

const W: i32 = 660;
/// Wide enough for the longest key, "Album artist" in every language.
const KEY_W: i32 = 150;
/// The text boxes end before the cover.
const FIELD_W: i32 = COVER_X - 10 - KEY_W;
/// Of several files, the keys are ticks, a little wider.
const MULTI_KEY_W: i32 = KEY_W + 20;
const COVER: i32 = 180;
const COVER_X: i32 = W - COVER - 10;
const FIELD_H: i32 = 22;
const FIELD_STEP: i32 = 26;

/// Tags and format of the selected (or current) entry; the tags and the
/// cover can be changed when the file is one Popamp can write.
pub struct FileInfo {
    pub(crate) form: Form<Act>,
    edit: Option<Editor>,
}

struct Editor {
    /// The file the changes go into, or the files picked to change at once.
    paths: Vec<PathBuf>,
    inputs: Vec<FieldBox>,
    cover: usize,
    change: CoverChange,
    status: usize,
}

/// A field's text box and the value it started with. Of several files,
/// the field has a tick, and is written into all of them when ticked.
struct FieldBox {
    field: Field,
    input: usize,
    was: String,
    tick: Option<usize>,
}

impl FieldBox {
    /// The new value, when it is to be written.
    fn change(&self, form: &Form<Act>) -> Option<(Field, String)> {
        let now = form.text(self.input).trim();
        let write = match self.tick {
            Some(t) => form.checked(t),
            None => now != self.was.trim(),
        };
        write.then(|| (self.field, now.to_string()))
    }
}

impl FileInfo {
    pub fn new(model: &Model) -> FileInfo {
        if !model.tag_files.is_empty() {
            return FileInfo::selection(model);
        }
        let entry = model.info_entry();
        match entry.and_then(editable) {
            Some(file) => FileInfo::editor(file),
            None => FileInfo::viewer(entry, &model.file_info_fields()),
        }
    }

    /// The files picked to change at once: those Popamp can write. One
    /// opens as itself.
    fn selection(model: &Model) -> FileInfo {
        let files: Vec<(PathBuf, Vec<(Field, String)>)> =
            model.tag_files.iter().filter(|p| tags::editable(p)).filter_map(|p| Some((p.clone(), tags::read(p).ok()?))).collect();
        match files.len() {
            0 => FileInfo::viewer(None, &[("".into(), tr!("fileInfo.editableFormats").into())]),
            1 => FileInfo::editor(editable(&Entry::new(files[0].0.to_string_lossy().into_owned())).expect("editable")),
            _ => FileInfo::several(files),
        }
    }

    /// The fields `files` may share as text boxes with ticks, the values
    /// they all hold filled in; and a cover for all of them.
    fn several(files: Vec<(PathBuf, Vec<(Field, String)>)>) -> FileInfo {
        let common = tags::common(&files.iter().map(|(_, values)| values.clone()).collect::<Vec<_>>());
        let paths: Vec<PathBuf> = files.into_iter().map(|(p, _)| p).collect();
        let mut form = Form::new(W, 0);
        form.add(Rect::new(10, 10, W - 20, ROW_H), Widget::Label { text: trn!(paths.len(), "fileInfo.files"), dim: false });
        let top = 10 + ROW_H + 8;
        let mut y = top;
        let differ = common.iter().any(|(_, shared)| shared.is_none());
        let inputs = common
            .into_iter()
            .map(|(field, shared)| {
                let mark = if shared.is_none() { " *" } else { "" };
                let name = format!("{}{mark}", label(field));
                let tick = form.add(
                    Rect::new(10, y, MULTI_KEY_W - 10, FIELD_H),
                    Widget::Check { label: name, checked: false, action: Act::WriteField },
                );
                let was = shared.unwrap_or_default();
                let cursor = was.chars().count();
                let w = COVER_X - 10 - MULTI_KEY_W;
                let input = form.add(Rect::new(MULTI_KEY_W, y, w, FIELD_H), Widget::Input { text: was.clone(), cursor });
                y += FIELD_STEP;
                FieldBox { field, input, was, tick: Some(tick) }
            })
            .collect();
        if differ {
            form.add(Rect::new(10, y + 2, COVER_X - 20, ROW_H), Widget::Label { text: tr!("fileInfo.differ").into(), dim: true });
            y += ROW_H + 4;
        }
        let cover = form.add(Rect::new(COVER_X, top, COVER, COVER), Widget::Image { image: None, note: tr!("fileInfo.coverKept").into() });
        FileInfo::finish(form, Editor { paths, inputs, cover, change: CoverChange::Keep, status: 0 }, top, y)
    }

    /// The fields as text boxes, the format as labels, the cover with its
    /// buttons.
    fn editor(file: Writable) -> FileInfo {
        let Writable { path, values, rows } = file;
        let mut form = Form::new(W, 0);
        let mut y = location(&mut form, &path.to_string_lossy());
        let top = y;
        let inputs = values
            .into_iter()
            .map(|(field, was)| {
                form.add(Rect::new(10, y + 2, KEY_W - 10, ROW_H), Widget::Label { text: label(field).into(), dim: true });
                let cursor = was.chars().count();
                let input = form.add(Rect::new(KEY_W, y, FIELD_W, FIELD_H), Widget::Input { text: was.clone(), cursor });
                y += FIELD_STEP;
                FieldBox { field, input, was, tick: None }
            })
            .collect();
        y = labels(&mut form, y + 4, rows.iter().filter(|(k, _)| !is_field(k)), FIELD_W);
        let cover =
            form.add(Rect::new(COVER_X, top, COVER, COVER), Widget::Image { image: shown(&path), note: tr!("fileInfo.noCover").into() });
        FileInfo::finish(form, Editor { paths: vec![path], inputs, cover, change: CoverChange::Keep, status: 0 }, top, y)
    }

    /// The cover's buttons, the status line and Save and Close under the
    /// fields, which end at `y`; the cover is at `top`.
    fn finish(mut form: Form<Act>, mut edit: Editor, top: i32, y: i32) -> FileInfo {
        let by = top + COVER + 8;
        button(&mut form, COVER_X, by, tr!("fileInfo.change"), Act::ChangeCover, false);
        button(&mut form, W - 10 - BUTTON.0, by, tr!("common.remove"), Act::RemoveCover, false);
        let y = y.max(by + BUTTON.1) + 8;
        edit.status = form.add(Rect::new(10, y, W - 20, ROW_H), Widget::Label { text: String::new(), dim: false });
        let by = y + ROW_H + 8;
        button(&mut form, W - 2 * BUTTON.0 - 16, by, tr!("common.save"), Act::Ok, true);
        button(&mut form, W - BUTTON.0 - 10, by, tr!("common.close"), Act::Close, false);
        form.h = by + BUTTON.1 + 10;
        FileInfo { form, edit: Some(edit) }
    }

    /// `rows` as labels, with the cover and why nothing can be changed.
    fn viewer(entry: Option<&Entry>, rows: &[(String, String)]) -> FileInfo {
        let mut form = Form::new(W, 0);
        let local = entry.filter(|e| !is_url(&e.location)).map(|e| PathBuf::from(&e.location));
        let y = labels(&mut form, 10, rows.iter(), FIELD_W);
        if let Some(path) = &local {
            form.add(Rect::new(COVER_X, 10, COVER, COVER), Widget::Image { image: shown(path), note: tr!("fileInfo.noCover").into() });
        }
        let why = entry.map_or("", |e| why_shown(&e.location));
        let y = y.max(if local.is_some() { 10 + COVER } else { 0 }) + 8;
        form.add(Rect::new(10, y, W - 20, ROW_H), Widget::Label { text: why.into(), dim: true });
        let by = y + ROW_H + 8;
        button(&mut form, W - BUTTON.0 - 10, by, tr!("common.close"), Act::Close, true);
        form.h = by + BUTTON.1 + 10;
        FileInfo { form, edit: None }
    }

    /// Acts on what happened in the form. Returns `false` when the window
    /// should close.
    pub fn handle(&mut self, ev: Event<Act>, model: &mut Model) -> bool {
        match ev {
            Event::Clicked(Act::Ok) => self.save(model),
            Event::Clicked(Act::ChangeCover) => {
                let dir = self.edit.as_ref().and_then(|e| e.paths[0].parent()).map(Path::to_path_buf);
                model.request_dialog(DialogKind::PickCover { dir });
                true
            }
            Event::Clicked(Act::RemoveCover) => {
                self.remove_cover();
                true
            }
            Event::Clicked(_) | Event::Cancel => false,
            Event::Edited => {
                self.tick_edited();
                true
            }
            _ => true,
        }
    }

    /// Ticks the fields of several files whose text was changed.
    fn tick_edited(&mut self) {
        let Some(ed) = &self.edit else { return };
        for b in &ed.inputs {
            if let Some(t) = b.tick.filter(|_| self.form.text(b.input) != b.was) {
                self.form.set_checked(t, true);
            }
        }
    }

    /// Writes what changed into each file. Keeps the window open, saying
    /// why, when that fails for any.
    fn save(&mut self, model: &mut Model) -> bool {
        let Some(ed) = &self.edit else { return false };
        let fields: Vec<(Field, String)> = ed.inputs.iter().filter_map(|b| b.change(&self.form)).collect();
        if fields.is_empty() && ed.change == CoverChange::Keep {
            return false;
        }
        let changes = Changes { fields, cover: ed.change.clone() };
        if let Err(e) = changes.check() {
            self.form.set_label(ed.status, tr!("fileInfo.notSaved", e));
            return true;
        }
        let mut failed = Vec::new();
        for path in &ed.paths {
            match tags::write(path, &changes) {
                Ok(()) => model.tags_changed(&path.to_string_lossy()),
                Err(e) => {
                    log::warn!("tags not saved into {}: {e}", path.display());
                    failed.push(e);
                }
            }
        }
        match failed.as_slice() {
            [] => false,
            [e] if ed.paths.len() == 1 => {
                self.form.set_label(ed.status, tr!("fileInfo.notSaved", e));
                true
            }
            [e, ..] => {
                self.form.set_label(ed.status, trn!(failed.len(), "fileInfo.notSavedInto", e));
                true
            }
        }
    }

    /// The picture at `path` becomes the cover, once saved.
    pub fn cover_picked(&mut self, path: &Path) {
        let Some(ed) = &mut self.edit else { return };
        let picture = std::fs::read(path).ok().and_then(tags::picture);
        match picture.as_ref().and_then(|p| Bitmap::decode(&p.data).ok()) {
            Some(img) => {
                self.form.set_image(ed.cover, Some(fit(&img, largest(COVER), largest(COVER))), "");
                self.form.set_label(ed.status, String::new());
                ed.change = CoverChange::Set(picture.expect("decoded"));
            }
            None => self.form.set_label(ed.status, tr!("fileInfo.notAPicture", file = path.display())),
        }
    }

    /// No pictures in the tags, once saved; a cover file beside the track
    /// still shows.
    fn remove_cover(&mut self) {
        let Some(ed) = &mut self.edit else { return };
        ed.change = CoverChange::Remove;
        let beside = (ed.paths.len() == 1).then(|| cover::beside(&ed.paths[0]).and_then(|p| decode_file(&p))).flatten();
        self.form.set_image(ed.cover, beside.map(|b| fit(&b, largest(COVER), largest(COVER))), tr!("fileInfo.noCover"));
    }
}

/// A file whose tags Popamp can change, as read from the file itself: the
/// playlist may hold older tags, or none yet.
struct Writable {
    path: PathBuf,
    values: Vec<(Field, String)>,
    /// What File info says about the format.
    rows: Vec<(String, String)>,
}

/// The file of `e`, when Popamp can change its tags.
fn editable(e: &Entry) -> Option<Writable> {
    let path = PathBuf::from(&e.location);
    if is_url(&e.location) || !tags::editable(&path) {
        return None;
    }
    let values = tags::read(&path).ok()?;
    // A file Popamp edits is of a format of its own, not a plug-in's.
    let rows = popamp_audio::read_meta(&path, &Default::default()).map(|m| crate::model::meta_rows(&m)).unwrap_or_default();
    Some(Writable { path, values, rows })
}

/// Why the tags of what is at `location` are shown but cannot be changed.
fn why_shown(location: &str) -> &'static str {
    let path = Path::new(location);
    if !popamp_core::playlist::is_file(location) {
        tr!("fileInfo.streamTagsFixed")
    } else if cue::split_location(location).is_some() {
        tr!("fileInfo.cueTrackTags")
    } else if !path.exists() {
        tr!("fileInfo.fileIsNotThere")
    } else if tags::named_editable(path) {
        tr!("fileInfo.unreadable")
    } else {
        tr!("fileInfo.editableFormats")
    }
}

fn is_field(key: &str) -> bool {
    key == tr!("fileInfo.location") || Field::ALL.iter().any(|&f| label(f) == key)
}

/// The name of `field` in the user's language, as the format's rows have
/// it.
fn label(field: Field) -> &'static str {
    match field {
        Field::Title => tr!("fileInfo.title"),
        Field::Artist => tr!("fileInfo.artist"),
        Field::Album => tr!("fileInfo.album"),
        Field::AlbumArtist => tr!("fileInfo.albumArtist"),
        Field::Year => tr!("fileInfo.year"),
        Field::Genre => tr!("fileInfo.genre"),
        Field::Track => tr!("fileInfo.track"),
        Field::Disc => tr!("fileInfo.disc"),
        Field::Composer => tr!("fileInfo.composer"),
        Field::Comment => tr!("fileInfo.comment"),
    }
}

/// The location across the top. Returns where the next row goes.
fn location(form: &mut Form<Act>, path: &str) -> i32 {
    form.add(Rect::new(10, 10, KEY_W - 10, ROW_H), Widget::Label { text: tr!("fileInfo.location").into(), dim: true });
    form.add(Rect::new(KEY_W, 10, W - KEY_W - 10, ROW_H), Widget::Label { text: path.into(), dim: false });
    10 + ROW_H + 8
}

/// `rows` as key and value labels from `y` down. Returns where the next row
/// goes.
fn labels<'a>(form: &mut Form<Act>, mut y: i32, rows: impl Iterator<Item = &'a (String, String)>, value_w: i32) -> i32 {
    for (k, v) in rows {
        form.add(Rect::new(10, y, KEY_W - 10, ROW_H), Widget::Label { text: k.clone(), dim: true });
        form.add(Rect::new(KEY_W, y, value_w, ROW_H), Widget::Label { text: v.clone(), dim: false });
        y += ROW_H;
    }
    y
}

/// The cover of the track at `path`, sized for the File info window.
fn shown(path: &Path) -> Option<Bitmap> {
    cover_of(path).map(|b| fit(&b, largest(COVER), largest(COVER)))
}

/// The cover of the track at `path`: in its tags, else a file beside it;
/// for a catalog's track, the one kept for it.
pub fn cover_of(path: &Path) -> Option<Bitmap> {
    if let Some(kept) = path.to_str().and_then(crate::library::catalog_covers::file_of) {
        return decode_file(&kept);
    }
    match cover::find(path)? {
        Cover::Tagged(p) => Bitmap::decode(&p.data).ok(),
        Cover::File(f) => decode_file(&f),
    }
}

/// Where a missing cover's stand-in goes in `r` (skin pixels) with a
/// caption `text_h` high: the logo's square, and the caption's line
/// under it, the two together in the middle of `r`.
pub fn no_cover_parts(r: popamp_skin::Rect, text_h: i32) -> (popamp_skin::Rect, popamp_skin::Rect) {
    let side = (r.w.min(r.h - text_h - 2) * 3 / 5).max(0);
    let top = r.y + (r.h - side - 2 - text_h) / 2;
    let logo = popamp_skin::Rect { x: r.x + (r.w - side) / 2, y: top, w: side, h: side };
    (logo, popamp_skin::Rect { x: r.x, y: top + side + 2, w: r.w, h: text_h })
}

/// Runs `f` with the player's logo in grey, `side` screen pixels square,
/// laid on `bg`: what stands where a track has no cover. The last few
/// are kept, since a grid of albums draws many at one size.
pub fn with_no_cover<R>(side: i32, bg: u32, f: impl FnOnce(&Bitmap) -> R) -> R {
    thread_local! {
        static MADE: std::cell::RefCell<Vec<((i32, u32), Bitmap)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    MADE.with_borrow_mut(|made| {
        let i = match made.iter().position(|(k, _)| *k == (side, bg)) {
            Some(i) => i,
            None => {
                if made.len() >= 4 {
                    made.remove(0);
                }
                made.push(((side, bg), grey_logo(side.max(1), bg)));
                made.len() - 1
            }
        };
        f(&made[i].1)
    })
}

fn grey_logo(side: i32, bg: u32) -> Bitmap {
    static PNG: &[u8] = include_bytes!("../../../assets/logo/png/popamp-256.png");
    let mut out = Bitmap::new(side, side, bg);
    let Ok(img) = image::load_from_memory(PNG) else { return out };
    let img = image::imageops::resize(&img.to_rgba8(), side as u32, side as u32, image::imageops::FilterType::Triangle);
    for (x, y, p) in img.enumerate_pixels() {
        let luma = (0.3 * p[0] as f32 + 0.59 * p[1] as f32 + 0.11 * p[2] as f32) as u32;
        let grey = luma << 16 | luma << 8 | luma;
        // Faint, so it reads as a stand-in and not as a cover.
        let a = p[3] as f32 / 255.0 * 0.4;
        out.set(x as i32, y as i32, popamp_skin::bitmap::mix(bg, grey, a));
    }
    out
}

/// The cover of one track at a time: read from its file (a CUE track's
/// from its sheet's) when the track changes, and kept shrunk to the size
/// it was last drawn at.
#[derive(Default)]
pub struct OneCover(std::cell::RefCell<Option<Held>>);

struct Held {
    track: String,
    art: Option<Bitmap>,
    sized: Option<((i32, i32), Bitmap)>,
}

impl OneCover {
    /// Runs `f` with the cover of `track` fitted into `size` screen
    /// pixels; none when it has no cover.
    pub fn with<R>(&self, track: &str, size: (i32, i32), f: impl FnOnce(Option<&Bitmap>) -> R) -> R {
        let mut held = self.0.borrow_mut();
        let h = match &mut *held {
            Some(h) if h.track == track => h,
            slot => {
                let file = cue::split_location(track).map_or(track, |(sheet, _)| sheet);
                let most = largest(300);
                let art = cover_of(Path::new(file)).map(|a| fit(&a, most, most));
                slot.insert(Held { track: track.to_string(), art, sized: None })
            }
        };
        let Some(art) = &h.art else { return f(None) };
        if h.sized.as_ref().is_none_or(|(at, _)| *at != size) {
            h.sized = Some((size, fit(art, size.0, size.1)));
        }
        f(h.sized.as_ref().map(|(_, b)| b))
    }

    /// The cover may be another now: it is read again when next drawn.
    pub fn forget(&self) {
        self.0.replace(None);
    }
}

fn decode_file(path: &Path) -> Option<Bitmap> {
    Bitmap::decode(&std::fs::read(path).ok()?).ok()
}

// --- Album art -------------------------------------------------------------------

const ART: i32 = 300;

/// The cover of the current track, following it.
pub struct AlbumArt {
    pub(crate) form: Form<Act>,
    image: usize,
    /// The track whose cover shows, and the tags generation it was read at.
    shown: Option<(String, u64)>,
}

impl AlbumArt {
    pub fn new(model: &Model) -> AlbumArt {
        let mut form = Form::new(ART, ART);
        let image = form.add(Rect::new(0, 0, ART, ART), Widget::Image { image: None, note: String::new() });
        let mut p = AlbumArt { form, image, shown: Some((String::new(), u64::MAX)) };
        p.refresh(model);
        p
    }

    /// Shows the cover of the current track if it changed, or its tags did.
    /// Returns whether it did.
    pub fn refresh(&mut self, model: &Model) -> bool {
        let now = model.playing_entry().map(|e| (e.location.clone(), model.tags_generation));
        if now == self.shown {
            return false;
        }
        let image = now.as_ref().filter(|(l, _)| !is_url(l)).and_then(|(l, _)| cover_of(Path::new(l)));
        let note = if now.is_some() { tr!("fileInfo.noCover") } else { tr!("fileInfo.nothingToPlay") };
        self.form.set_image(self.image, image.map(|b| fit(&b, largest(ART), largest(ART))), note);
        self.shown = now;
        true
    }

    pub fn handle(&mut self, ev: Event<Act>) -> bool {
        !matches!(ev, Event::Cancel)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A folder with a 400 by 200 `cover.png` and the path of a track in it.
    pub(crate) fn folder_with_cover(name: &str) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("popamp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Bitmap::new(400, 200, 0xff11_2233).save_png(&dir.join("cover.png")).unwrap();
        let song = dir.join("song.mp3").to_string_lossy().into_owned();
        (dir, song)
    }

    #[test]
    fn a_missing_cover_is_the_logo_in_grey_over_its_caption() {
        let bg = 0x20_2020;
        let (corner, centre) = with_no_cover(60, bg, |b| (b.get(0, 0), b.get(30, 30)));
        assert_eq!(corner, Some(bg), "the logo's round corners show the background");
        let c = centre.unwrap();
        let (r, g, b) = (c >> 16 & 0xff, c >> 8 & 0xff, c & 0xff);
        assert!(c != bg && r == g && g == b, "grey laid on it: {c:06x}");
        let area = popamp_skin::Rect { x: 0, y: 0, w: 100, h: 120 };
        let (logo, caption) = no_cover_parts(area, 13);
        assert_eq!((logo.w, logo.h, logo.x), (60, 60, 20));
        assert_eq!((caption.y, caption.y - (logo.y + logo.h)), (logo.y + 62, 2), "the caption under it");
    }

    #[test]
    fn one_cover_is_the_picture_beside_the_track_shrunk_to_its_frame() {
        let (dir, song) = folder_with_cover("one-cover");
        let cover = OneCover::default();
        let size = |w| cover.with(&song, (w, w), |a| a.map(|a| (a.w, a.h, a.px[0] & 0xff_ffff)));
        assert_eq!(size(100), Some((100, 50, 0x11_2233)), "shrunk to fit, its shape kept");
        assert_eq!(size(80), Some((80, 40, 0x11_2233)), "a new size fits it again");
        assert!(cover.with("/nowhere/x.mp3", (80, 80), |a| a.is_none()), "a track without one");
        let _ = std::fs::remove_dir_all(&dir);
    }
    use crate::panels::tests::click_button as click;
    use crate::panels::{Panel, PanelKind};
    use crate::widgets::Key;
    use popamp_core::plformats::Item;

    /// A copy of the silent fixture of type `ext`, and a model playing it.
    fn track(ext: &str, name: &str) -> (Model, PathBuf) {
        let dir = std::env::temp_dir().join(format!("popamp-fileinfo-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("song.{ext}"));
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../crates/popamp-audio/tests/fixtures/silence.{ext}"));
        std::fs::copy(fixture, &path).unwrap();
        let mut m = Model::for_tests();
        let item = Item { location: path.to_string_lossy().into_owned(), ..Item::default() };
        m.on_expanded(vec![item], crate::model::AddMode::Append);
        m.playlist.select_only(0);
        (m, path)
    }

    fn editor(p: &Panel) -> &Editor {
        let Panel::Info(info) = p else { panic!("not File info") };
        info.edit.as_ref().expect("editable")
    }

    /// Replaces the text of `field` as typed.
    fn set(p: &mut Panel, m: &mut Model, field: Field, text: &str) {
        let i = editor(p).inputs.iter().find(|b| b.field == field).unwrap().input;
        let r = p.form().rect(i);
        p.form_mut().mouse_down(r.x + 2, r.y + 2, false);
        for _ in 0..p.form().text(i).chars().count() {
            let ev = p.form_mut().key(Key::Backspace);
            p.handle(ev, m);
        }
        for c in text.chars() {
            let ev = p.form_mut().key(Key::Char(c));
            p.handle(ev, m);
        }
    }

    fn press(p: &mut Panel, m: &mut Model, key: Key) -> bool {
        let ev = p.form_mut().key(key);
        p.handle(ev, m)
    }

    fn status(p: &Panel) -> String {
        match p.form().widget(editor(p).status) {
            Widget::Label { text, .. } => text.clone(),
            _ => unreachable!(),
        }
    }

    fn texts(p: &Panel) -> Vec<String> {
        (0..p.form().count_all())
            .filter_map(|i| match p.form().widget(i) {
                Widget::Label { text, .. } | Widget::Input { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn saving_writes_what_changed_and_the_playlist_reads_it_again() {
        let (mut m, path) = track("flac", "save");
        let mut p = Panel::open(PanelKind::FileInfo, &m);
        set(&mut p, &mut m, Field::Title, "New title");
        set(&mut p, &mut m, Field::Track, "2/9");
        assert!(!press(&mut p, &mut m, Key::Enter), "Save closes the window");
        let meta = popamp_audio::read_meta(&path, &Default::default()).unwrap();
        assert_eq!((meta.title.as_deref(), meta.track.as_deref()), (Some("New title"), Some("2")));
        assert!(m.playlist.entry(0).unwrap().meta.is_none(), "the entry reads its tags again");
        assert_eq!(m.tags_generation, 1);
        let p = Panel::open(PanelKind::FileInfo, &m);
        let shown = texts(&p);
        for want in ["New title", "2/9", "FLAC"] {
            assert!(shown.iter().any(|t| t == want), "{want} read from the file: {shown:?}");
        }
    }

    #[test]
    fn a_bad_value_keeps_the_window_open_and_says_why() {
        let (mut m, path) = track("mp3", "bad");
        let before = std::fs::read(&path).unwrap();
        let mut p = Panel::open(PanelKind::FileInfo, &m);
        set(&mut p, &mut m, Field::Year, "soon");
        assert!(click(&mut p, &mut m, Act::Ok));
        assert_eq!(status(&p), "Not saved: Year must be a year or a date");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(m.tags_generation, 0);
    }

    #[test]
    fn nothing_changed_closes_without_writing() {
        let (mut m, path) = track("ogg", "same");
        let before = std::fs::read(&path).unwrap();
        let mut p = Panel::open(PanelKind::FileInfo, &m);
        assert!(!click(&mut p, &mut m, Act::Ok));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(!press(&mut Panel::open(PanelKind::FileInfo, &m), &mut m, Key::Escape));
    }

    #[test]
    fn a_picked_picture_becomes_the_cover_and_remove_takes_it() {
        let (mut m, path) = track("m4a", "cover");
        let png = path.with_file_name("art.png");
        Bitmap::new(1200, 600, 0xff00_80ff).save_png(&png).unwrap();
        let mut p = Panel::open(PanelKind::FileInfo, &m);
        assert!(click(&mut p, &mut m, Act::ChangeCover), "asks for a picture");
        let not = path.with_file_name("notes.txt");
        std::fs::write(&not, "hello").unwrap();
        p.cover_picked(&not);
        assert!(status(&p).ends_with("is not a JPEG, PNG, GIF or BMP picture."), "{}", status(&p));
        p.cover_picked(&png);
        assert_eq!(status(&p), "");
        let Widget::Image { image: Some(shown), .. } = p.form().widget(editor(&p).cover) else { panic!("no preview") };
        assert_eq!((shown.w, shown.h), (3 * COVER, 3 * COVER / 2), "fitted to the cover at ×3");
        assert!(!click(&mut p, &mut m, Act::Ok));
        assert_eq!(cover::tagged(&path).map(|c| c.data.to_vec()), Some(std::fs::read(&png).unwrap()));
        let mut p = Panel::open(PanelKind::FileInfo, &m);
        assert!(matches!(p.form().widget(editor(&p).cover), Widget::Image { image: Some(_), .. }), "shows the saved cover");
        assert!(click(&mut p, &mut m, Act::RemoveCover));
        assert!(matches!(p.form().widget(editor(&p).cover), Widget::Image { image: None, .. }));
        assert!(!click(&mut p, &mut m, Act::Ok));
        assert_eq!(cover::tagged(&path), None);
    }

    #[test]
    fn it_says_why_the_tags_cannot_be_changed() {
        let (mut m, path) = track("flac", "why");
        let says = |m: &mut Model, location: &str, words: &str| {
            m.info_file = Some(Entry::new(location.to_string()));
            let shown = texts(&Panel::open(PanelKind::FileInfo, m));
            assert!(shown.iter().any(|t| t.contains(words)), "{location}: {shown:?}");
        };
        says(&mut m, &path.with_file_name("disc.cue#4").to_string_lossy(), "CUE sheet");
        // Of a size, but nothing written yet: a download still going.
        std::fs::write(&path, vec![0u8; 4096]).unwrap();
        let file = path.to_string_lossy().into_owned();
        says(&mut m, &file, "damaged or still downloading");
        std::fs::remove_file(&path).unwrap();
        says(&mut m, &file, "not there");
    }

    #[test]
    fn files_popamp_cannot_write_are_only_shown() {
        let (mut m, _) = track("wav", "wav");
        let mut p = Panel::open(PanelKind::FileInfo, &m);
        let Panel::Info(info) = &p else { panic!() };
        assert!(info.edit.is_none());
        assert!(texts(&p).contains(&"Popamp can change the tags of MP3, FLAC, Ogg Vorbis and MP4 files.".to_string()));
        assert!(!press(&mut p, &mut m, Key::Enter), "Enter closes");
        let mut m = Model::for_tests();
        m.on_expanded(vec![Item { location: "http://radio.example/live".into(), ..Item::default() }], crate::model::AddMode::Append);
        m.playlist.select_only(0);
        let p = Panel::open(PanelKind::FileInfo, &m);
        assert!(texts(&p).contains(&"A stream's tags cannot be changed.".to_string()));
        assert!(texts(&Panel::open(PanelKind::FileInfo, &Model::for_tests())).contains(&"No file selected.".to_string()));
    }

    /// Two files with their own titles and years, both picked in the
    /// playlist, and File info opened on them as Shift+E does.
    fn two_tracks(name: &str) -> (Model, [PathBuf; 2], Panel) {
        let (mut m, first) = track("flac", name);
        let second = first.with_file_name("other.mp3");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-audio/tests/fixtures/silence.mp3");
        std::fs::copy(fixture, &second).unwrap();
        for (path, title, year) in [(&first, "One", "1975"), (&second, "Two", "1976")] {
            let fields = vec![(Field::Title, title.into()), (Field::Year, year.into()), (Field::Album, "Opera".into())];
            tags::write(path, &Changes { fields, cover: CoverChange::Keep }).unwrap();
        }
        m.on_expanded(vec![Item { location: second.to_string_lossy().into_owned(), ..Item::default() }], crate::model::AddMode::Append);
        m.playlist.select_all(true);
        m.exec(popamp_core::Command::EditSelectionTags);
        let p = Panel::open(PanelKind::FileInfo, &m);
        (m, [first, second], p)
    }

    fn read(path: &Path, field: Field) -> String {
        tags::read(path).unwrap().into_iter().find(|(f, _)| *f == field).unwrap().1
    }

    fn tick(p: &mut Panel, field: Field) -> usize {
        editor(p).inputs.iter().find(|b| b.field == field).unwrap().tick.expect("a tick")
    }

    #[test]
    fn several_files_take_the_fields_typed_and_keep_their_own_titles() {
        let (mut m, files, mut p) = two_tracks("several");
        assert!(texts(&p).contains(&"2 files".to_string()), "{:?}", texts(&p));
        assert!(editor(&p).inputs.iter().all(|b| b.field != Field::Title && b.field != Field::Track));
        let album = editor(&p).inputs.iter().find(|b| b.field == Field::Album).unwrap().input;
        assert_eq!(p.form().text(album), "Opera", "the value both hold");
        set(&mut p, &mut m, Field::Artist, "Queen");
        let artist = tick(&mut p, Field::Artist);
        assert!(p.form().checked(artist), "typing ticks the field");
        assert!(!press(&mut p, &mut m, Key::Enter), "Save closes the window");
        for (path, title, year) in [(&files[0], "One", "1975"), (&files[1], "Two", "1976")] {
            assert_eq!(read(path, Field::Artist), "Queen");
            assert_eq!((read(path, Field::Title), read(path, Field::Year)), (title.into(), year.into()), "untouched");
        }
        assert_eq!(m.tags_generation, 2, "both read again");
    }

    #[test]
    fn a_ticked_empty_field_clears_it_in_all_and_a_bad_one_writes_none() {
        let (mut m, files, mut p) = two_tracks("clear");
        let year = tick(&mut p, Field::Year);
        assert!(matches!(p.form().widget(year), Widget::Check { label, .. } if label == "Year *"), "marked as differing");
        p.form_mut().set_checked(year, true);
        assert!(!click(&mut p, &mut m, Act::Ok));
        assert!(files.iter().all(|f| read(f, Field::Year).is_empty()));
        let mut p = Panel::open(PanelKind::FileInfo, &m);
        set(&mut p, &mut m, Field::Disc, "one");
        assert!(click(&mut p, &mut m, Act::Ok), "stays open");
        assert_eq!(status(&p), "Not saved: Disc must be a number, or two as 3/12");
        assert!(files.iter().all(|f| read(f, Field::Disc).is_empty()));
    }

    #[test]
    fn file_info_after_several_is_about_one_again() {
        let (mut m, _, _) = two_tracks("back");
        m.exec(popamp_core::Command::FileInfo);
        let p = Panel::open(PanelKind::FileInfo, &m);
        assert!(editor(&p).inputs.iter().any(|b| b.field == Field::Title), "one file's own editor");
    }

    #[test]
    fn album_art_follows_the_current_track_and_its_tags() {
        let (mut m, path) = track("flac", "art");
        let png = path.with_file_name("cover.png");
        let mut art = AlbumArt::new(&m);
        let shows = |a: &AlbumArt| match a.form.widget(a.image) {
            Widget::Image { image, note } => (image.as_ref().map(|b| (b.w, b.h)), note.clone()),
            _ => unreachable!(),
        };
        assert_eq!(shows(&art), (None, "Nothing to play".into()));
        m.play_index(0);
        assert!(art.refresh(&m));
        assert_eq!(shows(&art), (None, "No cover".into()));
        assert!(!art.refresh(&m), "nothing new");
        Bitmap::new(1000, 1000, 0xffff_0000).save_png(&png).unwrap();
        m.tags_changed(&path.to_string_lossy());
        assert!(art.refresh(&m));
        assert_eq!(shows(&art).0, Some((3 * ART, 3 * ART)), "a cover file beside it, fitted to the window at ×3");
        assert!(art.handle(Event::None) && !art.handle(Event::Cancel));
    }
}
