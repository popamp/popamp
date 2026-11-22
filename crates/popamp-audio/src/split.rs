//! Cutting a whole-disc image into a FLAC file a track. The sound of each
//! is the image's to the sample: decoded, cut where the sheet says, coded
//! again without loss, and read back to make sure before it counts.

use crate::cover;
use crate::decoder::{audio_track, hint_for};
use crate::tags::{self, Changes, CoverChange, Field};
use flacenc::bitsink::ByteSink;
use flacenc::component::BitRepr;
use flacenc::error::Verify;
use popamp_core::cue::{self, Sheet, CD_RATE};
use popamp_core::text;
use std::io::Write;
use std::path::{Path, PathBuf};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::Decoder;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// One track to make: it starts at `start_cd` (CD frames into the image)
/// and runs to where the next one starts, the last to the image's end.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// Where the track was played from: `<sheet>#<number>`.
    pub was: String,
    pub start_cd: u64,
    pub path: PathBuf,
    pub tags: Changes,
}

/// What cutting a sheet's image makes.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The whole-disc file.
    pub image: PathBuf,
    /// The `.cue` file beside it; `None` when the sheet is in the image.
    pub sheet: Option<PathBuf>,
    pub pieces: Vec<Piece>,
}

/// The tracks the sheet at `path` cuts its image into: `NN - Title.flac`
/// beside the image, tagged from the sheet and, where it says nothing,
/// from the image, with the image's cover.
pub fn plan(path: &Path) -> Result<Plan, String> {
    let sheet = cue::read(path, &[]).map_err(|e| format!("{}: {e}", path.display()))?;
    let image = match sheet.tracks.first() {
        None => return Err("the sheet has no tracks".into()),
        Some(t) if sheet.tracks.iter().any(|o| o.file != t.file) => return Err("the sheet cuts more than one file".into()),
        Some(t) => t.file.clone(),
    };
    if !image.is_file() {
        return Err(format!("{} is not there", image.display()));
    }
    let base = tags::read(&image).unwrap_or_default();
    let cover = cover::tagged(&image).map_or(CoverChange::Keep, CoverChange::Set);
    let dir = image.parent().unwrap_or(Path::new("")).to_path_buf();
    let total = sheet.tracks.len();
    let pieces = sheet
        .tracks
        .iter()
        .map(|t| {
            let title = t.title.clone().unwrap_or_else(|| format!("Track {}", t.number));
            let name = format!("{:02} - {}.flac", t.number, text::file_name(&title).unwrap_or_default());
            let fields = track_fields(&sheet, t, &base, total);
            let was = cue::track_location(&path.to_string_lossy(), t.number);
            Piece { was, start_cd: t.start_cd, path: dir.join(name), tags: Changes { fields, cover: cover.clone() } }
        })
        .collect();
    let sheet = cue::is_cue(&path.to_string_lossy()).then(|| path.to_path_buf());
    Ok(Plan { image, sheet, pieces })
}

/// The tags of track `t`: what the sheet says, else what the image has;
/// none a tag cannot hold.
fn track_fields(sheet: &Sheet, t: &cue::Track, base: &[(Field, String)], total: usize) -> Vec<(Field, String)> {
    let said = |f: Field| match f {
        Field::Title => t.title.clone(),
        Field::Artist => t.performer.clone().or_else(|| sheet.performer.clone()),
        Field::Album => sheet.title.clone(),
        Field::AlbumArtist => sheet.performer.clone(),
        Field::Year => sheet.date.clone(),
        Field::Genre => sheet.genre.clone(),
        Field::Track => Some(format!("{}/{total}", t.number)),
        Field::Disc | Field::Composer | Field::Comment => None,
    };
    // The image's title and number are the disc's, not a track's.
    let had =
        |f: Field| base.iter().find(|(b, v)| *b == f && !v.is_empty() && !matches!(f, Field::Title | Field::Track)).map(|(_, v)| v.clone());
    let fits = |f: Field| move |v: &String| Changes { fields: vec![(f, v.clone())], cover: CoverChange::Keep }.check().is_ok();
    Field::ALL.iter().filter_map(|&f| said(f).filter(fits(f)).or_else(|| had(f).filter(fits(f))).map(|v| (f, v))).collect()
}

/// Cuts `image` into `pieces`, which go in the order they start. Makes no
/// file that is there already. Calls `done` with the number of pieces made
/// after each. On any failure removes what it made and says why.
pub fn cut(image: &Path, pieces: &[Piece], done: &dyn Fn(usize)) -> Result<(), String> {
    if let Some(p) = pieces.iter().find(|p| p.path.exists()) {
        return Err(format!("{} is there already", p.path.display()));
    }
    if pieces.windows(2).any(|w| w[0].start_cd >= w[1].start_cd) {
        return Err("the tracks of the sheet are out of order".into());
    }
    let mut made = Vec::new();
    let result = cut_into(image, pieces, done, &mut made);
    if result.is_err() {
        for path in made {
            let _ = std::fs::remove_file(path);
        }
    }
    result
}

fn cut_into(image: &Path, pieces: &[Piece], done: &dyn Fn(usize), made: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut pcm = Pcm::open(image)?;
    let format = pcm.format;
    let at = |cd: u64| (cd * u64::from(format.rate) / CD_RATE) as usize * format.channels;
    // Samples read and not yet in a piece, and where in the image they start.
    let (mut held, mut from) = (Vec::new(), 0usize);
    for (n, piece) in pieces.iter().enumerate() {
        let (start, end) = (at(piece.start_cd), pieces.get(n + 1).map(|next| at(next.start_cd)));
        while end.is_none_or(|end| from + held.len() < end) && pcm.read(&mut held)? {}
        // What is before the first track (a hidden one) is in no piece.
        let skip = start.saturating_sub(from).min(held.len());
        held.drain(..skip);
        from += skip;
        let take = end.map_or(held.len(), |end| (end - from).min(held.len()));
        let samples: Vec<i32> = held.drain(..take).collect();
        from += take;
        if samples.is_empty() {
            return Err(format!("track {} is past the end of {}", n + 1, image.display()));
        }
        made.push(piece.path.clone());
        write_flac(&piece.path, &samples, format)?;
        tags::write(&piece.path, &piece.tags)?;
        check(&piece.path, &samples)?;
        done(n + 1);
    }
    Ok(())
}

fn write_flac(path: &Path, samples: &[i32], f: Format) -> Result<(), String> {
    let config = flacenc::config::Encoder::default().into_verified().map_err(|(_, e)| format!("{e:?}"))?;
    let source = flacenc::source::MemSource::from_samples(samples, f.channels, f.bits, f.rate as usize);
    let mut stream =
        flacenc::encode_with_fixed_block_size(&config, source, config.block_size).map_err(|e| format!("cannot code FLAC: {e:?}"))?;
    // The coder's threads put the short last block's size as the least;
    // FLAC leaves that block out, and readers then take the stream for
    // one of blocks of any size, which it is not.
    stream.stream_info_mut().set_block_sizes(config.block_size, config.block_size).map_err(|e| format!("cannot code FLAC: {e:?}"))?;
    let mut sink = ByteSink::new();
    stream.write(&mut sink).map_err(|e| format!("cannot code FLAC: {e:?}"))?;
    let mut file = std::fs::File::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(sink.as_slice()).and_then(|()| file.sync_all()).map_err(|e| format!("{}: {e}", path.display()))
}

/// Reads `path` back: its sound must be `samples`, every one.
fn check(path: &Path, samples: &[i32]) -> Result<(), String> {
    let mut pcm = Pcm::open(path)?;
    let mut back = Vec::with_capacity(samples.len());
    while pcm.read(&mut back)? {}
    if back != samples {
        return Err(format!("{} does not read back as it was cut", path.display()));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Format {
    rate: u32,
    channels: usize,
    bits: usize,
}

/// The sound of a lossless file, sample by sample as it was recorded.
struct Pcm {
    reader: Box<dyn FormatReader>,
    codec: Box<dyn Decoder>,
    track_id: u32,
    format: Format,
    buf: Option<SampleBuffer<i32>>,
}

impl Pcm {
    fn open(path: &Path) -> Result<Pcm, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let probed = symphonia::default::get_probe()
            .format(&hint_for(ext.as_deref()), mss, &FormatOptions::default(), &MetadataOptions::default())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let reader = probed.format;
        let (track, codec) = audio_track(reader.as_ref())?;
        let p = &track.codec_params;
        let not_lossless = || format!("{} is not lossless sound Popamp can cut", path.display());
        let (rate, channels, bits) = (
            p.sample_rate.ok_or_else(not_lossless)?,
            p.channels.ok_or_else(not_lossless)?.count(),
            p.bits_per_sample.ok_or_else(not_lossless)? as usize,
        );
        // FLAC itself holds no more than 32 bits; the coder no more than 24.
        if !(4..=24).contains(&bits) {
            return Err(format!("{}: {bits}-bit sound cannot be put in FLAC here", path.display()));
        }
        Ok(Pcm { reader, codec, track_id: track.id, format: Format { rate, channels, bits }, buf: None })
    }

    /// Appends the next packet's samples, interleaved, to `out`. Returns
    /// `false` at the end.
    fn read(&mut self, out: &mut Vec<i32>) -> Result<bool, String> {
        loop {
            let packet = match self.reader.next_packet() {
                Ok(p) => p,
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
                Err(e) => return Err(e.to_string()),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let decoded = self.codec.decode(&packet).map_err(|e| e.to_string())?;
            let buf = self.buf.get_or_insert_with(|| SampleBuffer::new(decoded.capacity() as u64, *decoded.spec()));
            if buf.capacity() < decoded.capacity() * decoded.spec().channels.count() {
                *buf = SampleBuffer::new(decoded.capacity() as u64, *decoded.spec());
            }
            buf.copy_interleaved_ref(decoded);
            // Symphonia gives each sample at the top of 32 bits.
            let shift = 32 - self.format.bits;
            out.extend(buf.samples().iter().map(|s| s >> shift));
            return Ok(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("popamp-split-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A second of stereo sound at `bits`, no two samples alike.
    fn sound(bits: usize) -> Vec<i32> {
        let top = 1i64 << (bits - 1);
        (0..RATE as i64 * 2).map(|i| ((i * 7919) % (2 * top) - top) as i32).collect()
    }

    fn image(d: &Path, bits: usize) -> (PathBuf, Vec<i32>) {
        let path = d.join("disc.flac");
        let samples = sound(bits);
        write_flac(&path, &samples, Format { rate: RATE, channels: 2, bits }).unwrap();
        (path, samples)
    }

    fn piece(d: &Path, start_cd: u64, title: &str) -> Piece {
        let fields = vec![(Field::Title, title.to_string()), (Field::Album, "Disc".into())];
        Piece { was: String::new(), start_cd, path: d.join(format!("{title}.flac")), tags: Changes { fields, cover: CoverChange::Keep } }
    }

    fn read_all(path: &Path) -> Vec<i32> {
        let mut pcm = Pcm::open(path).unwrap();
        let mut out = Vec::new();
        while pcm.read(&mut out).unwrap() {}
        out
    }

    #[test]
    fn each_track_has_the_sound_of_the_image_to_the_sample() {
        for bits in [16, 24] {
            let d = dir(&format!("cut{bits}"));
            let (disc, all) = image(&d, bits);
            // At 44.1 kHz a CD frame is 588 samples a channel.
            let pieces = [piece(&d, 10, "One"), piece(&d, 40, "Two"), piece(&d, 61, "Three")];
            let counted = std::cell::Cell::new(0);
            cut(&disc, &pieces, &|n| counted.set(n)).unwrap();
            assert_eq!(counted.get(), 3);
            let at = |cd: usize| cd * 588 * 2;
            assert_eq!(read_all(&pieces[0].path), all[at(10)..at(40)], "{bits} bits");
            assert_eq!(read_all(&pieces[1].path), all[at(40)..at(61)]);
            assert_eq!(read_all(&pieces[2].path), all[at(61)..], "the last runs to the end");
            let fields = tags::read(&pieces[1].path).unwrap();
            assert!(fields.contains(&(Field::Title, "Two".into())) && fields.contains(&(Field::Album, "Disc".into())), "{fields:?}");
            std::fs::remove_dir_all(&d).unwrap();
        }
    }

    #[test]
    fn the_sheet_names_the_tracks_and_gives_them_their_tags() {
        let d = dir("plan");
        let (disc, _) = image(&d, 16);
        let sheet = d.join("disc.cue");
        let text = "REM GENRE Trance\nREM DATE 1999 / 2005\nPERFORMER \"666\"\nTITLE \"Alarma!\"\nFILE \"disc.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"Intro: a/b?\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    PERFORMER \"Guest\"\n    INDEX 00 00:00:20\n    INDEX 01 00:00:30\n";
        std::fs::write(&sheet, text).unwrap();
        let plan = plan(&sheet).unwrap();
        assert_eq!((plan.image.as_path(), plan.sheet.as_deref()), (disc.as_path(), Some(sheet.as_path())));
        let names: Vec<_> = plan.pieces.iter().map(|p| p.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["01 - Intro_ a_b_.flac", "02 - Track 2.flac"]);
        assert_eq!(plan.pieces[1].start_cd, 30, "from INDEX 01, the gap before it ends the track before");
        assert_eq!(plan.pieces[1].was, format!("{}#2", sheet.display()));
        let fields = &plan.pieces[1].tags.fields;
        for want in [
            (Field::Artist, "Guest"),
            (Field::AlbumArtist, "666"),
            (Field::Album, "Alarma!"),
            (Field::Genre, "Trance"),
            (Field::Track, "2/2"),
        ] {
            assert!(fields.contains(&(want.0, want.1.to_string())), "{want:?} in {fields:?}");
        }
        assert!(!fields.iter().any(|(f, _)| *f == Field::Year), "a date tags cannot hold is left out");
        assert!(!fields.iter().any(|(f, _)| *f == Field::Title), "no title, none made up");
        cut(&plan.image, &plan.pieces, &|_| {}).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn nothing_is_made_over_a_file_or_left_half_made() {
        let d = dir("safe");
        let (disc, _) = image(&d, 16);
        let pieces = [piece(&d, 0, "One"), piece(&d, 30, "Two")];
        std::fs::write(&pieces[1].path, b"mine").unwrap();
        assert!(cut(&disc, &pieces, &|_| {}).unwrap_err().contains("is there already"));
        assert_eq!(std::fs::read(&pieces[1].path).unwrap(), b"mine", "left as it was");
        assert!(!pieces[0].path.exists());
        std::fs::remove_file(&pieces[1].path).unwrap();
        // A track the image does not reach: what was made goes again.
        let past = [piece(&d, 0, "One"), piece(&d, 30, "Two"), piece(&d, 500, "Gone")];
        assert!(cut(&disc, &past, &|_| {}).unwrap_err().contains("past the end"));
        assert!(past.iter().all(|p| !p.path.exists()));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
