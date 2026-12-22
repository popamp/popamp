//! A plug-in for the host's tests: a source with `fixtures/test`, where
//! the path of a location under `https://test.invalid/` says what to do,
//! a dsp with `fixtures/test-dsp`, where its `mode` setting does, a
//! visual with `fixtures/test-visual`, a decoder with
//! `fixtures/test-decoder`, a broadcast with `fixtures/test-broadcast`
//! and a panel with `fixtures/test-panel`, where a track's title says
//! what to do.

use extism_pdk::*;
use popamp_plugin_api::{
    bytes_of, config as keys, samples_of, Browse, Contents, ExecOutput, ExecRequest, FileData, FileInfo, Folder, Format, HttpResponse,
    Listing, Play, Range, ReadRequest, Stream, Track, TrackMeta, VERSION,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

#[host_fn]
extern "ExtismHost" {
    fn popamp_exec(req: Json<ExecRequest>) -> Json<ExecOutput>;
    fn popamp_now() -> Json<u64>;
    fn popamp_http(req: Json<popamp_plugin_api::HttpRequest>) -> Json<HttpResponse>;
    fn popamp_list(path: Json<String>) -> Json<Listing>;
    fn popamp_read(req: Json<ReadRequest>) -> Json<FileData>;
    fn popamp_input(req: Json<Range>) -> Vec<u8>;
    fn popamp_state_get() -> String;
    fn popamp_stream_open(req: Json<popamp_plugin_api::StreamOpen>) -> Json<popamp_plugin_api::Opened>;
    fn popamp_stream_write(input: Vec<u8>) -> Json<popamp_plugin_api::Sent>;
    fn popamp_stream_read(handle: Json<u32>) -> Json<popamp_plugin_api::Received>;
    fn popamp_stream_close(handle: Json<u32>);
    fn popamp_state_set(value: String);
    fn popamp_off_air(why: String);
    fn popamp_publish(p: Json<popamp_plugin_api::Publish>) -> Json<popamp_plugin_api::Done>;
    fn popamp_timer(t: Json<popamp_plugin_api::SetTimer>) -> Json<popamp_plugin_api::Done>;
}

fn path(location: &str) -> &str {
    location.strip_prefix("https://test.invalid").unwrap_or(location)
}

fn exec(command: &str, vars: &[(&str, &str)]) -> Result<ExecOutput, Error> {
    let vars: BTreeMap<String, String> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    Ok(unsafe { popamp_exec(Json(ExecRequest { command: command.into(), vars }))? }.0)
}

/// The error `popamp_http` answers for `url`, as this plug-in's own.
fn http_error(url: &str) -> Result<Play, Error> {
    let req = popamp_plugin_api::HttpRequest { method: "GET".into(), url: url.into(), headers: BTreeMap::new(), body: None };
    let out = unsafe { popamp_http(Json(req))? }.0;
    Err(Error::msg(out.error.unwrap_or_else(|| "no error".into())))
}

/// What the first file of the first folder the user allowed says.
fn first_file() -> Result<String, Error> {
    let roots = unsafe { popamp_list(Json(String::new()))? }.0;
    let root = roots.entries.first().ok_or_else(|| Error::msg("no folders"))?;
    let files = unsafe { popamp_list(Json(root.path.clone()))? }.0;
    let file = files.entries.first().ok_or_else(|| Error::msg("no files"))?;
    let data = unsafe { popamp_read(Json(ReadRequest { path: file.path.clone(), offset: 0, length: 100 }))? }.0;
    Ok(String::from_utf8_lossy(&data.data).into_owned())
}

#[plugin_fn]
pub fn api_version(_: String) -> FnResult<Json<popamp_plugin_api::Version>> {
    Ok(Json(VERSION))
}

/// A catalog: Jazz given opened, Rock to open later, in two parts.
#[plugin_fn]
pub fn browse(Json(ask): Json<Browse>) -> FnResult<Json<Contents>> {
    let station = |id: &str| Track {
        location: format!("test:{id}"),
        meta: TrackMeta { title: Some(format!("Station {id}")), ..TrackMeta::default() },
    };
    let rock = |more: Option<&str>| match more {
        None => Contents { tracks: vec![station("rock/1"), station("rock/2")], more: Some("2".into()), ..Contents::default() },
        Some(_) => Contents { tracks: vec![station("rock/3")], ..Contents::default() },
    };
    Ok(Json(match ask.node.as_str() {
        "" => Contents {
            folders: vec![
                Folder {
                    id: "jazz".into(),
                    title: "Jazz".into(),
                    contents: Some(Contents { tracks: vec![station("jazz/1")], ..Contents::default() }),
                },
                Folder { id: "rock".into(), title: "Rock".into(), contents: ask.whole.then(|| rock(None)) },
            ],
            ..Contents::default()
        },
        "rock" => rock(ask.more.as_deref()),
        other => return Err(WithReturnCode::new(Error::msg(format!("no folder {other}")), 1)),
    }))
}

#[plugin_fn]
pub fn expand(Json(location): Json<String>) -> FnResult<Json<Option<Vec<Track>>>> {
    Ok(Json((path(&location) == "/list").then(|| {
        (1..=2)
            .map(|i| Track {
                location: format!("{location}/{i}"),
                meta: TrackMeta { title: Some(format!("Track {i}")), length_ms: Some(i * 1000), ..TrackMeta::default() },
            })
            .collect()
    })))
}

#[plugin_fn]
pub fn describe(Json(location): Json<String>) -> FnResult<Json<Option<TrackMeta>>> {
    Ok(Json(
        (path(&location) != "/untagged").then(|| TrackMeta { title: Some(format!("Title of {}", path(&location))), ..Default::default() }),
    ))
}

#[plugin_fn]
pub fn open(Json(location): Json<String>) -> FnResult<Json<Play>> {
    let play = match path(&location) {
        // The settings and the proxy reach the plug-in as its config.
        "/config" => {
            let greeting = config::get("greeting")?.unwrap_or_default();
            let proxy = config::get(keys::PROXY)?.unwrap_or_default();
            Play::http(format!("http://{greeting}/{proxy}"))
        }
        "/now" => Play::http(format!("http://now/{}", unsafe { popamp_now()? }.0)),
        // Asks a program for the rate, then plays 4 frames of silence.
        "/pipe" => {
            let out = exec("rate", &[("rate", "44100")])?;
            if let Some(e) = out.error {
                return Err(WithReturnCode::new(Error::msg(e), 1));
            }
            Play::Pipe {
                command: "silence".into(),
                vars: BTreeMap::new(),
                rate: out.stdout.trim().parse()?,
                seekable: false,
                tags: TrackMeta { title: Some("Piped".into()), ..Default::default() },
            }
        }
        // A program that does not stop is stopped when the call's time is up.
        "/slow" => {
            let out = exec("slow", &[])?;
            return Err(WithReturnCode::new(Error::msg(out.error.unwrap_or_default()), 1));
        }
        "/forbidden" => {
            exec("rm", &[])?;
            unreachable!("the host refuses rm")
        }
        "/option" => {
            exec("rate", &[("rate", "--help")])?;
            unreachable!("the host refuses an option as a value")
        }
        "/extra" => {
            exec("rate", &[("rate", "1"), ("more", "x")])?;
            unreachable!("the host refuses a value the command has no place for")
        }
        "/files" => match first_file() {
            Ok(text) => Play::http(format!("http://files/{text}")),
            Err(e) => return Err(WithReturnCode::new(e, 1)),
        },
        "/net-refused" => return Err(WithReturnCode::new(http_error("https://not-listed.invalid/").unwrap_err(), 1)),
        "/net-listed" => return Err(WithReturnCode::new(http_error("https://test.invalid/").unwrap_err(), 1)),
        // The runtime's own HTTP, with a host the manifest lists.
        "/extism-http" => {
            let req = extism_pdk::HttpRequest::new("https://test.invalid/");
            let e = http::request::<()>(&req, None).err().unwrap_or_else(|| Error::msg("it was let through"));
            return Err(WithReturnCode::new(e, 1));
        }
        // A source has no file to read.
        "/input" => return Err(WithReturnCode::new(input(0, 4).unwrap_err(), 1)),
        "/trap" => panic!("a bug in the plug-in"),
        "/loop" => loop {
            std::hint::black_box(());
        },
        other => return Err(WithReturnCode::new(Error::msg(format!("no track at {other}")), 1)),
    };
    Ok(Json(play))
}

/// The rate of the last `reset`.
static RATE: AtomicU32 = AtomicU32::new(0);

#[plugin_fn]
pub fn reset(Json(format): Json<Format>) -> FnResult<()> {
    RATE.store(format.rate, Ordering::Relaxed);
    Ok(())
}

#[plugin_fn]
pub fn process(block: Vec<u8>) -> FnResult<Vec<u8>> {
    let mut samples = samples_of(&block);
    match config::get("mode")?.unwrap_or_default().as_str() {
        "gain" => {
            let gain: f32 = config::get("gain")?.unwrap_or_default().parse()?;
            samples.iter_mut().for_each(|s| *s *= gain);
        }
        // Every sample is the rate it was told.
        "rate" => samples.fill(RATE.load(Ordering::Relaxed) as f32),
        "short" => samples.truncate(1),
        "trap" => panic!("a bug in the plug-in"),
        "loop" => loop {
            std::hint::black_box(());
        },
        other => return Err(WithReturnCode::new(Error::msg(format!("no mode {other:?}")), 1)),
    }
    Ok(bytes_of(&samples))
}

/// The answer of a visual plug-in; `fixtures/test-visual` selects it.
#[plugin_fn]
pub fn scene(_: Vec<u8>) -> FnResult<String> {
    Ok(r#"{"data_bytes":4,"passes":[{"shader":"x"}]}"#.to_string())
}

/// `echo` gives back the first four bytes; `hang` never answers.
#[plugin_fn]
pub fn frame(input: Vec<u8>) -> FnResult<Vec<u8>> {
    if config::get("mode")?.unwrap_or_default() == "hang" {
        loop {
            std::hint::black_box(0);
        }
    }
    Ok(input[..4].to_vec())
}

// The decoder plays `.ptest` files: a u32 rate, then mono f32 samples,
// all little-endian. Its `mode` setting says how it misbehaves.

/// Frames of the file, and the next one to give.
static FRAMES: AtomicU64 = AtomicU64::new(0);
static POS: AtomicU64 = AtomicU64::new(0);

fn input(offset: u64, length: u32) -> Result<Vec<u8>, Error> {
    unsafe { popamp_input(Json(Range { offset, length })) }
}

#[plugin_fn]
pub fn open_file(Json(file): Json<FileInfo>) -> FnResult<Json<Stream>> {
    let head = input(0, 4)?;
    let rate = u32::from_le_bytes(head.try_into().map_err(|_| Error::msg("no rate"))?);
    let frames = file.size.saturating_sub(4) / 4;
    FRAMES.store(frames, Ordering::Relaxed);
    POS.store(0, Ordering::Relaxed);
    let tags = TrackMeta {
        title: Some(format!("A .{} file", file.extension)),
        codec: Some("TEST".into()),
        channels: Some(1),
        sample_rate: Some(rate),
        ..Default::default()
    };
    Ok(Json(Stream { rate, length_ms: Some(frames * 1000 / rate as u64), seekable: true, tags }))
}

#[plugin_fn]
pub fn decode(_: Vec<u8>) -> FnResult<Vec<u8>> {
    match config::get("mode")?.unwrap_or_default().as_str() {
        "trap" => panic!("a bug in the plug-in"),
        "loop" => loop {
            std::hint::black_box(());
        },
        _ => {}
    }
    let pos = POS.load(Ordering::Relaxed);
    let n = FRAMES.load(Ordering::Relaxed).saturating_sub(pos).min(1024);
    let mono = samples_of(&input(4 + pos * 4, n as u32 * 4)?);
    POS.store(pos + mono.len() as u64, Ordering::Relaxed);
    Ok(bytes_of(&mono.iter().flat_map(|&s| [s, s]).collect::<Vec<f32>>()))
}

#[plugin_fn]
pub fn seek(Json(ms): Json<u64>) -> FnResult<Json<u64>> {
    let rate = u32::from_le_bytes(input(0, 4)?.try_into().map_err(|_| Error::msg("no rate"))?) as u64;
    let pos = (ms * rate / 1000).min(FRAMES.load(Ordering::Relaxed));
    POS.store(pos, Ordering::Relaxed);
    Ok(Json(pos * 1000 / rate))
}

// The broadcast side, `fixtures/test-broadcast`: its `mode` setting says
// how it misbehaves.

#[plugin_fn]
pub fn start(_: Vec<u8>) -> FnResult<()> {
    match config::get("mode")?.unwrap_or_default().as_str() {
        "refuse" => Err(WithReturnCode::new(Error::msg("no server"), 1)),
        _ => Ok(()),
    }
}

#[plugin_fn]
pub fn feed(input: Vec<u8>) -> FnResult<()> {
    let feed = popamp_plugin_api::Feed::from_bytes(&input).map_err(Error::msg)?;
    match config::get("mode")?.unwrap_or_default().as_str() {
        "trap" => panic!("a bug in the plug-in"),
        "hang-up" => {
            unsafe { popamp_off_air("the server hung up".into())? };
            Ok(())
        }
        _ if feed.music.is_empty() => Err(WithReturnCode::new(Error::msg("an empty feed"), 1)),
        _ => Ok(()),
    }
}

#[plugin_fn]
pub fn track(Json(_): Json<TrackMeta>) -> FnResult<()> {
    Ok(())
}

#[plugin_fn]
pub fn stop(_: Vec<u8>) -> FnResult<()> {
    Ok(())
}

/// Asks `popamp_off_air` outside a station.
#[plugin_fn]
pub fn off_air(_: String) -> FnResult<String> {
    unsafe { popamp_off_air("done".into())? };
    Ok(String::new())
}

/// Keeps its input with `popamp_state_set`; `recall` gives back what is kept.
#[plugin_fn]
pub fn remember(value: String) -> FnResult<()> {
    unsafe { popamp_state_set(value)? };
    Ok(())
}

#[plugin_fn]
pub fn recall(_: Vec<u8>) -> FnResult<String> {
    Ok(unsafe { popamp_state_get()? })
}

/// Opens its input, `host:port`, sends `hello` and answers what the
/// server sends back, or the error; gives up after 3 s.
#[plugin_fn]
pub fn relay(address: String) -> FnResult<String> {
    let opened = unsafe { popamp_stream_open(Json(popamp_plugin_api::StreamOpen { address, tls: false }))? }.0;
    if let Some(e) = opened.error {
        return Ok(format!("error: {e}"));
    }
    let h = opened.handle;
    unsafe { popamp_stream_write(popamp_plugin_api::stream_write_bytes(h, b"hello"))? };
    let until = unsafe { popamp_now()? }.0 + 3000;
    let mut got = Vec::new();
    while got.len() < 8 && unsafe { popamp_now()? }.0 < until {
        let r = unsafe { popamp_stream_read(Json(h))? }.0;
        got.extend(r.data);
        if let Some(e) = r.error.filter(|_| got.len() < 8) {
            return Ok(format!("error: {e}"));
        }
    }
    unsafe { popamp_stream_close(Json(h))? };
    Ok(String::from_utf8_lossy(&got).into_owned())
}

/// Tracks this instance heard: what it keeps in its memory between events.
static HEARD: AtomicU32 = AtomicU32::new(0);

fn publish(p: popamp_plugin_api::Publish) -> Result<popamp_plugin_api::Done, Error> {
    Ok(unsafe { popamp_publish(Json(p))? }.0)
}

fn says(word: &str, text: &str) -> popamp_plugin_api::Publish {
    popamp_plugin_api::Publish::default().text(word, text)
}

#[plugin_fn]
pub fn on_load(_: String) -> FnResult<()> {
    publish(says("loaded", &HEARD.load(Ordering::Relaxed).to_string()))?;
    Ok(())
}

/// The title says what to do: `crash`, `refuse` (an error of its own after
/// publishing), `bad` (a value out of range, then what the refusal said),
/// `timer` (one in 100 ms) or `short` (one too short); any other is
/// published with the count of tracks heard.
#[plugin_fn]
pub fn on_track(Json(t): Json<popamp_plugin_api::NowPlaying>) -> FnResult<()> {
    let heard = HEARD.fetch_add(1, Ordering::Relaxed) + 1;
    let title = t.title.unwrap_or_default();
    let timer = |ms| popamp_plugin_api::SetTimer { id: "t".into(), when: popamp_plugin_api::When::After(ms) };
    match title.as_str() {
        "crash" => panic!("a bug in the plug-in"),
        "refuse" => {
            publish(says("title", "not found"))?;
            Err(WithReturnCode::new(Error::msg("no lyrics found"), 1))
        }
        "bad" => {
            let refused = publish(popamp_plugin_api::Publish::default().value("v", 2.0))?;
            publish(says("refused", &refused.error.unwrap_or_default()))?;
            Ok(())
        }
        "timer" | "short" => {
            let done = unsafe { popamp_timer(Json(timer(if title == "timer" { 100 } else { 10 })))? }.0;
            publish(says("timer", &done.error.unwrap_or_else(|| "set".into())))?;
            Ok(())
        }
        _ => {
            let location = t.location.unwrap_or_else(|| "none".into());
            publish(says("title", &format!("{title} #{heard} at {location}")))?;
            Ok(())
        }
    }
}

#[plugin_fn]
pub fn on_state(Json(s): Json<popamp_plugin_api::StateChange>) -> FnResult<()> {
    publish(says("state", &format!("{:?}", s.state)))?;
    Ok(())
}

#[plugin_fn]
pub fn on_timer(Json(t): Json<popamp_plugin_api::Timer>) -> FnResult<()> {
    publish(says("timer", &format!("rang {}", t.id)))?;
    Ok(())
}

#[plugin_fn]
pub fn on_command(Json(c): Json<popamp_plugin_api::PanelCommand>) -> FnResult<()> {
    publish(says("command", &format!("ran {}", c.command)))?;
    Ok(())
}

// No on_seek: a manifest that listens to seeks is refused.
