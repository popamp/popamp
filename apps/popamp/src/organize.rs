//! Copy to library, Move to library and Organize files: Strawberry's
//! Organize Files dialog. The picked tracks go into a collection folder
//! under names made from a format of their tags, away from the window;
//! what could not be done is told after. See `popamp_core::organize`.

use crate::library::LibEvent;
use crate::model::{AppEvent, Model, UiReq};
use crate::panels::{button, Act, PanelKind};
use crate::widgets::{Event, Form, Rect, Widget, BUTTON, ROW_H, SPACE_H};
use popamp_core::meta::TrackMeta;
use popamp_core::organize::{self, Format, NewSong, Options, Outcome, Problem, Song, UniqueNames, DEFAULT_FORMAT};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

/// The tracks to organize and how the dialog opens on them.
#[derive(Debug, Clone)]
pub struct Request {
    pub songs: Vec<(String, Arc<TrackMeta>)>,
    /// "Keep the original files" picked at first.
    pub copy: bool,
}

/// The tags the Insert... menu offers, by their names, which it lists in
/// order as Strawberry does.
fn tag_titles() -> Vec<(&'static str, &'static str)> {
    let mut tags = vec![
        (tr!("organize.tag.title"), "title"),
        (tr!("organize.tag.album"), "album"),
        (tr!("organize.tag.artist"), "artist"),
        (tr!("organize.tag.artistInitial"), "artistinitial"),
        (tr!("organize.tag.albumArtist"), "albumartist"),
        (tr!("organize.tag.composer"), "composer"),
        (tr!("organize.tag.performer"), "performer"),
        (tr!("organize.tag.grouping"), "grouping"),
        (tr!("organize.tag.track"), "track"),
        (tr!("organize.tag.disc"), "disc"),
        (tr!("organize.tag.year"), "year"),
        (tr!("organize.tag.originalYear"), "originalyear"),
        (tr!("organize.tag.genre"), "genre"),
        (tr!("organize.tag.comment"), "comment"),
        (tr!("organize.tag.length"), "length"),
        (tr!("organize.tag.bitrate"), "bitrate"),
        (tr!("organize.tag.sampleRate"), "samplerate"),
        (tr!("organize.tag.bitDepth"), "bitdepth"),
        (tr!("organize.tag.fileExtension"), "extension"),
    ];
    tags.sort_by(|a, b| a.0.cmp(b.0));
    tags
}

/// The check boxes of the naming options, in the dialog's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opt {
    RemoveProblematic,
    RemoveNonFat,
    RemoveNonAscii,
    AllowAsciiExt,
    ReplaceSpaces,
    Overwrite,
    AlbumCover,
}

impl Opt {
    const ALL: [Opt; 7] = [
        Opt::RemoveProblematic,
        Opt::RemoveNonFat,
        Opt::RemoveNonAscii,
        Opt::AllowAsciiExt,
        Opt::ReplaceSpaces,
        Opt::Overwrite,
        Opt::AlbumCover,
    ];

    fn label(self) -> &'static str {
        match self {
            Opt::RemoveProblematic => tr!("organize.removeProblematic"),
            Opt::RemoveNonFat => tr!("organize.removeNonFat"),
            Opt::RemoveNonAscii => tr!("organize.removeNonAscii"),
            Opt::AllowAsciiExt => tr!("organize.allowAsciiExt"),
            Opt::ReplaceSpaces => tr!("organize.replaceSpaces"),
            Opt::Overwrite => tr!("organize.overwrite"),
            Opt::AlbumCover => tr!("organize.albumCover"),
        }
    }

    fn slot(self, s: &mut popamp_core::config::Settings) -> &mut bool {
        match self {
            Opt::RemoveProblematic => &mut s.organize_remove_problematic,
            Opt::RemoveNonFat => &mut s.organize_remove_non_fat,
            Opt::RemoveNonAscii => &mut s.organize_remove_non_ascii,
            Opt::AllowAsciiExt => &mut s.organize_allow_ascii_ext,
            Opt::ReplaceSpaces => &mut s.organize_replace_spaces,
            Opt::Overwrite => &mut s.organize_overwrite,
            Opt::AlbumCover => &mut s.organize_albumcover,
        }
    }

    /// Strawberry's `RestoreDefaults`.
    fn default(self) -> bool {
        matches!(self, Opt::RemoveProblematic | Opt::ReplaceSpaces | Opt::AlbumCover)
    }
}

const W: i32 = 820;
const KEY_W: i32 = 190;
/// The two buttons on the left hold longer words than OK and Cancel:
/// "Восстановить значения по умолчанию" is about 250 wide.
const WIDE_BUTTON: i32 = 270;
const PREVIEW_ROWS: i32 = 8;

pub struct OrganizeDialog {
    pub(crate) form: Form<Act>,
    songs: Vec<(String, Arc<TrackMeta>)>,
    folders: Vec<String>,
    destination: usize,
    after_copying: usize,
    naming: usize,
    insert: usize,
    checks: [usize; 7],
    preview: usize,
    free_space: usize,
    ok: usize,
    /// What the tracks take on the disk, Strawberry's `total_size_`.
    total_size: u64,
    /// The names the tracks get, as the preview shows them.
    new_songs: Vec<NewSong>,
}

impl OrganizeDialog {
    pub fn new(model: &Model) -> OrganizeDialog {
        let request = model.organize.clone().unwrap_or(Request { songs: Vec::new(), copy: true });
        let folders = model.library.lib.folders.clone();
        let mut form = Form::new(W, 0);
        let key = |form: &mut Form<Act>, y: i32, text: &str| {
            form.add(Rect::new(10, y + 3, KEY_W - 10, ROW_H), Widget::Label { text: text.into(), dim: false });
        };
        key(&mut form, 10, tr!("organize.destination"));
        let options = folders.iter().map(|f| native(f)).collect();
        let destination = form.add(Rect::new(KEY_W, 10, W - KEY_W - 10, 24), Widget::Choice { options, selected: 0 });
        key(&mut form, 40, tr!("organize.afterCopying"));
        let options = vec![tr!("organize.keepOriginals").to_string(), tr!("organize.deleteOriginals").to_string()];
        let after_copying =
            form.add(Rect::new(KEY_W, 40, W - KEY_W - 10, 24), Widget::Choice { options, selected: usize::from(!request.copy) });
        let free_space = form.add(Rect::new(10, 72, W - 20, SPACE_H), Widget::Space { free: 0, total: 0, adding: 0 });
        let top = 76 + SPACE_H + 4;
        let rows = 3 + Opt::ALL.len() as i32;
        form.add(Rect::new(6, top, W - 12, 26 + rows * 24 + 8), Widget::Group { label: tr!("organize.namingOptions").into() });
        let mut y = top + 22;
        for hint in [tr!("organize.tokensHint"), tr!("organize.blocksHint")] {
            form.add(Rect::new(16, y, W - 32, ROW_H), Widget::Label { text: hint.into(), dim: true });
            y += ROW_H + 2;
        }
        y += 4;
        let insert_w = 140;
        let naming = form.add(Rect::new(16, y, W - 32 - insert_w - 8, 24), Widget::Input { text: String::new(), cursor: 0 });
        let mut options = vec![tr!("organize.insert").to_string()];
        options.extend(tag_titles().into_iter().map(|(t, _)| t.to_string()));
        let insert = form.add(Rect::new(W - 16 - insert_w, y, insert_w, 24), Widget::Choice { options, selected: 0 });
        y += 30;
        let checks = Opt::ALL.map(|o| {
            let i = form
                .add(Rect::new(16, y, W - 32, 22), Widget::Check { label: o.label().into(), checked: false, action: Act::OrganizeOption });
            y += 24;
            i
        });
        let top = y + 14;
        let h = 22 + PREVIEW_ROWS * ROW_H + 4 + 10;
        form.add(Rect::new(6, top, W - 12, h), Widget::Group { label: tr!("organize.preview").into() });
        let preview = form.add(Rect::new(16, top + 22, W - 32, PREVIEW_ROWS * ROW_H + 4), Widget::list());
        let by = top + h + 10;
        let wide = |form: &mut Form<Act>, x: i32, label: &str, action: Act| {
            form.add(Rect::new(x, by, WIDE_BUTTON, BUTTON.1), Widget::Button { label: label.into(), action, default: false });
        };
        wide(&mut form, 10, tr!("organize.restoreDefaults"), Act::RestoreDefaults);
        wide(&mut form, 16 + WIDE_BUTTON, tr!("organize.saveSettings"), Act::SaveSettings);
        let ok = button(&mut form, W - 2 * BUTTON.0 - 16, by, tr!("common.ok"), Act::Ok, true);
        button(&mut form, W - BUTTON.0 - 10, by, tr!("common.cancel"), Act::Close, false);
        form.h = by + BUTTON.1 + 10;
        let total_size = request.songs.iter().filter_map(|(p, _)| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
        let mut d = OrganizeDialog {
            form,
            songs: request.songs,
            folders,
            destination,
            after_copying,
            naming,
            insert,
            checks,
            preview,
            free_space,
            ok,
            total_size,
            new_songs: Vec::new(),
        };
        d.load_settings(model);
        d
    }

    /// Strawberry's `LoadSettings`, when the dialog shows.
    fn load_settings(&mut self, model: &Model) {
        let s = model.settings();
        self.form.set_text(self.naming, &s.organize_format);
        for (o, &i) in Opt::ALL.iter().zip(&self.checks) {
            self.form.set_checked(i, *o.slot(&mut s.clone()));
        }
        if let Some(n) = self.folders.iter().position(|f| *f == s.organize_destination) {
            self.form.set_choice(self.destination, n);
        }
        self.update_previews();
    }

    /// Strawberry's `SaveSettings`: only its button keeps them.
    fn save_settings(&self, model: &mut Model) {
        let format = self.form.text(self.naming).to_string();
        let destination = self.folders.get(self.form.choice(self.destination)).cloned().unwrap_or_default();
        let s = model.settings_mut();
        s.organize_format = format;
        s.organize_destination = destination;
        for (o, &i) in Opt::ALL.iter().zip(&self.checks) {
            *o.slot(s) = self.form.checked(i);
        }
    }

    fn restore_defaults(&mut self) {
        self.form.set_text(self.naming, DEFAULT_FORMAT);
        for (o, &i) in Opt::ALL.iter().zip(&self.checks) {
            self.form.set_checked(i, o.default());
        }
        self.update_previews();
    }

    fn checked(&self, o: Opt) -> bool {
        self.form.checked(self.checks[Opt::ALL.iter().position(|&p| p == o).expect("an option")])
    }

    fn format(&self) -> Format {
        Format {
            remove_problematic: self.checked(Opt::RemoveProblematic),
            remove_non_fat: self.checked(Opt::RemoveNonFat),
            remove_non_ascii: self.checked(Opt::RemoveNonAscii),
            allow_ascii_ext: self.checked(Opt::AllowAsciiExt),
            replace_spaces: self.checked(Opt::ReplaceSpaces),
            ..Format::new(self.form.text(self.naming))
        }
    }

    fn root(&self) -> Option<&String> {
        self.folders.get(self.form.choice(self.destination))
    }

    /// Strawberry's `UpdatePreviews`: the names the tracks get, OK only
    /// when every one has a name of its own.
    fn update_previews(&mut self) {
        let allow_ext = self.checks[Opt::ALL.iter().position(|&o| o == Opt::AllowAsciiExt).expect("an option")];
        self.form.set_disabled(allow_ext, !self.checked(Opt::RemoveNonAscii));
        let format = self.format();
        let root = self.root().cloned();
        let mut ok = format.is_valid() && !self.songs.is_empty() && root.is_some();
        let (free, total) = root.as_deref().and_then(|r| disk_space(Path::new(r))).unwrap_or((0, 0));
        self.form.set_space(self.free_space, free, total, self.total_size);
        if total != 0 && self.total_size > free {
            ok = false;
        }
        self.new_songs = match (&root, ok) {
            (Some(root), true) => new_songs(&self.songs, &format, root),
            _ => Vec::new(),
        };
        if self.new_songs.is_empty() {
            ok = false;
        }
        let rows = root.map_or_else(Vec::new, |root| {
            self.new_songs
                .iter()
                .map(|s| {
                    let path = native(&format!("{root}/{}", s.new_filename));
                    if s.unique {
                        path
                    } else {
                        format!("[!] {path}")
                    }
                })
                .collect()
        });
        ok &= self.new_songs.iter().all(|s| s.unique);
        self.form.set_rows(self.preview, rows, None);
        self.form.set_disabled(self.ok, !ok);
    }

    /// Acts on what happened in the form. Returns `false` when the window
    /// should close.
    pub fn handle(&mut self, ev: Event<Act>, model: &mut Model) -> bool {
        match ev {
            Event::Clicked(Act::Ok) => !self.accept(model),
            Event::Clicked(Act::SaveSettings) => {
                self.save_settings(model);
                true
            }
            Event::Clicked(Act::RestoreDefaults) => {
                self.restore_defaults();
                true
            }
            Event::Clicked(_) | Event::Cancel => false,
            Event::Selected => {
                let picked = self.form.choice(self.insert);
                if picked > 0 {
                    if let Some((_, tag)) = tag_titles().get(picked - 1) {
                        self.form.insert_text(self.naming, &format!("%{tag}"));
                    }
                    self.form.set_choice(self.insert, 0);
                }
                self.update_previews();
                true
            }
            Event::Edited | Event::Toggled(..) => {
                self.update_previews();
                true
            }
            _ => true,
        }
    }

    /// Strawberry's `accept`: starts organizing; false when OK is off.
    fn accept(&self, model: &mut Model) -> bool {
        let Some(root) = self.root().cloned() else { return false };
        if self.new_songs.is_empty() || !self.new_songs.iter().all(|s| s.unique) {
            return false;
        }
        let options = Options {
            copy: self.form.choice(self.after_copying) == 0,
            overwrite: self.checked(Opt::Overwrite),
            albumcover: self.checked(Opt::AlbumCover),
            remove_empty: model.settings().ml_remove_empty_folders,
        };
        model.start_organize(root, self.new_songs.clone(), options);
        true
    }
}

/// The free and whole space of the disk `path` is on, Strawberry's
/// `FileSystemFreeSpace` and `FileSystemCapacity`.
#[cfg(unix)]
fn disk_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut fs = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: `c` is a NUL-terminated path and `fs` is room for the answer.
    if unsafe { libc::statvfs(c.as_ptr(), fs.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs filled it in.
    let fs = unsafe { fs.assume_init() };
    // f_blocks and f_bavail count f_frsize; f_bsize is larger on macOS.
    // The fields are u64 on Linux but u32 on macOS, hence the casts.
    #[allow(clippy::unnecessary_cast)]
    let (unit, free, blocks) = (fs.f_frsize as u64, fs.f_bavail as u64, fs.f_blocks as u64);
    Some((free * unit, blocks * unit))
}

#[cfg(windows)]
fn disk_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: `wide` is a NUL-terminated path and the answers are u64s.
    let done = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    (done != 0).then_some((free, total))
}

/// The names `songs` get under `root`, Strawberry's
/// `ComputeNewSongsFilenames`: none when one of them gets no name.
fn new_songs(songs: &[(String, Arc<TrackMeta>)], format: &Format, root: &str) -> Vec<NewSong> {
    let sources: Vec<&str> = songs.iter().map(|(p, _)| p.as_str()).collect();
    let mut unique = UniqueNames::new(root, &sources);
    let mut out = Vec::new();
    for (path, meta) in songs {
        let file = popamp_core::cue::split_location(path).map_or(path.as_str(), |(f, _)| f);
        let Some((mut name, is_unique)) = format.filename_for(&Song { meta, path: Path::new(file) }, "") else { return Vec::new() };
        if is_unique {
            name = unique.make(&name, path);
        }
        out.push(NewSong { source: path.clone(), new_filename: name, unique: is_unique });
    }
    out
}

/// `path` with the system's separators, as Strawberry's preview shows it.
fn native(path: &str) -> String {
    if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_string()
    }
}

/// Strawberry's message for `p`.
fn problem_text(p: &Problem) -> String {
    match p {
        Problem::Cue(sheet) => tr!("organize.problem.cue", a = native(sheet)),
        Problem::NotThere(f) => tr!("organize.problem.notThere", a = f),
        Problem::Outside(f, root) => tr!("organize.problem.outside", a = f, b = root),
        Problem::NoFolder(d) => tr!("organize.problem.noFolder", a = d),
        Problem::Exists(f) => tr!("organize.problem.exists", a = f),
        Problem::CannotMove(f, to) => tr!("organize.problem.cannotMove", a = f, b = to),
        Problem::CannotCopy(f, to) => tr!("organize.problem.cannotCopy", a = f, b = to),
    }
}

impl Model {
    /// Opens Organize Files on the tracks at `locations` with their tags;
    /// `copy` picks "Keep the original files". Only files are organized.
    pub fn organize_tracks(&mut self, tracks: Vec<(String, Option<Arc<TrackMeta>>)>, copy: bool) {
        let songs: Vec<(String, Arc<TrackMeta>)> = tracks
            .into_iter()
            .filter(|(l, _)| popamp_core::playlist::is_file(l))
            .map(|(l, meta)| {
                let meta =
                    meta.unwrap_or_else(|| Arc::new(popamp_audio::read_meta(Path::new(&l), &Default::default()).unwrap_or_default()));
                (l, meta)
            })
            .collect();
        if songs.is_empty() {
            let text = tr!("organize.noSongs").into();
            return self.ui.push(UiReq::Dialog(
                crate::dialogs::DialogKind::Info,
                crate::dialogs::Request::Info { title: tr!("organize.error").into(), text },
            ));
        }
        self.organize = Some(Request { songs, copy });
        self.ui.push(UiReq::Panel(PanelKind::Organize));
    }

    /// The playlist's picked tracks, with the tags it has of them.
    pub fn playlist_picked_tracks(&self) -> Vec<(String, Option<Arc<TrackMeta>>)> {
        self.playlist.entries().iter().filter(|e| e.selected).map(|e| (e.location.clone(), e.meta.clone())).collect()
    }

    /// Whether the playlist's first picked track is in the collection: its
    /// menu then offers Organize files... in place of Copy and Move.
    pub fn picked_in_collection(&self) -> bool {
        let first = self.playlist.entries().iter().find(|e| e.selected);
        first.is_some_and(|e| self.library.lib.tracks.iter().any(|t| t.path == e.location))
    }

    /// Organizes `songs` into `root` away from the window;
    /// `LibEvent::Organized` tells when it is done.
    pub fn start_organize(&mut self, root: String, songs: Vec<NewSong>, options: Options) {
        let (events, roots) = (self.events.clone(), self.library.lib.folders.clone());
        let spawned = std::thread::Builder::new().name("popamp-organize".into()).spawn(move || {
            let cover = |p: &Path| popamp_audio::cover::beside(p);
            let cue = |l: &str| popamp_core::cue::split_location(l).map(|(f, _)| f.to_string());
            let outcome = organize::organize(&root, &songs, options, &roots, &cover, &cue);
            events.send(AppEvent::Library(LibEvent::Organized(outcome, options.copy)));
        });
        if let Err(e) = spawned {
            log::warn!("cannot start organizing: {e}");
        }
    }

    /// Organizing ended: as in Clementine, a playlist keeps the files it
    /// had, and those moved away show as missing, for Remove missing
    /// files to take away; the library looks through its folders, and
    /// what failed is told, as Strawberry's error dialog does.
    pub fn organized(&mut self, out: &Outcome, copy: bool) {
        if !copy {
            let moved: HashSet<&str> = out.done.iter().map(|(old, _)| old.as_str()).collect();
            for list in [&mut self.playlist, &mut self.lib_queue] {
                list.mark_missing(|location| moved.contains(location));
            }
            self.pl_dirty += 1;
        }
        self.library_rescan(crate::library::Reread::Changed);
        if out.failed.is_empty() {
            return;
        }
        let label = if out.done.is_empty() { tr!("organize.problemsAll") } else { tr!("organize.problemsSome") };
        let mut text = format!("{label}\n\n{}", out.failed.join("\n"));
        if !out.log.is_empty() {
            text.push_str("\n\n");
            text.push_str(&out.log.iter().map(problem_text).collect::<Vec<_>>().join("\n"));
        }
        let title = tr!("organize.errorCopying").into();
        self.ui.push(UiReq::Dialog(crate::dialogs::DialogKind::Info, crate::dialogs::Request::Info { title, text }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::tests::click_button as click;
    use crate::panels::Panel;
    use popamp_core::plformats::Item;

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("popamp-organize-app-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A model with a tagged FLAC in `in/` picked in the playlist and a
    /// collection folder `lib/`.
    #[test]
    fn the_free_space_bar_shows_the_disk_and_ok_goes_off_when_the_songs_do_not_fit() {
        let (mut m, d) = setup("space");
        std::fs::create_dir_all(d.join("lib")).unwrap();
        m.exec(popamp_core::Command::CopyToLibrary);
        let mut p = Panel::open(PanelKind::Organize, &m);
        let size = std::fs::metadata(d.join("in/song.flac")).unwrap().len();
        let Widget::Space { free, total, adding } = *p.form().widget(dialog(&p).free_space) else { panic!() };
        assert!(total > 0 && free <= total, "the disk the library folder is on");
        assert_eq!(adding, size, "the new songs are the picked files");
        assert!(!p.form().disabled(dialog(&p).ok));
        let Panel::Organize(o) = &mut p else { panic!() };
        // Far past the disk: its free space can change between two looks.
        o.total_size = u64::MAX;
        o.update_previews();
        assert!(p.form().disabled(dialog(&p).ok), "more than the disk has room for");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn setup(name: &str) -> (Model, std::path::PathBuf) {
        let d = scratch(name);
        let file = d.join("in/song.flac");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-audio/tests/fixtures/silence.flac");
        std::fs::copy(fixture, &file).unwrap();
        use popamp_audio::tags::{Changes, CoverChange, Field};
        let fields = vec![
            (Field::Artist, "Queen".into()),
            (Field::Album, "Opera".into()),
            (Field::Title, "Song".into()),
            (Field::Track, "1".into()),
        ];
        popamp_audio::tags::write(&file, &Changes { fields, cover: CoverChange::Keep }).unwrap();
        let mut m = Model::for_tests();
        m.library.lib.folders.push(d.join("lib").to_string_lossy().into_owned());
        m.on_expanded(vec![Item { location: file.to_string_lossy().into_owned(), ..Item::default() }], crate::model::AddMode::Append);
        m.playlist.select_all(true);
        (m, d)
    }

    fn dialog(p: &Panel) -> &OrganizeDialog {
        let Panel::Organize(d) = p else { panic!("not Organize Files") };
        d
    }

    #[test]
    fn move_to_library_previews_the_default_name_and_moves_the_file() {
        let (mut m, d) = setup("move");
        m.exec(popamp_core::Command::MoveToLibrary);
        let mut p = Panel::open(PanelKind::Organize, &m);
        let want = native(&format!("{}/Queen/Opera/01_-_Queen_-_Opera_-_Song.flac", d.join("lib").display()));
        assert_eq!(dialog(&p).new_songs.len(), 1);
        let Widget::List { rows, .. } = p.form().widget(dialog(&p).preview) else { panic!() };
        assert_eq!(rows, std::slice::from_ref(&want));
        assert_eq!(p.form().choice(dialog(&p).after_copying), 1, "Delete the original files");
        assert!(!click(&mut p, &mut m, Act::Ok), "OK starts and closes");
        let (old, new) = (d.join("in/song.flac").to_string_lossy().into_owned(), want);
        m.organized(&Outcome { done: vec![(old.clone(), new)], ..Outcome::default() }, false);
        let e = m.playlist.entry(0).unwrap();
        assert_eq!(
            (e.location.as_str(), e.missing),
            (old.as_str(), true),
            "as in Clementine, the playlist keeps the old file, now missing"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_format_without_a_unique_tag_or_with_an_unknown_one_turns_ok_off() {
        let (mut m, d) = setup("bad");
        m.exec(popamp_core::Command::CopyToLibrary);
        let mut p = Panel::open(PanelKind::Organize, &m);
        let Panel::Organize(o) = &mut p else { panic!() };
        assert_eq!(o.form.choice(o.after_copying), 0, "Keep the original files");
        for (format, ok) in [("%artist/%album", false), ("%artist/%nope", false), ("%artist/%title", true)] {
            o.form.set_text(o.naming, format);
            o.update_previews();
            assert_eq!(!o.form.disabled(o.ok), ok, "{format}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn insert_puts_a_tag_and_settings_are_kept_only_by_their_button() {
        let (mut m, d) = setup("settings");
        m.exec(popamp_core::Command::CopyToLibrary);
        let mut p = Panel::open(PanelKind::Organize, &m);
        let Panel::Organize(o) = &mut p else { panic!() };
        o.form.set_text(o.naming, "%artist/");
        let year = tag_titles().iter().position(|(_, t)| *t == "year").unwrap() + 1;
        o.form.set_choice(o.insert, year);
        o.handle(Event::Selected, &mut m);
        assert_eq!((o.form.text(o.naming), o.form.choice(o.insert)), ("%artist/%year", 0));
        o.handle(Event::Cancel, &mut m);
        assert_eq!(m.settings().organize_format, DEFAULT_FORMAT, "not saved by Cancel");
        assert!(click(&mut p, &mut m, Act::SaveSettings));
        assert_eq!(m.settings().organize_format, "%artist/%year");
        assert!(click(&mut p, &mut m, Act::RestoreDefaults));
        let Panel::Organize(o) = &p else { panic!() };
        assert_eq!(o.form.text(o.naming), DEFAULT_FORMAT);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn what_failed_is_told_with_strawberrys_words() {
        let mut m = Model::for_tests();
        let out = Outcome { failed: vec!["a.mp3".into()], log: vec![Problem::NotThere("/x/a.mp3".into())], ..Outcome::default() };
        m.organized(&out, true);
        let Some(UiReq::Dialog(_, crate::dialogs::Request::Info { title, text })) = m.ui.last() else { panic!("no dialog") };
        assert_eq!(title, "Error copying songs");
        assert_eq!(text, "There were problems copying the songs.\n\na.mp3\n\nFile /x/a.mp3 does not exist.");
    }
}
