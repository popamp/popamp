//! Recording the station that plays: the file is the stream as the
//! station sent it, named after the station and the time it started.

use popamp_core::home;
use std::fs::File;
use std::path::{Path, PathBuf};

/// The stream playing, which can be recorded, and its file while it is.
#[derive(Debug)]
pub struct Record {
    /// The extension its codec is recorded with.
    pub ext: &'static str,
    pub to: Option<PathBuf>,
}

/// The folder recordings go to: the user's, else `Popamp` in their
/// music folder.
pub fn folder(setting: &str, home: Option<&Path>) -> PathBuf {
    let set = home::expanded(setting.trim(), home).filter(|p| p.is_absolute());
    set.unwrap_or_else(|| home.map_or_else(|| PathBuf::from("."), home::music_folder).join("Popamp"))
}

/// `station 2026-12-22 18-05-09.mp3`, with what no file name may hold
/// taken out of the station's name.
pub fn file_name(station: &str, at: &jiff::Zoned, ext: &str) -> String {
    let clean: String = station.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '_' } else { c }).take(100).collect();
    let name = clean.trim().trim_matches('.').trim();
    let name = if name.is_empty() { "Radio" } else { name };
    format!("{name} {}.{ext}", at.strftime("%Y-%m-%d %H-%M-%S"))
}

/// A new file for the recording in `folder`; one already there is kept.
pub fn create(folder: &Path, name: &str) -> std::io::Result<(PathBuf, File)> {
    std::fs::create_dir_all(folder)?;
    let path = folder.join(name);
    let file = File::create_new(&path)?;
    Ok((path, file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_is_named_after_the_station_and_its_start() {
        let at: jiff::Zoned = "2026-12-22T18:05:09[Europe/Sofia]".parse().unwrap();
        assert_eq!(file_name("BBC Radio 6 Music", &at, "aac"), "BBC Radio 6 Music 2026-12-22 18-05-09.aac");
        assert_eq!(file_name("AC/DC: \"Live\"?", &at, "mp3"), "AC_DC_ _Live__ 2026-12-22 18-05-09.mp3");
        assert_eq!(file_name(" .. ", &at, "mp3"), "Radio 2026-12-22 18-05-09.mp3");
    }

    #[test]
    fn recordings_go_to_the_folder_set_else_popamp_in_the_music_folder() {
        let home = std::env::temp_dir().join("popamp-recording-home");
        assert_eq!(folder("~/Radio", Some(&home)), home.join("Radio"));
        assert_eq!(folder("relative", Some(&home)).file_name(), Some(std::ffi::OsStr::new("Popamp")));
        assert_eq!(folder("", Some(&home)), home::music_folder(&home).join("Popamp"));
    }

    #[test]
    fn a_recording_never_writes_over_a_file() {
        let dir = std::env::temp_dir().join(format!("popamp-recording-{}", std::process::id()));
        let (path, _) = create(&dir.join("new"), "a.mp3").unwrap();
        assert!(path.is_file());
        assert!(create(&dir.join("new"), "a.mp3").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
