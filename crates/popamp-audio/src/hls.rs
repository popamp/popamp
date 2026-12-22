//! HTTP Live Streaming (HLS): a station sends a list (`.m3u8`) of short
//! pieces of sound and adds new ones as it goes; the player reads the list
//! again for them. A list may instead name lists of other bitrates.
//!
//! Pieces are AAC or MP3, bare or in MPEG-TS, which is taken apart here.
//! Encrypted pieces and fMP4 pieces are not played; nor is seeking.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Cursor, Read};
use std::time::Duration;
use url::Url;

/// Whether `text` is an HLS list rather than a plain M3U playlist.
pub fn is_hls(text: &str) -> bool {
    text.contains("#EXT-X-TARGETDURATION") || text.contains("#EXT-X-STREAM-INF")
}

/// Whether a reply of this type, or this address, may be an HLS list.
pub(crate) fn may_be_list(content_type: &str, url: &str) -> bool {
    matches!(content_type, "application/vnd.apple.mpegurl" | "application/x-mpegurl" | "audio/mpegurl" | "audio/x-mpegurl")
        || url.split(['?', '#']).next().is_some_and(|path| path.to_ascii_lowercase().ends_with(".m3u8"))
}

#[derive(Debug, PartialEq)]
enum List {
    Variants(Vec<Variant>),
    Pieces(Pieces),
}

#[derive(Debug, PartialEq)]
struct Variant {
    bandwidth: u32,
    url: Url,
}

#[derive(Debug, PartialEq)]
struct Pieces {
    /// The sequence number of the first piece listed.
    first: u64,
    target: Duration,
    urls: Vec<Url>,
    /// No pieces will be added: a recording, not a live station.
    ended: bool,
}

fn parse(text: &str, base: &Url) -> Result<List, String> {
    if !is_hls(text) {
        return Err("a playlist, not a stream".into());
    }
    let join = |line: &str| base.join(line).map_err(|e| format!("bad address in the HLS list: {e}"));
    let mut variants = Vec::new();
    let mut pieces = Pieces { first: 0, target: Duration::from_secs(10), urls: Vec::new(), ended: false };
    let mut bandwidth = None;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            bandwidth = Some(attribute(attrs, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0));
        } else if let Some(attrs) = line.strip_prefix("#EXT-X-KEY:") {
            if attribute(attrs, "METHOD").is_some_and(|m| m != "NONE") {
                return Err("encrypted HLS is not played".into());
            }
        } else if line.starts_with("#EXT-X-MAP:") {
            return Err("HLS in fMP4 pieces is not played".into());
        } else if let Some(n) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            pieces.first = n.trim().parse().unwrap_or(0);
        } else if let Some(s) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            pieces.target = Duration::from_secs(s.trim().parse::<u64>().unwrap_or(10).clamp(1, 60));
        } else if line == "#EXT-X-ENDLIST" {
            pieces.ended = true;
        } else if !line.starts_with('#') {
            match bandwidth.take() {
                Some(bandwidth) => variants.push(Variant { bandwidth, url: join(line)? }),
                None => pieces.urls.push(join(line)?),
            }
        }
    }
    Ok(if variants.is_empty() { List::Pieces(pieces) } else { List::Variants(variants) })
}

/// The value of `key` in an attribute list: `KEY=value,KEY="a, b"`.
fn attribute<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {
    let mut rest = attrs;
    while !rest.is_empty() {
        let (name, after) = rest.split_once('=')?;
        let (value, next) = match after.strip_prefix('"') {
            Some(quoted) => {
                let end = quoted.find('"')?;
                (&quoted[..end], quoted[end + 1..].trim_start_matches(','))
            }
            None => after.split_once(',').unwrap_or((after, "")),
        };
        if name.trim() == key {
            return Some(value);
        }
        rest = next;
    }
    None
}

/// Bits a second, at most, of the variant chosen when there are better.
const BEST_BANDWIDTH: u32 = 320_000;

/// The best variant up to [`BEST_BANDWIDTH`], else the smallest.
fn choose(variants: &[Variant]) -> Option<&Variant> {
    variants
        .iter()
        .filter(|v| v.bandwidth <= BEST_BANDWIDTH)
        .max_by_key(|v| v.bandwidth)
        .or_else(|| variants.iter().min_by_key(|v| v.bandwidth))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Codec {
    Aac,
    Mp3,
}

impl Codec {
    /// The extension the decoder knows the codec by.
    pub(crate) fn hint(self) -> &'static str {
        match self {
            Codec::Aac => "aac",
            Codec::Mp3 => "mp3",
        }
    }
}

/// The sound in a piece, and its codec.
fn audio(piece: &[u8]) -> Result<(Codec, Vec<u8>), String> {
    const TS: usize = 188;
    if piece.first() == Some(&0x47) && piece.get(TS).is_none_or(|&b| b == 0x47) {
        return transport_stream(piece);
    }
    let sound = without_id3(piece);
    match sound {
        [0xFF, b, ..] if b & 0xF6 == 0xF0 => Ok((Codec::Aac, sound.to_vec())),
        [0xFF, b, ..] if b & 0xE0 == 0xE0 => Ok((Codec::Mp3, sound.to_vec())),
        _ => Err("an HLS piece of unknown format".into()),
    }
}

/// Skips the ID3 tags a bare piece starts with (its time on the station).
fn without_id3(mut bytes: &[u8]) -> &[u8] {
    while let [b'I', b'D', b'3', _, _, flags, s0, s1, s2, s3, ..] = *bytes {
        let size = [s0, s1, s2, s3].iter().fold(0usize, |n, &b| n << 7 | (b & 0x7F) as usize);
        let footer = if flags & 0x10 != 0 { 10 } else { 0 };
        bytes = bytes.get(10 + size + footer..).unwrap_or_default();
    }
    bytes
}

/// The first audio stream of an MPEG-TS piece: its program is named in
/// the program table (PID 0), its streams in the program's own table.
fn transport_stream(piece: &[u8]) -> Result<(Codec, Vec<u8>), String> {
    let mut program = None;
    let mut audio: Option<(u16, Codec)> = None;
    let mut sound = Vec::new();
    for packet in piece.as_chunks::<188>().0 {
        if packet[0] != 0x47 {
            return Err("a broken MPEG-TS piece".into());
        }
        let starts = packet[1] & 0x40 != 0;
        let pid = u16::from_be_bytes([packet[1] & 0x1F, packet[2]]);
        let payload = match (packet[3] >> 4) & 3 {
            1 => &packet[4..],
            3 => packet.get(5 + packet[4] as usize..).unwrap_or_default(),
            _ => continue,
        };
        if pid == 0 && starts {
            program = section(payload).and_then(program_table);
        } else if Some(pid) == program && starts && audio.is_none() {
            audio = section(payload).and_then(stream_table);
        } else if audio.is_some_and(|(a, _)| a == pid) {
            sound.extend_from_slice(if starts { pes_payload(payload) } else { payload });
        }
    }
    audio.map(|(_, codec)| (codec, sound)).ok_or_else(|| "no AAC or MP3 in the MPEG-TS piece".into())
}

/// A table section, from its table id to its CRC.
fn section(payload: &[u8]) -> Option<&[u8]> {
    let s = payload.get(1 + *payload.first()? as usize..)?;
    let len = u16::from_be_bytes([*s.get(1)? & 0x0F, *s.get(2)?]) as usize;
    s.get(..3 + len)
}

/// The PID of the first program's table.
fn program_table(s: &[u8]) -> Option<u16> {
    s.get(8..s.len().checked_sub(4)?)?
        .as_chunks::<4>()
        .0
        .iter()
        .find(|e| e[0] != 0 || e[1] != 0)
        .map(|e| u16::from_be_bytes([e[2] & 0x1F, e[3]]))
}

/// The PID and codec of the program's first AAC or MP3 stream.
fn stream_table(s: &[u8]) -> Option<(u16, Codec)> {
    let info = u16::from_be_bytes([*s.get(10)? & 0x0F, *s.get(11)?]) as usize;
    let mut streams = s.get(12 + info..s.len().checked_sub(4)?)?;
    while let [kind, p0, p1, i0, i1, ref rest @ ..] = *streams {
        let codec = match kind {
            0x0F => Some(Codec::Aac),
            0x03 | 0x04 => Some(Codec::Mp3),
            _ => None,
        };
        if let Some(codec) = codec {
            return Some((u16::from_be_bytes([p0 & 0x1F, p1]), codec));
        }
        streams = rest.get(u16::from_be_bytes([i0 & 0x0F, i1]) as usize..)?;
    }
    None
}

/// The sound after a PES header.
fn pes_payload(payload: &[u8]) -> &[u8] {
    match payload {
        [0, 0, 1, _, _, _, _, _, len, ..] => payload.get(9 + *len as usize..).unwrap_or_default(),
        _ => payload,
    }
}

/// The largest list and piece read.
const MAX_LIST: u64 = 1 << 20;
const MAX_PIECE: u64 = 16 << 20;
/// Pieces of a live list played before its newest, so the player starts
/// with something read ahead, as the HLS standard asks.
const LIVE_BEHIND: usize = 3;
/// Target durations a live list may go without a new piece.
const PATIENCE: u32 = 3;

/// The sound of an HLS list, piece after piece, as one stream.
pub(crate) struct Live {
    agent: ureq::Agent,
    sent: BTreeMap<String, String>,
    list: Url,
    queue: VecDeque<Url>,
    /// The sequence number of the next piece not yet queued.
    next: u64,
    target: Duration,
    ended: bool,
    codec: Codec,
    piece: Cursor<Vec<u8>>,
}

/// An opened HLS stream: its sound, codec and kilobits a second.
pub(crate) struct Opened {
    pub live: Live,
    pub codec: Codec,
    pub bandwidth: Option<u32>,
}

impl Live {
    /// Opens the list `text` read from `url` and reads its first piece.
    pub(crate) fn open(agent: ureq::Agent, sent: &BTreeMap<String, String>, url: &str, text: &str) -> Result<Opened, String> {
        let base = Url::parse(url).map_err(|e| e.to_string())?;
        let get = |url: &Url, max| fetch(&agent, sent, url, max);
        let (list, pieces, bandwidth) = match parse(text, &base)? {
            List::Pieces(pieces) => (base, pieces, None),
            List::Variants(variants) => {
                let variant = choose(&variants).ok_or("an HLS list with no streams")?;
                let text = popamp_core::text::decode_lossy(&get(&variant.url, MAX_LIST)?);
                match parse(&text, &variant.url)? {
                    List::Pieces(pieces) => (variant.url.clone(), pieces, (variant.bandwidth > 0).then_some(variant.bandwidth / 1000)),
                    List::Variants(_) => return Err("an HLS list of lists of lists".into()),
                }
            }
        };
        let skip = if pieces.ended { 0 } else { pieces.urls.len().saturating_sub(LIVE_BEHIND) };
        let first = pieces.urls.get(skip).ok_or("an HLS list with no pieces")?;
        let (codec, sound) = audio(&get(first, MAX_PIECE)?)?;
        let live = Live {
            next: pieces.first + pieces.urls.len() as u64,
            queue: pieces.urls[skip + 1..].iter().cloned().collect(),
            agent,
            sent: sent.clone(),
            list,
            target: pieces.target,
            ended: pieces.ended,
            codec,
            piece: Cursor::new(sound),
        };
        Ok(Opened { codec, bandwidth, live })
    }

    /// Loads the next piece; false when a recording has ended.
    fn next_piece(&mut self) -> Result<bool, String> {
        let mut waited = Duration::ZERO;
        loop {
            if let Some(url) = self.queue.pop_front() {
                let (codec, sound) = audio(&fetch(&self.agent, &self.sent, &url, MAX_PIECE)?)?;
                if codec != self.codec {
                    return Err("the HLS stream changed its codec".into());
                }
                self.piece = Cursor::new(sound);
                return Ok(true);
            }
            if self.ended {
                return Ok(false);
            }
            if waited > self.target * PATIENCE {
                return Err("the HLS stream sends no more".into());
            }
            if waited > Duration::ZERO || self.queue.is_empty() {
                self.refresh()?;
            }
            if self.queue.is_empty() {
                let pause = self.target / 2;
                std::thread::sleep(pause);
                waited += pause;
            }
        }
    }

    /// Reads the list again and queues the pieces added to it.
    fn refresh(&mut self) -> Result<(), String> {
        let text = popamp_core::text::decode_lossy(&fetch(&self.agent, &self.sent, &self.list, MAX_LIST)?);
        let List::Pieces(pieces) = parse(&text, &self.list)? else {
            return Err("the HLS list became a list of lists".into());
        };
        let end = pieces.first + pieces.urls.len() as u64;
        let known = self.next.saturating_sub(pieces.first) as usize;
        self.queue.extend(pieces.urls.into_iter().skip(known));
        self.next = self.next.max(end);
        self.target = pieces.target;
        self.ended = pieces.ended;
        Ok(())
    }
}

impl Read for Live {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let n = self.piece.read(buf)?;
            if n > 0 || buf.is_empty() {
                return Ok(n);
            }
            if !self.next_piece().map_err(io::Error::other)? {
                return Ok(0);
            }
        }
    }
}

fn fetch(agent: &ureq::Agent, sent: &BTreeMap<String, String>, url: &Url, max: u64) -> Result<Vec<u8>, String> {
    let request = sent.iter().fold(agent.get(url.as_str()), |r, (k, v)| r.set(k, v));
    let resp = request.call().map_err(|e| format!("cannot connect: {e}"))?;
    let mut bytes = Vec::new();
    resp.into_reader().take(max).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://radio.example/live/index.m3u8?token=1").unwrap()
    }

    #[test]
    fn a_list_of_pieces_gives_their_addresses_from_the_list() {
        let text = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:120\n\
                    #EXTINF:6.0,\npiece120.ts\n#EXTINF:6.0,\n/other/piece121.aac\n#EXTINF:6.0,\nhttps://cdn.example/p122.ts\n";
        let List::Pieces(pieces) = parse(text, &base()).unwrap() else { panic!("pieces") };
        assert_eq!(pieces.first, 120);
        assert_eq!(pieces.target, Duration::from_secs(6));
        assert!(!pieces.ended);
        let urls: Vec<&str> = pieces.urls.iter().map(Url::as_str).collect();
        assert_eq!(
            urls,
            ["https://radio.example/live/piece120.ts", "https://radio.example/other/piece121.aac", "https://cdn.example/p122.ts"]
        );
    }

    #[test]
    fn a_list_of_lists_is_read_for_the_best_up_to_320_kbps() {
        let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=64000,CODECS=\"mp4a.40.5\"\nlow.m3u8\n\
                    #EXT-X-STREAM-INF:CODECS=\"mp4a.40.2,avc1.4d401f\",BANDWIDTH=2500000\nvideo.m3u8\n\
                    #EXT-X-STREAM-INF:BANDWIDTH=128000\nmid.m3u8\n";
        let List::Variants(variants) = parse(text, &base()).unwrap() else { panic!("variants") };
        assert_eq!(variants.iter().map(|v| v.bandwidth).collect::<Vec<_>>(), [64_000, 2_500_000, 128_000]);
        assert_eq!(choose(&variants).unwrap().url.as_str(), "https://radio.example/live/mid.m3u8");
        assert_eq!(choose(&variants[1..2]).unwrap().bandwidth, 2_500_000, "only one, too big: still played");
    }

    #[test]
    fn a_plain_playlist_an_encrypted_list_and_fmp4_are_not_played() {
        assert!(parse("#EXTM3U\n#EXTINF:-1,Radio\nhttp://radio.example:8000/\n", &base()).is_err());
        let key = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\np.ts\n";
        assert_eq!(parse(key, &base()), Err("encrypted HLS is not played".into()));
        let open = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-KEY:METHOD=NONE\np.ts\n#EXT-X-ENDLIST\n";
        assert!(matches!(parse(open, &base()), Ok(List::Pieces(Pieces { ended: true, .. }))));
        assert!(parse("#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MAP:URI=\"init.mp4\"\np.m4s\n", &base()).is_err());
    }

    #[test]
    fn an_m3u8_address_or_an_hls_type_may_be_a_list() {
        assert!(may_be_list("application/octet-stream", "https://r.example/live.M3U8?t=1"));
        assert!(may_be_list("application/vnd.apple.mpegurl", "https://r.example/live"));
        assert!(!may_be_list("audio/mpeg", "https://r.example/stream.mp3"));
    }

    /// ADTS frames of silence, the codec's own sync word at each.
    const AAC: [u8; 9] = [0xFF, 0xF1, 0x50, 0x80, 0x01, 0x3F, 0xFC, 0x21, 0x00];

    fn packet(pid: u16, starts: bool, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0x47, (pid >> 8) as u8 | if starts { 0x40 } else { 0 }, pid as u8, 0x10];
        p.extend_from_slice(payload);
        assert!(p.len() <= 188);
        // Short payloads are padded in the adaptation field.
        let pad = 188 - p.len();
        if pad > 0 {
            p[3] = 0x30;
            let mut field = vec![(pad - 1) as u8];
            if pad > 1 {
                field.push(0);
                field.resize(pad, 0xFF);
            }
            p.splice(4..4, field);
        }
        p
    }

    fn table(id: u8, body: &[u8]) -> Vec<u8> {
        let len = body.len() + 5 + 4;
        let mut s = vec![0, id, 0xB0 | (len >> 8) as u8, len as u8, 0, 1, 0xC1, 0, 0];
        s.extend_from_slice(body);
        s.extend_from_slice(&[0; 4]);
        s
    }

    /// A piece: the program table, a program with a video and an AAC
    /// stream, the sound in two PES packets, the second in two parts.
    fn piece() -> Vec<u8> {
        let pat = table(0, &[0, 1, 0xE1, 0x00]);
        let pmt = table(2, &[0xE1, 0x01, 0xF0, 0, 0x1B, 0xE1, 0x01, 0xF0, 0, 0x0F, 0xE1, 0x02, 0xF0, 0]);
        let pes = |data: &[u8]| [&[0, 0, 1, 0xC0, 0, 0, 0x80, 0x80, 5, 0x21, 0, 1, 0, 1][..], data].concat();
        [
            packet(0, true, &pat),
            packet(0x100, true, &pmt),
            packet(0x101, true, b"video"),
            packet(0x102, true, &pes(&AAC)),
            packet(0x102, true, &pes(&AAC[..4])),
            packet(0x102, false, &AAC[4..]),
        ]
        .concat()
    }

    #[test]
    fn the_sound_is_taken_out_of_an_mpeg_ts_piece() {
        assert_eq!(audio(&piece()), Ok((Codec::Aac, [AAC, AAC].concat())));
    }

    #[test]
    fn a_bare_piece_is_played_without_its_id3_tag() {
        let id3 = [b'I', b'D', b'3', 4, 0, 0, 0, 0, 0, 3, b'a', b'b', b'c'];
        assert_eq!(audio(&[&id3[..], &AAC].concat()), Ok((Codec::Aac, AAC.to_vec())));
        let mp3 = [0xFF, 0xFB, 0x90, 0x64, 0];
        assert_eq!(audio(&mp3), Ok((Codec::Mp3, mp3.to_vec())));
        assert!(audio(b"<html>").is_err());
    }
}
