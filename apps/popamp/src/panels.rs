//! Popamp's own dialog windows: Jump to file, Preferences, the Skin
//! browser and the Skin Museum (File info and Album art are in `fileinfo.rs`, the Plug-ins
//! pages of Preferences in `plugins.rs`).
//! Each is a [`Form`] plus the logic that turns its events into changes to
//! the [`Model`]; the windows themselves live in `app.rs`.

use crate::fileinfo::{AlbumArt, FileInfo};
#[cfg(linux_like)]
#[cfg(linux_like)]
use crate::filetypes::{Group, FORMATS};
use crate::i18n::Lang;
use crate::model::{Model, UiReq};
use crate::museum::{self, Fetched, Job};
use crate::shortcuts;
use crate::widgets::{Event, Form, PageEntry, Rect, Widget, BUTTON, PAGE_H, ROW_H};
use popamp_audio::output::Device;
use popamp_core::config::{Settings, MAX_READ_AHEAD_MB, MAX_RESCAN_MINUTES, MAX_STREAM_BUFFER_S};
use popamp_core::Command;
use popamp_skin::Bitmap;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelKind {
    JumpToFile,
    FileInfo,
    Preferences,
    /// Preferences, at the Plug-ins page. A build without plug-ins never
    /// opens it.
    #[allow(dead_code)]
    Plugins,
    SkinMuseum,
    Gallery,
    AlbumArt,
    SkinBrowser,
    History,
    ReplayGainScan,
    SmartPlaylist,
    Organize,
}

/// What a button or check box in a panel stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Ok,
    Close,
    /// Picks a picture for the cover in File info.
    ChangeCover,
    RemoveCover,
    /// The tick that says File info writes a field into all the files.
    WriteField,
    Flag(Flag),
    /// A section of Preferences was picked.
    Section,
    /// Ticks these file types and clears the others.
    #[cfg(linux_like)]
    TickTypes(Ticks),
    /// Opens the system's default apps.
    #[cfg(windows)]
    DefaultApps,
    Search,
    More,
    /// Asks for a skin file to install.
    InstallSkin,
    /// Opens the Gallery.
    Gallery,
    /// Puts the title-bar shortcut in the drop-downs into the table.
    AssignShortcut,
    /// Takes the title-bar shortcut picked in the table out.
    RemoveShortcut,
    /// Forgets the plays and ratings of the files that are gone.
    ForgetMissing,
    /// Organize Files: a naming option was ticked; its defaults back; its
    /// settings kept.
    OrganizeOption,
    RestoreDefaults,
    SaveSettings,
    /// Adds a folder to the collection, or takes the one picked out.
    AddFolder,
    RemoveFolder,
    /// Adds a rule to the smart playlist, in the group at this row or at
    /// the end.
    SmartAdd(Option<usize>),
    /// Adds a group of rules to the smart playlist.
    SmartGroup,
    /// Takes the rule at this row out of the smart playlist.
    SmartRemove(usize),
    /// A control of the plug-ins' pages. A build without plug-ins has
    /// none, so never makes one.
    #[allow(dead_code)]
    Plugin(crate::plugins::PluginAct),
}

impl PanelKind {
    /// The kind of window it opens: Plug-ins open in Preferences.
    pub fn window(self) -> PanelKind {
        match self {
            PanelKind::Plugins => PanelKind::Preferences,
            kind => kind,
        }
    }
}

pub enum Panel {
    Jump(JumpToFile),
    Info(FileInfo),
    Prefs(Preferences),
    Museum(SkinMuseum),
    Gallery(crate::gallery::GalleryPanel),
    Art(AlbumArt),
    Skins(SkinBrowser),
    History(crate::history::HistoryPanel),
    Scan(crate::scan::ScanPanel),
    Organize(crate::organize::OrganizeDialog),
    Smart(crate::smart_edit::SmartEditor),
}

impl Panel {
    pub fn open(kind: PanelKind, model: &Model) -> Panel {
        match kind {
            PanelKind::JumpToFile => Panel::Jump(JumpToFile::new(model)),
            PanelKind::FileInfo => Panel::Info(FileInfo::new(model)),
            PanelKind::Preferences => Panel::Prefs(Preferences::new(model, popamp_audio::output::devices(), FileTypes::from_env())),
            PanelKind::Plugins => {
                let mut p = Panel::open(PanelKind::Preferences, model);
                p.show(PanelKind::Plugins);
                p
            }
            PanelKind::SkinMuseum => Panel::Museum(SkinMuseum::new()),
            PanelKind::Gallery => Panel::Gallery(crate::gallery::GalleryPanel::new(model)),
            PanelKind::AlbumArt => Panel::Art(AlbumArt::new(model)),
            PanelKind::SkinBrowser => Panel::Skins(SkinBrowser::new(model)),
            PanelKind::History => Panel::History(crate::history::HistoryPanel::new(model)),
            PanelKind::ReplayGainScan => Panel::Scan(crate::scan::ScanPanel::new(model)),
            PanelKind::Organize => Panel::Organize(crate::organize::OrganizeDialog::new(model)),
            PanelKind::SmartPlaylist => Panel::Smart(crate::smart_edit::SmartEditor::new(model)),
        }
    }

    pub fn kind(&self) -> PanelKind {
        match self {
            Panel::Jump(_) => PanelKind::JumpToFile,
            Panel::Info(_) => PanelKind::FileInfo,
            Panel::Prefs(_) => PanelKind::Preferences,
            Panel::Museum(_) => PanelKind::SkinMuseum,
            Panel::Gallery(_) => PanelKind::Gallery,
            Panel::Art(_) => PanelKind::AlbumArt,
            Panel::Skins(_) => PanelKind::SkinBrowser,
            Panel::History(_) => PanelKind::History,
            Panel::Scan(_) => PanelKind::ReplayGainScan,
            Panel::Organize(_) => PanelKind::Organize,
            Panel::Smart(_) => PanelKind::SmartPlaylist,
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Panel::Jump(_) => tr!("window.jumpToFile"),
            Panel::Info(_) => tr!("window.fileInfo"),
            Panel::Prefs(_) => tr!("window.popampPreferences"),
            Panel::Museum(_) => tr!("window.winampSkinMuseum"),
            Panel::Gallery(_) => tr!("window.popampGallery"),
            Panel::Art(_) => tr!("window.albumArt"),
            Panel::Skins(_) => tr!("window.skinBrowser"),
            Panel::History(_) => tr!("window.history"),
            Panel::Scan(_) => tr!("window.replayGainScan"),
            Panel::Organize(_) => tr!("organize.title"),
            Panel::Smart(_) => tr!("window.smartPlaylist"),
        }
    }

    pub fn form(&self) -> &Form<Act> {
        match self {
            Panel::Jump(p) => &p.form,
            Panel::Info(p) => &p.form,
            Panel::Prefs(p) => &p.form,
            Panel::Museum(p) => &p.form,
            Panel::Gallery(p) => &p.form,
            Panel::Art(p) => &p.form,
            Panel::Skins(p) => &p.form,
            Panel::History(p) => &p.form,
            Panel::Scan(p) => &p.form,
            Panel::Organize(p) => &p.form,
            Panel::Smart(p) => &p.form,
        }
    }

    pub fn form_mut(&mut self) -> &mut Form<Act> {
        match self {
            Panel::Jump(p) => &mut p.form,
            Panel::Info(p) => &mut p.form,
            Panel::Prefs(p) => &mut p.form,
            Panel::Museum(p) => &mut p.form,
            Panel::Gallery(p) => &mut p.form,
            Panel::Art(p) => &mut p.form,
            Panel::Skins(p) => &mut p.form,
            Panel::History(p) => &mut p.form,
            Panel::Scan(p) => &mut p.form,
            Panel::Organize(p) => &mut p.form,
            Panel::Smart(p) => &mut p.form,
        }
    }

    /// Acts on what happened in the form. Returns `false` when the panel
    /// should close.
    pub fn handle(&mut self, ev: Event<Act>, model: &mut Model) -> bool {
        match self {
            Panel::Jump(p) => p.handle(ev, model),
            Panel::Info(p) => p.handle(ev, model),
            Panel::Prefs(p) => p.handle(ev, model),
            Panel::Museum(p) => p.handle(ev, model),
            Panel::Gallery(p) => p.handle(ev, model),
            Panel::Art(p) => p.handle(ev),
            Panel::Skins(p) => p.handle(ev, model),
            Panel::History(p) => p.handle(ev, model),
            Panel::Scan(p) => p.handle(ev, model),
            Panel::Organize(p) => p.handle(ev, model),
            Panel::Smart(p) => p.handle(ev, model),
        }
    }

    /// Network work the panel asked for since the last call.
    pub fn take_jobs(&mut self) -> Vec<Job> {
        match self {
            Panel::Museum(p) => std::mem::take(&mut p.jobs),
            _ => Vec::new(),
        }
    }

    /// Gallery work the panel asked for since the last call.
    pub fn take_gallery_jobs(&mut self) -> Vec<crate::gallery::Job> {
        match self {
            Panel::Gallery(p) => std::mem::take(&mut p.jobs),
            _ => Vec::new(),
        }
    }

    /// A gallery job finished.
    pub fn gallery_fetched(&mut self, f: crate::gallery::Fetched, model: &mut Model) {
        if let Panel::Gallery(p) = self {
            p.fetched(f, model);
        }
    }

    /// A background job finished.
    pub fn fetched(&mut self, f: Fetched, model: &mut Model) {
        if let Panel::Museum(p) = self {
            p.fetched(f, model);
        }
    }

    /// The playlist changed while the panel is open.
    pub fn playlist_changed(&mut self, model: &Model) {
        if let Panel::Jump(p) = self {
            p.refilter(model);
        }
    }

    /// The model may have moved to another track or changed tags. Returns
    /// whether the panel needs drawing again.
    pub fn refresh(&mut self, model: &Model) -> bool {
        match self {
            Panel::Art(p) => p.refresh(model),
            Panel::Skins(p) => p.refresh(model),
            Panel::History(p) => p.refresh(model),
            Panel::Scan(p) => p.refresh(model),
            Panel::Prefs(p) => p.show_folders(model) | p.plugins.refresh(&mut p.form, p.pages, model),
            _ => false,
        }
    }

    /// Shows the part of the panel `kind` opens at, for a panel already
    /// open: the Plug-ins page of Preferences.
    pub fn show(&mut self, kind: PanelKind) {
        if let (Panel::Prefs(p), PanelKind::Plugins) = (&mut *self, kind) {
            p.plugins.show(&mut p.form, p.pages);
        }
    }

    /// The panel's work is over and it closes by itself.
    pub fn wants_close(&self) -> bool {
        matches!(self, Panel::Scan(p) if p.wants_close())
    }

    /// The picture the user chose for a cover.
    pub fn cover_picked(&mut self, path: &std::path::Path) {
        if let Panel::Info(p) = self {
            p.cover_picked(path);
        }
    }
}

/// Adds a button; returns its index.
pub(crate) fn button(form: &mut Form<Act>, x: i32, y: i32, label: &str, action: Act, default: bool) -> usize {
    form.add(Rect::new(x, y, BUTTON.0, BUTTON.1), Widget::Button { label: label.into(), action, default })
}

// --- Jump to file ---------------------------------------------------------------

/// Playlist positions whose title contains every word of `query`, ignoring case.
pub fn search<'a>(titles: impl Iterator<Item = &'a str>, query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    titles
        .enumerate()
        .filter(|(_, t)| {
            let t = t.to_lowercase();
            words.iter().all(|w| t.contains(w))
        })
        .map(|(i, _)| i)
        .collect()
}

/// Search the playlist as you type; Enter plays the selected entry.
pub struct JumpToFile {
    form: Form<Act>,
    search: usize,
    list: usize,
    /// The playlist position of each visible row.
    shown: Vec<usize>,
}

impl JumpToFile {
    fn new(model: &Model) -> JumpToFile {
        let (w, list_h) = (460, 4 + 16 * ROW_H);
        let mut form = Form::new(w, 10 + 24 + 8 + list_h + 10 + BUTTON.1 + 10);
        form.add(Rect::new(10, 10, 70, 24), Widget::Label { text: tr!("jumpToFile.searchFor").into(), dim: false });
        let search = form.add(Rect::new(80, 10, w - 90, 24), Widget::Input { text: String::new(), cursor: 0 });
        let list = form.add(Rect::new(10, 42, w - 20, list_h), Widget::list());
        let by = 42 + list_h + 10;
        button(&mut form, w - 2 * BUTTON.0 - 16, by, tr!("jumpToFile.jump"), Act::Ok, true);
        button(&mut form, w - BUTTON.0 - 10, by, tr!("common.close"), Act::Close, false);
        let mut p = JumpToFile { form, search, list, shown: vec![] };
        p.refilter(model);
        p
    }

    /// Lists the entries matching the search, keeping the selected entry (or
    /// else the playing one) selected.
    fn refilter(&mut self, model: &Model) {
        let keep = self.form.selected(self.list).and_then(|r| self.shown.get(r).copied()).or(model.playlist.current());
        let entries = model.playlist.entries();
        self.shown = search(entries.iter().map(|e| e.display.as_str()), self.form.text(self.search));
        let rows = self.shown.iter().map(|&i| format!("{}. {}", i + 1, entries[i].display)).collect();
        let select = keep.and_then(|k| self.shown.iter().position(|&i| i == k)).unwrap_or(0);
        self.form.set_rows(self.list, rows, Some(select));
    }

    fn handle(&mut self, ev: Event<Act>, model: &mut Model) -> bool {
        match ev {
            Event::Edited => {
                // A new search starts from the best match, not the old selection.
                self.form.set_rows(self.list, vec![], None);
                self.refilter(model);
                true
            }
            Event::Clicked(Act::Ok) | Event::Activated => match self.form.selected(self.list).and_then(|r| self.shown.get(r)) {
                Some(&i) => {
                    model.play_index(i);
                    false
                }
                None => true,
            },
            Event::Clicked(_) | Event::Cancel => false,
            _ => true,
        }
    }
}

// --- Preferences ----------------------------------------------------------------

/// The on/off preferences. Check boxes take effect at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    Snap,
    EasyMove,
    KeepOnScreen,
    AlwaysOnTop,
    DoubleSize,
    SkinCursors,
    ScrollTitle,
    DimInactive,
    ShowNumbers,
    ZeroPad,
    AutoAdvance,
    TrayIcon,
    MinimizeToTray,
    NotifyTracks,
    GlobalHotkeys,
    KeepScanOpen,
    CheckUpdates,
    ScanAtStart,
    ScanPeriodically,
    ListPanes,
    LibraryTopStrip,
    RemoveEmptyFolders,
    DeleteSkipTrash,
}

impl Flag {
    fn label(self) -> &'static str {
        match self {
            Flag::Snap => tr!("prefs.option.snapWindowsTogether"),
            Flag::EasyMove => tr!("prefs.option.easyMove"),
            Flag::KeepOnScreen => tr!("prefs.option.keepWindowsOnScreen"),
            Flag::AlwaysOnTop => tr!("prefs.option.alwaysOnTop"),
            Flag::DoubleSize => tr!("prefs.option.largerSize"),
            Flag::SkinCursors => tr!("prefs.option.useSkinCursors"),
            Flag::ScrollTitle => tr!("prefs.option.scrollSongTitle"),
            Flag::DimInactive => tr!("prefs.option.dimInactivePlaylist"),
            Flag::ShowNumbers => tr!("prefs.option.showPlaylistNumbers"),
            Flag::ZeroPad => tr!("prefs.option.zeroPadNumbers"),
            Flag::AutoAdvance => tr!("prefs.option.advanceToNextTrack"),
            Flag::TrayIcon => tr!("prefs.option.iconInSystemTray"),
            Flag::MinimizeToTray => tr!("prefs.option.minimizeToTray"),
            Flag::NotifyTracks => tr!("prefs.option.notifyOfEachNewTrack"),
            Flag::CheckUpdates => tr!("prefs.option.checkForNewVersion"),
            Flag::GlobalHotkeys => tr!("prefs.option.globalHotkeysCtrlAlt"),
            Flag::KeepScanOpen => tr!("prefs.option.keepReplayGainWindowOpen"),
            Flag::ScanAtStart => tr!("prefs.option.scanFoldersAtStartup"),
            Flag::ScanPeriodically => tr!("prefs.option.scanFoldersPeriodically"),
            Flag::ListPanes => tr!("prefs.option.artistsAlbumsInPlaylists"),
            Flag::LibraryTopStrip => tr!("prefs.option.libraryTopStrip"),
            Flag::RemoveEmptyFolders => tr!("prefs.option.removeEmptyFolders"),
            Flag::DeleteSkipTrash => tr!("prefs.option.deleteSkipTrash"),
        }
    }

    /// The command that toggles the preference elsewhere (menu, keys), when
    /// changing it needs more than storing it.
    fn command(self) -> Option<Command> {
        match self {
            Flag::EasyMove => Some(Command::ToggleEasyMove),
            Flag::AlwaysOnTop => Some(Command::ToggleAlwaysOnTop),
            Flag::DoubleSize => Some(Command::ToggleDoubleSize),
            Flag::ScrollTitle => Some(Command::ToggleAutoscroll),
            Flag::AutoAdvance => Some(Command::ToggleManualAdvance),
            _ => None,
        }
    }

    fn slot(self, s: &mut Settings) -> &mut bool {
        match self {
            Flag::Snap => &mut s.snap,
            Flag::EasyMove => &mut s.easymove,
            Flag::KeepOnScreen => &mut s.keeponscreen,
            Flag::AlwaysOnTop => &mut s.aot,
            Flag::DoubleSize => &mut s.dsize,
            Flag::SkinCursors => &mut s.usecursors,
            Flag::ScrollTitle => &mut s.autoscrollname,
            Flag::DimInactive => &mut s.dim_inactive,
            Flag::ShowNumbers => &mut s.shownumsinpl,
            Flag::ZeroPad => &mut s.zeropadplnum,
            Flag::AutoAdvance => &mut s.pladv,
            Flag::TrayIcon => &mut s.tray_icon,
            Flag::MinimizeToTray => &mut s.minimize_to_tray,
            Flag::NotifyTracks => &mut s.notify_tracks,
            Flag::CheckUpdates => &mut s.update_check,
            Flag::GlobalHotkeys => &mut s.global_hotkeys,
            Flag::KeepScanOpen => &mut s.rg_scan_keep_open,
            Flag::ScanAtStart => &mut s.ml_scan_at_start,
            Flag::ScanPeriodically => &mut s.ml_rescan,
            Flag::ListPanes => &mut s.ml_list_panes,
            Flag::LibraryTopStrip => &mut s.ml_top_strip,
            Flag::RemoveEmptyFolders => &mut s.ml_remove_empty_folders,
            Flag::DeleteSkipTrash => &mut s.delete_skip_trash,
        }
    }

    pub fn get(self, s: &Settings) -> bool {
        // A copy keeps the list of fields in one place, `slot`; it is
        // only read when a check box is drawn or clicked.
        *self.slot(&mut s.clone())
    }

    /// Sets the preference the way its menu entry or key would, so that
    /// windows, flashes and the engine follow.
    pub fn set(self, model: &mut Model, on: bool) {
        if self.get(model.settings()) == on {
            return;
        }
        match self.command() {
            Some(c) => model.exec(c),
            None => *self.slot(model.settings_mut()) = on,
        }
        if self == Flag::SkinCursors {
            model.ui.push(UiReq::SkinChanged);
        }
        if self == Flag::ListPanes {
            model.library.set_list_panes(on);
        }
        if self == Flag::LibraryTopStrip {
            model.reload_current_skin();
        }
        model.pl_dirty += 1;
    }
}

/// The preferences typed in. They apply on OK; Cancel forgets the edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    FontSize,
    TitleFormat,
    FadeMs,
    CrossfadeMs,
    BufferMs,
    ReadAheadMb,
    Proxy,
    StreamBufferS,
    RecordFolder,
    SoundFont,
    ListenPercent,
    RescanMinutes,
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Field::FontSize => tr!("prefs.field.playlistFontSize"),
            Field::TitleFormat => tr!("prefs.field.titleFormat"),
            Field::FadeMs => tr!("prefs.field.fadeOutMs"),
            Field::CrossfadeMs => tr!("prefs.field.crossfadeMs"),
            Field::BufferMs => tr!("prefs.field.outputBufferMs"),
            Field::ReadAheadMb => tr!("prefs.field.readAheadMb"),
            Field::Proxy => tr!("prefs.field.httpProxy"),
            Field::StreamBufferS => tr!("prefs.field.streamBufferS"),
            Field::RecordFolder => tr!("prefs.field.recordFolder"),
            Field::SoundFont => tr!("prefs.field.midiSoundFont"),
            Field::ListenPercent => tr!("prefs.field.countPlayAfterHearing"),
            Field::RescanMinutes => tr!("prefs.field.scanEveryMinutes"),
        }
    }

    fn get(self, s: &Settings) -> String {
        match self {
            Field::FontSize => s.pe_fontsize.to_string(),
            Field::TitleFormat => s.titlefmt.clone(),
            Field::FadeMs => s.fade_ms.to_string(),
            Field::CrossfadeMs => s.crossfade_ms.to_string(),
            Field::BufferMs => s.buffer_ms.to_string(),
            Field::ReadAheadMb => s.read_ahead_mb.to_string(),
            Field::Proxy => s.proxy.clone(),
            Field::StreamBufferS => s.stream_buffer_s.to_string(),
            Field::RecordFolder => record_folder_shown(&s.record_folder),
            Field::SoundFont => s.soundfont.clone(),
            Field::ListenPercent => s.listen_percent.to_string(),
            Field::RescanMinutes => s.ml_rescan_minutes.to_string(),
        }
    }

    /// Checks `text` without changing anything.
    fn check(self, text: &str) -> Result<(), String> {
        let number = |what| text.trim().parse::<u32>().map(drop).map_err(|_| tr!("prefs.field.wholeNumber", what));
        match self {
            Field::FontSize => number(tr!("prefs.field.fontSize")),
            Field::FadeMs => number(tr!("prefs.field.fadeOut")),
            Field::CrossfadeMs => number(tr!("prefs.field.crossfade")),
            Field::BufferMs => number(tr!("prefs.field.outputBuffer")),
            Field::ReadAheadMb => match text.trim().parse::<u32>() {
                Ok(n) if (1..=MAX_READ_AHEAD_MB).contains(&n) => Ok(()),
                _ => Err(tr!("prefs.field.readAheadRange", max = MAX_READ_AHEAD_MB)),
            },
            Field::StreamBufferS => match text.trim().parse::<u32>() {
                Ok(n) if (1..=MAX_STREAM_BUFFER_S).contains(&n) => Ok(()),
                _ => Err(tr!("prefs.field.streamBufferRange", max = MAX_STREAM_BUFFER_S)),
            },
            Field::ListenPercent => match text.trim().parse::<u32>() {
                Ok(n) if (50..=100).contains(&n) && n % 5 == 0 => Ok(()),
                _ => Err(tr!("prefs.field.countPlayRange").into()),
            },
            Field::RescanMinutes => match text.trim().parse::<u32>() {
                Ok(n) if (1..=MAX_RESCAN_MINUTES).contains(&n) => Ok(()),
                _ => Err(tr!("prefs.field.scanEveryRange", max = MAX_RESCAN_MINUTES)),
            },
            Field::TitleFormat if text.trim().is_empty() => Err(tr!("prefs.field.titleFormatEmpty").into()),
            Field::SoundFont if !text.trim().is_empty() && !std::path::Path::new(text.trim()).is_file() => {
                Err(tr!("prefs.field.soundFontMissing").into())
            }
            Field::RecordFolder
                if popamp_core::home::expanded(text.trim(), std::env::home_dir().as_deref()).is_none_or(|p| !p.is_absolute()) =>
            {
                Err(tr!("prefs.field.recordFolderWhole").into())
            }
            Field::TitleFormat | Field::Proxy | Field::SoundFont | Field::RecordFolder => Ok(()),
        }
    }

    /// Stores a checked value; numbers are kept in range by the settings.
    fn apply(self, model: &mut Model, text: &str) {
        let n = || text.trim().parse::<u32>().unwrap_or(0);
        match self {
            Field::FontSize => model.settings_mut().pe_fontsize = n().min(1000) as i32,
            Field::FadeMs => model.settings_mut().fade_ms = n(),
            Field::CrossfadeMs => model.settings_mut().crossfade_ms = n(),
            Field::BufferMs => model.settings_mut().buffer_ms = n(),
            Field::ReadAheadMb => model.settings_mut().read_ahead_mb = n(),
            Field::StreamBufferS => model.settings_mut().stream_buffer_s = n(),
            Field::ListenPercent => model.settings_mut().listen_percent = n(),
            Field::RescanMinutes => model.settings_mut().ml_rescan_minutes = n(),
            Field::Proxy => model.settings_mut().proxy = text.trim().to_string(),
            // The folder shown when none is set stays unset: it follows the music folder.
            Field::RecordFolder if text.trim() == record_folder_shown("") => model.settings_mut().record_folder.clear(),
            Field::RecordFolder => model.settings_mut().record_folder = text.trim().to_string(),
            Field::SoundFont => model.settings_mut().soundfont = text.trim().to_string(),
            Field::TitleFormat => {
                if text != model.settings().titlefmt {
                    model.set_title_format(text);
                }
            }
        }
    }
}

/// The tags the title format's Insert… offers: their names, as the
/// library's columns call them, and their fields.
fn title_tags() -> Vec<(&'static str, &'static str)> {
    vec![
        (tr!("library.column.artist"), "artist"),
        (tr!("library.column.title"), "title"),
        (tr!("library.column.album"), "album"),
        (tr!("library.column.albumArtist"), "albumartist"),
        (tr!("library.column.trackNumber"), "tracknumber"),
        (tr!("library.column.disc"), "discnumber"),
        (tr!("library.column.year"), "year"),
        (tr!("library.column.originalDate"), "originaldate"),
        (tr!("library.column.genre"), "genre"),
        (tr!("library.column.composer"), "composer"),
        (tr!("library.column.grouping"), "grouping"),
        (tr!("library.column.label"), "label"),
        (tr!("library.column.comment"), "comment"),
        (tr!("library.column.time"), "length"),
        (tr!("library.column.bpm"), "bpm"),
        (tr!("library.column.codec"), "codec"),
        (tr!("library.column.bitRate"), "bitrate"),
        (tr!("library.column.sampleRate"), "samplerate"),
        (tr!("library.column.channels"), "channels"),
        (tr!("library.column.bitDepth"), "bitspersample"),
        (tr!("library.column.fileName"), "filename"),
    ]
}

/// The tags of [`title_tags`] as the drop-down shows them: the name and
/// what goes into the format.
fn title_tags_shown() -> Vec<String> {
    title_tags().into_iter().map(|(label, field)| format!("{label}  %{field}%")).collect()
}

/// The folder recordings go to, `~` for the home.
fn record_folder_shown(setting: &str) -> String {
    let home = std::env::home_dir();
    popamp_core::home::shown(&crate::recording::folder(setting, home.as_deref()), home.as_deref())
}

/// The label and drop-down of the language in `r`, with `code` picked
/// (empty for the system's); the drop-down's index.
fn language_choice(form: &mut Form<Act>, page: usize, r: Rect, code: &str) -> usize {
    form.add_on(page, Rect { w: LABEL_W, ..r }, Widget::Label { text: tr!("prefs.field.language").into(), dim: false });
    let system = tr!("prefs.field.systemLanguage", language = crate::i18n::system_language().name());
    let options = std::iter::once(system).chain(Lang::ALL.iter().map(|l| l.name().to_string())).collect();
    let selected = Lang::ALL.iter().position(|l| l.code() == code).map_or(0, |n| n + 1);
    form.add_on(page, Rect { x: r.x + LABEL_W, w: (r.w - LABEL_W).min(200), ..r }, Widget::Choice { options, selected })
}

/// What the Media Library page says of the plays and ratings kept for
/// missing files.
fn missing_text(model: &Model) -> String {
    let days = popamp_core::stats::KEEP_MISSING / 86_400;
    match model.library.lib.stats.missing() {
        0 => trn!(days, "prefs.field.missingKeptDays"),
        n => trn!(n, "prefs.field.nMissingKeptDays", days),
    }
}

/// Which file types a button of the File types page ticks.
#[cfg(linux_like)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ticks {
    All,
    Audio,
    None,
}

#[cfg(linux_like)]
impl Ticks {
    fn takes(self, group: Group) -> bool {
        match self {
            Ticks::All => true,
            Ticks::Audio => group == Group::Audio,
            Ticks::None => false,
        }
    }
}

#[cfg(linux_like)]
type FileTypes = crate::filetypes::Desktop;
/// Windows and macOS keep the choice to themselves.
#[cfg(not(linux_like))]
struct FileTypes;
#[cfg(not(linux_like))]
impl FileTypes {
    fn from_env() -> FileTypes {
        FileTypes
    }
}

/// The sections of Preferences, listed down its left side; each shows its
/// check boxes, then its typed values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Windows,
    Playlist,
    Playback,
    Library,
    Desktop,
    FileTypes,
    Internet,
    Shortcuts,
}

impl Section {
    const ALL: [Section; 8] = [
        Section::Windows,
        Section::Playlist,
        Section::Playback,
        Section::Library,
        Section::Desktop,
        Section::FileTypes,
        Section::Internet,
        Section::Shortcuts,
    ];

    fn label(self) -> &'static str {
        match self {
            Section::Windows => tr!("prefs.page.windows"),
            Section::Playlist => tr!("prefs.page.playlist"),
            Section::Playback => tr!("prefs.page.playback"),
            Section::Library => tr!("prefs.page.mediaLibrary"),
            Section::Desktop => tr!("prefs.page.desktop"),
            Section::FileTypes => tr!("prefs.page.fileTypes"),
            Section::Internet => tr!("prefs.page.internet"),
            Section::Shortcuts => tr!("prefs.page.shortcuts"),
        }
    }

    fn flags(self) -> &'static [Flag] {
        match self {
            Section::Windows => {
                &[Flag::Snap, Flag::EasyMove, Flag::KeepOnScreen, Flag::AlwaysOnTop, Flag::DoubleSize, Flag::SkinCursors, Flag::ScrollTitle]
            }
            Section::Playlist => &[Flag::DimInactive, Flag::ShowNumbers, Flag::ZeroPad],
            Section::Playback => &[Flag::AutoAdvance, Flag::KeepScanOpen],
            Section::Library => &[
                Flag::ScanAtStart,
                Flag::ScanPeriodically,
                Flag::ListPanes,
                Flag::LibraryTopStrip,
                Flag::RemoveEmptyFolders,
                Flag::DeleteSkipTrash,
            ],
            Section::Desktop => &[Flag::TrayIcon, Flag::MinimizeToTray, Flag::NotifyTracks, Flag::GlobalHotkeys],
            Section::Internet => &[Flag::CheckUpdates],
            Section::FileTypes | Section::Shortcuts => &[],
        }
    }

    fn fields(self) -> &'static [Field] {
        match self {
            Section::Playlist => &[Field::FontSize, Field::TitleFormat],
            Section::Playback => &[Field::FadeMs, Field::CrossfadeMs, Field::BufferMs, Field::ReadAheadMb, Field::SoundFont],
            Section::Internet => &[Field::Proxy, Field::StreamBufferS, Field::RecordFolder],
            Section::Library => &[Field::RescanMinutes, Field::ListenPercent],
            Section::Windows | Section::Desktop | Section::FileTypes | Section::Shortcuts => &[],
        }
    }
}

pub struct Preferences {
    form: Form<Act>,
    /// Where the default players are chosen, and the list with a check
    /// box for each format, in [`FORMATS`] order.
    #[cfg_attr(not(linux_like), allow(dead_code))]
    file_types: FileTypes,
    #[cfg(linux_like)]
    type_list: usize,
    fields: Vec<(Field, usize)>,
    /// The devices to play on, and the list that shows them.
    devices: Vec<Device>,
    device_list: usize,
    status: usize,
    /// Tells how many tracks' plays and ratings wait for their file.
    missing_note: usize,
    /// The collection's folders, as Strawberry's Collection page lists them.
    folder_list: usize,
    folders: Vec<String>,
    /// The drop-down of languages: the system's, then [`Lang::ALL`].
    language: usize,
    /// The Insert… drop-down of tags under the title format.
    pub(crate) title_tags: usize,
    shortcuts: ShortcutEditor,
    /// The list of pages on the left.
    pages: usize,
    pub(crate) plugins: crate::plugins::PluginPages,
}

/// The Shortcuts page: the title-bar shortcuts as a table, and under it the
/// window, mouse and action of the one to assign or remove.
struct ShortcutEditor {
    rules: Vec<shortcuts::Rule>,
    list: usize,
    window: usize,
    mouse: usize,
    action: usize,
    /// The row of the table last put into the drop-downs.
    shown: Option<usize>,
}

/// Rows the shortcut table shows at once.
const SHORTCUT_ROWS: i32 = 6;

impl ShortcutEditor {
    /// Lays the editor out on `page` of `form`, from `y` down, `w` wide at
    /// `x`. Returns it, the bottom of its frame and how far down the
    /// options of its drop-downs reach.
    fn build(form: &mut Form<Act>, page: usize, (x, y, w): (i32, i32, i32), spec: &str) -> (ShortcutEditor, i32, i32) {
        let note = tr!("prefs.shortcuts.help");
        form.add_on(page, Rect::new(x - 8, y - 6, w + 16, 20), Widget::Label { text: note.into(), dim: true });
        let col = w / 3;
        let y = y + 20;
        for (n, head) in
            [tr!("prefs.shortcuts.window"), tr!("prefs.shortcuts.mouse"), tr!("prefs.shortcuts.action")].into_iter().enumerate()
        {
            form.add_on(page, Rect::new(x + 5 + n as i32 * col, y, col, 18), Widget::Label { text: head.into(), dim: true });
        }
        let y = y + 20;
        let list_h = SHORTCUT_ROWS * ROW_H + 4;
        let list = form.add_on(page, Rect::new(x, y, w, list_h), Widget::list());
        let y = y + list_h + 8;
        let names = |v: &[&'static str]| v.iter().map(|s| crate::i18n::tr(s).to_string()).collect::<Vec<_>>();
        let mut choice = |n: i32, options: Vec<String>| {
            form.add_on(page, Rect::new(x + n * col, y, col - 6, 24), Widget::Choice { options, selected: 0 })
        };
        let window = choice(0, names(&shortcuts::TARGETS.map(|t| t.2)));
        let mouse = choice(1, names(&shortcuts::CLICKS.map(|t| t.2)));
        let action = choice(2, names(&shortcuts::ACTIONS.map(|t| t.2)));
        let options_bottom = y + 24 + shortcuts::ACTIONS.len() as i32 * ROW_H + 4;
        let y = y + 24 + 8;
        let add = Widget::Button { label: tr!("prefs.shortcuts.assign").into(), action: Act::AssignShortcut, default: false };
        form.add_on(page, Rect::new(x, y, BUTTON.0, BUTTON.1), add);
        let remove = Widget::Button { label: tr!("common.remove").into(), action: Act::RemoveShortcut, default: false };
        form.add_on(page, Rect::new(x + BUTTON.0 + 6, y, BUTTON.0, BUTTON.1), remove);
        let mut editor = ShortcutEditor { rules: shortcuts::parse(spec), list, window, mouse, action, shown: None };
        editor.show_rules(form, None);
        (editor, y + BUTTON.1 + 10, options_bottom)
    }

    /// The table, then the window, mouse and action drop-downs.
    #[cfg(test)]
    fn controls(&self) -> [usize; 4] {
        [self.list, self.window, self.mouse, self.action]
    }

    fn show_rules(&mut self, form: &mut Form<Act>, select: Option<usize>) {
        form.set_rows(self.list, self.rules.iter().map(shortcuts::row).collect(), select);
        self.shown = select;
    }

    /// The rule the drop-downs make.
    fn picked(&self, form: &Form<Act>) -> Option<shortcuts::Rule> {
        Some(shortcuts::Rule {
            window: shortcuts::TARGETS.get(form.choice(self.window))?.0,
            click: shortcuts::CLICKS.get(form.choice(self.mouse))?.0,
            command: shortcuts::ACTIONS.get(form.choice(self.action))?.0,
        })
    }

    fn assign(&mut self, form: &mut Form<Act>) {
        let Some(rule) = self.picked(form) else { return };
        shortcuts::assign(&mut self.rules, rule);
        let row = self.rules.iter().position(|r| *r == rule);
        self.show_rules(form, row);
    }

    fn remove(&mut self, form: &mut Form<Act>) {
        let Some(n) = form.selected(self.list).filter(|&n| n < self.rules.len()) else { return };
        self.rules.remove(n);
        self.show_rules(form, None);
    }

    /// A row newly picked in the table shows in the drop-downs.
    fn follow(&mut self, form: &mut Form<Act>) {
        let picked = form.selected(self.list);
        if picked == self.shown {
            return;
        }
        self.shown = picked;
        let Some(rule) = picked.and_then(|n| self.rules.get(n)) else { return };
        let at = |found: Option<usize>| found.unwrap_or(0);
        form.set_choice(self.window, at(shortcuts::TARGETS.iter().position(|t| t.0 == rule.window)));
        form.set_choice(self.mouse, at(shortcuts::CLICKS.iter().position(|t| t.0 == rule.click)));
        form.set_choice(self.action, at(shortcuts::ACTIONS.iter().position(|t| t.0 == rule.command)));
    }
}

/// Rows the list of file types shows at once.
#[cfg(linux_like)]
const TYPE_ROWS: i32 = 12;
/// Rows the list of the collection's folders shows at once.
const FOLDER_ROWS: i32 = 4;
/// Rows the device list shows at once.
const DEVICE_ROWS: i32 = 4;
/// The labels of the typed values in Preferences: "Count a play after
/// hearing (%)" is about 160 wide in a common sans-serif.
const LABEL_W: i32 = 172;

impl Preferences {
    /// Lists the collection's folders again; true when they changed.
    fn show_folders(&mut self, model: &Model) -> bool {
        if self.folders == model.library.lib.folders {
            return false;
        }
        self.folders = model.library.lib.folders.clone();
        self.form.set_rows(self.folder_list, self.folders.clone(), None);
        true
    }

    fn new(model: &Model, mut devices: Vec<Device>, file_types: FileTypes) -> Preferences {
        let s = model.settings();
        let w = 680;
        let mut form = Form::new(w, 0);
        let mut entries: Vec<PageEntry> = Section::ALL.iter().map(|p| PageEntry::top(p.label())).collect();
        let (x0, cw) = (160, w - 170);
        let mut bottom = 14 + entries.len() as i32 * PAGE_H;
        let mut fields = Vec::new();
        #[cfg(linux_like)]
        let mut type_list = 0;
        let mut device_list = 0;
        let mut shortcuts = None;
        let mut missing_note = 0;
        let mut folder_list = 0;
        let mut language = 0;
        let mut title_tags = 0;
        for (page, section) in Section::ALL.into_iter().enumerate() {
            let flags = section.flags();
            let rows = flags.len() as i32;
            let frame = Rect::new(x0, 10, cw, 22 + rows * 22);
            let group = form.add_on(page, frame, Widget::Group { label: section.label().into() });
            for (n, &f) in flags.iter().enumerate() {
                form.add_on(
                    page,
                    Rect::new(x0 + 12, 30 + n as i32 * 22, cw - 24, 20),
                    Widget::Check { label: f.label().into(), checked: f.get(s), action: Act::Flag(f) },
                );
            }
            let mut y = 40 + rows * 22;
            for &f in section.fields() {
                form.add_on(page, Rect::new(x0 + 4, y, LABEL_W, 24), Widget::Label { text: f.label().into(), dim: false });
                let text = f.get(s);
                let cursor = text.chars().count();
                let r = Rect::new(x0 + 4 + LABEL_W, y, cw - 4 - LABEL_W, 24);
                fields.push((f, form.add_on(page, r, Widget::Input { text, cursor })));
                y += 30;
            }
            match section {
                Section::Playback => {
                    if !devices.iter().any(|d| d.name == s.output_device) {
                        // Unplugged, or typed into the settings file: kept until changed.
                        devices
                            .push(Device { label: tr!("prefs.deviceNotFound", device = s.output_device), name: s.output_device.clone() });
                    }
                    let current = devices.iter().position(|d| d.name == s.output_device);
                    form.add_on(
                        page,
                        Rect::new(x0 + 4, y, LABEL_W, 24),
                        Widget::Label { text: tr!("prefs.outputDevice").into(), dim: false },
                    );
                    let list = Widget::list();
                    let r = Rect::new(x0 + 4 + LABEL_W, y, cw - 4 - LABEL_W, DEVICE_ROWS * ROW_H + 4);
                    device_list = form.add_on(page, r, list);
                    form.set_rows(device_list, devices.iter().map(|d| d.label.clone()).collect(), current);
                    y += DEVICE_ROWS * ROW_H + 10;
                }
                Section::Shortcuts => {
                    let (editor, frame_bottom, options_bottom) =
                        ShortcutEditor::build(&mut form, page, (x0 + 12, y, cw - 24), &s.title_shortcuts);
                    form.set_rect(group, Rect { h: frame_bottom - frame.y, ..frame });
                    shortcuts = Some(editor);
                    y = options_bottom;
                }
                Section::Desktop => {
                    language = language_choice(&mut form, page, Rect::new(x0 + 4, y, cw - 4, 24), &s.language);
                    y += 34;
                }
                Section::FileTypes => {
                    #[cfg(linux_like)]
                    {
                        let help = tr!("prefs.fileTypesHelp").into();
                        form.add_on(page, Rect::new(x0 + 4, y - 10, cw - 8, 20), Widget::Label { text: help, dim: true });
                        y += 14;
                        let r = Rect::new(x0 + 4, y, cw - 8, TYPE_ROWS * ROW_H + 4);
                        type_list = form.add_on(page, r, Widget::list());
                        form.set_rows(type_list, FORMATS.iter().map(|f| format!("{}\t{}", f.ext, f.about)).collect(), None);
                        form.set_ticks(type_list, file_types.defaults());
                        y += r.h + 8;
                        let buttons = [
                            (tr!("prefs.ticksAudio"), Ticks::Audio),
                            (tr!("prefs.ticksAll"), Ticks::All),
                            (tr!("prefs.ticksNone"), Ticks::None),
                        ];
                        for (n, (label, ticks)) in buttons.into_iter().enumerate() {
                            let r = Rect::new(x0 + 4 + n as i32 * (BUTTON.0 + 26), y, BUTTON.0 + 20, BUTTON.1);
                            form.add_on(page, r, Widget::Button { label: label.into(), action: Act::TickTypes(ticks), default: false });
                        }
                        y += BUTTON.1 + 10;
                    }
                    #[cfg(windows)]
                    {
                        let note = tr!("prefs.windowsDefaultApps").into();
                        form.add_on(page, Rect::new(x0 + 12, y, cw - 24, 24), Widget::Label { text: note, dim: false });
                        let r = Rect::new(x0 + 12, y + 28, BUTTON.0 + 20, BUTTON.1);
                        form.add_on(
                            page,
                            r,
                            Widget::Button { label: tr!("prefs.defaultApps").into(), action: Act::DefaultApps, default: false },
                        );
                        y += 28 + BUTTON.1 + 10;
                    }
                    #[cfg(target_os = "macos")]
                    {
                        let note = tr!("prefs.macDefaultApps").into();
                        form.add_on(page, Rect::new(x0 + 12, y, cw - 24, 24), Widget::Label { text: note, dim: false });
                        y += 34;
                    }
                }
                Section::Library => {
                    let r = Rect::new(x0 + 4, y, cw - 8, 24);
                    missing_note = form.add_on(page, r, Widget::Label { text: missing_text(model), dim: false });
                    let r = Rect::new(x0 + 4, y + 28, BUTTON.0 + 60, BUTTON.1);
                    form.add_on(
                        page,
                        r,
                        Widget::Button { label: tr!("prefs.forgetThemNow").into(), action: Act::ForgetMissing, default: false },
                    );
                    y += 28 + BUTTON.1 + 10;
                    let note = tr!("prefs.foldersScanned").into();
                    form.add_on(page, Rect::new(x0 + 4, y, cw - 8, 24), Widget::Label { text: note, dim: false });
                    let r = Rect::new(x0 + 4, y + 26, cw - 8, FOLDER_ROWS * ROW_H + 4);
                    folder_list = form.add_on(page, r, Widget::list());
                    form.set_rows(folder_list, model.library.lib.folders.clone(), None);
                    let by = y + 26 + FOLDER_ROWS * ROW_H + 10;
                    let r = Rect::new(x0 + 4, by, BUTTON.0 + 40, BUTTON.1);
                    form.add_on(
                        page,
                        r,
                        Widget::Button { label: tr!("prefs.addNewFolder").into(), action: Act::AddFolder, default: false },
                    );
                    let r = Rect::new(x0 + 12 + BUTTON.0 + 40, by, BUTTON.0 + 40, BUTTON.1);
                    form.add_on(
                        page,
                        r,
                        Widget::Button { label: tr!("prefs.removeFolder").into(), action: Act::RemoveFolder, default: false },
                    );
                    y = by + BUTTON.1 + 10;
                }
                Section::Playlist => {
                    let options = std::iter::once(tr!("organize.insert").to_string()).chain(title_tags_shown()).collect();
                    let r = Rect::new(x0 + 4 + LABEL_W, y - 2, 200, 24);
                    title_tags = form.add_on(page, r, Widget::Choice { options, selected: 0 });
                    y += 30;
                }
                _ => {}
            }
            bottom = bottom.max(y);
        }
        let plugins = {
            let (plugins, y) = crate::plugins::PluginPages::build(&mut form, &mut entries, (x0, cw - 4), model);
            bottom = bottom.max(y);
            plugins
        };
        let y = bottom.max(14 + entries.len() as i32 * PAGE_H) + 10;
        // The pages scroll above the buttons when the screen is too low for them.
        form.set_view(Rect::new(x0 - 6, 0, w - x0 + 6, y - 6));
        let status = form.add(Rect::new(x0, y, w - 2 * BUTTON.0 - 22 - x0, BUTTON.1), Widget::Label { text: String::new(), dim: false });
        button(&mut form, w - 2 * BUTTON.0 - 16, y, tr!("common.ok"), Act::Ok, true);
        button(&mut form, w - BUTTON.0 - 10, y, tr!("common.cancel"), Act::Close, false);
        form.h = y + BUTTON.1 + 10;
        // The list of sections runs down to the buttons, room to spare.
        let pages = form.add(Rect::new(10, 10, 140, form.h - 20), Widget::Pages { entries, selected: 0, action: Act::Section });
        Preferences {
            form,
            file_types,
            #[cfg(linux_like)]
            type_list,
            fields,
            devices,
            device_list,
            status,
            missing_note,
            folder_list,
            folders: model.library.lib.folders.clone(),
            language,
            title_tags,
            shortcuts: shortcuts.expect("Preferences has a Shortcuts page"),
            pages,
            plugins,
        }
    }

    fn handle(&mut self, ev: Event<Act>, model: &mut Model) -> bool {
        if self.plugins.handle(ev, &mut self.form, model) {
            return true;
        }
        match ev {
            Event::Toggled(Act::Flag(f), on) => {
                f.set(model, on);
                true
            }
            Event::Clicked(Act::Ok) => self.apply(model),
            Event::Clicked(Act::AssignShortcut) => {
                self.shortcuts.assign(&mut self.form);
                true
            }
            Event::Clicked(Act::RemoveShortcut) => {
                self.shortcuts.remove(&mut self.form);
                true
            }
            Event::Clicked(Act::AddFolder) => {
                model.exec(Command::LibraryAddFolder);
                true
            }
            Event::Clicked(Act::RemoveFolder) => {
                let picked = self.form.selected(self.folder_list).and_then(|n| model.library.lib.folders.get(n).cloned());
                if let Some(folder) = picked {
                    model.library_remove_folder_at(&folder);
                    self.show_folders(model);
                }
                true
            }
            Event::Clicked(Act::ForgetMissing) => {
                let n = model.forget_missing_stats();
                self.form.set_label(self.missing_note, trn!(n, "prefs.forgotMissing"));
                true
            }
            Event::Selected => {
                self.insert_title_tag();
                self.shortcuts.follow(&mut self.form);
                true
            }
            #[cfg(linux_like)]
            Event::Clicked(Act::TickTypes(ticks)) => {
                self.form.set_ticks(self.type_list, FORMATS.iter().map(|f| ticks.takes(f.group)).collect());
                true
            }
            #[cfg(windows)]
            Event::Clicked(Act::DefaultApps) => {
                crate::filetypes::open_default_apps();
                true
            }
            Event::Clicked(_) | Event::Cancel => false,
            _ => true,
        }
    }

    /// A tag picked in Insert… goes into the title format where its
    /// cursor is, as `%tag%`; the drop-down shows Insert… again.
    fn insert_title_tag(&mut self) {
        let Some(n) = self.form.choice(self.title_tags).checked_sub(1) else { return };
        let format = self.fields.iter().find(|&&(f, _)| f == Field::TitleFormat).map(|&(_, i)| i);
        if let (Some(i), Some((_, tag))) = (format, title_tags().get(n)) {
            self.form.insert_text(i, &format!("%{tag}%"));
        }
        self.form.set_choice(self.title_tags, 0);
    }

    /// Stores the typed values when all are valid; otherwise shows the first
    /// problem and keeps the window open.
    fn apply(&mut self, model: &mut Model) -> bool {
        let checked = self.fields.iter().try_for_each(|&(f, i)| f.check(self.form.text(i)));
        if let Err(e) = checked {
            self.form.set_label(self.status, e);
            return true;
        }
        let proxy = model.settings().proxy.clone();
        for &(f, i) in &self.fields {
            f.apply(model, self.form.text(i));
        }
        if let Some(d) = self.form.selected(self.device_list).and_then(|i| self.devices.get(i)) {
            model.settings_mut().output_device = d.name.clone();
        }
        model.settings_mut().title_shortcuts = shortcuts::format(&self.shortcuts.rules);
        let code = self.form.choice(self.language).checked_sub(1).map_or("", |n| Lang::ALL[n].code());
        if code != model.settings().language {
            model.settings_mut().language = code.to_string();
            crate::i18n::apply_setting(code);
        }
        model.settings_mut().sanitize();
        model.push_engine_settings();
        // Plug-ins get the proxy when they load.
        if self.plugins.apply(&self.form, model) || model.settings().proxy != proxy {
            model.load_plugins();
        }
        model.pl_dirty += 1;
        // The rest is kept either way; a file that cannot be written says so.
        #[cfg(linux_like)]
        if let Err(e) = self.file_types.set(self.form.ticks(self.type_list)) {
            self.form.set_label(self.status, e);
            return true;
        }
        false
    }
}

// --- Skin browser --------------------------------------------------------------

/// The installed skins; picking one puts it on at once.
pub struct SkinBrowser {
    form: Form<Act>,
    list: usize,
    /// The skin of each row after the first, the built-in one.
    skins: Vec<std::path::PathBuf>,
    /// The skin on when the rows were made.
    current: Option<std::path::PathBuf>,
}

impl SkinBrowser {
    fn new(model: &Model) -> SkinBrowser {
        let (w, list_h) = (380, 4 + 16 * ROW_H);
        let mut form = Form::new(w, 10 + list_h + 10 + BUTTON.1 + 10);
        let list = form.add(Rect::new(10, 10, w - 20, list_h), Widget::list());
        let by = 10 + list_h + 10;
        form.add(
            Rect::new(10, by, 120, BUTTON.1),
            Widget::Button { label: tr!("skinBrowser.installFromFile").into(), action: Act::InstallSkin, default: false },
        );
        form.add(
            Rect::new(136, by, BUTTON.0, BUTTON.1),
            Widget::Button { label: tr!("skinBrowser.gallery").into(), action: Act::Gallery, default: false },
        );
        button(&mut form, w - BUTTON.0 - 10, by, tr!("common.close"), Act::Close, true);
        let mut p = SkinBrowser { form, list, skins: vec![], current: None };
        p.relist(model);
        p
    }

    /// Lists the skins installed now, with the one on selected.
    fn relist(&mut self, model: &Model) {
        self.skins = popamp_skin::list_skins(&model.paths.skins_dirs());
        self.current = model.skin_path.clone();
        let names = self.skins.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned());
        let rows = std::iter::once("Popamp Default".to_string()).chain(names).collect();
        let on = self.current.as_ref().and_then(|c| self.skins.iter().position(|s| s == c)).map_or(0, |i| i + 1);
        self.form.set_rows(self.list, rows, Some(on));
    }

    /// A skin installed or put on elsewhere shows here too.
    fn refresh(&mut self, model: &Model) -> bool {
        if model.skin_path == self.current {
            return false;
        }
        self.relist(model);
        true
    }

    fn handle(&mut self, ev: Event<Act>, model: &mut Model) -> bool {
        match ev {
            Event::Selected => {
                let skin = self.form.selected(self.list).and_then(|r| r.checked_sub(1)).and_then(|i| self.skins.get(i).cloned());
                if skin != model.skin_path {
                    model.set_skin(skin);
                }
                self.current = model.skin_path.clone();
                true
            }
            Event::Clicked(Act::InstallSkin) => {
                model.request_dialog(crate::dialogs::DialogKind::InstallSkin);
                true
            }
            Event::Clicked(Act::Gallery) => {
                model.exec(Command::Gallery);
                true
            }
            Event::Activated | Event::Clicked(_) | Event::Cancel => false,
            _ => true,
        }
    }
}

// --- Skin Museum -----------------------------------------------------------------

/// Browse and search skins.webamp.org, preview one, download and use it.
pub struct SkinMuseum {
    form: Form<Act>,
    search: usize,
    list: usize,
    shot: usize,
    status: usize,
    /// The search the list shows (empty: the museum's own order).
    query: String,
    entries: Vec<museum::Entry>,
    /// A page request is under way.
    loading: bool,
    /// The last page was full, so there may be more.
    more: bool,
    shots: HashMap<String, Bitmap>,
    /// Requests for `app.rs` to run in the background.
    jobs: Vec<Job>,
}

impl SkinMuseum {
    fn credit() -> &'static str {
        tr!("skinMuseum.credit")
    }

    fn new() -> SkinMuseum {
        let (list_w, shot_w, shot_h) = (260, 275, 348);
        let w = 10 + list_w + 10 + shot_w + 10;
        let mut form = Form::new(w, 0);
        let search = form.add(Rect::new(10, 10, list_w - 80, 24), Widget::Input { text: String::new(), cursor: 0 });
        button(&mut form, 10 + list_w - 74, 10, tr!("common.search"), Act::Search, true);
        let list_h = 4 + 16 * ROW_H;
        let list = form.add(Rect::new(10, 42, list_w, list_h), Widget::list());
        button(&mut form, 10, 42 + list_h + 8, tr!("skinMuseum.more"), Act::More, false);
        let shot = form.add(Rect::new(10 + list_w + 10, 10, shot_w, shot_h), Widget::Image { image: None, note: String::new() });
        let y = 10 + shot_h + 14;
        let status = form.add(Rect::new(10, y, w - 2 * BUTTON.0 - 36, BUTTON.1), Widget::Label { text: Self::credit().into(), dim: true });
        form.add(
            Rect::new(w - 2 * BUTTON.0 - 56, y, BUTTON.0 + 40, BUTTON.1),
            Widget::Button { label: tr!("skinMuseum.downloadAndUse").into(), action: Act::Ok, default: false },
        );
        button(&mut form, w - BUTTON.0 - 10, y, tr!("common.close"), Act::Close, false);
        form.h = y + BUTTON.1 + 10;
        let mut p = SkinMuseum {
            form,
            search,
            list,
            shot,
            status,
            query: String::new(),
            entries: vec![],
            loading: false,
            more: false,
            shots: HashMap::new(),
            jobs: vec![],
        };
        p.load(String::new());
        p
    }

    /// Starts a new list for `query`.
    fn load(&mut self, query: String) {
        self.entries.clear();
        self.form.set_rows(self.list, vec![], None);
        self.form.set_image(self.shot, None, "");
        self.query = query;
        self.request_page();
    }

    fn request_page(&mut self) {
        self.loading = true;
        self.form.set_label(self.status, tr!("common.loading").into());
        self.jobs.push(Job::Page { query: self.query.clone(), offset: self.entries.len() });
    }

    fn selected(&self) -> Option<&museum::Entry> {
        self.form.selected(self.list).and_then(|i| self.entries.get(i))
    }

    /// Shows the selected skin's screenshot, fetching it the first time.
    fn show_selected(&mut self) {
        let Some(md5) = self.selected().map(|e| e.md5.clone()) else { return };
        match self.shots.get(&md5) {
            Some(img) => self.form.set_image(self.shot, Some(img.clone()), ""),
            None => {
                self.form.set_image(self.shot, None, tr!("skinMuseum.loadingPreview"));
                self.jobs.push(Job::Screenshot { md5 });
            }
        }
    }

    fn handle(&mut self, ev: Event<Act>, model: &mut Model) -> bool {
        match ev {
            Event::Clicked(Act::Search) => self.load(self.form.text(self.search).trim().to_string()),
            Event::Clicked(Act::More) if self.more && !self.loading => self.request_page(),
            Event::Selected => self.show_selected(),
            Event::Clicked(Act::Ok) | Event::Activated => {
                if let Some(entry) = self.selected().cloned() {
                    self.form.set_label(self.status, tr!("skinMuseum.downloadingName", name = entry.name()));
                    self.jobs.push(Job::Download { entry, dir: model.paths.skins_dir() });
                }
            }
            Event::Clicked(Act::Close) | Event::Cancel => return false,
            _ => {}
        }
        true
    }

    fn fetched(&mut self, f: Fetched, model: &mut Model) {
        match f {
            Fetched::Page { query, offset, result } => self.page_fetched(&query, offset, result),
            Fetched::Screenshot { md5, result } => self.screenshot_fetched(md5, result),
            Fetched::Download { name, result } => {
                let note = match result {
                    Ok(path) => {
                        model.set_skin(Some(path));
                        tr!("skinMuseum.usingName", name)
                    }
                    Err(e) => format!("{name}: {e}"),
                };
                self.form.set_label(self.status, note);
            }
        }
    }

    fn page_fetched(&mut self, query: &str, offset: usize, result: Result<Vec<museum::Entry>, String>) {
        // Answers to an older search, or a page already shown, are dropped.
        if query != self.query || offset != self.entries.len() {
            return;
        }
        self.loading = false;
        match result {
            Ok(page) => self.add_page(page),
            Err(e) => self.form.set_label(self.status, tr!("skinMuseum.loadError", e)),
        }
    }

    fn screenshot_fetched(&mut self, md5: String, result: Result<Bitmap, String>) {
        let showing = self.selected().is_some_and(|e| e.md5 == md5);
        match result {
            Ok(img) => {
                self.shots.insert(md5, img);
                if showing {
                    self.show_selected();
                }
            }
            Err(e) if showing => self.form.set_image(self.shot, None, &tr!("skinMuseum.noPreviewError", e)),
            Err(_) => {}
        }
    }

    fn add_page(&mut self, page: Vec<museum::Entry>) {
        self.more = page.len() >= museum::PAGE;
        let first = self.entries.is_empty();
        let names: Vec<String> = page.iter().map(museum::Entry::name).collect();
        self.entries.extend(page);
        if first {
            self.form.set_rows(self.list, names, Some(0));
            self.show_selected();
        } else {
            self.form.push_rows(self.list, names);
        }
        let note = match self.entries.len() {
            0 => tr!("skinMuseum.nothingFound").to_string(),
            n => format!("{} {}", trn!(n, "skinMuseum.nSkins"), Self::credit()),
        };
        self.form.set_label(self.status, note);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::widgets::Key;
    use popamp_core::meta::TrackMeta;
    use popamp_core::plformats::Item;

    pub(crate) fn songs(titles: &[&str]) -> Model {
        let mut m = Model::for_tests();
        let items = titles.iter().enumerate().map(|(i, t)| Item {
            location: format!("/music/{i}.mp3"),
            meta: TrackMeta { title: Some(t.to_string()), ..TrackMeta::default() },
        });
        m.on_expanded(items.collect(), crate::model::AddMode::Append);
        m
    }

    pub(crate) fn type_text(p: &mut Panel, m: &mut Model, s: &str) -> bool {
        s.chars().all(|c| {
            let ev = p.form_mut().key(Key::Char(c));
            p.handle(ev, m)
        })
    }

    pub(crate) fn press(p: &mut Panel, m: &mut Model, k: Key) -> bool {
        let ev = p.form_mut().key(k);
        p.handle(ev, m)
    }

    fn rows(p: &Panel) -> Vec<String> {
        let Panel::Jump(j) = p else { panic!("not jump to file") };
        match j.form.widget(j.list) {
            Widget::List { rows, .. } => rows.clone(),
            _ => unreachable!(),
        }
    }

    fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            if e.path().is_dir() {
                copy_dir(&e.path(), &to.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }

    /// Clicks the button for `act`.
    pub(crate) fn click_button(p: &mut Panel, m: &mut Model, act: Act) -> bool {
        let i = (0..).find(|&i| matches!(p.form().widget(i), Widget::Button { action, .. } if *action == act)).unwrap();
        let r = p.form().rect(i);
        p.form_mut().mouse_down(r.x + 2, r.y + 2, false);
        let ev = p.form_mut().mouse_up(r.x + 2, r.y + 2);
        p.handle(ev, m)
    }

    #[test]
    fn the_skin_browser_puts_on_the_skin_picked_and_follows_new_ones() {
        let mut m = Model::for_tests();
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-skin/tests/fixtures");
        let dir = m.paths.skins_dir();
        copy_dir(&fixtures.join("fonts-shade"), &dir.join("fonts-shade"));
        let mut p = Panel::open(PanelKind::SkinBrowser, &m);
        let Panel::Skins(b) = &p else { panic!("not the skin browser") };
        let (rows, selected) = match b.form.widget(b.list) {
            Widget::List { rows, selected, .. } => (rows.clone(), *selected),
            _ => unreachable!(),
        };
        assert_eq!(rows[0], "Popamp Default");
        assert_eq!(selected, Some(0), "the built-in skin is on");
        let at = rows.iter().position(|r| r == "fonts-shade").expect("the installed skin is listed");
        for _ in 0..at {
            assert!(press(&mut p, &mut m, Key::Down));
        }
        assert_eq!(m.skin_path, Some(dir.join("fonts-shade")), "on at once");
        assert!(press(&mut p, &mut m, Key::PageUp));
        assert_eq!(m.skin_path, None, "back to the built-in one");

        copy_dir(&fixtures.join("shaped"), &dir.join("shaped"));
        m.set_skin(Some(dir.join("shaped")));
        assert!(p.refresh(&m), "a skin put on elsewhere");
        let Panel::Skins(b) = &p else { unreachable!() };
        let Widget::List { rows, selected, .. } = b.form.widget(b.list) else { unreachable!() };
        assert_eq!(selected.map(|i| rows[i].as_str()), Some("shaped"));
        assert!(!p.refresh(&m), "nothing new");
    }

    #[test]
    fn the_skin_browser_installs_from_a_file_or_the_gallery() {
        let mut m = Model::for_tests();
        let mut p = Panel::open(PanelKind::SkinBrowser, &m);
        assert!(click_button(&mut p, &mut m, Act::InstallSkin));
        assert!(matches!(m.ui.last(), Some(UiReq::Dialog(crate::dialogs::DialogKind::InstallSkin, _))));
        assert!(click_button(&mut p, &mut m, Act::Gallery));
        assert!(matches!(m.ui.last(), Some(UiReq::Panel(PanelKind::Gallery))));
        assert!(!press(&mut p, &mut m, Key::Escape));
    }

    #[test]
    fn search_needs_every_word_in_any_case() {
        let titles = ["Pink Floyd - Time", "Floyd Cramer - Last Date", "Time After Time"];
        assert_eq!(search(titles.into_iter(), "time"), [0, 2]);
        assert_eq!(search(titles.into_iter(), "FLOYD time"), [0]);
        assert_eq!(search(titles.into_iter(), "  "), [0, 1, 2]);
        assert!(search(titles.into_iter(), "jazz").is_empty());
    }

    #[test]
    fn jump_to_file_filters_and_plays() {
        let mut m = songs(&["Alpha", "Beta", "Gamma", "Alphabet"]);
        let mut p = Panel::open(PanelKind::JumpToFile, &m);
        assert_eq!(rows(&p).len(), 4);
        assert!(type_text(&mut p, &mut m, "alp"));
        assert_eq!(rows(&p), ["1. Alpha", "4. Alphabet"]);
        press(&mut p, &mut m, Key::Down);
        assert!(!press(&mut p, &mut m, Key::Enter), "jumping closes the window");
        assert_eq!(m.playlist.current(), Some(3));
    }

    #[test]
    fn jump_to_file_follows_the_playlist() {
        let mut m = songs(&["Alpha", "Beta"]);
        let mut p = Panel::open(PanelKind::JumpToFile, &m);
        type_text(&mut p, &mut m, "a");
        m.on_expanded(
            vec![Item { location: "/x.mp3".into(), meta: TrackMeta { title: Some("Delta".into()), ..TrackMeta::default() } }],
            crate::model::AddMode::Append,
        );
        p.playlist_changed(&m);
        assert_eq!(rows(&p), ["1. Alpha", "2. Beta", "3. Delta"]);
        // Nothing matches: Enter does nothing, Escape closes.
        type_text(&mut p, &mut m, "zzz");
        assert!(press(&mut p, &mut m, Key::Enter));
        assert!(!press(&mut p, &mut m, Key::Escape));
        assert_eq!(m.playlist.current(), None);
    }

    #[test]
    fn file_info_lists_the_selected_entry() {
        let mut m = songs(&["Alpha", "Beta"]);
        m.playlist.select_only(1);
        let p = Panel::open(PanelKind::FileInfo, &m);
        let labels: Vec<String> = (0..4)
            .map(|i| match p.form().widget(i) {
                Widget::Label { text, .. } => text.clone(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(labels, ["Location", "/music/1.mp3", "Title", "Beta"]);
        let mut p = p;
        assert!(!press(&mut p, &mut m, Key::Enter));
    }

    /// Shows the section of Preferences control `i` is on, picking it on
    /// the left as a user would, and gives where the control is.
    pub(crate) fn reach(p: &mut Panel, m: &mut Model, i: usize) -> Rect {
        let Panel::Prefs(pr) = &*p else { panic!("not preferences") };
        let (page, r) = (pr.form.page_of(i), pr.form.rect(i));
        if let Some(page) = page {
            let row = pr.form.page_row(pr.pages, page).expect("its page is listed");
            click(p, m, row);
        }
        r
    }

    fn check_index(p: &Panel, flag: Flag) -> usize {
        let Panel::Prefs(pr) = p else { panic!("not preferences") };
        (0..).find(|&i| matches!(pr.form.widget(i), Widget::Check { action: Act::Flag(f), .. } if *f == flag)).unwrap()
    }

    /// Where the check box for `flag` is, its section shown.
    fn check_box(p: &mut Panel, m: &mut Model, flag: Flag) -> Rect {
        let i = check_index(p, flag);
        reach(p, m, i)
    }

    pub(crate) fn click(p: &mut Panel, m: &mut Model, r: Rect) -> bool {
        let ev = p.form_mut().mouse_down(r.x + 2, r.y + 2, false);
        p.handle(ev, m)
    }

    #[test]
    fn the_library_page_forgets_the_plays_of_missing_files_on_request() {
        let mut m = songs(&[]);
        let file = m.paths.stats_file();
        let here = file.parent().unwrap().to_string_lossy().into_owned();
        m.library.lib.stats.rate(&file, "/nowhere/gone.mp3", popamp_core::stats::Rating::new(3).unwrap());
        m.library.lib.stats.rate(&file, &here, popamp_core::stats::Rating::new(5).unwrap());
        let mut p = Panel::open(PanelKind::Preferences, &m);
        let Panel::Prefs(pr) = &p else { unreachable!() };
        let (note, button) =
            (pr.missing_note, (0..).find(|&i| matches!(pr.form.widget(i), Widget::Button { action: Act::ForgetMissing, .. })).unwrap());
        let r = reach(&mut p, &mut m, button);
        p.form_mut().mouse_down(r.x + 2, r.y + 2, false);
        let ev = p.form_mut().mouse_up(r.x + 2, r.y + 2);
        assert!(p.handle(ev, &mut m), "the window stays open");
        let Panel::Prefs(pr) = &p else { unreachable!() };
        assert!(matches!(pr.form.widget(note), Widget::Label { text, .. } if text.contains(" 1 ")), "{:?}", pr.form.widget(note));
        let kept = popamp_core::stats::Stats::load(&file);
        assert_eq!((kept.get("/nowhere/gone.mp3").rating.stars(), kept.get(&here).rating.stars()), (0, 5));
    }

    #[test]
    fn preference_check_boxes_apply_at_once() {
        let mut m = songs(&[]);
        let mut p = Panel::open(PanelKind::Preferences, &m);
        assert!(m.settings().snap && m.settings().pladv && !m.settings().aot);
        let r = check_box(&mut p, &mut m, Flag::Snap);
        click(&mut p, &mut m, r);
        let r = check_box(&mut p, &mut m, Flag::AutoAdvance);
        click(&mut p, &mut m, r);
        let r = check_box(&mut p, &mut m, Flag::AlwaysOnTop);
        click(&mut p, &mut m, r);
        assert!(!m.settings().snap && !m.settings().pladv && m.settings().aot);
        assert!(m.ui.iter().any(|r| matches!(r, UiReq::AlwaysOnTop)), "the windows are told");
    }

    /// Opens drop-down `i` of Preferences with the mouse and picks its option `n`.
    fn pick(p: &mut Panel, m: &mut Model, i: usize, n: i32) {
        let r = reach(p, m, i);
        click(p, m, r);
        click(p, m, Rect::new(r.x, r.y + r.h + 2 + n * ROW_H + 1, 1, 1));
    }

    #[test]
    fn the_shortcuts_table_assigns_changes_and_removes_rules() {
        let mut m = songs(&[]);
        m.settings_mut().title_shortcuts = "main:right:next".into();
        let mut p = Panel::open(PanelKind::Preferences, &m);
        assert!(Section::ALL.last() == Some(&Section::Shortcuts), "after Internet");
        let [list, window, mouse, action] = {
            let Panel::Prefs(pr) = &p else { unreachable!() };
            pr.shortcuts.controls()
        };
        let rows = |p: &Panel| match p.form().widget(list) {
            Widget::List { rows, .. } => rows.clone(),
            _ => unreachable!(),
        };
        assert_eq!(rows(&p), ["Main\tRight Mouse\tNext track"]);
        // Equalizer window, Middle Mouse, Pause: a new row.
        pick(&mut p, &mut m, window, 1);
        pick(&mut p, &mut m, mouse, 1);
        pick(&mut p, &mut m, action, 2);
        click_button(&mut p, &mut m, Act::AssignShortcut);
        assert_eq!(rows(&p).len(), 2);
        // The same click again, now Stop: the row changes, no new one.
        pick(&mut p, &mut m, action, 3);
        click_button(&mut p, &mut m, Act::AssignShortcut);
        assert_eq!(rows(&p), ["Main\tRight Mouse\tNext track", "Equalizer\tMiddle Mouse\tStop"]);
        // A row picked in the table shows in the drop-downs, and Remove takes it out.
        let r = p.form().rect(list);
        click(&mut p, &mut m, Rect::new(r.x, r.y, 1, 1));
        assert_eq!([window, mouse, action].map(|i| p.form().choice(i)), [0, 0, 1]);
        click_button(&mut p, &mut m, Act::RemoveShortcut);
        assert_eq!(rows(&p), ["Equalizer\tMiddle Mouse\tStop"]);
        assert!(!press(&mut p, &mut m, Key::Enter), "OK closes it");
        assert_eq!(m.settings().title_shortcuts, "eq:middle:stop");
    }

    #[test]
    fn each_section_shows_only_its_own_controls() {
        let mut m = songs(&[]);
        let mut p = Panel::open(PanelKind::Preferences, &m);
        let snap = check_box(&mut p, &mut m, Flag::Snap);
        let dim = check_box(&mut p, &mut m, Flag::DimInactive);
        assert_eq!(snap, dim, "both are the first box of their section");
        let Panel::Prefs(pr) = &p else { unreachable!() };
        assert_eq!(pr.form.shown_page(), Section::ALL.iter().position(|&s| s == Section::Playlist).unwrap());
        let before = (m.settings().dim_inactive, m.settings().snap);
        click(&mut p, &mut m, dim);
        assert_eq!((m.settings().dim_inactive, m.settings().snap), (!before.0, before.1), "the box shown is the one ticked");
        for section in Section::ALL {
            for &f in section.flags() {
                let Panel::Prefs(pr) = &p else { unreachable!() };
                assert_eq!(pr.form.page_of(check_index(&p, f)), Section::ALL.iter().position(|&s| s == section), "{f:?}");
            }
        }
    }

    fn field(p: &Panel, f: Field) -> usize {
        let Panel::Prefs(pr) = p else { panic!("not preferences") };
        pr.fields.iter().find(|(g, _)| *g == f).unwrap().1
    }

    fn retype(p: &mut Panel, m: &mut Model, f: Field, text: &str) {
        let i = field(p, f);
        let r = reach(p, m, i);
        click(p, m, r);
        for _ in 0..100 {
            press(p, m, Key::Backspace);
        }
        type_text(p, m, text);
    }

    #[test]
    fn typed_preferences_apply_on_ok_only_when_valid() {
        let mut m = songs(&["Alpha"]);
        let mut p = Panel::open(PanelKind::Preferences, &m);
        retype(&mut p, &mut m, Field::FontSize, "14");
        retype(&mut p, &mut m, Field::FadeMs, "soon");
        assert!(press(&mut p, &mut m, Key::Enter), "a bad number keeps the window open");
        assert_eq!(m.settings().pe_fontsize, 10);
        let status = match &p {
            Panel::Prefs(pr) => pr.form.widget(pr.status).clone(),
            _ => unreachable!(),
        };
        assert!(matches!(status, Widget::Label { text, .. } if text.contains("Fade-out")));
        retype(&mut p, &mut m, Field::FadeMs, "500");
        retype(&mut p, &mut m, Field::TitleFormat, "%title%!");
        retype(&mut p, &mut m, Field::CrossfadeMs, "60000");
        assert!(!press(&mut p, &mut m, Key::Enter));
        assert_eq!((m.settings().pe_fontsize, m.settings().fade_ms), (14, 500));
        assert_eq!(m.settings().crossfade_ms, 10_000, "kept to ten seconds");
        assert_eq!(m.settings().titlefmt, "%title%!");
    }

    #[test]
    fn insert_puts_a_tag_into_the_title_format_where_the_cursor_is() {
        let mut m = songs(&[]);
        let mut p = Panel::open(PanelKind::Preferences, &m);
        retype(&mut p, &mut m, Field::TitleFormat, "%artist% - ");
        let insert = match &p {
            Panel::Prefs(pr) => pr.title_tags,
            _ => unreachable!(),
        };
        let title = title_tags().iter().position(|&(_, f)| f == "title").unwrap() + 1;
        // Where the form puts the long list of options, as the mouse finds it.
        let r = reach(&mut p, &mut m, insert);
        click(&mut p, &mut m, r);
        let o = p.form().option_rect(insert, title);
        click(&mut p, &mut m, Rect::new(o.x + 2, o.y + 4, 1, 1));
        assert_eq!(p.form().choice(insert), 0, "back to Insert… for the next tag");
        assert!(!press(&mut p, &mut m, Key::Enter));
        assert_eq!(m.settings().titlefmt, "%artist% - %title%");
    }

    #[test]
    fn every_tag_offered_for_the_title_format_is_one_it_knows() {
        let meta = popamp_core::meta::TrackMeta {
            title: Some("t".into()),
            artist: Some("a".into()),
            album: Some("b".into()),
            album_artist: Some("aa".into()),
            year: Some("1999".into()),
            genre: Some("g".into()),
            track: Some("1".into()),
            disc: Some("1".into()),
            comment: Some("c".into()),
            composer: Some("w".into()),
            length_ms: Some(1000),
            bitrate_kbps: Some(320),
            sample_rate: Some(44_100),
            channels: Some(2),
            bits_per_sample: Some(16),
            codec: Some("MP3".into()),
            bpm: Some("120".into()),
            original_date: Some("1998".into()),
            label: Some("l".into()),
            grouping: Some("gr".into()),
            ..Default::default()
        };
        let fields = popamp_core::meta::TrackFields { location: "/m/x/y.mp3", meta: Some(&meta) };
        for (label, field) in title_tags() {
            use popamp_core::atf::Fields;
            assert!(fields.field(field).is_some(), "{label}: %{field}% shows nothing");
        }
    }

    #[test]
    fn cancel_forgets_typed_preferences() {
        let mut m = songs(&[]);
        let mut p = Panel::open(PanelKind::Preferences, &m);
        retype(&mut p, &mut m, Field::FontSize, "30");
        assert!(!press(&mut p, &mut m, Key::Escape));
        assert_eq!(m.settings().pe_fontsize, 10);
    }

    fn device(name: &str, label: &str) -> Device {
        Device { name: name.into(), label: label.into() }
    }

    /// Preferences listing a default device and two cards.
    fn prefs_with_devices(m: &Model) -> Panel {
        let cards =
            vec![device("default", "Default device"), device("hdmi:CARD=NVidia,DEV=0", "HDMI"), device("front:CARD=Audio,DEV=0", "USB")];
        Panel::Prefs(Preferences::new(m, cards, test_types("devices")))
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn preferences_say_where_a_mac_chooses_the_player() {
        let m = songs(&[]);
        let p = Panel::Prefs(Preferences::new(&m, vec![], test_types("mac")));
        let Panel::Prefs(pr) = &p else { unreachable!() };
        assert!(pr.form.labels().iter().any(|l| l.starts_with("Choose Popamp in Finder")));
    }

    /// File types kept in a folder of the test's own.
    #[cfg(linux_like)]
    fn test_types(name: &str) -> FileTypes {
        let root = std::env::temp_dir().join(format!("popamp-prefs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        test_types_at(&root)
    }

    #[cfg(not(linux_like))]
    fn test_types(_: &str) -> FileTypes {
        FileTypes
    }

    #[cfg(linux_like)]
    fn type_check(p: &mut Panel, m: &mut Model, ext: &str) -> Rect {
        let Panel::Prefs(pr) = &*p else { panic!("not preferences") };
        let (list, row) = (pr.type_list, FORMATS.iter().position(|f| f.ext == ext).unwrap() as i32);
        let r = reach(p, m, list);
        if row >= TYPE_ROWS {
            p.form_mut().wheel(r.x + 4, r.y + 4, -3);
        }
        let Widget::List { scroll, .. } = p.form().widget(list) else { unreachable!() };
        Rect::new(r.x + 4, r.y + 2 + (row - *scroll as i32) * ROW_H, 10, ROW_H - 4)
    }

    #[cfg(linux_like)]
    fn ticked(p: &Panel) -> Vec<&'static str> {
        let Panel::Prefs(pr) = p else { panic!("not preferences") };
        FORMATS.iter().zip(pr.form.ticks(pr.type_list)).filter(|(_, &on)| on).map(|(f, _)| f.ext).collect()
    }

    #[cfg(linux_like)]
    #[test]
    fn ticked_file_types_open_with_popamp_after_ok() {
        let mut m = songs(&[]);
        let types = test_types("ok");
        let root = types.config.parent().unwrap().to_path_buf();
        let mut p = Panel::Prefs(Preferences::new(&m, vec![], types));
        for name in ["FLAC", "PLS"] {
            let r = type_check(&mut p, &mut m, name);
            click(&mut p, &mut m, r);
        }
        assert!(!root.exists(), "nothing written before OK");
        assert!(!press(&mut p, &mut m, Key::Enter));
        let Panel::Prefs(pr) = &p else { unreachable!() };
        let on: Vec<&str> = FORMATS.iter().zip(pr.file_types.defaults()).filter(|(_, on)| *on).map(|(f, _)| f.ext).collect();
        assert_eq!(on, ["FLAC", "PLS"]);
        let reopened = Panel::Prefs(Preferences::new(&m, vec![], test_types_at(&root)));
        assert_eq!(ticked(&reopened), ["FLAC", "PLS"], "shown ticked next time");
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(linux_like)]
    #[test]
    fn the_buttons_tick_the_audio_all_or_none() {
        let mut m = songs(&[]);
        let mut p = Panel::Prefs(Preferences::new(&m, vec![], test_types("buttons")));
        let button = |p: &Panel, t: Ticks| {
            let Panel::Prefs(pr) = p else { panic!("not preferences") };
            (0..).find(|&i| matches!(pr.form.widget(i), Widget::Button { action: Act::TickTypes(x), .. } if *x == t)).unwrap()
        };
        let press = |p: &mut Panel, m: &mut Model, r: Rect| {
            p.form_mut().mouse_down(r.x + 2, r.y + 2, false);
            let ev = p.form_mut().mouse_up(r.x + 2, r.y + 2);
            p.handle(ev, m)
        };
        let audio = FORMATS.iter().filter(|f| f.group == Group::Audio).count();
        for (t, want) in [(Ticks::All, FORMATS.len()), (Ticks::Audio, audio), (Ticks::None, 0)] {
            let b = button(&p, t);
            let r = reach(&mut p, &mut m, b);
            press(&mut p, &mut m, r);
            assert_eq!(ticked(&p).len(), want, "{t:?}");
        }
        let b = button(&p, Ticks::Audio);
        let r = reach(&mut p, &mut m, b);
        press(&mut p, &mut m, r);
        assert!(ticked(&p).contains(&"MP3") && !ticked(&p).contains(&"CUE"));
    }

    #[cfg(linux_like)]
    fn test_types_at(root: &std::path::Path) -> FileTypes {
        FileTypes { config: root.join("config"), data: root.join("data"), dirs: vec![], exe: Some("/usr/bin/popamp".into()) }
    }

    #[cfg(linux_like)]
    #[test]
    fn cancel_leaves_the_file_types() {
        let mut m = songs(&[]);
        let types = test_types("cancel");
        let root = types.config.parent().unwrap().to_path_buf();
        let mut p = Panel::Prefs(Preferences::new(&m, vec![], types));
        let r = type_check(&mut p, &mut m, "MP3");
        click(&mut p, &mut m, r);
        assert!(!press(&mut p, &mut m, Key::Escape));
        assert!(!root.exists());
    }

    fn device_rows(p: &Panel) -> (Vec<String>, Option<usize>) {
        let Panel::Prefs(pr) = p else { panic!("not preferences") };
        match pr.form.widget(pr.device_list) {
            Widget::List { rows, selected, .. } => (rows.clone(), *selected),
            _ => unreachable!(),
        }
    }

    /// Clicks the n-th row of the device list.
    fn pick_device(p: &mut Panel, m: &mut Model, row: i32) {
        let Panel::Prefs(pr) = &*p else { panic!("not preferences") };
        let r = reach(p, m, pr.device_list);
        click(p, m, Rect::new(r.x, r.y + row * ROW_H, r.w, ROW_H));
    }

    #[test]
    fn a_picked_device_is_kept_on_ok() {
        let mut m = songs(&[]);
        let mut p = prefs_with_devices(&m);
        assert_eq!(device_rows(&p), (vec!["Default device".into(), "HDMI".into(), "USB".into()], Some(0)));
        pick_device(&mut p, &mut m, 2);
        assert_eq!(m.settings().output_device, "default", "not before OK");
        assert!(!press(&mut p, &mut m, Key::Enter));
        assert_eq!(m.settings().output_device, "front:CARD=Audio,DEV=0");
        assert_eq!(device_rows(&prefs_with_devices(&m)).1, Some(2), "shown as chosen next time");
    }

    #[test]
    fn cancel_keeps_the_device() {
        let mut m = songs(&[]);
        let mut p = prefs_with_devices(&m);
        pick_device(&mut p, &mut m, 1);
        assert!(!press(&mut p, &mut m, Key::Escape));
        assert_eq!(m.settings().output_device, "default");
    }

    #[test]
    fn a_missing_device_stays_chosen_until_changed() {
        let mut m = songs(&[]);
        m.settings_mut().output_device = "usb-dac".into();
        let mut p = prefs_with_devices(&m);
        let (rows, selected) = device_rows(&p);
        assert_eq!((rows.last().map(String::as_str), selected), (Some("usb-dac (not found)"), Some(3)));
        assert!(!press(&mut p, &mut m, Key::Enter));
        assert_eq!(m.settings().output_device, "usb-dac");
    }

    #[test]
    fn numbers_are_kept_in_range() {
        let mut m = songs(&[]);
        let mut p = Panel::open(PanelKind::Preferences, &m);
        retype(&mut p, &mut m, Field::FontSize, "999");
        press(&mut p, &mut m, Key::Enter);
        assert_eq!(m.settings().pe_fontsize, 40);
    }

    fn museum_entry(n: u8) -> museum::Entry {
        museum::Entry { md5: format!("{n:032x}"), filename: format!("Skin {n}.wsz") }
    }

    fn museum_page(query: &str, offset: usize, n: usize) -> Fetched {
        let result = Ok((0..n).map(|i| museum_entry((offset + i) as u8)).collect());
        Fetched::Page { query: query.into(), offset, result }
    }

    fn museum(p: &Panel) -> &SkinMuseum {
        match p {
            Panel::Museum(m) => m,
            _ => panic!("not the museum"),
        }
    }

    #[test]
    fn museum_lists_pages_and_previews_the_selection() {
        let mut m = songs(&[]);
        let mut p = Panel::open(PanelKind::SkinMuseum, &m);
        assert!(matches!(&p.take_jobs()[..], [Job::Page { query, offset: 0 }] if query.is_empty()));
        p.fetched(museum_page("", 0, museum::PAGE), &mut m);
        assert_eq!(museum(&p).form.selected(museum(&p).list), Some(0));
        let md5_0 = museum_entry(0).md5;
        assert!(matches!(&p.take_jobs()[..], [Job::Screenshot { md5 }] if *md5 == md5_0));
        // More appends the next page; a late copy of the first is ignored.
        let ev = Event::Clicked(Act::More);
        p.handle(ev, &mut m);
        assert!(matches!(&p.take_jobs()[..], [Job::Page { offset, .. }] if *offset == museum::PAGE));
        p.fetched(museum_page("", 0, 3), &mut m);
        p.fetched(museum_page("", museum::PAGE, 2), &mut m);
        assert_eq!(museum(&p).entries.len(), museum::PAGE + 2);
        p.handle(Event::Clicked(Act::More), &mut m);
        assert!(p.take_jobs().is_empty(), "a short page was the last");
        // A preview is fetched once, then shown from the cache.
        p.fetched(Fetched::Screenshot { md5: md5_0.clone(), result: Ok(Bitmap::new(2, 2, 0)) }, &mut m);
        assert!(matches!(museum(&p).form.widget(museum(&p).shot), Widget::Image { image: Some(_), .. }));
        press(&mut p, &mut m, Key::Down);
        assert_eq!(p.take_jobs().len(), 1);
        press(&mut p, &mut m, Key::Up);
        assert!(p.take_jobs().is_empty());
    }

    #[test]
    fn museum_search_replaces_the_list() {
        let mut m = songs(&[]);
        let mut p = Panel::open(PanelKind::SkinMuseum, &m);
        p.fetched(museum_page("", 0, 5), &mut m);
        type_text(&mut p, &mut m, "bento");
        press(&mut p, &mut m, Key::Enter);
        assert!(matches!(&p.take_jobs()[..], [_, _, Job::Page { query, offset: 0 }] if query == "bento"));
        p.fetched(museum_page("", 5, 5), &mut m);
        assert!(museum(&p).entries.is_empty(), "answer to the old list");
        p.fetched(Fetched::Page { query: "bento".into(), offset: 0, result: Ok(vec![]) }, &mut m);
        let status = museum(&p).form.widget(museum(&p).status).clone();
        assert!(matches!(status, Widget::Label { text, .. } if text == "Nothing found."));
    }

    #[test]
    fn museum_downloads_into_the_skins_folder() {
        let mut m = songs(&[]);
        let mut p = Panel::open(PanelKind::SkinMuseum, &m);
        p.fetched(museum_page("", 0, 2), &mut m);
        p.take_jobs();
        p.handle(Event::Activated, &mut m);
        let dir = m.paths.skins_dir();
        assert!(matches!(&p.take_jobs()[..], [Job::Download { entry, dir: d }] if entry.md5 == museum_entry(0).md5 && *d == dir));
        let failed = Fetched::Download { name: "Skin 0".into(), result: Err("not a usable skin".into()) };
        p.fetched(failed, &mut m);
        let status = museum(&p).form.widget(museum(&p).status).clone();
        assert!(matches!(status, Widget::Label { text, .. } if text == "Skin 0: not a usable skin"));
        assert!(!press(&mut p, &mut m, Key::Escape));
    }

    /// #107: the library's top strip, with the track playing and the
    /// visualizer, can be turned off; its list then starts under the title.
    #[test]
    fn the_library_top_strip_can_be_hidden() {
        use popamp_skin::layout::{Kind, WindowKey};
        let mut m = Model::for_tests();
        let vis = |m: &Model| m.window_def(WindowKey::Library).unwrap().normal.elements.iter().any(|e| matches!(e.kind, Kind::Vis));
        assert!(vis(&m), "shown by default");
        Flag::LibraryTopStrip.set(&mut m, false);
        assert!(!vis(&m));
        assert!(!m.settings().ml_top_strip, "kept in the settings");
        Flag::LibraryTopStrip.set(&mut m, true);
        assert!(vis(&m));
    }
}
