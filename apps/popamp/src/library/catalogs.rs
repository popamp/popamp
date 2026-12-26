//! The catalogs of plug-ins in the library: roots of its tree beside the
//! folders, each folder opened when the user opens it (or the whole tree
//! at once, when the user ticked that), asked on a thread of its own. What
//! the library knew is shown at once and asked again behind it; a spinner
//! on a row says that it is being asked.

use super::{Columns, LibEvent, LibraryPane, Node, Row, View};
use crate::model::{AppEvent, Model};
use popamp_core::catalog::Tree;
use popamp_core::library::{Browse, Contents};
use std::collections::HashSet;
use std::sync::Arc;

/// The limit of a catalog plug-in's settings that says to ask for its
/// whole tree at once: `true` or nothing.
pub const WHOLE: &str = "whole";
/// The limit of a catalog plug-in's settings with the columns the user
/// set for it and their widths, as `ml_columns` has the library's; none
/// or empty for the plug-in's own.
pub const COLUMNS: &str = "columns";
/// The parts of one folder asked for at most, so that a plug-in that
/// always has more cannot ask forever.
const MAX_PARTS: usize = 1000;

/// A catalog as the library shows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalog {
    /// The plug-in's id, which starts its locations.
    pub id: String,
    pub title: String,
    pub tree: Tree,
    /// The columns its manifest names, and those the table shows.
    pub first: Columns,
    pub columns: Columns,
    /// The folders being asked for, by node.
    pub asking: HashSet<String>,
}

/// What a catalog gave for a folder, or why it gave nothing.
#[derive(Debug)]
pub struct Browsed {
    pub id: String,
    pub node: String,
    /// A further part of what it held.
    pub part: bool,
    /// The last part.
    pub last: bool,
    pub got: Result<Contents, String>,
}

impl LibraryPane {
    pub(super) fn catalog(&self, id: &str) -> Option<&Catalog> {
        self.catalogs.iter().find(|c| c.id == id)
    }

    /// Adds the row of `node` of catalog `c` at `depth`, and when it is
    /// open, the rows of its folders. A folder not asked for yet opens.
    pub(super) fn grow_catalog(&self, rows: &mut Vec<Row>, c: &Catalog, node: &str, depth: u8) {
        let open = self.open.contains(&Node::Catalog(c.id.clone(), node.to_string()));
        let folders = c.tree.get(node).map(|o| o.folders.as_slice());
        let fold = match folders {
            Some([]) if !node.is_empty() => None,
            _ => Some(open),
        };
        rows.push(Row { view: View::Catalog(c.id.clone(), node.to_string()), depth, fold });
        if open {
            for f in folders.unwrap_or_default() {
                self.grow_catalog(rows, c, &f.id, depth + 1);
            }
        }
    }

    /// The name of a catalog's row: the catalog's for its top, else the
    /// folder's.
    pub(super) fn catalog_label(&self, id: &str, node: &str) -> String {
        let Some(c) = self.catalog(id) else { return String::new() };
        match node {
            "" => c.title.clone(),
            _ => c.tree.title(node).unwrap_or(node).to_string(),
        }
    }

    /// Whether the folder of a catalog is still there: the catalog is, and
    /// its tree has the folder.
    pub(super) fn catalog_has(&self, id: &str, node: &str) -> bool {
        self.catalog(id).is_some_and(|c| node.is_empty() || c.tree.title(node).is_some())
    }

    /// The tracks of a catalog's folder, in its order, after the search.
    pub(super) fn catalog_tracks(&self, id: &str, node: &str) -> Vec<usize> {
        let tracks = self.catalog(id).and_then(|c| c.tree.get(node)).map(|o| o.tracks.as_slice()).unwrap_or_default();
        self.lib.places(tracks, &self.query)
    }

    /// Asks for a catalog's folder that was never asked for, once.
    pub(super) fn want(&mut self, id: &str, node: &str) {
        let Some(c) = self.catalogs.iter_mut().find(|c| c.id == id) else { return };
        if c.tree.get(node).is_none() && c.asking.insert(node.to_string()) {
            self.wanted.push((id.to_string(), node.to_string()));
        }
    }

    /// Asks for a catalog's folder again, as the user asked.
    pub(super) fn ask_again(&mut self, id: &str, node: &str) {
        let Some(c) = self.catalogs.iter_mut().find(|c| c.id == id) else { return };
        if c.asking.insert(node.to_string()) {
            self.wanted.push((id.to_string(), node.to_string()));
        }
    }

    /// Whether `r` is a catalog's row being asked for.
    pub(super) fn asking_row(&self, r: &Row) -> bool {
        match &r.view {
            View::Catalog(id, node) => self.catalog(id).is_some_and(|c| c.asking.contains(node)),
            _ => false,
        }
    }

    /// Whether any catalog is being asked: the spinner turns.
    pub fn busy(&self) -> bool {
        self.catalogs.iter().any(|c| !c.asking.is_empty())
    }

    /// The first selected track, when it is a catalog's: its title is
    /// the user's to change.
    pub fn renamable(&self) -> Option<String> {
        self.selected_paths().into_iter().next().filter(|p| popamp_core::library::catalog_of(p).is_some())
    }

    /// Asks the catalog's folder on screen again.
    pub fn refresh_catalog_view(&mut self) {
        if let Some((id, node)) = self.catalog_view().map(|(i, n)| (i.to_string(), n.to_string())) {
            self.ask_again(&id, &node);
            self.grow_tree();
        }
    }

    /// The catalog on screen.
    fn catalog_shown(&self) -> Option<&Catalog> {
        self.catalog_view().and_then(|(id, _)| self.catalog(id))
    }

    /// The columns of the table: the catalog's on screen, or the library's.
    pub(super) fn table_columns(&self) -> &Columns {
        self.catalog_shown().map_or(&self.columns, |c| &c.columns)
    }

    pub(super) fn table_columns_mut(&mut self) -> &mut Columns {
        let id = self.catalog_shown().map(|c| c.id.clone());
        match self.catalogs.iter_mut().find(|c| Some(&c.id) == id.as_ref()) {
            Some(c) => &mut c.columns,
            None => &mut self.columns,
        }
    }

    /// The columns a reset gives the table.
    pub(super) fn first_columns(&self) -> Columns {
        self.catalog_shown().map_or_else(Columns::default, |c| c.first.clone())
    }

    /// The catalog and the folder on screen.
    pub fn catalog_view(&self) -> Option<(&str, &str)> {
        match &self.view {
            View::Catalog(id, node) => Some((id, node)),
            _ => None,
        }
    }
}

impl Model {
    /// Gives the library's track at `path` the user's title, or the
    /// catalog's back for an empty one.
    pub fn library_rename(&mut self, path: &str, title: &str) {
        if self.library.lib.rename(path, title) {
            self.save_library();
            self.library.changed();
        }
    }

    /// Takes the catalogs of the plug-ins now loaded: one the library had
    /// keeps its tree, a new one shows what was kept of it; each is asked
    /// for its top again.
    #[cfg(feature = "plugins")]
    pub fn library_catalogs_changed(&mut self) {
        let mut before = std::mem::take(&mut self.library.catalogs);
        for source in self.sources.catalogs() {
            let id = source.id().to_string();
            let Some(about) = source.catalog() else { continue };
            let mut c = match before.iter().position(|c| c.id == id) {
                Some(i) => before.swap_remove(i),
                None => Catalog { tree: self.load_catalog(&id), id: id.clone(), ..Catalog::default() },
            };
            c.title = about.title.clone();
            c.first = Columns::of_keys(&about.columns);
            let set = self.config.plugins().limit(&id, COLUMNS).filter(|s| !s.is_empty()).map(Columns::parse);
            c.columns = set.unwrap_or_else(|| c.first.clone());
            self.library.catalogs.push(c);
            self.library.ask_again(&id, "");
        }
        // The folders left open last time that were never asked for.
        let open: Vec<Node> = self.library.open.iter().filter(|n| matches!(n, Node::Catalog(..))).cloned().collect();
        for n in open {
            if let Node::Catalog(id, node) = n {
                self.library.want(&id, &node);
            }
        }
        self.library.changed();
        if let Some(v) = self.library.awaited.take().filter(|v| self.library.exists(v)) {
            self.library.open_view(v);
        }
    }

    #[cfg(feature = "plugins")]
    fn load_catalog(&mut self, id: &str) -> Tree {
        let tree = Tree::parse(&std::fs::read_to_string(self.paths.catalog_file(id)).unwrap_or_default());
        self.library.lib.keep_catalog(id, &tree.locations());
        tree
    }

    /// Sends what the library wants of its catalogs, each folder on a
    /// thread of its own.
    pub fn library_ask(&mut self) {
        for (id, node) in std::mem::take(&mut self.library.wanted) {
            let Some(source) = self.sources.catalogs().into_iter().find(|s| s.id() == id) else {
                self.library.catalogs.iter_mut().for_each(|c| _ = (c.id == id).then(|| c.asking.remove(&node)));
                continue;
            };
            let whole = self.config.plugins().limit(&id, WHOLE) == Some("true");
            let events = self.events.clone();
            let _ = std::thread::Builder::new().name("popamp-catalog".into()).spawn(move || {
                let first = Browse { node, whole, more: None };
                ask(source, &id, first, &|b| events.send(AppEvent::Library(LibEvent::Browsed(b))));
            });
        }
    }

    /// Takes what a catalog gave: into its tree, its tracks into the
    /// library, both kept on disk once the last part came.
    pub fn on_browsed(&mut self, b: Browsed) {
        let Some(c) = self.library.catalogs.iter_mut().find(|c| c.id == b.id) else { return };
        if b.last {
            c.asking.remove(&b.node);
        }
        let contents = match b.got {
            Ok(contents) => contents,
            Err(e) => {
                log::warn!("catalog {}, folder {:?}: {e}", b.id, b.node);
                let why = format!("{}: {e}", c.title);
                self.library.changed();
                return self.flash(why);
            }
        };
        let tracks = c.tree.take(&b.node, contents, b.part);
        for location in super::catalog_covers::renamed(&self.library.lib.tracks, &tracks) {
            self.library.catalog_covers.forget(&location);
        }
        let now = popamp_core::history::now();
        self.library.lib.take_catalog(&b.id, tracks, now);
        if b.last {
            let (id, text) = (b.id.clone(), c.tree.to_text());
            self.library.lib.keep_catalog(&id, &c.tree.locations());
            if let Err(e) = popamp_core::files::replace(&self.paths.catalog_file(&id), &text) {
                log::warn!("cannot keep catalog {id}: {e}");
            }
            self.save_library();
        }
        self.library.changed();
    }
}

/// Asks `source` for `first` and each further part, telling `send` of
/// each, until the last or until nobody listens.
fn ask(source: Arc<dyn popamp_audio::source::Source>, id: &str, first: Browse, send: &dyn Fn(Browsed) -> bool) {
    let mut asked = first;
    for n in 0..MAX_PARTS {
        let got = source.browse(&asked);
        let more = got.as_ref().ok().and_then(|c| c.more.clone()).filter(|_| n + 1 < MAX_PARTS);
        let last = more.is_none();
        if !send(Browsed { id: id.to_string(), node: asked.node.clone(), part: n > 0, last, got }) || last {
            return;
        }
        asked.more = more;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use popamp_core::library::{CatalogTrack, Folder};
    use std::sync::Mutex;

    /// A catalog of two levels: Jazz with one station, Rock with two in
    /// two parts.
    struct Radio;

    impl popamp_audio::source::Source for Radio {
        fn id(&self) -> &str {
            "radio"
        }
        fn handles(&self, location: &str) -> bool {
            location.starts_with("radio:")
        }
        fn expand(&self, _: &str, _: &popamp_audio::source::Context) -> Result<Option<Vec<popamp_core::plformats::Item>>, String> {
            Ok(None)
        }
        fn describe(&self, _: &str) -> Option<Result<popamp_core::meta::TrackMeta, String>> {
            None
        }
        fn open(&self, _: &str, _: &popamp_audio::source::Context) -> Result<popamp_audio::source::Playback, String> {
            Err("no sound in a test".into())
        }
        fn catalog(&self) -> Option<&popamp_core::catalog::About> {
            static ABOUT: std::sync::LazyLock<popamp_core::catalog::About> = std::sync::LazyLock::new(|| popamp_core::catalog::About {
                title: "Internet radio".into(),
                columns: vec!["title".into(), "genre".into(), "country".into()],
            });
            Some(&ABOUT)
        }
        fn browse(&self, ask: &Browse) -> Result<Contents, String> {
            let station = |n: &str, title: &str| CatalogTrack {
                location: format!("radio:{n}"),
                meta: popamp_core::meta::TrackMeta { title: Some(title.into()), ..Default::default() },
            };
            let folder = |id: &str| Folder { id: id.into(), title: id.to_uppercase(), contents: None };
            Ok(match (ask.node.as_str(), ask.more.as_deref()) {
                ("", _) => Contents { folders: vec![folder("jazz"), folder("rock")], ..Contents::default() },
                ("jazz", _) => Contents { tracks: vec![station("1", "Jazz FM")], ..Contents::default() },
                ("rock", None) => Contents { tracks: vec![station("2", "Rock FM")], more: Some("2".into()), ..Contents::default() },
                ("rock", Some(_)) => Contents { tracks: vec![station("3", "Metal FM")], ..Contents::default() },
                _ => return Err("no such folder".into()),
            })
        }
    }

    fn browsed(node: &str) -> Vec<Browsed> {
        let got = Mutex::new(Vec::new());
        let send = |b| {
            got.lock().unwrap().push(b);
            true
        };
        ask(Arc::new(Radio), "radio", Browse { node: node.into(), ..Browse::default() }, &send);
        got.into_inner().unwrap()
    }

    #[test]
    fn a_folder_comes_in_its_parts_the_last_one_said() {
        let parts: Vec<(bool, bool, usize)> =
            browsed("rock").iter().map(|b| (b.part, b.last, b.got.as_ref().unwrap().tracks.len())).collect();
        assert_eq!(parts, [(false, false, 1), (true, true, 1)]);
        assert!(browsed("pop")[0].got.is_err());
    }

    #[cfg(feature = "plugins")]
    fn model() -> Model {
        let m = Model::for_tests();
        m.sources.set_plugins(vec![Arc::new(Radio)], popamp_audio::formats::Decoders::default());
        m
    }

    #[cfg(feature = "plugins")]
    /// Runs what the library asked of its catalogs on this thread.
    fn answer(m: &mut Model) {
        for (id, node) in std::mem::take(&mut m.library.wanted) {
            assert_eq!(id, "radio");
            for b in browsed(&node) {
                m.on_browsed(b);
            }
        }
    }

    #[cfg(feature = "plugins")]
    fn rows(m: &Model) -> Vec<String> {
        let shown = m.library.tree.iter().filter(|r| matches!(r.view, View::Catalog(..)));
        shown
            .map(|r| {
                format!(
                    "{}{}{}",
                    " ".repeat(r.depth as usize),
                    m.library.view_label(&r.view),
                    if m.library.asking_row(r) { " ~" } else { "" }
                )
            })
            .collect()
    }

    #[test]
    #[cfg(feature = "plugins")]
    fn a_catalog_is_a_root_of_the_tree_whose_folders_open_as_asked_with_a_spinner_meanwhile() {
        let mut m = model();
        m.library_catalogs_changed();
        assert_eq!(rows(&m), ["Internet radio ~"], "its top is being asked for");
        answer(&mut m);
        assert_eq!(rows(&m), ["Internet radio"], "shut until the user opens it");
        m.library.fold(Node::Catalog("radio".into(), String::new()));
        assert_eq!(rows(&m), ["Internet radio", " JAZZ", " ROCK"]);
        m.library.fold(Node::Catalog("radio".into(), "rock".into()));
        assert_eq!(rows(&m), ["Internet radio", " JAZZ", " ROCK ~"]);
        answer(&mut m);
        m.library.open_view(View::Catalog("radio".into(), "rock".into()));
        let titles: Vec<&str> = m.library.shown.iter().map(|&i| m.library.lib.tracks[i].title()).collect();
        assert_eq!(titles, ["Rock FM", "Metal FM"], "in the catalog's order");
        assert_eq!(m.library.lib.find(&Default::default(), Default::default(), false), Vec::<usize>::new(), "no part of all music");
    }

    #[test]
    #[cfg(feature = "plugins")]
    fn a_station_the_user_renamed_keeps_that_name_through_a_refresh_and_into_the_playlist() {
        let mut m = model();
        m.library_catalogs_changed();
        answer(&mut m);
        m.library.open_view(View::Catalog("radio".into(), "jazz".into()));
        answer(&mut m);
        m.library.select_all();
        assert_eq!(m.library.renamable().as_deref(), Some("radio:1"));
        m.library_rename("radio:1", "My jazz");
        m.library.refresh_catalog_view();
        assert!(m.library.busy(), "asked again");
        answer(&mut m);
        let titles: Vec<&str> = m.library.shown.iter().map(|&i| m.library.lib.tracks[i].title()).collect();
        assert_eq!(titles, ["My jazz"]);
        let e = super::super::queue_entry(&m.library.lib.tracks[m.library.shown[0]]);
        assert_eq!((e.display.as_str(), e.meta.as_ref().and_then(|t| t.title.as_deref())), ("My jazz", Some("My jazz")));
        assert!(!crate::model::wants_meta(&e), "the catalog's tags are known, the user's title in them");
    }

    #[cfg(feature = "plugins")]
    fn keys(c: &super::super::Columns) -> String {
        c.to_setting().split(',').map(|c| c.split(':').next().unwrap_or("")).collect::<Vec<_>>().join(" ")
    }

    #[test]
    #[cfg(feature = "plugins")]
    fn a_catalog_shows_its_own_columns_which_the_user_may_change_for_it_alone() {
        let mut m = model();
        m.library_catalogs_changed();
        answer(&mut m);
        let library = keys(m.library.table_columns());
        m.library.open_view(View::Catalog("radio".into(), "jazz".into()));
        assert_eq!(keys(m.library.table_columns()), "title genre country", "the plug-in's, on every folder");
        m.library_column_command(popamp_core::Command::LibraryColumnRating);
        assert_eq!(keys(m.library.table_columns()), "title genre country rating");
        assert_eq!(m.config.plugins().limit("radio", COLUMNS).map(|s| s.contains("rating")), Some(true), "kept for the catalog");
        m.library.open_view(View::All);
        assert_eq!(keys(m.library.table_columns()), library, "the library's own stay as they were");
        assert_eq!(m.settings().ml_columns, "");
        m.library_catalogs_changed();
        m.library.open_view(View::Catalog("radio".into(), "rock".into()));
        assert_eq!(keys(m.library.table_columns()), "title genre country rating", "the user's, after the plug-ins load again");
        m.library_column_command(popamp_core::Command::LibraryColumnsReset);
        assert_eq!(keys(m.library.table_columns()), "title genre country", "reset is the plug-in's");
        assert_eq!(m.config.plugins().limit("radio", COLUMNS), Some(""));
    }

    #[test]
    #[cfg(feature = "plugins")]
    fn a_catalog_that_names_no_columns_shows_the_title_and_the_time() {
        assert_eq!(keys(&super::super::Columns::of_keys(&[])), "title time");
    }

    #[test]
    #[cfg(feature = "plugins")]
    fn what_a_catalog_gave_is_shown_after_a_restart_while_it_is_asked_again() {
        let mut m = model();
        m.library_catalogs_changed();
        answer(&mut m);
        m.library.fold(Node::Catalog("radio".into(), String::new()));
        m.library.open_view(View::Catalog("radio".into(), "jazz".into()));
        answer(&mut m);
        m.library.open.insert(Node::Catalog("radio".into(), "rock".into()));
        let (open, view) = m.library.tree_state();
        let paths = m.paths.clone();
        let mut again = Model::headless(paths.clone(), popamp_core::config::Config::load(paths.config_dir.join("popamp.ini")));
        again.sources.set_plugins(vec![Arc::new(Radio)], popamp_audio::formats::Decoders::default());
        again.library.restore_tree_state(&open, &view);
        assert_eq!(again.library.tree_state().1, "catalog:radio:jazz", "kept while the plug-ins load");
        again.library_catalogs_changed();
        assert_eq!(again.library.view, View::Catalog("radio".into(), "jazz".into()), "shown once they did");
        let titles: Vec<&str> = again.library.shown.iter().map(|&i| again.library.lib.tracks[i].title()).collect();
        assert_eq!(titles, ["Jazz FM"], "kept on disk, before the catalog answers");
        let mut wanted: Vec<&str> = again.library.wanted.iter().map(|(_, node)| node.as_str()).collect();
        wanted.sort();
        assert_eq!(wanted, ["", "rock"], "its top again, and a folder left open that it never gave");
    }
}
