//! The user's own folders: the home, written `~`, and the music folder.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// A folder as the user wrote it, `~` for the home.
pub fn expanded(text: &str, home: Option<&Path>) -> Option<PathBuf> {
    match text.strip_prefix('~') {
        None => Some(PathBuf::from(text)),
        Some("") => home.map(Path::to_path_buf),
        Some(rest) => rest.strip_prefix(['/', '\\']).and_then(|r| Some(home?.join(r))),
    }
}

/// The user's music folder: named by their desktop, which translates it.
pub fn music_folder(home: &Path) -> PathBuf {
    let dirs = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from).join("user-dirs.dirs");
    std::fs::read_to_string(dirs).ok().and_then(|text| music_in_user_dirs(&text, home)).unwrap_or_else(|| home.join("Music"))
}

fn music_in_user_dirs(text: &str, home: &Path) -> Option<PathBuf> {
    let line = text.lines().find_map(|l| l.trim().strip_prefix("XDG_MUSIC_DIR="))?;
    let value = line.trim().trim_matches('"');
    match value.strip_prefix("$HOME") {
        Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
        None => Some(PathBuf::from(value)).filter(|p| p.is_absolute()),
    }
}

/// `~` for the home, so a setting stays short and can be read.
pub fn shown(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str() == OsStr::new("") => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where an absolute path starts: on Windows it needs a drive.
    const ROOT: &str = if cfg!(windows) { "C:" } else { "" };

    fn absolute(path: &str) -> PathBuf {
        PathBuf::from(format!("{ROOT}{path}"))
    }

    #[test]
    fn a_folder_is_shown_and_read_with_a_tilde_for_the_home() {
        let home = absolute("/home/u");
        let home = Some(home.as_path());
        assert_eq!(shown(&absolute("/home/u/Music"), home), "~/Music");
        assert_eq!(shown(&absolute("/home/u"), home), "~");
        assert_eq!(shown(&absolute("/mnt/a"), home), format!("{ROOT}/mnt/a"));
        assert_eq!(expanded("~/Music", home), Some(absolute("/home/u/Music")));
        assert_eq!(expanded("~", home), home.map(Path::to_path_buf));
        assert_eq!(expanded("~/x", None), None);
        assert_eq!(expanded("~other", home), None);
    }

    #[test]
    fn the_music_folder_has_the_name_the_desktop_gave_it() {
        let home = absolute("/home/u");
        let text = "# comment\nXDG_DESKTOP_DIR=\"$HOME/x\"\nXDG_MUSIC_DIR=\"$HOME/Музыка\"\n";
        assert_eq!(music_in_user_dirs(text, &home), Some(absolute("/home/u/Музыка")));
        assert_eq!(music_in_user_dirs(&format!("XDG_MUSIC_DIR=\"{ROOT}/data/m\""), &home), Some(absolute("/data/m")));
        assert_eq!(music_in_user_dirs("", &home), None);
    }
}
