//! HTTP / SHOUTcast / Icecast streams with inline ICY metadata.

use crate::prefetch::{Link, LinkState, Prefetch};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::num::NonZeroU32;
use std::sync::Arc;
use symphonia::core::io::{MediaSource, ReadOnlySource};

#[derive(Debug, Clone, Default)]
pub struct StreamHeaders {
    pub name: Option<String>,
    pub genre: Option<String>,
    pub url: Option<String>,
    pub bitrate: Option<u32>,
    pub content_type: String,
    /// The file extension the stream is recorded with; none for a codec
    /// that cannot be recorded.
    pub record_as: Option<&'static str>,
}

/// Latest `StreamTitle` seen in the stream; the engine polls it.
pub type TitleSlot = Arc<Mutex<Option<String>>>;

/// What the engine follows of a stream as it plays: its song titles and
/// its recording.
#[derive(Clone, Default)]
pub struct Slots {
    pub title: TitleSlot,
    pub recording: Recording,
}

/// The file a stream's bytes are copied to as they play, while the user
/// records it: the station's own MP3 or AAC, as it was sent.
#[derive(Clone, Default)]
pub struct Recording(Arc<Mutex<Copy>>);

#[derive(Default)]
struct Copy {
    to: Option<std::fs::File>,
    failed: Option<String>,
}

impl Recording {
    /// Records into `to` from now on, or stops with `None`.
    pub fn set(&self, to: Option<std::fs::File>) {
        *self.0.lock() = Copy { to, failed: None };
    }

    /// Why recording stopped on its own (a full disk), once.
    pub fn failure(&self) -> Option<String> {
        self.0.lock().failed.take()
    }

    fn copy(&self, bytes: &[u8]) {
        let mut copy = self.0.lock();
        if let Some(Err(e)) = copy.to.as_mut().map(|f| f.write_all(bytes)) {
            *copy = Copy { to: None, failed: Some(e.to_string()) };
        }
    }
}

/// A stream's reader that copies what is read to its [`Recording`].
struct Recorded<R> {
    inner: R,
    recording: Recording,
}

impl<R: Read> Read for Recorded<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.recording.copy(&buf[..n]);
        Ok(n)
    }
}

/// The codecs whose stream, cut anywhere, still plays from a file: the
/// decoder finds the next frame. Ogg, Opus and FLAC need their headers.
fn recordable(ext: Option<&'static str>) -> Option<&'static str> {
    ext.filter(|e| matches!(*e, "mp3" | "aac"))
}

/// Strips ICY metadata blocks interleaved every `metaint` bytes.
struct IcyReader<R> {
    inner: R,
    metaint: usize,
    until_meta: usize,
    title: TitleSlot,
}

impl<R: Read> Read for IcyReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.metaint == 0 {
            return self.inner.read(buf);
        }
        if self.until_meta == 0 {
            let mut len = [0u8; 1];
            if self.inner.read(&mut len)? == 0 {
                return Ok(0);
            }
            let meta_len = len[0] as usize * 16;
            if meta_len > 0 {
                let mut meta = vec![0u8; meta_len];
                self.inner.read_exact(&mut meta)?;
                if let Some(t) = parse_stream_title(&meta) {
                    *self.title.lock() = Some(t);
                }
            }
            self.until_meta = self.metaint;
        }
        let want = buf.len().min(self.until_meta);
        let n = self.inner.read(&mut buf[..want])?;
        self.until_meta -= n;
        Ok(n)
    }
}

pub fn parse_stream_title(meta: &[u8]) -> Option<String> {
    let text = popamp_core::text::decode_lossy(meta);
    let text = text.trim_end_matches('\0');
    let start = text.find("StreamTitle='")? + "StreamTitle='".len();
    let rest = &text[start..];
    // The value ends at "';" (titles may contain single quotes).
    let end = rest.find("';").or_else(|| rest.rfind('\''))?;
    let title = rest[..end].trim();
    (!title.is_empty()).then(|| title.to_string())
}

/// An opened stream: media source, format hint, headers and its slots.
pub type Opened = (Box<dyn MediaSource>, Option<&'static str>, StreamHeaders, Slots);

/// Connects to `url`. Returns a media source, an extension hint and headers.
/// `buffer_s` seconds are gathered before it plays. `link` follows the
/// connection: connecting, gathering, lost.
pub fn open(url: &str, sent: &BTreeMap<String, String>, proxy: &str, buffer_s: NonZeroU32, link: Arc<LinkState>) -> Result<Opened, String> {
    link.set(Some(Link::Connecting));
    let opened = connect(url, sent, proxy, buffer_s, link.clone());
    if opened.is_err() {
        link.set(None); // the error says why
    }
    opened
}

fn connect(url: &str, sent: &BTreeMap<String, String>, proxy: &str, buffer_s: NonZeroU32, link: Arc<LinkState>) -> Result<Opened, String> {
    let mut builder = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout_read(std::time::Duration::from_secs(20))
        .user_agent(concat!("Popamp/", env!("CARGO_PKG_VERSION")));
    if !proxy.trim().is_empty() {
        let p = ureq::Proxy::new(proxy.trim()).map_err(|e| format!("bad proxy: {e}"))?;
        builder = builder.proxy(p);
    }
    let agent = builder.build();
    let request = sent.iter().fold(agent.get(url).set("Icy-MetaData", "1"), |r, (k, v)| r.set(k, v));
    let resp = request.call().map_err(|e| format!("cannot connect: {e}"))?;
    let header = |k: &str| resp.header(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    // Radio sends no length; a file on a web server does.
    let endless = header("content-length").is_none();
    let headers = StreamHeaders {
        name: header("icy-name"),
        genre: header("icy-genre"),
        url: header("icy-url"),
        bitrate: header("icy-br").and_then(|b| b.split(',').next().and_then(|v| v.trim().parse().ok())),
        content_type: resp.content_type().to_ascii_lowercase(),
        record_as: None,
    };
    // A web page (a video site without its plug-in) is a link for a
    // plug-in, not a stream.
    if headers.content_type == "text/html" {
        return Err("no plug-in plays this link".into());
    }
    if crate::hls::may_be_list(&headers.content_type, url) {
        let text = popamp_core::text::decode_lossy(&read_body(resp, 1 << 20)?);
        let hls = crate::hls::Live::open(agent, sent, url, &text)?;
        let ext = Some(hls.codec.hint());
        let headers = StreamHeaders { bitrate: hls.bandwidth.or(headers.bitrate), record_as: recordable(ext), ..headers };
        // A list ends only when the station says so; a stall is an error.
        let ahead = read_ahead(hls.live, headers.bitrate, buffer_s, link, false);
        let slots = Slots::default();
        let reader = Recorded { inner: ahead, recording: slots.recording.clone() };
        return Ok((Box::new(ReadOnlySource::new(reader)), ext, headers, slots));
    }
    let metaint: usize = header("icy-metaint").and_then(|v| v.parse().ok()).unwrap_or(0);
    let ext = match headers.content_type.as_str() {
        "audio/mpeg" | "audio/mp3" => Some("mp3"),
        "audio/aac" | "audio/aacp" | "audio/x-aac" => Some("aac"),
        "audio/ogg" | "application/ogg" | "audio/vorbis" | "audio/opus" => Some("ogg"),
        "audio/flac" | "audio/x-flac" => Some("flac"),
        "audio/wav" | "audio/x-wav" | "audio/wave" => Some("wav"),
        _ => url.rsplit('.').next().and_then(|e| match e.to_ascii_lowercase().as_str() {
            "mp3" => Some("mp3"),
            "ogg" | "oga" | "opus" => Some("ogg"),
            "aac" => Some("aac"),
            "flac" => Some("flac"),
            _ => None,
        }),
    };
    let headers = StreamHeaders { record_as: recordable(ext), ..headers };
    let slots = Slots::default();
    // Titles are read from the bytes as they play, not as they arrive.
    let ahead = read_ahead(resp.into_reader(), headers.bitrate, buffer_s, link, endless);
    let sound = IcyReader { inner: ahead, metaint, until_meta: metaint, title: slots.title.clone() };
    let reader = Recorded { inner: sound, recording: slots.recording.clone() };
    Ok((Box::new(ReadOnlySource::new(reader)), ext, headers, slots))
}

/// Seconds read ahead at most (or two buffers, if more), filled when the
/// server sends faster than it plays (many send a burst on connecting).
const READ_AHEAD_S: usize = 30;
/// Guessed when the server does not say its bitrate.
const DEFAULT_KBPS: u32 = 128;

fn read_ahead(inner: impl Read + Send + 'static, kbps: Option<u32>, buffer_s: NonZeroU32, link: Arc<LinkState>, endless: bool) -> Prefetch {
    let bytes_per_s = kbps.unwrap_or(DEFAULT_KBPS).clamp(32, 1536) as usize * 1000 / 8;
    let buffer_s = buffer_s.get() as usize;
    Prefetch::spawn(inner, bytes_per_s * READ_AHEAD_S.max(2 * buffer_s), bytes_per_s * buffer_s, link, endless)
}

/// An HTTP client for small downloads, through `proxy` when set.
fn agent(proxy: &str, timeout_s: u64) -> Result<ureq::Agent, String> {
    let mut builder = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(timeout_s))
        .user_agent(concat!("Popamp/", env!("CARGO_PKG_VERSION")));
    if !proxy.trim().is_empty() {
        builder = builder.proxy(ureq::Proxy::new(proxy.trim()).map_err(|e| e.to_string())?);
    }
    Ok(builder.build())
}

fn read_body(resp: ureq::Response, max: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    resp.into_reader().take(max).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// Downloads a small text resource (remote playlists).
pub fn fetch_text(url: &str, proxy: &str) -> Result<String, String> {
    Ok(popamp_core::text::decode_lossy(&fetch_bytes(url, proxy, 1 << 20)?))
}

/// Downloads at most `max` bytes from `url`.
pub fn fetch_bytes(url: &str, proxy: &str, max: u64) -> Result<Vec<u8>, String> {
    let resp = agent(proxy, 60)?.get(url).call().map_err(|e| e.to_string())?;
    read_body(resp, max)
}

/// POSTs a JSON body (a GraphQL query, say) and parses the JSON reply.
pub fn post_json(url: &str, proxy: &str, body: &serde_json::Value) -> Result<serde_json::Value, String> {
    let resp =
        agent(proxy, 30)?.post(url).set("Content-Type", "application/json").send_string(&body.to_string()).map_err(|e| e.to_string())?;
    serde_json::from_slice(&read_body(resp, 4 << 20)?).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icy_title_parsing() {
        assert_eq!(parse_stream_title(b"StreamTitle='Artist - It's Song';StreamUrl='';\0\0").as_deref(), Some("Artist - It's Song"));
        assert_eq!(parse_stream_title(b"StreamTitle='';"), None);
        assert_eq!(parse_stream_title(b"garbage"), None);
    }

    #[test]
    fn strips_metadata_blocks() {
        let mut data = b"abcd".to_vec();
        let meta = b"StreamTitle='X';";
        data.push(1); // 16 bytes of metadata follow
        data.extend_from_slice(meta);
        data.extend_from_slice(b"efgh");
        data.push(0);
        data.extend_from_slice(b"ij");
        let title: TitleSlot = Default::default();
        let mut r = IcyReader { inner: &data[..], metaint: 4, until_meta: 4, title: title.clone() };
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abcdefghij");
        assert_eq!(title.lock().as_deref(), Some("X"));
    }

    #[test]
    fn a_recording_holds_the_sound_read_while_on_without_the_titles() {
        let data = [&b"ab"[..], &[1], b"StreamTitle='X';", b"cd"].concat();
        let recording = Recording::default();
        let icy = IcyReader { inner: &data[..], metaint: 2, until_meta: 2, title: TitleSlot::default() };
        let mut r = Recorded { inner: icy, recording: recording.clone() };
        r.read_exact(&mut [0; 2]).unwrap();
        let path = std::env::temp_dir().join(format!("popamp-stream-{}-recording", std::process::id()));
        recording.set(Some(std::fs::File::create(&path).unwrap()));
        r.read_to_end(&mut Vec::new()).unwrap();
        recording.set(None);
        let written = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(path);
        assert_eq!(written, b"cd");
        assert_eq!(recording.failure(), None);
    }

    /// A connection that sends `n` bytes, then stays silent.
    struct Stalls(usize);

    impl Read for Stalls {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 == 0 {
                std::thread::park();
                return Ok(0);
            }
            let n = buf.len().min(self.0);
            self.0 -= n;
            Ok(n)
        }
    }

    /// Whether a stream that sent `sent` bytes starts playing.
    fn plays_after(sent: usize, kbps: u32, buffer_s: u32) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut ahead = read_ahead(Stalls(sent), Some(kbps), NonZeroU32::new(buffer_s).unwrap(), Arc::default(), true);
            let _ = tx.send(ahead.read(&mut [0u8; 64]).is_ok());
        });
        rx.recv_timeout(std::time::Duration::from_millis(300)).unwrap_or(false)
    }

    #[test]
    fn a_stream_plays_once_the_set_seconds_are_gathered() {
        // 32 kbps is 4000 bytes a second.
        assert!(!plays_after(3 * 4000 - 1, 32, 3));
        assert!(plays_after(3 * 4000, 32, 3));
        assert!(plays_after(4000, 32, 1));
    }
}
