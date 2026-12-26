//! Reads `library.txt`, the library as Popamp kept it before 1.6, once,
//! into `library.jsonl`. The old file stays where it was, as a backup.
//! Remove this module five or six releases after 1.6.0.
//!
//! The old file was lines of tab-separated fields: `R<TAB>reading`,
//! `D<TAB>folder` for a folder and `T<TAB>...` for a track, the track's
//! fields in a fixed order.

use crate::library::{Library, Track};
use crate::meta::TrackMeta;
use crate::replaygain::Stamp;
use crate::text::unescape_field as unescape;
use std::path::Path;

/// When `jsonl` is not there yet and `library.txt` is beside it, writes
/// what the old file holds as the new one.
pub fn migrate(jsonl: &Path) -> std::io::Result<()> {
    let old = jsonl.with_file_name("library.txt");
    if jsonl.exists() || !old.exists() {
        return Ok(());
    }
    parse(&std::fs::read_to_string(&old)?).save(jsonl)
}

/// The library in the old text; broken lines are skipped.
fn parse(text: &str) -> Library {
    let mut lib = Library::default();
    let mut reading = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.split_first() {
            Some((&"D", [folder])) if !folder.is_empty() => lib.folders.push(unescape(folder)),
            Some((&"T", rest)) => lib.tracks.extend(track(rest)),
            Some((&"R", [n])) => reading = n.parse().unwrap_or(0),
            _ => {}
        }
    }
    lib.forget_stamps_read_before(reading);
    lib
}

/// A track line's fields after the `T`. A line from before comments and
/// bit rates were kept has the eleven first; its stamp is dropped, so the
/// next scan reads the file for them.
fn track(fields: &[&str]) -> Option<Track> {
    let (tags, extra) = fields.split_at_checked(11)?;
    let [size, modified, added, number, length, path, title, artist, album, genre, year] = tags else { return None };
    let (stamp, bitrate, comment) = match extra {
        [bitrate, comment] => {
            (Stamp { size: size.parse().ok()?, modified: modified.parse().ok()? }, bitrate.parse().ok()?, unescape(comment))
        }
        [] => (Stamp::default(), 0u32, String::new()),
        _ => return None,
    };
    let number: u32 = number.parse().ok()?;
    let tag = |t: &str| Some(unescape(t)).filter(|t| !t.is_empty());
    let meta = TrackMeta {
        title: tag(title),
        artist: tag(artist),
        album: tag(album),
        genre: tag(genre),
        year: tag(year),
        comment: Some(comment).filter(|c| !c.is_empty()),
        track: (number > 0).then(|| number.to_string()),
        length_ms: length.parse().ok(),
        bitrate_kbps: (bitrate > 0).then_some(bitrate),
        ..TrackMeta::default()
    };
    Some(Track { path: Some(unescape(path)).filter(|p| !p.is_empty())?, stamp, added: added.parse().ok()?, name: None, meta })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "R\t1\nD\t/music\n\
        T\t7\t9\t5\t3\t1000\t/music/a.mp3\tTab\\there\tAir\tMoon Safari\tPop\t1998\t320\tLive\\tat home\n\
        T\t7\t9\t6\t0\t\t/music/b.mp3\tB\t\t\t\t\t0\t\n\
        nonsense\nT\t1\t2\nD\t\n";

    #[test]
    fn an_old_library_keeps_its_folders_tracks_and_tags_in_the_new_file() {
        let lib = parse(OLD);
        assert_eq!(lib.folders, ["/music"]);
        let a = &lib.tracks[0];
        assert_eq!((a.title(), a.artist(), a.album(), a.genre(), a.year()), ("Tab\there", "Air", "Moon Safari", "Pop", "1998"));
        assert_eq!((a.number(), a.length_ms(), a.bitrate_kbps(), a.comment(), a.added), (3, Some(1000), 320, "Live\tat home", 5));
        assert_eq!(a.stamp, Stamp { size: 7, modified: 9 }, "read as it was, not read again");
        let b = &lib.tracks[1].meta;
        assert_eq!(
            (b.artist.as_ref(), b.track.as_ref(), b.length_ms, b.bitrate_kbps),
            (None, None, None, None),
            "an empty field is no tag"
        );
        assert_eq!(lib.tracks.len(), 2, "broken lines are skipped");
        assert_eq!(Library::parse(&lib.to_text()), lib, "and the new file holds all of it");
    }

    #[test]
    fn a_track_saved_before_comments_reads_and_is_read_again_at_the_next_scan() {
        let lib = parse("R\t1\nT\t7\t9\t5\t3\t1000\t/m/a.mp3\tA\tB\tC\tD\t1999\n");
        let t = &lib.tracks[0];
        assert_eq!((t.title(), t.year(), t.number(), t.added), ("A", "1999", 3, 5));
        assert_eq!(t.stamp, Stamp::default(), "no file has this stamp, so a scan reads the tags again");
    }

    #[test]
    fn a_library_saved_before_code_pages_and_id3v1_rereads_non_ascii_and_untitled_tracks_once() {
        let old = "T\t7\t9\t5\t3\t1000\t/m/a.mp3\tSong\t¼\u{ad}ÅÂÁö\t\t\t\t0\t\n\
                   T\t7\t9\t5\t3\t1000\t/m/b.mp3\t\tA\t\t\t\t0\t\n\
                   T\t7\t9\t5\t3\t1000\t/m/c.mp3\tSong\tA\t\t\t\t0\t\n";
        let read = parse(old);
        assert_eq!(read.tracks[0].stamp, Stamp::default(), "the next scan reads the file again");
        assert_eq!(read.tracks[1].stamp, Stamp::default(), "an ID3v1 tag may name it now");
        assert_eq!(read.tracks[2].stamp, Stamp { size: 7, modified: 9 }, "ASCII tags read the same as before");
        assert_eq!(Library::parse(&read.to_text()), read, "once saved, it is not read again");
    }

    #[test]
    fn migrating_writes_the_new_file_once_and_keeps_the_old_one() {
        let dir = std::env::temp_dir().join(format!("popamp-library-txt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (old, new) = (dir.join("library.txt"), dir.join("library.jsonl"));
        std::fs::write(&old, OLD).unwrap();
        migrate(&new).unwrap();
        assert_eq!(Library::load(&new), parse(OLD));
        std::fs::write(&old, "D\t/elsewhere\n").unwrap();
        migrate(&new).unwrap();
        assert_eq!(Library::load(&new).folders, ["/music"], "the new file is never overwritten from the old");
        assert!(old.exists(), "the old file stays as a backup");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
