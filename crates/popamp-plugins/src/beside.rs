//! The files a panel plug-in keeps beside a track, named after it:
//! `Song.lrc` beside `Song.flac`. Only of the kinds its manifest names
//! under `beside`, only beside a local file, and only beside the track
//! its handler is about, so a slow search never writes beside the next
//! track. Every read and write goes in its journal.

use crate::journal::Journal;
use popamp_plugin_api::{Beside, BesideText, BesideWrite, BESIDE_MAX};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The track a handler is about: its id as the plug-in heard it, and its
/// location.
pub type Heard = (u64, String);

/// What a plug-in may keep beside its tracks.
#[derive(Debug, Clone)]
pub struct Kept {
    kinds: Vec<String>,
    journal: Arc<Journal>,
}

impl Kept {
    /// The kinds of the manifest's `beside`, already checked.
    pub fn new(kinds: &[String], journal: Arc<Journal>) -> Kept {
        Kept { kinds: kinds.to_vec(), journal }
    }

    /// The file of kind `ext` beside track `track`, or why there is none.
    fn path(&self, heard: Option<&Heard>, track: u64, ext: &str) -> Result<PathBuf, String> {
        if !self.kinds.iter().any(|k| k == ext) {
            return Err(format!("its manifest does not name {ext:?} under beside"));
        }
        let Some((_, location)) = heard.filter(|h| h.0 == track) else {
            return Err("that is not the track it heard last".into());
        };
        let audio = Path::new(location);
        if !audio.is_absolute() || !audio.is_file() {
            return Err("the track is not a file on this computer".into());
        }
        if audio.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
            return Err(format!("the track itself is a .{ext} file"));
        }
        Ok(audio.with_extension(ext))
    }

    /// What the file of `ask` holds; no text when there is no such file.
    pub fn read(&self, heard: Option<&Heard>, ask: &Beside) -> BesideText {
        let read = self.path(heard, ask.track, &ask.ext).and_then(|path| {
            let text = read_text(&path);
            let outcome = match &text {
                Ok(Some(_)) => "read",
                Ok(None) => "none",
                Err(_) => "failed",
            };
            self.journal.record("beside", &path.display().to_string(), outcome);
            text
        });
        match read {
            Ok(text) => BesideText { text, error: None },
            Err(why) => BesideText { text: None, error: Some(why) },
        }
    }

    /// Writes the file of `w` in place of what it held.
    pub fn write(&self, heard: Option<&Heard>, w: &BesideWrite) -> Result<(), String> {
        if w.text.len() > BESIDE_MAX {
            return Err(format!("larger than {} KiB", BESIDE_MAX >> 10));
        }
        let path = self.path(heard, w.track, &w.ext)?;
        let written = popamp_core::files::replace(&path, &w.text).map_err(|e| e.to_string());
        let outcome = if written.is_ok() { "written" } else { "failed" };
        self.journal.record("beside", &path.display().to_string(), outcome);
        written
    }
}

/// The text of `path`, none when it is not there. A file in another
/// encoding than UTF-8 reads with its odd bytes replaced.
fn read_text(path: &Path) -> Result<Option<String>, String> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(BESIDE_MAX as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > BESIDE_MAX {
        return Err(format!("larger than {} KiB", BESIDE_MAX >> 10));
    }
    let text = String::from_utf8_lossy(&bytes);
    Ok(Some(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("popamp-beside-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A track in a folder of its own, heard as track 7.
    fn track(name: &str) -> (PathBuf, Heard) {
        let dir = folder(name);
        let song = dir.join("Song.flac");
        std::fs::write(&song, b"fLaC").unwrap();
        (dir, (7, song.display().to_string()))
    }

    fn lyrics() -> Kept {
        Kept::new(&["lrc".to_string()], Arc::new(Journal::default()))
    }

    fn ask(track: u64) -> Beside {
        Beside { track, ext: "lrc".into() }
    }

    fn put(track: u64, text: &str) -> BesideWrite {
        BesideWrite { track, ext: "lrc".into(), text: text.into() }
    }

    #[test]
    fn lyrics_written_beside_a_track_are_read_back() {
        let (dir, heard) = track("back");
        assert_eq!(lyrics().read(Some(&heard), &ask(7)), BesideText::default(), "none yet");
        lyrics().write(Some(&heard), &put(7, "[00:01.00]Hi")).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("Song.lrc")).unwrap(), "[00:01.00]Hi");
        assert_eq!(lyrics().read(Some(&heard), &ask(7)).text.as_deref(), Some("[00:01.00]Hi"));
        lyrics().write(Some(&heard), &put(7, "again")).unwrap();
        assert_eq!(lyrics().read(Some(&heard), &ask(7)).text.as_deref(), Some("again"), "in place of what it held");
        assert_eq!(std::fs::read(dir.join("Song.flac")).unwrap(), b"fLaC", "the track is untouched");
    }

    #[test]
    fn a_file_with_a_byte_order_mark_reads_without_it() {
        let (dir, heard) = track("bom");
        std::fs::write(dir.join("Song.lrc"), "\u{feff}[00:01.00]Hi").unwrap();
        assert_eq!(lyrics().read(Some(&heard), &ask(7)).text.as_deref(), Some("[00:01.00]Hi"));
    }

    #[test]
    fn nothing_is_written_beside_another_track_than_the_one_heard_last() {
        let (dir, heard) = track("late");
        let late = lyrics().write(Some(&heard), &put(6, "old song"));
        assert_eq!(late.unwrap_err(), "that is not the track it heard last");
        assert!(lyrics().write(None, &put(7, "x")).is_err(), "no track heard");
        assert!(!dir.join("Song.lrc").exists());
    }

    #[test]
    fn only_the_kinds_of_its_manifest_beside_a_local_file_that_is_not_one_itself() {
        let (dir, heard) = track("kinds");
        let txt = BesideWrite { ext: "txt".into(), ..put(7, "x") };
        assert_eq!(lyrics().write(Some(&heard), &txt).unwrap_err(), "its manifest does not name \"txt\" under beside");
        let station = (7, "https://radio.example/live".to_string());
        assert_eq!(lyrics().write(Some(&station), &put(7, "x")).unwrap_err(), "the track is not a file on this computer");
        let lrc = dir.join("Odd.LRC");
        std::fs::write(&lrc, "keep").unwrap();
        let itself = (7, lrc.display().to_string());
        assert_eq!(lyrics().write(Some(&itself), &put(7, "x")).unwrap_err(), "the track itself is a .lrc file");
        assert_eq!(std::fs::read_to_string(&lrc).unwrap(), "keep");
    }

    #[test]
    fn a_file_too_large_is_neither_written_nor_read() {
        let (dir, heard) = track("large");
        let big = "x".repeat(BESIDE_MAX + 1);
        assert!(lyrics().write(Some(&heard), &put(7, &big)).is_err());
        std::fs::write(dir.join("Song.lrc"), &big).unwrap();
        assert!(lyrics().read(Some(&heard), &ask(7)).error.is_some());
    }
}
