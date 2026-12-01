//! Each plug-in's settings in a folder of its own, so `popamp.ini` does not
//! fill with sections of plug-ins the user removed long ago:
//!
//! ```text
//! <config>/plugin-settings/<id>/
//!     settings.ini   the settings form's values, under [settings]
//!     access.ini     the grant under [access] and the limits under [limits];
//!                    no manifest or setting can name or read these
//!     secrets.ini    settings of type password, under [secrets]; only the
//!                    user may read it, and it is there only while one is set
//!     state.json     what the plug-in keeps between runs, written by it
//! ```
//!
//! Not `plugins/`: where settings and data share a folder (Windows, macOS,
//! portable mode) that is where plug-ins are installed, and an update
//! replaces those folders.

use crate::config::write_atomic;
use crate::ini::Ini;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

const SETTINGS: &str = "settings.ini";
const ACCESS: &str = "access.ini";
const SECRETS: &str = "secrets.ini";

/// What one plug-in's folder holds.
#[derive(Clone, Debug, Default)]
struct Files {
    settings: Ini,
    access: Ini,
    secrets: Ini,
}

impl Files {
    fn read(folder: &Path) -> Files {
        let read = |name| std::fs::read(folder.join(name)).map(|b| Ini::parse_bytes(&b)).unwrap_or_default();
        Files { settings: read(SETTINGS), access: read(ACCESS), secrets: read(SECRETS) }
    }

    fn write(&self, folder: &Path) -> io::Result<()> {
        write_atomic(&folder.join(SETTINGS), self.settings.to_string_pretty().as_bytes())?;
        write_atomic(&folder.join(ACCESS), self.access.to_string_pretty().as_bytes())?;
        let secrets = folder.join(SECRETS);
        match self.secrets.entries("secrets").next() {
            Some(_) => write_private(&secrets, self.secrets.to_string_pretty().as_bytes()),
            None => match std::fs::remove_file(&secrets) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        }
    }
}

/// Like [`write_atomic`], readable and writable by the user alone from
/// the start: the temp file is made so, and the rename keeps it.
fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp~");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    io::Write::write_all(&mut options.open(&tmp)?, data)?;
    std::fs::rename(&tmp, path)
}

/// A plug-in id that is safe as a folder name: what a manifest allows.
fn is_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Plug-in settings and the permissions the user allowed each plug-in: a
/// copy for a loading thread.
#[derive(Clone, Debug, Default)]
pub struct PluginConfig {
    /// The folder of the plug-ins' folders; empty in a config made for tests.
    dir: PathBuf,
    files: BTreeMap<String, Files>,
}

impl PluginConfig {
    /// The user's value for setting `key` of plug-in `id`.
    pub fn value(&self, id: &str, key: &str) -> Option<&str> {
        self.files.get(id)?.settings.get("settings", key)
    }

    /// Where plug-in `id` keeps its state; none without a settings folder.
    pub fn state_file(&self, id: &str) -> Option<PathBuf> {
        (!self.dir.as_os_str().is_empty() && is_id(id)).then(|| self.dir.join(id).join("state.json"))
    }

    /// What the player keeps for plug-in `id` (where its window is, its
    /// text size), apart from its settings, so that the plug-in never
    /// gets it.
    pub fn player_value(&self, id: &str, key: &str) -> Option<&str> {
        self.files.get(id)?.settings.get("player", key)
    }

    /// The user's value for setting `key` of type password.
    pub fn secret(&self, id: &str, key: &str) -> Option<&str> {
        self.files.get(id)?.secrets.get("secrets", key)
    }

    /// How far the user narrowed what plug-in `id` may do. Apart from its
    /// settings, so that no manifest can write or read these.
    pub fn limit(&self, id: &str, key: &str) -> Option<&str> {
        self.files.get(id)?.access.get("limits", key)
    }

    /// The permissions allowed to plug-in `id`, as the plug-in host writes
    /// them; empty when it is off.
    pub fn grant(&self, id: &str) -> &str {
        self.files.get(id).and_then(|f| f.access.get("access", "grant")).unwrap_or("")
    }
}

/// The folders under `dir`, read at start and written on save.
#[derive(Debug)]
pub struct PluginStore {
    dir: PathBuf,
    plugins: PluginConfig,
    changed: BTreeSet<String>,
}

impl PluginStore {
    /// Reads every plug-in folder in `dir`; a missing `dir` is none yet.
    pub fn load(dir: PathBuf) -> PluginStore {
        let mut plugins = BTreeMap::new();
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if is_id(&id) && entry.path().is_dir() {
                plugins.insert(id, Files::read(&entry.path()));
            }
        }
        PluginStore { plugins: PluginConfig { dir: dir.clone(), files: plugins }, dir, changed: BTreeSet::new() }
    }

    /// Moves the plug-in sections of an old `popamp.ini` (`[plugin.<id>]`,
    /// `[limits.<id>]`, `<id>` under `[plugins]`) into folders. A folder is
    /// written before its sections leave `ini`, so a crash between the two
    /// loses nothing; a folder there already wins, and the sections go.
    pub fn adopt(&mut self, ini: &mut Ini) {
        let named = |prefix| move |s: &str| s.strip_prefix(prefix).map(str::to_string);
        let mut ids: BTreeSet<String> = ini.entries("plugins").map(|(k, _)| k.to_string()).collect();
        ids.extend(ini.section_names().filter_map(named("plugin.")));
        ids.extend(ini.section_names().filter_map(named("limits.")));
        for id in ids.into_iter().filter(|id| is_id(id)) {
            if !self.plugins.files.contains_key(&id) {
                let files = old_files(ini, &id);
                if let Err(e) = files.write(&self.dir.join(&id)) {
                    log::warn!("plug-in {id}: cannot write its settings folder: {e}");
                    self.plugins.files.insert(id.clone(), files);
                    self.changed.insert(id);
                    continue;
                }
                self.plugins.files.insert(id.clone(), files);
            }
            ini.remove(OLD_GRANTS, &id);
            ini.remove_section(&format!("plugin.{id}"));
            ini.remove_section(&format!("limits.{id}"));
        }
        if ini.entries(OLD_GRANTS).next().is_none() {
            ini.remove_section(OLD_GRANTS);
        }
    }

    /// A copy for a loading thread.
    pub fn snapshot(&self) -> PluginConfig {
        self.plugins.clone()
    }

    fn files(&mut self, id: &str) -> &mut Files {
        self.changed.insert(id.to_string());
        self.plugins.files.entry(id.to_string()).or_default()
    }

    pub fn set_value(&mut self, id: &str, key: &str, value: &str) {
        self.files(id).settings.set("settings", key, value);
    }

    pub fn set_player_value(&mut self, id: &str, key: &str, value: &str) {
        self.files(id).settings.set("player", key, value);
    }

    /// An empty value removes the password.
    pub fn set_secret(&mut self, id: &str, key: &str, value: &str) {
        let secrets = &mut self.files(id).secrets;
        match value.is_empty() {
            true => drop(secrets.remove("secrets", key)),
            false => secrets.set("secrets", key, value),
        }
    }

    pub fn set_limit(&mut self, id: &str, key: &str, value: &str) {
        self.files(id).access.set("limits", key, value);
    }

    pub fn set_grant(&mut self, id: &str, grant: &str) {
        self.files(id).access.set("access", "grant", grant);
    }

    /// Deletes plug-in `id`'s folder and all it held.
    pub fn forget(&mut self, id: &str) -> io::Result<()> {
        self.plugins.files.remove(id);
        self.changed.remove(id);
        let folder = self.dir.join(id);
        match std::fs::remove_dir_all(&folder) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Writes the folders changed since the last save; one that fails is
    /// tried again on the next.
    pub fn save(&mut self) -> io::Result<()> {
        let mut first_error = Ok(());
        for id in std::mem::take(&mut self.changed) {
            let Some(files) = self.plugins.files.get(&id) else { continue };
            if !is_id(&id) {
                log::warn!("not saving settings of plug-in {id:?}: not an id");
            } else if let Err(e) = files.write(&self.dir.join(&id)) {
                self.changed.insert(id);
                first_error = first_error.and(Err(e));
            }
        }
        first_error
    }
}

const OLD_GRANTS: &str = "plugins";

fn old_files(ini: &Ini, id: &str) -> Files {
    let mut files = Files::default();
    for (k, v) in ini.entries(&format!("plugin.{id}")) {
        files.settings.set("settings", k, v);
    }
    if let Some(grant) = ini.get(OLD_GRANTS, id) {
        files.access.set("access", "grant", grant);
    }
    for (k, v) in ini.entries(&format!("limits.{id}")) {
        files.access.set("limits", k, v);
    }
    files
}
