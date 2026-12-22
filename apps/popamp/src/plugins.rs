//! Plug-ins, in a build with the `plugins` feature: loading them, telling
//! them what plays, and the Plug-ins pages of Preferences that turn them
//! on and off. A build without plug-ins has `plugins_off.rs` in its place,
//! whose functions do nothing.

use crate::dialogs::{DialogKind, Request};
use crate::menu::MenuItem;
use crate::model::{AppEvent, Model, UiReq};
use crate::panels::{Act, PanelKind};
use crate::widgets::{Event, Form, PageEntry, Rect, Widget, BUTTON};
use popamp_audio::dsp::Effect;
use popamp_audio::formats::Decoders;
use popamp_audio::tap::Tap;
use popamp_audio::EngineCmd;
use popamp_audio::PlayState;
use popamp_core::config::PluginConfig;
use popamp_plugins::api::{self, NowPlaying, Publish};
use popamp_plugins::broadcast::Station;
use popamp_plugins::events::Listener;
use popamp_plugins::installed::{self, Installed, State};
use popamp_plugins::manifest::{Kind, Manifest, Setting, SettingKind};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The plug-ins in the plug-ins folder and what became of each.
#[derive(Default)]
pub struct Plugins {
    pub list: Vec<Installed>,
    /// The folders removed since the player started.
    pub removed: Vec<PathBuf>,
    /// Requests to load the plug-ins; only the last one's answer counts.
    loads: u64,
    /// The station on the air, if one is: the plug-in's id and its thread.
    station: Option<(String, Station)>,
    /// Stations put on the air so far; the last is the one on it.
    pub stations: u64,
    /// The panel plug-ins that are on, by id, listening.
    listeners: Vec<(String, Listener)>,
    /// What each panel plug-in published so far, by its id.
    pub words: HashMap<String, Publish>,
    /// Tracks the panels heard so far; a plug-in knows a track by it.
    heard: u64,
    /// The state the panels were told last.
    told_state: Option<PlayState>,
    /// The plug-in windows on screen, by their number.
    pub windows: Vec<Option<crate::plugin_windows::PluginWindow>>,
}

/// Whether the build has plug-ins.
pub const ON: bool = true;

/// The id and version of the plug-in installed in `dir`.
#[cfg(test)]
pub fn id_and_version(dir: &Path) -> Option<(String, String)> {
    let m = Manifest::load(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    Some((m.id, m.version))
}

/// What the plug-ins' threads tell the player, through `AppEvent::Plugin`.
#[derive(Debug)]
pub enum PluginEvent {
    /// The plug-ins, loaded anew, and an instance of each dsp one for the
    /// engine; the number is that of the request.
    Loaded(u64, Vec<Installed>, Vec<Box<dyn Effect>>),
    /// A plug-in stopped after failing: its id, and the last failure.
    Stopped(String, String),
    /// What panel plug-in `.1` published, for load number `.0`.
    Published(u64, String, Publish),
    /// Station number `.0` went off: why, or `None` when it was asked to.
    BroadcastEnded(u64, Option<String>),
}

/// The questions of the plug-ins' pages, through `DialogKind::Plugin`.
#[derive(Debug, Clone)]
pub enum PluginDialog {
    /// Asks before deleting a plug-in's folder.
    Remove { dir: PathBuf, id: Option<String>, name: String },
    /// After a plug-in is removed, asks whether its settings go too.
    Forget { id: String, name: String },
}

impl Plugins {
    /// How long panel plug-in `id` has been working on something, if it is.
    pub fn busy_for(&self, id: &str) -> Option<std::time::Duration> {
        self.listeners.iter().find(|(own, _)| own == id).and_then(|(_, l)| l.busy_for())
    }
}

impl PluginDialog {
    pub fn request(&self) -> Request {
        match self {
            PluginDialog::Remove { dir, name, .. } => Request::Question {
                default_no: false,
                title: tr!("dialog.removePlugIn").into(),
                text: tr!("dialog.removePlugInAsk", name, folder = dir.display()),
            },
            PluginDialog::Forget { name, .. } => {
                Request::Question { default_no: true, title: tr!("dialog.forgetPlugIn").into(), text: tr!("dialog.forgetPlugInAsk", name) }
            }
        }
    }
}

/// The controls of the plug-ins' pages, through `Act::Plugin`; each is of
/// the n-th plug-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginAct {
    /// Its check box.
    On(usize),
    /// One of its hosts, by its place in the manifest.
    Host(usize, usize),
    Journal(usize),
    /// Shows or puts away the commands it runs.
    Commands(usize),
    /// Asks to remove it.
    Remove(usize),
    /// The tabs of its settings.
    Tab(usize),
    /// A check box among its settings; read on OK.
    Setting(usize),
    /// Puts it on the air, or takes it off.
    Broadcast(usize),
}

impl Model {
    /// Takes in what a plug-in's thread said; whether the plug-in windows
    /// are to be drawn again.
    pub fn on_plugin_event(&mut self, ev: PluginEvent) -> bool {
        match ev {
            PluginEvent::Loaded(n, list, effects) => self.on_plugins(n, list, effects),
            PluginEvent::Stopped(id, why) => self.on_plugin_stopped(&id, &why),
            PluginEvent::Published(n, id, words) => {
                self.on_published(n, id, words);
                return true;
            }
            PluginEvent::BroadcastEnded(n, why) => self.on_broadcast_ended(n, why),
        }
        false
    }

    /// The user's answer to a question of the plug-ins' pages.
    pub fn answer_plugin_dialog(&mut self, d: PluginDialog, yes: bool) {
        match d {
            PluginDialog::Remove { dir, id, name } if yes => self.remove_plugin(&dir, id.as_deref(), &name),
            PluginDialog::Forget { id, .. } if yes => self.forget_plugin(&id),
            _ => {}
        }
    }

    /// Opens Preferences at the Plug-ins page.
    pub fn open_plugins(&mut self) {
        self.ui.push(UiReq::Panel(PanelKind::Plugins));
    }

    /// The Options menu's item for the Plug-ins page.
    pub fn plugin_option_items(&self) -> Vec<MenuItem> {
        vec![MenuItem::cmd(tr!("menu.options.plugIns"), "", popamp_core::Command::Plugins)]
    }

    /// Loads the plug-ins the user allowed, on a thread of its own:
    /// compiling a module takes a while.
    pub fn load_plugins(&mut self) {
        self.plugins.loads += 1;
        let n = self.plugins.loads;
        let (roots, config, cx, events) = (self.paths.plugins_dirs(), self.config.plugins(), self.source_context(), self.events.clone());
        let own = [self.paths.config_dir.clone(), self.paths.data_dir.clone()];
        let _ = std::thread::Builder::new().name("popamp-plugins".into()).spawn(move || {
            let list = installed::load_all(&roots, &config, &cx, &own);
            let effects = installed::effects(&list);
            events.send(AppEvent::Plugin(PluginEvent::Loaded(n, list, effects)));
        });
    }

    /// Puts the source plug-ins that are on in front of the built-in
    /// sources, adds the formats of the decoder ones, and gives the engine
    /// the dsp ones.
    pub fn on_plugins(&mut self, n: u64, list: Vec<Installed>, effects: Vec<Box<dyn Effect>>) {
        if n != self.plugins.loads {
            return;
        }
        for p in list.iter().filter_map(|i| if let State::On(p) = &i.state { Some(p) } else { None }) {
            let (events, id) = (self.events.clone(), p.manifest().id.clone());
            p.when_stopped(Box::new(move |why| {
                events.send(AppEvent::Plugin(PluginEvent::Stopped(id.clone(), why.to_string())));
            }));
        }
        // The engine first: a track waiting for the sources opens next,
        // and may be of a plug-in's format.
        self.decoders = Decoders::new(installed::decoders(&list));
        self.push_engine_settings();
        self.sources.set_plugins(installed::sources(&list), self.decoders.clone());
        self.library_catalogs_changed();
        self.engine.send(EngineCmd::Effects(effects));
        let still =
            self.plugins.station.as_ref().is_some_and(|(id, _)| installed::broadcasts(&list).iter().any(|p| &p.manifest().id == id));
        if !still {
            self.stop_broadcast();
        }
        self.plugins.list = list;
        self.start_listeners();
        self.reopen_plugin_windows();
    }

    /// Starts each panel plug-in that is on listening anew, and tells it
    /// what plays. What it showed before is gone: it publishes again.
    fn start_listeners(&mut self) {
        let n = self.plugins.loads;
        let panels = installed::panels(&self.plugins.list);
        self.plugins.listeners = panels
            .iter()
            .filter_map(|p| {
                let (events, id) = (self.events.clone(), p.manifest().id.clone());
                let sink = Box::new(move |words| {
                    events.send(AppEvent::Plugin(PluginEvent::Published(n, id.clone(), words)));
                });
                p.listener(sink)
                    .map_err(|why| log::warn!("plug-in {} does not listen: {why}", p.manifest().id))
                    .ok()
                    .map(|l| (p.manifest().id.clone(), l))
            })
            .collect();
        self.plugins.words.clear();
        self.plugins.told_state = None;
        if let Some(playing) = self.status.playing_id {
            self.tell_panels(playing);
        }
    }

    /// Keeps what panel plug-in `id` of load `n` published.
    pub fn on_published(&mut self, n: u64, id: String, words: Publish) {
        if n == self.plugins.loads {
            self.plugins.words.entry(id).or_default().merge(words);
        }
    }

    /// Tells the panel plug-ins that entry `id` is heard now. They get its
    /// tags and never its name: an untagged file has no title for them.
    pub(crate) fn tell_panels(&mut self, id: u64) {
        if self.plugins.listeners.is_empty() {
            return;
        }
        self.plugins.heard += 1;
        let heard = self.plugins.heard;
        let stream_title = self.status.stream_title.clone().filter(|_| self.status.playing_id == Some(id));
        let Some(e) = self.entry_by_id(id) else { return };
        let tags = e.meta.as_deref().cloned().unwrap_or_default();
        let track = NowPlaying {
            id: heard,
            title: tags.title,
            artist: tags.artist,
            album: tags.album,
            length_ms: e.length_ms,
            stream: !e.is_file() && e.length_ms.is_none(),
            stream_title,
            location: Some(e.location.clone()),
        };
        for (_, l) in &self.plugins.listeners {
            l.track(track.clone());
        }
        for (_, view) in self.plugins.windows.iter().flatten().filter_map(|w| w.panel()) {
            view.borrow_mut().new_track();
        }
    }

    /// Tells the panel plug-ins that the player plays, pauses or stops,
    /// when that changed. Called every frame: the engine pauses on its own
    /// thread.
    pub(crate) fn tell_panels_state(&mut self, state: PlayState) {
        if self.plugins.told_state == Some(state) || self.plugins.listeners.is_empty() {
            return;
        }
        self.plugins.told_state = Some(state);
        let state = match state {
            PlayState::Playing => api::PlayState::Playing,
            PlayState::Paused => api::PlayState::Paused,
            PlayState::Stopped => api::PlayState::Stopped,
        };
        for (_, l) in &self.plugins.listeners {
            l.state(state);
        }
    }

    /// A button of plug-in `id`'s panel ran its command `command`.
    pub fn plugin_command(&self, id: &str, command: &str) {
        if let Some((_, l)) = self.plugins.listeners.iter().find(|(on, _)| on == id) {
            l.command(command);
        }
    }

    /// Tells the panel plug-ins that the user moved the position to `ms`.
    pub(crate) fn tell_panels_seek(&self, ms: u64) {
        for (_, l) in &self.plugins.listeners {
            l.seek(ms);
        }
    }

    /// Deletes a plug-in's folder, one in the user's plug-ins folder and
    /// nowhere else, and takes back its permission, so a new copy asks
    /// again. Loads the plug-ins anew.
    pub fn remove_plugin(&mut self, dir: &Path, id: Option<&str>, name: &str) {
        if dir.parent() != Some(self.paths.plugins_dir().as_path()) {
            log::warn!("not removing {}: not in the plug-ins folder", dir.display());
            return;
        }
        if let Err(e) = std::fs::remove_dir_all(dir) {
            log::warn!("cannot remove {}: {e}", dir.display());
            self.flash(tr!("plugins.cannotRemove", e));
            return;
        }
        self.plugins.removed.push(dir.to_path_buf());
        self.load_plugins();
        if let Some(id) = id {
            self.config.set_plugin_grant(id, "");
            self.request_dialog(DialogKind::Plugin(PluginDialog::Forget { id: id.to_string(), name: name.to_string() }));
        }
    }

    /// Deletes a removed plug-in's settings folder: its settings, grant
    /// and limits.
    pub fn forget_plugin(&mut self, id: &str) {
        if let Err(e) = self.config.forget_plugin(id) {
            log::warn!("cannot delete the settings of plug-in {id}: {e}");
            self.flash(tr!("plugins.cannotRemove", e));
        }
    }

    /// Says in the title display that a plug-in stopped, and why; the
    /// Plug-ins page says it too.
    /// Whether broadcast plug-in `id` is on the air.
    pub fn on_air(&self, id: &str) -> bool {
        self.plugins.station.as_ref().is_some_and(|(on, _)| on == id)
    }

    /// Puts broadcast plug-in `id` on the air, or takes it off. One is on
    /// the air at a time: another one goes off first.
    pub fn toggle_broadcast(&mut self, id: &str) {
        let was = self.on_air(id);
        self.stop_broadcast();
        if was {
            return;
        }
        let Some(plugin) = installed::broadcasts(&self.plugins.list).into_iter().find(|p| p.manifest().id == id) else { return };
        let air = match plugin.broadcaster() {
            Ok(air) => air,
            Err(why) => return self.flash(tr!("plugins.broadcastEnded", why)),
        };
        self.plugins.stations += 1;
        let (n, events, tap) = (self.plugins.stations, self.events.clone(), Tap::new());
        self.engine.send(EngineCmd::Tap(Some(tap.clone())));
        let station = Station::start(
            Box::new(air),
            tap,
            Box::new(move |why| {
                events.send(AppEvent::Plugin(PluginEvent::BroadcastEnded(n, why)));
            }),
        );
        self.plugins.station = Some((id.to_string(), station));
        if let Some(playing) = self.status.playing_id {
            self.tell_station(playing);
        }
    }

    /// Takes the station off the air, if one is on it.
    fn stop_broadcast(&mut self) {
        if self.plugins.station.take().is_some() {
            self.engine.send(EngineCmd::Tap(None));
        }
    }

    /// Station number `n` went off by itself: why, or `None` when it was asked to.
    pub fn on_broadcast_ended(&mut self, n: u64, why: Option<String>) {
        if n != self.plugins.stations || self.plugins.station.is_none() {
            return;
        }
        self.stop_broadcast();
        if let Some(why) = why {
            log::warn!("broadcast stopped: {why}");
            self.flash(tr!("plugins.broadcastEnded", why));
        }
    }

    /// Tells the station on the air that entry `id` plays now.
    pub(crate) fn tell_station(&mut self, id: u64) {
        if self.plugins.station.is_none() {
            return;
        }
        let Some(e) = self.entry_by_id(id) else { return };
        let mut tags = e.meta.as_deref().cloned().unwrap_or_default();
        tags.title = tags.title.or_else(|| Some(e.display.clone()));
        if let Some((_, station)) = &self.plugins.station {
            station.track(tags);
        }
    }

    pub fn on_plugin_stopped(&mut self, id: &str, why: &str) {
        let name = self.plugins.list.iter().filter_map(Installed::manifest).find(|m| m.id == id).map_or(id, |m| m.name.as_str());
        log::warn!("plug-in {id} stopped: {why}");
        self.flash(tr!("plugins.stopped", name = name.to_uppercase(), why));
    }
}

/// The Plug-ins page of Preferences, and under it a page for every
/// plug-in in the plug-ins folders: what it does, a tick that turns it on,
/// what it may do and its settings, greyed out while it is off. OK allows
/// what each ticked plug-in says it may do.
pub struct PluginPages {
    /// The Plug-ins page.
    pub page: usize,
    rows: Vec<PluginRow>,
    /// The page of each plug-in, in the order of `Plugins::list` when the
    /// pages were made: the list itself changes as plug-ins load anew.
    pages: Vec<PluginPage>,
    col: Column,
    /// What was ticked and typed when the pages opened, to tell whether
    /// OK changes anything.
    before: String,
}

/// A plug-in's page, and what is needed to remove it.
struct PluginPage {
    page: usize,
    name: String,
    dir: PathBuf,
    id: Option<String>,
    /// Its controls, put away once it is removed.
    controls: std::ops::Range<usize>,
    removed: bool,
}

struct PluginRow {
    /// Its place in `Plugins::list`.
    plugin: usize,
    id: String,
    /// The permissions it asks for now, stored as allowed when it is on.
    grant: String,
    on: bool,
    /// The hosts its manifest lists, and whether each is ticked.
    hosts: Vec<(String, bool)>,
    /// The field with the folders it may read, if it reads files.
    folders: Option<usize>,
    /// The field with the servers it may stream to, if it streams.
    streams: Option<usize>,
    /// The tick that asks a catalog for its whole tree at once.
    whole: Option<usize>,
    fields: Vec<Field>,
    /// What only a plug-in that is on lets the user change.
    tunables: Vec<usize>,
    /// The lines with the commands it runs, shown on request.
    commands: Vec<usize>,
    commands_shown: bool,
    /// The controls on each of its tabs, Access last; none without tabs.
    tabs: Vec<Vec<usize>>,
    /// The tab shown.
    tab: usize,
    /// The button that puts a broadcast plug-in on the air, while it is loaded.
    on_air: Option<usize>,
}

impl PluginRow {
    /// Greys out what it lets the user change while it is off.
    fn grey_out(&self, form: &mut Form<Act>) {
        for &i in &self.tunables {
            form.set_disabled(i, !self.on);
        }
    }

    /// Stores what is ticked and typed on its page.
    fn store(&self, form: &Form<Act>, model: &mut Model) {
        model.config.set_plugin_grant(&self.id, if self.on { &self.grant } else { "" });
        let (off, on) = installed::stored_addresses(&self.hosts);
        model.config.set_plugin_limit(&self.id, installed::HOSTS_OFF, &off);
        model.config.set_plugin_limit(&self.id, installed::HOSTS_ON, &on);
        if let Some(i) = self.folders {
            model.config.set_plugin_limit(&self.id, installed::FOLDERS, form.text(i));
        }
        if let Some(i) = self.streams {
            model.config.set_plugin_limit(&self.id, installed::STREAMS, form.text(i));
        }
        if let Some(i) = self.whole {
            model.config.set_plugin_limit(&self.id, crate::library::WHOLE, if form.checked(i) { "true" } else { "" });
        }
        for f in &self.fields {
            let (key, value) = (&f.setting.key, f.value(form));
            match f.setting.kind {
                // Untouched, the keyring is not asked again.
                SettingKind::Password if value == f.before => {}
                SettingKind::Password => {
                    if let Err(e) = model.config.set_plugin_secret(&self.id, key, &value) {
                        log::warn!("plug-in {}: password {key} not kept: {e}", self.id);
                        model.flash(tr!("plugins.noKeyring", e));
                    }
                }
                _ => model.config.set_plugin_value(&self.id, key, &value),
            }
        }
    }

    /// Shows tab `k` alone, the commands only if asked for.
    fn show_tab(&mut self, form: &mut Form<Act>, k: usize) {
        self.tab = k;
        for (j, controls) in self.tabs.iter().enumerate() {
            for &i in controls {
                form.set_hidden(i, j != k || (!self.commands_shown && self.commands.contains(&i)));
            }
        }
    }

    fn show_commands(&mut self, form: &mut Form<Act>, on: bool) {
        self.commands_shown = on;
        match self.tabs.is_empty() {
            true => self.commands.iter().for_each(|&i| form.set_hidden(i, !on)),
            false => self.show_tab(form, self.tab),
        }
    }
}

/// A control of one of the plug-in's own settings.
struct Field {
    setting: Setting,
    control: usize,
    /// What it held when the page opened: a number that is not one keeps it.
    before: String,
}

impl Field {
    /// The value to store, as the control holds it.
    fn value(&self, form: &Form<Act>) -> String {
        let i = self.control;
        match self.setting.kind {
            SettingKind::Bool => form.checked(i).to_string(),
            SettingKind::Choice => self.setting.options.get(form.choice(i)).cloned().unwrap_or_default(),
            SettingKind::Number => number_in(form.text(i), &self.setting).unwrap_or_else(|| self.before.clone()),
            SettingKind::Path | SettingKind::Text | SettingKind::Password | SettingKind::Server => form.text(i).to_string(),
        }
    }
}

/// `text` as a number within the setting's bounds; none if it is none.
fn number_in(text: &str, s: &Setting) -> Option<String> {
    let n: f64 = text.trim().parse().ok().filter(|n: &f64| n.is_finite())?;
    Some(n.clamp(s.min.unwrap_or(f64::MIN), s.max.unwrap_or(f64::MAX)).to_string())
}

/// Where the pages are laid out in the form: their left edge and width.
#[derive(Clone, Copy)]
struct Column {
    pub x: i32,
    pub w: i32,
}

impl Column {
    /// A line `height` high at `y`, `indent` in from the left.
    fn at(self, indent: i32, y: i32, height: i32) -> Rect {
        Rect::new(self.x + indent, y, self.w - indent, height)
    }
}

/// What the Plug-ins page says: how a plug-in is turned on.
const HELP: [&str; 3] = [tr_const!("plugins.intro"), tr_const!("plugins.howToTurnOn"), tr_const!("plugins.okKeepsChoice")];

/// How far in a page puts its headings and what is under them.
const HEADING: i32 = 4;
const BODY: i32 = 20;

/// Lines of `text`, broken between words, on `page` at `y`, which moves
/// down past them. Returns the labels.
fn lines(form: &mut Form<Act>, page: usize, (col, indent): (Column, i32), y: &mut i32, text: &str, dim: bool) -> Vec<usize> {
    wrapped(text)
        .into_iter()
        .map(|text| {
            let i = form.add_on(page, col.at(indent, *y, 20), Widget::Label { text, dim });
            *y += 20;
            i
        })
        .collect()
}

impl PluginPages {
    /// Shows the Plug-ins page.
    pub(crate) fn show(&self, form: &mut Form<Act>, pages: usize) {
        form.select_page(pages, self.page);
    }

    /// Adds the Plug-ins page and the pages of the plug-ins to `form` and
    /// to `entries`. Returns them, and how far down the tallest page goes.
    /// Lays the pages out at left edge `x`, `w` wide; how far down they go.
    pub(crate) fn build(form: &mut Form<Act>, entries: &mut Vec<PageEntry>, (x, w): (i32, i32), model: &Model) -> (PluginPages, i32) {
        let col = Column { x, w };
        let page = entries.len();
        entries.push(PageEntry::top(tr!("plugins.plugIns")));
        let mut y = 10;
        for text in HELP {
            lines(form, page, (col, HEADING), &mut y, crate::i18n::tr(text), false);
            y += 10;
        }
        let dir = model.paths.plugins_dir().display().to_string();
        let found = match model.plugins.list.is_empty() {
            true => tr!("plugins.thereAreNoneYetIn", dir),
            false => tr!("plugins.eachIsFolderInDir", dir),
        };
        lines(form, page, (col, HEADING), &mut y, &found, true);
        let mut bottom = y;
        let config = model.config.plugins();
        let own_dir = model.paths.plugins_dir();
        let (mut rows, mut pages) = (Vec::new(), Vec::new());
        for (n, p) in model.plugins.list.iter().enumerate() {
            let name = p.manifest().map_or(&p.folder, |m| &m.name).clone();
            entries.push(PageEntry::under(page, &name));
            let (own, first, mut y) = (entries.len() - 1, form.count(), 10);
            let removable = p.dir.parent() == Some(own_dir.as_path());
            let on_air = p.manifest().is_some_and(|m| model.on_air(&m.id));
            rows.extend(plugin_page(form, (own, col), &mut y, (n, removable, on_air), p, &config));
            bottom = bottom.max(y);
            let id = p.manifest().map(|m| m.id.clone());
            pages.push(PluginPage { page: own, name, dir: p.dir.clone(), id, controls: first..form.count(), removed: false });
        }
        let mut pages = PluginPages { page, rows, pages, col, before: String::new() };
        pages.before = pages.state(form);
        (pages, bottom)
    }

    /// Acts on an event of the plug-in pages. Returns whether it was theirs.
    pub(crate) fn handle(&mut self, ev: Event<Act>, form: &mut Form<Act>, model: &mut Model) -> bool {
        match ev {
            Event::Toggled(Act::Plugin(PluginAct::On(n)), on) => {
                if let Some(row) = self.rows.iter_mut().find(|r| r.plugin == n) {
                    row.on = on;
                    row.grey_out(form);
                }
            }
            Event::Toggled(Act::Plugin(PluginAct::Host(n, host)), on) => {
                if let Some(row) = self.rows.iter_mut().find(|r| r.plugin == n) {
                    row.hosts[host].1 = on;
                }
            }
            Event::Toggled(Act::Plugin(PluginAct::Commands(n)), on) => {
                for row in self.rows.iter_mut().filter(|r| r.plugin == n) {
                    row.show_commands(form, on);
                }
            }
            Event::Picked(Act::Plugin(PluginAct::Tab(n)), k) => {
                for row in self.rows.iter_mut().filter(|r| r.plugin == n) {
                    row.show_tab(form, k);
                }
            }
            Event::Toggled(Act::Plugin(PluginAct::Setting(_)), _) => {}
            Event::Clicked(Act::Plugin(PluginAct::Broadcast(n))) => self.toggle_broadcast(n, form, model),
            Event::Clicked(Act::Plugin(PluginAct::Journal(n))) => {
                if let Some(id) = self.pages.get(n).and_then(|pg| pg.id.as_deref()) {
                    open_journal(model, id);
                }
            }
            Event::Clicked(Act::Plugin(PluginAct::Remove(n))) => {
                if let Some(pg) = self.pages.get(n) {
                    model.request_dialog(DialogKind::Plugin(PluginDialog::Remove {
                        dir: pg.dir.clone(),
                        id: pg.id.clone(),
                        name: pg.name.clone(),
                    }));
                }
            }
            _ => return false,
        }
        true
    }

    /// Puts plug-in `n` on the air or takes it off, and says so on its button.
    fn toggle_broadcast(&self, n: usize, form: &mut Form<Act>, model: &mut Model) {
        let Some(row) = self.rows.iter().find(|r| r.plugin == n) else { return };
        model.toggle_broadcast(&row.id);
        if let Some(i) = row.on_air {
            form.set_label(i, on_air_label(model.on_air(&row.id)));
        }
    }

    /// Puts away the pages of the plug-ins removed since; `pages` is the
    /// list of pages. Returns whether one was.
    pub(crate) fn refresh(&mut self, form: &mut Form<Act>, pages: usize, model: &Model) -> bool {
        let col = self.col;
        let mut any = false;
        for pg in self.pages.iter_mut().filter(|pg| !pg.removed && model.plugins.removed.contains(&pg.dir)) {
            pg.removed = true;
            for i in pg.controls.clone() {
                form.set_hidden(i, true);
            }
            form.add_on(pg.page, col.at(HEADING, 10, 20), Widget::Label { text: tr!("plugins.nameIsRemoved", name = pg.name), dim: false });
            form.set_page_label(pages, pg.page, tr!("plugins.nameRemoved", name = pg.name));
            any = true;
        }
        any
    }

    /// Stores what is ticked and typed. Returns whether the plug-ins
    /// should load anew: something changed, or one stopped or did not
    /// load and OK tries it again.
    pub(crate) fn apply(&self, form: &Form<Act>, model: &mut Model) -> bool {
        let removed = |row: &PluginRow| self.pages.get(row.plugin).is_some_and(|pg| model.plugins.removed.contains(&pg.dir));
        let kept: Vec<&PluginRow> = self.rows.iter().filter(|r| !removed(r)).collect();
        for row in kept {
            row.store(form, model);
        }
        let retry = model.plugins.list.iter().any(|p| match &p.state {
            State::Failed(..) => true,
            State::On(plugin) => plugin.stopped_because().is_some(),
            _ => false,
        });
        retry || self.state(form) != self.before
    }

    /// What is ticked and typed, in a line.
    fn state(&self, form: &Form<Act>) -> String {
        let text = |i: usize| form.text(i).to_string();
        let rows = self.rows.iter().map(|r| {
            let fields: Vec<String> = r.fields.iter().map(|f| f.value(form)).collect();
            format!("{} {:?} {:?} {:?} {:?}", r.on, r.hosts, r.folders.map(text), r.streams.map(text), fields)
        });
        rows.collect::<Vec<_>>().join("\n")
    }
}

/// Lays out the page of plug-in number `n` from `y` down: its name, the
/// tick that turns it on, what it does and may do, what it may reach, its settings, and
/// the commands it runs, put away until asked for. `y` ends below all but
/// those. A plug-in that cannot be read gets its folder and why.
fn plugin_page(
    form: &mut Form<Act>,
    (page, col): (usize, Column),
    y: &mut i32,
    (n, removable, on_air): (usize, bool, bool),
    p: &Installed,
    config: &PluginConfig,
) -> Option<PluginRow> {
    let title = p.manifest().map_or_else(|| p.folder.clone(), |m| format!("{} {}", m.name, m.version));
    let room = if removable { BUTTON.0 + 8 } else { 0 };
    let line = col.at(HEADING, *y, 20);
    form.add_on(page, Rect { w: line.w - room, ..line }, Widget::Label { text: title, dim: false });
    if removable {
        let r = Rect::new(col.x + col.w - BUTTON.0, *y - 2, BUTTON.0, BUTTON.1);
        form.add_on(
            page,
            r,
            Widget::Button { label: tr!("common.remove").into(), action: Act::Plugin(PluginAct::Remove(n)), default: false },
        );
    }
    *y += 26;
    if !removable {
        let text = tr!("plugins.installedAsPackage", folder = p.folder);
        lines(form, page, (col, HEADING), y, &text, true);
        *y += 6;
    }
    let Some(m) = p.manifest() else {
        lines(form, page, (col, HEADING), y, &problem(p).unwrap_or_default(), true);
        return None;
    };
    let on = matches!(p.state, State::On(_) | State::Failed(..));
    form.add_on(
        page,
        col.at(HEADING, *y, 20),
        Widget::Check { label: tr!("plugins.enabled").into(), checked: on, action: Act::Plugin(PluginAct::On(n)) },
    );
    *y += 28;
    lines(form, page, (col, HEADING), y, &m.description, true);
    let grant = m.permissions.grant();
    let allowed = config.grant(&m.id);
    let more = if !allowed.is_empty() && allowed != grant { " (more than you allowed)" } else { "" };
    lines(form, page, (col, HEADING), y, &format!("It {}{more}.", m.permissions.describe()), false);
    lines(form, page, (col, HEADING), y, &problem(p).unwrap_or_default(), true);
    *y += 12;
    let mut row = PluginRow {
        plugin: n,
        id: m.id.clone(),
        grant,
        on,
        hosts: Vec::new(),
        folders: None,
        streams: None,
        whole: None,
        fields: Vec::new(),
        tunables: Vec::new(),
        commands: Vec::new(),
        commands_shown: false,
        tabs: Vec::new(),
        tab: 0,
        on_air: None,
    };
    row.on_air = on_air_button(form, (page, col), y, (n, p), on_air);
    let tabs = m.tabs();
    if tabs.is_empty() {
        permissions(form, (page, col), y, (n, m), config, &mut row);
        let all: Vec<&Setting> = m.settings.iter().collect();
        if !all.is_empty() {
            let heading = Widget::Label { text: tr!("plugins.settings").into(), dim: false };
            row.tunables.push(form.add_on(page, col.at(HEADING, *y, 20), heading));
            *y += 24;
        }
        row.fields = settings_fields(form, (page, col), y, &mut row.tunables, (n, m), &all, config);
        commands(form, (page, col), y, n, m, &mut row);
    } else {
        tabbed(form, (page, col), y, (n, m), &tabs, config, &mut row);
    }
    row.grey_out(form);
    Some(row)
}

/// The button that puts plug-in `n` on the air, if it is a broadcast one
/// and loaded.
fn on_air_button(
    form: &mut Form<Act>,
    (page, col): (usize, Column),
    y: &mut i32,
    (n, p): (usize, &Installed),
    on_air: bool,
) -> Option<usize> {
    let State::On(plugin) = &p.state else { return None };
    if plugin.manifest().kind != Kind::Broadcast {
        return None;
    }
    let r = Rect { w: 200, ..col.at(HEADING, *y, BUTTON.1) };
    let i =
        form.add_on(page, r, Widget::Button { label: on_air_label(on_air), action: Act::Plugin(PluginAct::Broadcast(n)), default: false });
    *y += BUTTON.1 + 12;
    Some(i)
}

/// What the button of a broadcast plug-in does now.
fn on_air_label(on_air: bool) -> String {
    match on_air {
        true => tr!("plugins.stopBroadcasting").into(),
        false => tr!("plugins.startBroadcasting").into(),
    }
}

/// The settings on the plug-in's tabs and its permissions on Access, the
/// last; all start at the same height, under the row of tabs.
fn tabbed(
    form: &mut Form<Act>,
    (page, col): (usize, Column),
    y: &mut i32,
    (n, m): (usize, &Manifest),
    tabs: &[&str],
    config: &PluginConfig,
    row: &mut PluginRow,
) {
    let labels = tabs.iter().map(|t| t.to_string()).chain([tr!("plugins.access").to_string()]).collect();
    form.add_on(page, col.at(HEADING, *y, 24), Widget::Tabs { labels, selected: 0, action: Act::Plugin(PluginAct::Tab(n)) });
    let top = *y + 34;
    let mut bottom = top;
    for &tab in tabs {
        let (first, mut ty) = (form.count(), top);
        let on_tab: Vec<&Setting> = m.settings.iter().filter(|s| s.tab.as_deref() == Some(tab)).collect();
        let fields = settings_fields(form, (page, col), &mut ty, &mut row.tunables, (n, m), &on_tab, config);
        row.fields.extend(fields);
        row.tabs.push((first..form.count()).collect());
        bottom = bottom.max(ty);
    }
    let (first, mut ty) = (form.count(), top);
    permissions(form, (page, col), &mut ty, (n, m), config, row);
    commands(form, (page, col), &mut ty, n, m, row);
    row.tabs.push((first..form.count()).collect());
    *y = bottom.max(ty);
    row.show_tab(form, 0);
}

/// The tick that shows the commands it runs, and those, put away.
fn commands(form: &mut Form<Act>, (page, col): (usize, Column), y: &mut i32, n: usize, m: &Manifest, row: &mut PluginRow) {
    if m.permissions.exec.is_empty() {
        return;
    }
    let check =
        Widget::Check { label: tr!("plugins.showCommandsItRuns").into(), checked: false, action: Act::Plugin(PluginAct::Commands(n)) };
    form.add_on(page, col.at(HEADING, *y, 20), check);
    *y += 22;
    let mut below = *y;
    for command in &m.permissions.exec {
        for text in std::iter::once(command.text()).chain(command.limits()) {
            row.commands.extend(lines(form, page, (col, BODY), &mut below, &text, true));
        }
    }
    for &i in &row.commands {
        form.set_hidden(i, true);
    }
}

/// The controls of `settings`, each by its type, at `y` down.
fn settings_fields(
    form: &mut Form<Act>,
    (page, col): (usize, Column),
    y: &mut i32,
    tunables: &mut Vec<usize>,
    (n, m): (usize, &Manifest),
    settings: &[&Setting],
    config: &PluginConfig,
) -> Vec<Field> {
    let mut fields = Vec::new();
    for &s in settings {
        let before = installed::stored(&m.id, s, config).unwrap_or_else(|| s.default.clone());
        let control = setting_control(form, (page, col), *y, tunables, n, s, &before);
        tunables.push(control);
        fields.push(Field { setting: s.clone(), control, before });
        *y += 28;
    }
    if !settings.is_empty() {
        *y += 8;
    }
    fields
}

/// The control of setting `s` holding `value`: a check box, or a label
/// and a field or drop-down.
fn setting_control(
    form: &mut Form<Act>,
    (page, col): (usize, Column),
    y: i32,
    tunables: &mut Vec<usize>,
    n: usize,
    s: &Setting,
    value: &str,
) -> usize {
    if s.kind == SettingKind::Bool {
        let check = Widget::Check { label: s.label.clone(), checked: value == "true", action: Act::Plugin(PluginAct::Setting(n)) };
        return form.add_on(page, col.at(BODY, y + 2, 20), check);
    }
    tunables.push(form.add_on(page, Rect::new(col.x + BODY, y + 2, 140, 24), Widget::Label { text: s.label.clone(), dim: false }));
    let r = col.at(BODY + 142, y, 24);
    if s.kind == SettingKind::Choice {
        let selected = s.options.iter().position(|o| o == value).unwrap_or(0);
        return form.add_on(page, r, Widget::Choice { options: s.options.clone(), selected });
    }
    let field = form.add_on(page, r, Widget::Input { text: value.to_string(), cursor: value.chars().count() });
    if s.kind == SettingKind::Password {
        form.set_masked(field);
    }
    field
}

/// The block where the user narrows what plug-in number `n` may do: a
/// check box per host, the folders it may read, the servers it may
/// stream to, and its journal. Comes before the plug-in's own settings.
fn permissions(
    form: &mut Form<Act>,
    (page, col): (usize, Column),
    y: &mut i32,
    (n, m): (usize, &Manifest),
    config: &PluginConfig,
    row: &mut PluginRow,
) {
    if m.library.is_some() {
        let checked = config.limit(&m.id, crate::library::WHOLE) == Some("true");
        let check = Widget::Check { label: tr!("plugins.wholeTree").into(), checked, action: Act::Plugin(PluginAct::Setting(n)) };
        let i = form.add_on(page, col.at(HEADING, *y, 20), check);
        row.whole = Some(i);
        row.tunables.push(i);
        *y += 28;
    }
    let asks = &m.permissions;
    if asks.exec.is_empty() && asks.net.is_empty() && asks.files.is_none() && asks.stream.is_empty() {
        return;
    }
    let heading = Widget::Label { text: tr!("plugins.permissions").into(), dim: false };
    row.tunables.push(form.add_on(page, col.at(HEADING, *y, 20), heading));
    *y += 24;
    row.hosts = installed::addresses(m, config);
    for (i, (address, open)) in row.hosts.iter().enumerate() {
        let label = match installed::caution(address) {
            Some(why) => tr!("plugins.connectToAddressWhy", address, why),
            None => tr!("plugins.connectToAddress", address),
        };
        row.tunables.push(form.add_on(
            page,
            col.at(BODY, *y, 20),
            Widget::Check { label, checked: *open, action: Act::Plugin(PluginAct::Host(n, i)) },
        ));
        *y += 22;
    }
    row.folders = asks.files.map(|_| {
        let text = installed::folders_text(m, config, std::env::home_dir().as_deref());
        let field = help_and_field(form, (page, col), y, tr!("plugins.readFoldersHelp"), text);
        lines(form, page, (col, BODY), y, tr!("plugins.hiddenFoldersClosed"), true);
        *y += 2;
        field
    });
    if !asks.stream.is_empty() {
        let text = installed::stream_servers(m, config).join("; ");
        row.streams = Some(help_and_field(form, (page, col), y, tr!("plugins.streamServersHelp"), text));
    }
    row.tunables.extend(row.folders.into_iter().chain(row.streams));
    let r = col.at(BODY, *y, BUTTON.1);
    form.add_on(
        page,
        Rect { w: BUTTON.0, ..r },
        Widget::Button { label: tr!("plugins.journal").into(), action: Act::Plugin(PluginAct::Journal(n)), default: false },
    );
    *y += BUTTON.1 + 12;
}

/// A dim line saying what goes in the field below it, holding `text`.
fn help_and_field(form: &mut Form<Act>, (page, col): (usize, Column), y: &mut i32, help: &str, text: String) -> usize {
    lines(form, page, (col, BODY), y, help, true);
    let cursor = text.chars().count();
    let field = form.add_on(page, col.at(BODY, *y, 24), Widget::Input { text, cursor });
    *y += 28;
    field
}

/// Shows what the plug-in `id` asked for; an empty file if nothing yet.
fn open_journal(model: &mut Model, id: &str) {
    let Some(path) = installed::journal_path(&model.paths.plugins_dirs(), id) else { return };
    let made = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::OpenOptions::new().create(true).append(true).open(&path));
    // The system's text viewer: TextEdit (or the user's choice) through `open -t` on macOS.
    let mut viewer = match () {
        _ if cfg!(windows) => std::process::Command::new("notepad"),
        _ if cfg!(target_os = "macos") => {
            let mut open = std::process::Command::new("open");
            open.arg("-t");
            open
        }
        _ => std::process::Command::new("xdg-open"),
    };
    if let Err(e) = made.and_then(|_| viewer.arg(&path).spawn()) {
        log::warn!("{}: {e}", path.display());
        model.flash(tr!("plugins.cannotOpenJournal", file = path.display()));
    }
}

/// The characters in a line of a plug-in page.
const COLUMNS: usize = 56;

/// A command, description or message in lines that fit the page, broken
/// between words; none for no text.
fn wrapped(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let last = lines.last_mut().expect("starts with one");
        if !last.is_empty() && last.len() + 1 + word.len() > COLUMNS {
            lines.push(word.to_string());
        } else {
            if !last.is_empty() {
                last.push(' ');
            }
            last.push_str(word);
        }
    }
    lines
}

/// Why a plug-in is not working, in words.
fn problem(p: &Installed) -> Option<String> {
    match &p.state {
        State::Broken(e) => Some(tr!("plugins.broken", e)),
        State::Failed(_, e) => Some(tr!("plugins.didNotLoad", e)),
        State::On(plugin) => plugin.stopped_because().map(|why| tr!("plugins.stoppedAfterFailing", why)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::{DialogKind, Request};
    use crate::model::{AddMode, UiReq};
    use crate::panels::tests::{click, press, reach, type_text};
    use crate::panels::{Panel, PanelKind};
    use crate::plugin_windows::frame_size;
    use crate::widgets::Key;
    use std::path::Path;

    /// The Plug-ins page; the pages of the plug-ins follow it.
    fn plugins_page(p: &Panel) -> usize {
        let Panel::Prefs(pr) = p else { panic!("not preferences") };
        pr.plugins.page
    }

    /// A model with plug-in folders holding `manifests`; their modules are
    /// not WebAssembly, so a plug-in that is allowed fails to load.
    fn with_plugins(manifests: &[(&str, &str)], allowed: &[(&str, &str)]) -> Model {
        let mut m = Model::for_tests();
        let root = m.paths.plugins_dir();
        for (id, text) in manifests {
            std::fs::create_dir_all(root.join(id)).unwrap();
            std::fs::write(root.join(id).join("plugin.toml"), text).unwrap();
            std::fs::write(root.join(id).join("plugin.wasm"), b"").unwrap();
        }
        for (id, grant) in allowed {
            m.config.set_plugin_grant(id, grant);
        }
        m.plugins.list = installed::load_all(&m.paths.plugins_dirs(), &m.config.plugins(), &Default::default(), &[]);
        m
    }

    const YT: &str = "id = \"yt\"\nname = \"YT\"\nversion = \"2\"\napi = \"2.0\"\nkind = \"source\"\ndescription = \"Videos.\"\n[source]\nhosts = [\"x.invalid\"]\n[[permissions.exec]]\nid = \"get\"\nprogram = \"yt-dlp\"\nargs = [\"-j\", \"{url}\"]\n[permissions.exec.vars]\nurl = { type = \"url\", hosts = [\"x.invalid\"] }\n[[setting]]\nkey = \"format\"\nlabel = \"Format\"\ntype = \"text\"\ndefault = \"best\"\n";

    fn grant_of(manifest: &str) -> String {
        popamp_plugins::manifest::Manifest::parse(manifest).unwrap().permissions.grant()
    }

    #[test]
    fn a_long_command_is_broken_between_words() {
        let lines = wrapped(&"word ".repeat(30));
        assert!(lines.len() > 1 && lines.iter().all(|l| l.len() <= COLUMNS), "{lines:?}");
        assert_eq!(lines.join(" ").trim_end(), "word ".repeat(30).trim_end());
        assert_eq!(wrapped("short one"), ["short one"]);
        assert!(wrapped("").is_empty());
        assert_eq!(wrapped("an error\n  --> at 1:1"), ["an error --> at 1:1"], "lines of a message run on");
    }

    /// The controls on the Plug-ins page and the plug-ins' own pages.
    fn controls(p: &Panel) -> Vec<usize> {
        let (f, first) = (p.form(), plugins_page(p));
        (0..f.count()).filter(|&i| f.page_of(i).is_some_and(|page| page >= first)).collect()
    }

    fn text_of(w: &Widget<Act>) -> Option<String> {
        match w {
            Widget::Label { text, .. } => Some(text.clone()),
            Widget::Check { label, checked, .. } => Some(format!("[{}] {label}", if *checked { "x" } else { " " })),
            _ => None,
        }
    }

    /// The texts on the plug-in pages, put away or not; a check box as `[x] label`.
    fn labels(p: &Panel) -> Vec<String> {
        controls(p).into_iter().filter_map(|i| text_of(p.form().widget(i))).collect()
    }

    /// The control whose text is `text`, as [`labels`] gives it.
    fn find(p: &Panel, text: &str) -> usize {
        controls(p).into_iter().find(|&i| text_of(p.form().widget(i)).as_deref() == Some(text)).unwrap_or_else(|| panic!("no {text}"))
    }

    /// Clicks the control whose text is `text`, its page shown first.
    fn click_on(p: &mut Panel, m: &mut Model, text: &str) {
        let i = find(p, text);
        let r = reach(p, m, i);
        click(p, m, r);
    }

    fn inputs(p: &Panel) -> Vec<usize> {
        controls(p).into_iter().filter(|&i| matches!(p.form().widget(i), Widget::Input { .. })).collect()
    }

    #[test]
    fn plug_ins_open_in_preferences_at_a_page_that_says_how_to_turn_one_on() {
        let m = with_plugins(&[("yt", YT)], &[]);
        let p = Panel::open(PanelKind::Plugins, &m);
        assert_eq!((p.kind(), p.title()), (PanelKind::Preferences, "Popamp Preferences"));
        let help = controls(&p).into_iter().find(|&i| text_of(p.form().widget(i)).is_some_and(|t| t.starts_with("To turn one on")));
        assert!(help.is_some_and(|i| p.form().visible(i)), "{:?}", labels(&p));
        let empty = labels(&Panel::open(PanelKind::Plugins, &Model::for_tests()));
        let dir = Model::for_tests().paths.plugins_dir();
        let said = empty.join(" ");
        assert!(said.contains("There are none yet in"), "{empty:?}");
        assert!(said.contains(dir.file_name().unwrap().to_str().unwrap()), "names the folder: {empty:?}");
    }

    #[test]
    fn every_plugin_has_a_page_whose_settings_wait_for_enabled() {
        let mut m = with_plugins(&[("yt", YT), ("bad", "id = 1")], &[]);
        let mut p = Panel::open(PanelKind::Plugins, &m);
        let shown = labels(&p);
        assert!(shown.contains(&"YT 2".to_string()) && shown.contains(&"Videos.".to_string()), "{shown:?}");
        assert!(shown.contains(&"It runs yt-dlp with your rights.".to_string()), "{shown:?}");
        assert!(shown.contains(&"bad".to_string()), "a broken one is listed by its folder: {shown:?}");
        assert!(shown.iter().any(|l| l.starts_with("Broken: plugin.toml:")), "{shown:?}");
        let field = inputs(&p)[0];
        let r = reach(&mut p, &mut m, field);
        click(&mut p, &mut m, r);
        type_text(&mut p, &mut m, "!");
        assert_eq!(p.form().text(field), "best", "greyed out while off");
        click_on(&mut p, &mut m, "[ ] Enabled");
        click(&mut p, &mut m, r);
        type_text(&mut p, &mut m, "!");
        assert!(!press(&mut p, &mut m, Key::Enter), "OK closes");
        assert_eq!(m.config.plugins().grant("yt"), grant_of(YT));
        assert_eq!(m.config.plugins().value("yt", "format"), Some("best!"));
    }

    #[test]
    fn the_commands_a_plugin_runs_are_shown_on_request() {
        let mut m = with_plugins(&[("yt", YT)], &[("yt", &grant_of(YT))]);
        let mut p = Panel::open(PanelKind::Plugins, &m);
        let (command, limit) = (find(&p, "yt-dlp -j {url}"), find(&p, "{url} only on x.invalid"));
        reach(&mut p, &mut m, command);
        assert!(!p.form().visible(command) && !p.form().visible(limit), "put away");
        click_on(&mut p, &mut m, "[ ] Show the commands it runs");
        assert!(p.form().visible(command) && p.form().visible(limit), "the user reads the command");
        click_on(&mut p, &mut m, "[x] Show the commands it runs");
        assert!(!p.form().visible(command));
    }

    #[test]
    fn unticking_enabled_greys_the_settings_out_and_ok_turns_it_off() {
        let mut m = with_plugins(&[("yt", YT)], &[("yt", &grant_of(YT))]);
        let mut p = Panel::open(PanelKind::Plugins, &m);
        let field = inputs(&p)[0];
        click_on(&mut p, &mut m, "[x] Enabled");
        let r = reach(&mut p, &mut m, field);
        click(&mut p, &mut m, r);
        type_text(&mut p, &mut m, "!");
        assert_eq!(p.form().text(field), "best");
        assert!(!press(&mut p, &mut m, Key::Enter));
        assert_eq!(m.config.plugins().grant("yt"), "");
    }

    #[test]
    fn a_plugin_without_settings_or_permissions_has_only_its_tick() {
        let plain = "id = \"p\"\nname = \"P\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"dsp\"\n";
        let m = with_plugins(&[("p", plain)], &[("p", "exec=;net=")]);
        let shown = labels(&Panel::open(PanelKind::Plugins, &m));
        assert!(shown.contains(&"[x] Enabled".to_string()), "{shown:?}");
        assert!(!shown.contains(&"Permissions".to_string()) && !shown.contains(&"Settings".to_string()), "{shown:?}");
    }

    const NET: &str = "id = \"n\"\nname = \"N\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"source\"\n[source]\nhosts = [\"x.invalid\"]\n[permissions]\nnet = [\"a.invalid\", \"b.invalid\"]\nfiles = \"read\"\n[[setting]]\nkey = \"own\"\nlabel = \"Own\"\ntype = \"text\"\ndefault = \"d\"\n";

    #[test]
    fn hosts_can_be_unticked_and_folders_chosen_above_the_plugins_own_settings() {
        let mut m = with_plugins(&[("n", NET)], &[]);
        let mut p = Panel::open(PanelKind::Plugins, &m);
        let shown = labels(&p);
        assert!(shown.contains(&"[x] Connect to a.invalid".to_string()), "{shown:?}");
        assert!(shown.contains(&"[x] Connect to b.invalid".to_string()), "{shown:?}");
        let (folders, own) = (inputs(&p)[0], inputs(&p)[1]);
        let f = p.form();
        assert!(f.rect(folders).y < f.rect(own).y, "the permissions come first");
        assert_eq!(f.text(own), "d");
        click_on(&mut p, &mut m, "[x] Connect to b.invalid");
        assert!(labels(&p).contains(&"[x] Connect to b.invalid".to_string()), "greyed out while off");
        click_on(&mut p, &mut m, "[ ] Enabled");
        click_on(&mut p, &mut m, "[x] Connect to b.invalid");
        let field = reach(&mut p, &mut m, folders);
        click(&mut p, &mut m, field);
        type_text(&mut p, &mut m, ";/mnt");
        assert!(!press(&mut p, &mut m, Key::Enter));
        let config = m.config.plugins();
        assert_eq!(config.limit("n", installed::HOSTS_OFF), Some("b.invalid"));
        assert!(config.limit("n", installed::FOLDERS).unwrap().ends_with(";/mnt"));
        assert_eq!(config.value("n", "folders"), None, "not one of its settings");
        let again = Panel::open(PanelKind::Plugins, &m);
        assert!(labels(&again).contains(&"[ ] Connect to b.invalid".to_string()), "kept: {:?}", labels(&again));
    }

    #[test]
    fn an_unusual_port_or_a_local_address_stays_off_until_ticked() {
        let text = NET.replace("\"b.invalid\"", "\"b.invalid:8000\", \"localhost:8000\"");
        let mut m = with_plugins(&[("n", &text)], &[]);
        let mut p = Panel::open(PanelKind::Plugins, &m);
        let shown = labels(&p);
        assert!(shown.contains(&"[x] Connect to a.invalid".to_string()), "{shown:?}");
        assert!(shown.contains(&"[ ] Connect to b.invalid:8000 (unusual port)".to_string()), "{shown:?}");
        assert!(shown.contains(&"[ ] Connect to localhost:8000 (this computer or your network)".to_string()), "{shown:?}");
        click_on(&mut p, &mut m, "[ ] Enabled");
        click_on(&mut p, &mut m, "[ ] Connect to localhost:8000 (this computer or your network)");
        assert!(!press(&mut p, &mut m, Key::Enter));
        let config = m.config.plugins();
        assert_eq!(config.limit("n", installed::HOSTS_ON), Some("localhost:8000"));
        assert_eq!(config.limit("n", installed::HOSTS_OFF), Some(""));
        let again = labels(&Panel::open(PanelKind::Plugins, &m));
        assert!(again.contains(&"[x] Connect to localhost:8000 (this computer or your network)".to_string()), "{again:?}");
        assert!(again.contains(&"[ ] Connect to b.invalid:8000 (unusual port)".to_string()), "{again:?}");
    }

    #[test]
    fn a_plugin_asking_for_more_than_allowed_says_so_and_cancel_changes_nothing() {
        let mut m = with_plugins(&[("yt", YT)], &[("yt", "exec=;net=")]);
        let mut p = Panel::open(PanelKind::Plugins, &m);
        let shown = labels(&p);
        assert!(shown.contains(&"[ ] Enabled".to_string()), "{shown:?}");
        assert!(shown.contains(&"It runs yt-dlp with your rights (more than you allowed).".to_string()), "{shown:?}");
        assert!(!press(&mut p, &mut m, Key::Escape));
        assert_eq!(m.config.plugins().grant("yt"), "exec=;net=");
    }

    #[test]
    fn an_allowed_plugin_that_did_not_load_is_shown_ticked_with_the_reason() {
        let m = with_plugins(&[("yt", YT)], &[("yt", &grant_of(YT))]);
        let shown = labels(&Panel::open(PanelKind::Plugins, &m));
        assert!(shown.contains(&"[x] Enabled".to_string()), "{shown:?}");
        assert!(shown.iter().any(|l| l.starts_with("Did not load: cannot compile")), "{shown:?}");
    }

    #[test]
    fn on_a_low_screen_a_plugin_page_scrolls_above_the_buttons() {
        let mut m = with_plugins(&[("yt", YT)], &[("yt", &grant_of(YT))]);
        let mut p = Panel::open(PanelKind::Plugins, &m);
        p.form_mut().limit_height(260);
        assert_eq!(p.form().h, 260);
        let (limit, show) = (find(&p, "{url} only on x.invalid"), find(&p, "[ ] Show the commands it runs"));
        reach(&mut p, &mut m, limit);
        assert!(p.form().screen_rect(show).y > p.form().h, "below the window");
        p.form_mut().wheel(300, 100, -1000);
        let r = p.form().screen_rect(show);
        click(&mut p, &mut m, r);
        assert!(p.form().visible(limit));
        p.form_mut().wheel(300, 100, 1000);
        let f = p.form();
        let ok = (0..f.count()).find(|&i| matches!(f.widget(i), Widget::Button { action: Act::Ok, .. })).unwrap();
        let ok = f.screen_rect(ok);
        assert!(ok.y + ok.h <= f.h, "OK is in the window: {ok:?}");
        assert!(f.screen_rect(limit).y > ok.y, "the last line is below");
        p.form_mut().wheel(300, 100, -1000);
        let r = p.form().screen_rect(limit);
        assert!(r.y + r.h < ok.y, "scrolled into view: {r:?}");
    }

    const TYPED: &str = "id = \"t\"\nname = \"T\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"dsp\"\n\
        [[setting]]\nkey = \"password\"\nlabel = \"Password\"\ntype = \"password\"\n\
        [[setting]]\nkey = \"format\"\nlabel = \"Format\"\ntype = \"choice\"\noptions = [\"mp3\", \"opus\"]\ndefault = \"mp3\"\n\
        [[setting]]\nkey = \"bitrate\"\nlabel = \"Bitrate\"\ntype = \"number\"\nmin = 32\nmax = 320\ndefault = \"128\"\n\
        [[setting]]\nkey = \"public\"\nlabel = \"Listed\"\ntype = \"bool\"\ndefault = \"false\"\n";

    fn choices(p: &Panel) -> Vec<usize> {
        controls(p).into_iter().filter(|&i| matches!(p.form().widget(i), Widget::Choice { .. })).collect()
    }

    /// Clicks into field `i` and types `text` at its end.
    fn type_into(p: &mut Panel, m: &mut Model, i: usize, text: &str) {
        let r = reach(p, m, i);
        click(p, m, r);
        type_text(p, m, text);
    }

    #[test]
    fn each_type_of_setting_has_its_own_control_and_a_password_the_keyring() {
        let mut m = with_plugins(&[("t", TYPED)], &[("t", "exec=;net=")]);
        m.config.use_keyring(popamp_core::keyring::Keyring::in_memory());
        let mut p = Panel::open(PanelKind::Plugins, &m);
        let [password, bitrate] = inputs(&p)[..] else { panic!("two fields: {:?}", labels(&p)) };
        assert!(p.form().masked(password) && !p.form().masked(bitrate));
        assert_eq!(p.form().text(bitrate), "128");
        let format = choices(&p)[0];
        assert!(matches!(p.form().widget(format), Widget::Choice { options, selected: 0 } if options == &["mp3", "opus"]));
        type_into(&mut p, &mut m, password, "hackme");
        type_into(&mut p, &mut m, bitrate, "0");
        p.form_mut().set_choice(format, 1);
        click_on(&mut p, &mut m, "[ ] Listed");
        assert!(!press(&mut p, &mut m, Key::Enter));
        let c = m.config.plugins();
        assert_eq!((c.secret("t", "password").as_deref(), c.value("t", "password")), (Some("hackme"), None));
        assert_eq!(c.value("t", "bitrate"), Some("320"), "1280 is above its max");
        assert_eq!((c.value("t", "format"), c.value("t", "public")), (Some("opus"), Some("true")));
        let again = Panel::open(PanelKind::Plugins, &m);
        assert_eq!(again.form().text(inputs(&again)[0]), "hackme");
        assert_eq!(again.form().choice(choices(&again)[0]), 1);
        assert!(labels(&again).contains(&"[x] Listed".to_string()));
    }

    #[test]
    fn a_number_that_is_not_one_keeps_what_was_there() {
        let mut m = with_plugins(&[("t", TYPED)], &[("t", "exec=;net=")]);
        let mut p = Panel::open(PanelKind::Plugins, &m);
        let bitrate = inputs(&p)[1];
        type_into(&mut p, &mut m, bitrate, "k");
        assert!(!press(&mut p, &mut m, Key::Enter));
        assert_eq!(m.config.plugins().value("t", "bitrate"), Some("128"));
    }

    const TABBED: &str = "id = \"r\"\nname = \"R\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"broadcast\"\n\
        [permissions]\nnet = [\"a.invalid\"]\n\
        [[setting]]\nkey = \"server\"\nlabel = \"Server\"\ntype = \"text\"\ntab = \"Server\"\n\
        [[setting]]\nkey = \"bitrate\"\nlabel = \"Bitrate\"\ntype = \"number\"\nmin = 32\nmax = 320\ndefault = \"128\"\ntab = \"Sound\"\n";

    /// Picks tab `k` of the tabs widget `i`.
    fn pick_tab(p: &mut Panel, m: &mut Model, i: usize, k: i32) {
        let r = reach(p, m, i);
        let n = match p.form().widget(i) {
            Widget::Tabs { labels, .. } => labels.len() as i32,
            other => panic!("{other:?}"),
        };
        click(p, m, Rect { x: r.x + r.w * (2 * k + 1) / (2 * n) - 2, w: 4, ..r });
    }

    #[test]
    fn settings_on_tabs_show_one_tab_at_a_time_and_access_comes_last() {
        let mut m = with_plugins(&[("r", TABBED)], &[]);
        let mut p = Panel::open(PanelKind::Plugins, &m);
        let tabs = controls(&p).into_iter().find(|&i| matches!(p.form().widget(i), Widget::Tabs { .. })).expect("tabs");
        let Widget::Tabs { labels: names, .. } = p.form().widget(tabs).clone() else { unreachable!() };
        assert_eq!(names, ["Server", "Sound", "Access"]);
        let [server, bitrate] = inputs(&p)[..] else { panic!("{:?}", labels(&p)) };
        let host = find(&p, "[x] Connect to a.invalid");
        reach(&mut p, &mut m, tabs);
        let shown = |p: &Panel| [server, bitrate, host].map(|i| p.form().visible(i));
        assert_eq!(shown(&p), [true, false, false]);
        pick_tab(&mut p, &mut m, tabs, 1);
        assert_eq!(shown(&p), [false, true, false]);
        pick_tab(&mut p, &mut m, tabs, 2);
        assert_eq!(shown(&p), [false, false, true]);
        let (f, enabled) = (p.form(), find(&p, "[ ] Enabled"));
        assert!(f.visible(enabled) && f.rect(enabled).y < f.rect(tabs).y, "the tick is above the tabs");
    }

    #[test]
    fn the_servers_a_station_may_send_to_are_entered_on_access() {
        let text = TABBED.replace("net = [\"a.invalid\"]", "net = [\"a.invalid\"]\nstream = [\"*\"]");
        let mut m = with_plugins(&[("r", &text)], &[]);
        let mut p = Panel::open(PanelKind::Plugins, &m);
        assert!(labels(&p).iter().any(|l| l.starts_with("Servers it may send to")), "{:?}", labels(&p));
        let [_, _, servers] = inputs(&p)[..] else { panic!("{:?}", labels(&p)) };
        assert_eq!(p.form().text(servers), "", "none until the user enters one");
        click_on(&mut p, &mut m, "[ ] Enabled");
        let tabs = controls(&p).into_iter().find(|&i| matches!(p.form().widget(i), Widget::Tabs { .. })).unwrap();
        assert!(!p.form().visible(servers), "on Access, not the first tab");
        pick_tab(&mut p, &mut m, tabs, 2);
        type_into(&mut p, &mut m, servers, "radio.example:8000");
        assert!(!press(&mut p, &mut m, Key::Enter));
        assert_eq!(m.config.plugins().limit("r", installed::STREAMS), Some("radio.example:8000"));
        let again = Panel::open(PanelKind::Plugins, &m);
        assert_eq!(again.form().text(inputs(&again)[2]), "radio.example:8000");
    }

    /// The question Remove asked, answered yes.
    fn answer_yes(m: &mut Model) {
        let Some(UiReq::Dialog(kind, Request::Question { text, .. })) = m.ui.pop() else { panic!("no question") };
        assert!(text.starts_with("Remove the plug-in YT?"), "{text}");
        m.on_dialog(crate::dialogs::DialogResult { kind, values: vec!["yes".into()] });
    }

    #[test]
    fn remove_deletes_the_plugins_folder_after_asking_and_takes_its_permission_back() {
        let mut m = with_plugins(&[("yt", YT)], &[("yt", &grant_of(YT))]);
        let dir = m.paths.plugins_dir().join("yt");
        let loads = m.plugins.loads;
        let mut p = Panel::open(PanelKind::Plugins, &m);
        let remove =
            controls(&p).into_iter().find(|&i| matches!(p.form().widget(i), Widget::Button { label, .. } if label == "Remove")).unwrap();
        let r = reach(&mut p, &mut m, remove);
        p.form_mut().mouse_down(r.x + 2, r.y + 2, false);
        let ev = p.form_mut().mouse_up(r.x + 2, r.y + 2);
        assert!(p.handle(ev, &mut m));
        assert!(dir.exists(), "not before the answer");
        answer_yes(&mut m);
        assert!(!dir.exists());
        assert_eq!(m.config.plugins().grant("yt"), "", "a new copy asks again");
        assert_eq!(m.plugins.loads, loads + 1, "the plug-ins load anew");
        assert!(p.refresh(&m), "the page says so");
        assert!(p.form().visible(find(&p, "YT is removed.")));
        assert!(!p.form().visible(find(&p, "[x] Enabled")), "nothing left to set");
        assert!(!press(&mut p, &mut m, Key::Enter));
        assert_eq!(m.config.plugins().grant("yt"), "", "OK does not allow it again");
    }

    /// Removes YT, answering the second question, about its settings.
    fn remove_yt(forget: bool) -> Model {
        let mut m = with_plugins(&[("yt", YT)], &[("yt", &grant_of(YT))]);
        m.config.set_plugin_value("yt", "format", "worst");
        m.config.save().unwrap();
        m.request_dialog(DialogKind::Plugin(PluginDialog::Remove {
            dir: m.paths.plugins_dir().join("yt"),
            id: Some("yt".into()),
            name: "YT".into(),
        }));
        answer_yes(&mut m);
        let Some(UiReq::Dialog(kind, Request::Question { text, default_no, .. })) = m.ui.pop() else { panic!("no second question") };
        assert!(text.starts_with("Also delete the settings of YT?") && default_no, "{text}");
        m.on_dialog(crate::dialogs::DialogResult { kind, values: if forget { vec!["yes".into()] } else { vec![] } });
        m
    }

    #[test]
    fn a_removed_plugins_settings_go_only_when_the_user_says_so() {
        let m = remove_yt(false);
        assert_eq!(m.config.plugins().value("yt", "format"), Some("worst"), "kept for a new copy");
        let m = remove_yt(true);
        assert_eq!(m.config.plugins().value("yt", "format"), None);
        assert!(!m.paths.config_dir.join("plugin-settings").join("yt").exists());
    }

    #[test]
    fn a_folder_outside_the_users_plugins_folder_is_never_removed() {
        let mut m = with_plugins(&[], &[]);
        let elsewhere = m.paths.plugins_dir().parent().unwrap().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        m.remove_plugin(&elsewhere, None, "");
        assert!(elsewhere.exists());
        std::fs::create_dir_all(m.paths.plugins_dir()).unwrap();
        m.remove_plugin(&m.paths.plugins_dir(), None, "");
        assert!(m.paths.plugins_dir().exists(), "nor the plug-ins folder itself");
    }

    #[test]
    fn ok_loads_the_plugins_again_only_when_something_changed() {
        let plain = "id = \"p\"\nname = \"P\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"dsp\"\n";
        let mut m = with_plugins(&[("p", plain)], &[]);
        let loads = m.plugins.loads;
        let mut p = Panel::open(PanelKind::Plugins, &m);
        assert!(!press(&mut p, &mut m, Key::Enter));
        assert_eq!(m.plugins.loads, loads, "nothing changed");
        let mut p = Panel::open(PanelKind::Plugins, &m);
        click_on(&mut p, &mut m, "[ ] Enabled");
        assert!(!press(&mut p, &mut m, Key::Enter));
        assert_eq!(m.plugins.loads, loads + 1);
    }

    /// A model with the broadcast side of the test plug-in, allowed and loaded.
    fn with_station(mode: &str) -> Model {
        let mut m = Model::for_tests();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-plugins/tests/fixtures");
        let dir = m.paths.plugins_dir().join("test-broadcast");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(fixtures.join("test-broadcast/plugin.toml"), dir.join("plugin.toml")).unwrap();
        std::fs::copy(fixtures.join("test/plugin.wasm"), dir.join("plugin.wasm")).unwrap();
        m.config.set_plugin_grant("test-broadcast", "exec=;net=");
        m.config.set_plugin_value("test-broadcast", "mode", mode);
        let list = installed::load_all(&m.paths.plugins_dirs(), &m.config.plugins(), &m.source_context(), &[]);
        m.on_plugins(m.plugins.loads, list, Vec::new());
        m
    }

    #[test]
    fn a_broadcast_plugin_goes_on_the_air_from_its_page_and_off_again() {
        let mut m = with_station("");
        let mut p = Panel::open(PanelKind::Plugins, &m);
        let button = |p: &Panel, label: &str| {
            controls(p).into_iter().find(|&i| matches!(p.form().widget(i), Widget::Button { label: l, .. } if l == label))
        };
        let start = button(&p, "Start broadcasting").expect("a button to start");
        let r = reach(&mut p, &mut m, start);
        let press_button = |p: &mut Panel, m: &mut Model| {
            p.form_mut().mouse_down(r.x + 2, r.y + 2, false);
            let ev = p.form_mut().mouse_up(r.x + 2, r.y + 2);
            assert!(p.handle(ev, m));
        };
        press_button(&mut p, &mut m);
        assert!(m.on_air("test-broadcast"));
        assert!(button(&p, "Stop broadcasting").is_some(), "the button says what it does now");
        press_button(&mut p, &mut m);
        assert!(!m.on_air("test-broadcast"));
        assert!(button(&p, "Start broadcasting").is_some());
    }

    #[test]
    fn a_station_that_goes_off_by_itself_says_why_and_an_old_one_is_not_heard() {
        let mut m = with_station("");
        m.toggle_broadcast("test-broadcast");
        let first = m.plugins.stations;
        m.toggle_broadcast("test-broadcast");
        m.toggle_broadcast("test-broadcast");
        m.on_broadcast_ended(first, None);
        assert!(m.on_air("test-broadcast"), "the end of an earlier station");
        m.on_broadcast_ended(m.plugins.stations, Some("no server".into()));
        assert!(!m.on_air("test-broadcast"));
        assert_eq!(m.transient.as_ref().map(|t| t.0.as_str()), Some("Broadcasting stopped: no server"));
    }

    #[test]
    fn a_plugin_that_stops_while_playing_says_why() {
        let mut m = Model::for_tests();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-plugins/tests/fixtures");
        let dir = m.paths.plugins_dir().join("test-dsp");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(fixtures.join("test-dsp/plugin.toml"), dir.join("plugin.toml")).unwrap();
        std::fs::copy(fixtures.join("test/plugin.wasm"), dir.join("plugin.wasm")).unwrap();
        m.config.set_plugin_grant("test-dsp", "exec=;net=");
        m.config.set_plugin_value("test-dsp", "mode", "short");
        let list = installed::load_all(&m.paths.plugins_dirs(), &m.config.plugins(), &m.source_context(), &[]);
        let mut fx = installed::effects(&list);
        m.on_plugins(m.plugins.loads, list, Vec::new());
        fx[0].reset(8_000);
        for _ in 0..popamp_plugins::host::FAILURES_TO_STOP {
            fx[0].process(&mut vec![0.0; 8192]);
        }
        let shown = labels(&Panel::open(PanelKind::Plugins, &m));
        let why = "Stopped after failing: a block of 32768 bytes came back as 4. OK starts it again.";
        assert!(shown.join(" ").contains(why), "wrapped: {shown:?}");
        m.on_plugin_stopped("test-dsp", "a block came back short");
        let flashed = m.transient.as_ref().map(|t| t.0.as_str());
        assert_eq!(flashed, Some("PLUG-IN TEST DSP STOPPED: a block came back short"));
    }

    #[test]
    fn an_allowed_plugin_takes_its_links_before_the_built_in_sources() {
        let mut m = Model::for_tests();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-plugins/tests/fixtures/test");
        let dir = m.paths.plugins_dir().join("test");
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["plugin.toml", "plugin.wasm"] {
            std::fs::copy(fixture.join(f), dir.join(f)).unwrap();
        }
        let load = |m: &Model| installed::load_all(&m.paths.plugins_dirs(), &m.config.plugins(), &m.source_context(), &[]);
        let list = load(&m);
        m.on_plugins(m.plugins.loads, list, Vec::new());
        assert_eq!(m.sources.of("https://test.invalid/list").id(), "http", "not allowed yet");
        m.config.set_plugin_grant("test", &grant_of(&std::fs::read_to_string(dir.join("plugin.toml")).unwrap()));
        let list = load(&m);
        m.on_plugins(m.plugins.loads, list, Vec::new());
        assert_eq!(m.sources.of("https://test.invalid/list").id(), "test");
        m.add_now(vec!["https://test.invalid/list".into()], AddMode::Append);
        let got: Vec<_> = m.playlist.entries().iter().map(|e| (e.location.clone(), e.file_title.clone())).collect();
        assert_eq!(got[1], ("https://test.invalid/list/2".to_string(), Some("Track 2".to_string())));
        m.on_plugins(m.plugins.loads - 1, Vec::new(), Vec::new());
        assert_eq!(m.plugins.list.len(), 1, "an older answer is dropped");
    }

    #[test]
    fn an_allowed_decoder_plays_its_files_and_offers_them_to_open() {
        let mut m = Model::for_tests();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-plugins/tests/fixtures");
        let dir = m.paths.plugins_dir().join("test-decoder");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(fixtures.join("test-decoder/plugin.toml"), dir.join("plugin.toml")).unwrap();
        std::fs::copy(fixtures.join("test/plugin.wasm"), dir.join("plugin.wasm")).unwrap();
        m.config.set_plugin_grant("test-decoder", &grant_of(&std::fs::read_to_string(dir.join("plugin.toml")).unwrap()));
        let list = installed::load_all(&m.paths.plugins_dirs(), &m.config.plugins(), &m.source_context(), &[]);
        m.on_plugins(m.plugins.loads, list, Vec::new());
        let song = m.paths.plugins_dir().join("song.ptest");
        let mut bytes = 8_000u32.to_le_bytes().to_vec();
        bytes.extend([0u8; 4 * 8_000]);
        std::fs::write(&song, bytes).unwrap();
        m.add_now(vec![song.to_string_lossy().into_owned()], AddMode::Append);
        let entry = &m.playlist.entries()[0];
        let title = entry.meta.as_ref().and_then(|m| m.title.clone());
        assert_eq!((title.as_deref(), entry.length_ms), (Some("A .ptest file"), Some(1_000)));
        m.request_dialog(DialogKind::OpenFiles { play: false });
        let Some(UiReq::Dialog(_, Request::Files { filter, .. })) = m.ui.pop() else { panic!() };
        assert!(filter.contains(&"*.ptest".to_string()), "{filter:?}");
        m.on_plugins(m.plugins.loads, Vec::new(), Vec::new());
        assert!(!m.source_context().decoders.plays("song.ptest"), "a decoder turned off takes its formats along");
    }

    /// A model with the panel side of the test plug-in, allowed and
    /// loaded, and the events its threads send.
    fn with_panel() -> (Model, std::sync::mpsc::Receiver<AppEvent>) {
        with_panel_of(|manifest| manifest)
    }

    /// The test panel, its manifest changed by `edit`.
    fn with_panel_of(edit: fn(String) -> String) -> (Model, std::sync::mpsc::Receiver<AppEvent>) {
        let mut m = crate::panels::tests::songs(&["Alpha", "Beta"]);
        let (tx, rx) = std::sync::mpsc::channel();
        m.events = crate::model::Events::Test(tx);
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-plugins/tests/fixtures");
        let dir = m.paths.plugins_dir().join("test-panel");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(fixtures.join("test-panel/panel.toml"), dir.join("panel.toml")).unwrap();
        std::fs::write(dir.join("plugin.toml"), edit(std::fs::read_to_string(fixtures.join("test-panel/plugin.toml")).unwrap())).unwrap();
        std::fs::copy(fixtures.join("test/plugin.wasm"), dir.join("plugin.wasm")).unwrap();
        m.config.set_plugin_grant("test-panel", &grant_of(&std::fs::read_to_string(dir.join("plugin.toml")).unwrap()));
        let list = installed::load_all(&m.paths.plugins_dirs(), &m.config.plugins(), &m.source_context(), &[]);
        m.on_plugins(m.plugins.loads, list, Vec::new());
        (m, rx)
    }

    /// Hands the model what the panel published until `word` says
    /// something, and returns that.
    fn shown(m: &mut Model, rx: &std::sync::mpsc::Receiver<AppEvent>, word: &str) -> String {
        loop {
            match rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the panel published nothing") {
                AppEvent::Plugin(PluginEvent::Published(n, id, words)) => m.on_published(n, id, words),
                _ => continue,
            }
            if let Some(text) = m.plugins.words.get("test-panel").and_then(|w| w.texts.get(word)) {
                return text.clone();
            }
        }
    }

    fn start(m: &mut Model, n: usize, title: &str) {
        let id = m.playlist.entries()[n].id;
        let meta = popamp_core::meta::TrackMeta { title: Some(title.into()), ..Default::default() };
        m.on_engine(popamp_audio::engine::EngineEvent::Started { id, info: Default::default(), meta, stream: None });
    }

    #[test]
    fn a_panel_plugin_hears_the_track_by_its_tags_and_not_its_name() {
        let (mut m, rx) = with_panel();
        assert_eq!(shown(&mut m, &rx, "loaded"), "0");
        start(&mut m, 1, "Beta");
        assert_eq!(shown(&mut m, &rx, "title"), "Beta #1 at none", "no files permission, no location");
        m.tell_panels_state(PlayState::Paused);
        m.tell_panels_state(PlayState::Paused);
        assert_eq!(shown(&mut m, &rx, "state"), "Paused");
    }

    #[test]
    fn a_panel_loaded_anew_forgets_its_words_and_hears_what_plays() {
        let (mut m, rx) = with_panel();
        start(&mut m, 0, "Alpha");
        assert_eq!(shown(&mut m, &rx, "title"), "Alpha #1 at none");
        let list = installed::load_all(&m.paths.plugins_dirs(), &m.config.plugins(), &m.source_context(), &[]);
        m.load_plugins();
        m.on_plugins(m.plugins.loads, list, Vec::new());
        assert!(m.plugins.words.is_empty());
        assert_eq!(shown(&mut m, &rx, "title"), "Alpha #1 at none", "a fresh plug-in, told on load");
    }

    #[test]
    fn a_panel_opens_from_the_menu_in_a_frame_that_holds_it() {
        let (mut m, _rx) = with_panel();
        let items = m.plugin_window_items();
        assert_eq!(items.iter().filter(|i| i.label == "Test").count(), 1, "the panel's title");
        m.toggle_plugin_window("test-panel");
        let w = m.plugin_window(0).expect("open in window 0");
        let def = m.window_def(popamp_skin::layout::WindowKey::Plugin).unwrap().clone();
        assert_eq!(w.size, frame_size(&def, (200, 100)));
        let content = def.normal.elements.iter().find(|e| matches!(e.kind, popamp_skin::layout::Kind::Content)).unwrap();
        let r = content.at.resolve(w.size.0, w.size.1);
        assert!(r.w >= 200 && r.h >= 100, "the panel fits: {r:?}");
        assert!(crate::bind::shown(&m, crate::win_slot::WinSlot::plugin(0)));
        assert_eq!(crate::bind::title(&m, crate::win_slot::WinSlot::plugin(0)), "Test");
    }

    #[test]
    fn a_panel_without_a_frame_is_its_window_whole_and_closes_by_its_own_button() {
        use crate::win_slot::WinSlot;
        let (mut m, _rx) = with_panel_of(|t| t.replace("title = \"Test\"", "title = \"Test\"\nframe = false"));
        m.toggle_plugin_window("test-panel");
        let slot = WinSlot::plugin(0);
        assert_eq!(crate::bind::window_size(&m, slot), (200, 100), "the panel's size, no frame around it");
        let (w, h) = (200, 100);
        let mut b = popamp_skin::Bitmap::new(w, h, 0);
        let win = crate::skinwin::SkinWin::new(slot);
        let mut fonts = crate::font::Fonts::for_skin(m.skin_of(popamp_skin::layout::WindowKey::Plugin));
        win.draw(&m, &mut fonts, &mut crate::canvas::Canvas::new(&mut b, crate::scale::Scale::ONE), true);
        let bg = m.skin_of(popamp_skin::layout::WindowKey::Plugin).pl.normal_bg & 0xffffff;
        // The top right one is the panel's button.
        let corners = [(0, 0), (0, h - 1), (w - 1, h - 1)];
        assert!(corners.iter().all(|&(x, y)| b.px[(y * w + x) as usize] & 0xffffff == bg), "the panel to its very corners");
        crate::skinwin::run(slot, &mut m, popamp_core::Command::CloseWindow);
        assert!(m.plugin_window(0).is_none() && !m.quit, "`close-window` on its button closes it");
    }

    #[test]
    fn a_new_window_opens_against_the_main_window_s_right_edge_at_any_size() {
        use crate::win_slot::WinSlot;
        let (mut m, _rx) = with_panel();
        {
            let s = m.settings_mut();
            (s.dsize, s.zoom, s.wx, s.wy) = (true, 150, 100, 50);
        }
        let main = crate::bind::scale(&m, WinSlot::Main).px(crate::bind::window_size(&m, WinSlot::Main).0);
        assert!(main > 275, "the main window is larger on the screen than in the skin");
        m.toggle_plugin_window("test-panel");
        assert_eq!(m.plugin_window(0).unwrap().pos, (100 + main, 50));
    }

    #[test]
    fn a_closed_window_opens_again_where_it_was_and_after_a_restart() {
        let (mut m, _rx) = with_panel();
        m.toggle_plugin_window("test-panel");
        crate::bind::set_position(&mut m, crate::win_slot::WinSlot::plugin(0), (500, 300));
        // Its frame's close button.
        crate::skinwin::run(crate::win_slot::WinSlot::plugin(0), &mut m, popamp_core::Command::CloseWindow);
        assert!(!m.quit, "the player goes on");
        assert!(m.plugin_window(0).is_none() && !crate::bind::shown(&m, crate::win_slot::WinSlot::plugin(0)));
        m.toggle_plugin_window("test-panel");
        assert_eq!(m.plugin_window(0).unwrap().pos, (500, 300));
        // The plug-ins loaded anew, as on the next start.
        m.plugins.windows.clear();
        let list = installed::load_all(&m.paths.plugins_dirs(), &m.config.plugins(), &m.source_context(), &[]);
        m.on_plugins(m.plugins.loads, list, Vec::new());
        assert_eq!(m.plugin_window(0).map(|w| w.pos), Some((500, 300)), "open when the player last ran");
        m.on_plugins(m.plugins.loads, Vec::new(), Vec::new());
        assert!(m.plugin_window(0).is_none(), "its plug-in turned off");
    }

    /// The test panel and the test visualizer, both on.
    #[cfg(feature = "visualizers")]
    fn with_visual() -> Model {
        let (mut m, _rx) = with_panel();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/popamp-plugins/tests/fixtures");
        let dir = m.paths.plugins_dir().join("test-visual");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(fixtures.join("test-visual/plugin.toml"), dir.join("plugin.toml")).unwrap();
        std::fs::copy(fixtures.join("test/plugin.wasm"), dir.join("plugin.wasm")).unwrap();
        m.config.set_plugin_grant("test-visual", &grant_of(&std::fs::read_to_string(dir.join("plugin.toml")).unwrap()));
        let list = installed::load_all(&m.paths.plugins_dirs(), &m.config.plugins(), &m.source_context(), &[]);
        m.on_plugins(m.plugins.loads, list, Vec::new());
        m
    }

    #[cfg(feature = "visualizers")]
    #[test]
    fn a_visualizer_opens_in_a_resizable_frame_beside_the_panels() {
        use crate::visualizer::VisualId;
        use crate::win_slot::WinSlot;
        let mut m = with_visual();
        m.toggle_plugin_window("test-panel");
        m.open_visualizer(VisualId("test-visual".into()));
        assert_eq!(m.scene_window(), Some((1, "test-visual")), "the panel keeps window 0");
        let slot = WinSlot::plugin(1);
        assert!(crate::bind::shown(&m, slot));
        assert_eq!(crate::bind::title(&m, slot), "Test Visual");
        let def = m.window_def(popamp_skin::layout::WindowKey::Plugin).unwrap().clone();
        let size = frame_size(&def, (400, 225));
        assert_eq!(m.plugin_window(1).unwrap().size, size, "the skin's frame around a 16:9 scene");
        assert!(m.plugin_window_def(1).is_none(), "in the skin's frame");
        assert!(m.set_plugin_window_size(1, (size.0 + 50, size.1 + 50)), "a scene resizes");
        let ticked: Vec<_> = m.visualizer_items().into_iter().filter(|i| i.checked).map(|i| i.label).collect();
        assert_eq!(ticked, ["Test Visual"]);
        m.open_visualizer(VisualId("test-visual".into()));
        assert_eq!(m.plugins.windows.iter().flatten().count(), 2, "opened again, still one");
        crate::skinwin::run(slot, &mut m, popamp_core::Command::CloseWindow);
        assert!(m.scene_window().is_none() && m.plugin_window(0).is_some() && !m.quit, "its frame's close button closes it alone");
        m.open_visualizer(VisualId("test-visual".into()));
        assert_eq!(m.plugin_window(1).unwrap().size, (size.0 + 50, size.1 + 50), "at its last size");
    }

    #[cfg(feature = "visualizers")]
    #[test]
    fn a_visualizer_s_window_stays_while_its_plug_in_is_on() {
        let mut m = with_visual();
        m.open_visualizer(crate::visualizer::VisualId("test-visual".into()));
        let list = installed::load_all(&m.paths.plugins_dirs(), &m.config.plugins(), &m.source_context(), &[]);
        m.on_plugins(m.plugins.loads, list, Vec::new());
        assert_eq!(m.scene_window(), Some((0, "test-visual")), "the plug-ins loaded anew");
        m.on_plugins(m.plugins.loads, Vec::new(), Vec::new());
        assert!(m.scene_window().is_none(), "its plug-in turned off");
    }

    #[test]
    fn a_frame_grows_around_its_panel_in_the_frames_steps() {
        let toml = "[meta]\nname = \"t\"\nformat_version = 1\n\n[[window]]\nkey = \"plugin\"\nnormal.size = [100, 60]\n\
                    normal.resize_step = [10, 10]\n\n[[window.normal.element]]\ntype = \"content\"\nedges = [4, 14, \"end-4\", \"end-4\"]\n";
        let skin = popamp_skin::vector::load(&[("skin.toml".to_string(), toml.as_bytes().to_vec())].into(), None).unwrap();
        let def = skin.layout.window(popamp_skin::layout::WindowKey::Plugin).unwrap();
        assert_eq!(frame_size(def, (1, 1)), (100, 60), "never under the frame's least size");
        // The content is 92x42 at the least size: 8 and 18 of frame round it.
        assert_eq!(frame_size(def, (300, 200)), (310, 220), "the panel fits, in steps, not a step more");
        assert_eq!(frame_size(def, (292, 203)), (300, 230));
    }
}
