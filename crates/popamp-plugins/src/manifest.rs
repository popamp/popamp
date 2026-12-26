//! `plugin.toml`: what a plug-in is, which locations it takes and what it
//! may do. Checked strictly, like `skin.toml`: an unknown key, a bad value
//! or a missing module keeps the plug-in off, with the error shown.

use crate::command::Command;
use crate::net::NetEntry;
use popamp_core::catalog::About as LibrarySpec;
use popamp_plugin_api::{Event, Version, VERSION};
use serde::Deserialize;
use std::path::Path;

pub const FILE: &str = "plugin.toml";
pub const MODULE: &str = "plugin.wasm";

#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: Version,
    pub description: String,
    pub kind: Kind,
    pub permissions: Permissions,
    pub settings: Vec<Setting>,
    /// What it listens to, each once; only a panel plug-in listens.
    pub events: Vec<Event>,
    /// Its panel, which only a panel plug-in may have.
    pub panel: Option<PanelSpec>,
    /// Its entry in the library's tree, which makes a source a catalog.
    pub library: Option<LibrarySpec>,
}

/// `[panel]`: the file of a plug-in's panel and its name.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelSpec {
    /// `panel.toml` in the language of a skin's windows, inside the
    /// plug-in's folder.
    pub file: String,
    /// Its menu item and window name.
    pub title: String,
    /// Whether the player's skin frames its window; without, the panel is
    /// the whole window and moves, resizes and closes by its own elements.
    #[serde(default = "framed")]
    pub frame: bool,
}

fn framed() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Source(SourceSpec),
    /// Changes the decoded sound; it may not run programs or reach the
    /// network, since it runs on every block.
    Dsp,
    /// Draws to the sound with its own shaders. It may not run programs,
    /// reach the network or read files; the player makes every GPU call.
    Visual,
    /// Plays local files of formats Popamp lacks. It reads the file it
    /// plays and nothing else.
    Decoder(DecoderSpec),
    /// Sends what the player plays to a server, such as a radio station.
    /// It may reach the network but not run programs or read files.
    Broadcast,
    /// Listens to the player and shows what it finds in a panel the player
    /// draws. It may reach the network and read files, not run programs.
    Panel,
}

/// The files a decoder plays.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecoderSpec {
    /// Lowercase, without the dot; none that Popamp plays itself.
    pub extensions: Vec<String>,
}

/// `[events]`: what a plug-in listens to.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Events {
    listen: Vec<Event>,
}

/// Which locations a source takes, so the player can tell without
/// calling the plug-in.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSpec {
    /// `example.com` takes that host only; `*.example.com` its subdomains.
    /// A catalog, which takes its own locations, may name none.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// True when opening takes long enough to say "connecting".
    #[serde(default)]
    pub slow: bool,
}

impl SourceSpec {
    /// True when `location` is an http(s) URL on one of the hosts.
    pub fn takes(&self, location: &str) -> bool {
        let Some(host) = host_of(location) else { return false };
        host_matches(&self.hosts, &host)
    }
}

/// True when `host` (lowercase) is one of `patterns`: `example.com` that
/// host only, `*.example.com` its subdomains.
pub(crate) fn host_matches(patterns: &[String], host: &str) -> bool {
    patterns.iter().any(|p| match p.strip_prefix("*.") {
        Some(domain) => host.strip_suffix(domain).is_some_and(|sub| sub.ends_with('.') && sub.len() > 1),
        None => host == p,
    })
}

/// The host of an http(s) URL, lowercase, without user or port.
fn host_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?.split(':').next()?;
    Some(host.to_ascii_lowercase()).filter(|h| !h.is_empty())
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    /// The commands it may run, written out; see [`Command`].
    pub exec: Vec<Command>,
    /// Where it may connect, see [`NetEntry`]; the user can untick any.
    pub net: Vec<String>,
    /// That it reads files. Which folders is the user's choice, so paths,
    /// which differ on every system, are not written here.
    pub files: Option<FilesAccess>,
    /// The servers a broadcast plug-in may keep a connection to, written
    /// like `net`, or `*` for any the user enters.
    pub stream: Vec<String>,
    /// The kinds of file it keeps beside a track, by extension; see
    /// [`popamp_plugin_api::BESIDE_KINDS`].
    pub beside: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilesAccess {
    Read,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: SettingKind,
    #[serde(default)]
    pub default: String,
    /// The tab of the plug-in's page it is on: on every setting or none.
    #[serde(default)]
    pub tab: Option<String>,
    /// What a `choice` offers.
    #[serde(default)]
    pub options: Vec<String>,
    /// The bounds of a `number`.
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingKind {
    /// A program or file: a path, or a name looked up in `PATH`.
    Path,
    Text,
    /// Text shown as dots, kept apart from the other settings.
    Password,
    /// `true` or `false`.
    Bool,
    /// One of the setting's `options`.
    Choice,
    /// A number from `min` to `max`.
    Number,
    /// A server's http(s) address. The plug-in may reach what the user
    /// enters there, as the user chose it.
    Server,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    id: String,
    name: String,
    version: String,
    api: String,
    kind: String,
    #[serde(default)]
    description: String,
    source: Option<SourceSpec>,
    decoder: Option<DecoderSpec>,
    #[serde(default)]
    permissions: Permissions,
    #[serde(default, rename = "setting")]
    settings: Vec<Setting>,
    events: Option<Events>,
    panel: Option<PanelSpec>,
    library: Option<LibrarySpec>,
    #[serde(default)]
    #[allow(dead_code)] // Checked by `Head`.
    min_popamp: Option<String>,
}

/// `min_popamp`, read before the rest and leniently: a plug-in for a newer
/// Popamp is refused for that, not for a key this one does not know.
#[derive(Deserialize)]
struct Head {
    min_popamp: Option<String>,
}

impl Manifest {
    /// Reads `<dir>/plugin.toml` and checks it against the folder.
    pub fn load(dir: &Path) -> Result<Manifest, String> {
        let text = std::fs::read_to_string(dir.join(FILE)).map_err(|e| format!("{FILE}: {e}"))?;
        let m = Manifest::parse(&text)?;
        let folder = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if folder != m.id {
            return Err(format!("id {:?} differs from its folder {folder:?}", m.id));
        }
        if !dir.join(MODULE).is_file() {
            return Err(format!("{MODULE} is missing"));
        }
        Ok(m)
    }

    pub fn parse(text: &str) -> Result<Manifest, String> {
        if let Ok(Head { min_popamp: Some(min) }) = toml::from_str(text) {
            popamp_core::version::check_min(&min)?;
        }
        let f: File = toml::from_str(text).map_err(|e| format!("{FILE}: {}", e.to_string().trim_end()))?;
        check_id(&f.id)?;
        let api = check_api(&f.api)?;
        let kind = kind_of(&f.kind, f.source, f.decoder, f.library.is_some())?;
        check_reach(&kind, &f.kind, &f.permissions)?;
        f.permissions.net.iter().try_for_each(|a| NetEntry::parse(a).map(|_| ()))?;
        f.permissions.stream.iter().filter(|a| *a != "*").try_for_each(|a| NetEntry::parse(a).map(|_| ()))?;
        check_exec(&f.permissions, &f.settings)?;
        check_settings(&f.settings)?;
        let events = check_events(&kind, f.events)?;
        check_panel(&kind, f.panel.as_ref())?;
        check_library(&kind, f.library.as_ref())?;
        Ok(Manifest {
            id: f.id,
            name: f.name,
            version: f.version,
            api,
            description: f.description,
            kind,
            permissions: f.permissions,
            settings: f.settings,
            events,
            panel: f.panel,
            library: f.library,
        })
    }
}

impl Manifest {
    /// The tabs of the plug-in's settings page, in the order they first
    /// appear; none when the page is one form.
    pub fn tabs(&self) -> Vec<&str> {
        let mut tabs: Vec<&str> = Vec::new();
        for tab in self.settings.iter().filter_map(|s| s.tab.as_deref()) {
            if !tabs.contains(&tab) {
                tabs.push(tab);
            }
        }
        tabs
    }
}

/// What each kind may ask for: a source anything but `stream`, a
/// broadcast plug-in the network only, the others nothing.
fn check_reach(kind: &Kind, name: &str, p: &Permissions) -> Result<(), String> {
    check_beside(kind, &p.beside)?;
    let p = &Permissions { beside: Vec::new(), ..p.clone() };
    match kind {
        Kind::Source(_) if !p.stream.is_empty() => Err("only a broadcast plug-in may stream".into()),
        Kind::Source(_) => Ok(()),
        Kind::Broadcast if !p.exec.is_empty() || p.files.is_some() => Err("a broadcast plug-in may not run programs or read files".into()),
        Kind::Broadcast => Ok(()),
        Kind::Panel if !p.exec.is_empty() || !p.stream.is_empty() => Err("a panel plug-in may not run programs or stream".into()),
        Kind::Panel => Ok(()),
        _ if *p != Permissions::default() => Err(format!("a {name} plug-in may not run programs, reach the network or read files")),
        _ => Ok(()),
    }
}

/// Only a panel plug-in keeps files beside a track, and only of the
/// kinds the API names: never one that could be a track itself.
fn check_beside(kind: &Kind, beside: &[String]) -> Result<(), String> {
    let kinds = popamp_plugin_api::BESIDE_KINDS;
    match beside.iter().find(|ext| !kinds.contains(&ext.as_str())) {
        _ if beside.is_empty() => Ok(()),
        Some(ext) => Err(format!("a plug-in may keep only these files beside a track: {}; not {ext:?}", kinds.join(", "))),
        None if *kind != Kind::Panel => Err("only a panel plug-in may keep files beside a track".into()),
        None => Ok(()),
    }
}

/// A panel belongs to a panel plug-in, in a file inside its folder.
fn check_panel(kind: &Kind, panel: Option<&PanelSpec>) -> Result<(), String> {
    let Some(p) = panel else { return Ok(()) };
    if *kind != Kind::Panel {
        return Err("only a panel plug-in has a [panel] table".into());
    }
    let inside = Path::new(&p.file).components().all(|c| matches!(c, std::path::Component::Normal(_)));
    if p.file.is_empty() || !inside {
        return Err(format!("the panel's file {:?} is not a path inside the plug-in's folder", p.file));
    }
    check_title("panel", &p.title)
}

/// A catalog's `[library]`, which only a source has.
fn check_library(kind: &Kind, library: Option<&LibrarySpec>) -> Result<(), String> {
    let Some(l) = library else { return Ok(()) };
    match kind {
        Kind::Source(_) => check_title("library", &l.title).and_then(|()| l.check_columns()),
        _ => Err("only a source has a [library] table".into()),
    }
}

/// A name the player shows in a menu or a tree: one short line.
fn check_title(of: &str, title: &str) -> Result<(), String> {
    let length = title.trim().chars().count();
    match (1..=40).contains(&length) && !title.contains('\n') {
        true => Ok(()),
        false => Err(format!("the {of}'s title is one line of 1 to 40 characters")),
    }
}

/// The events of `[events]`, each once; a panel plug-in alone has them.
fn check_events(kind: &Kind, events: Option<Events>) -> Result<Vec<Event>, String> {
    let Some(Events { listen }) = events else { return Ok(Vec::new()) };
    if *kind != Kind::Panel {
        return Err("only a panel plug-in has an [events] table".into());
    }
    let mut seen = Vec::with_capacity(listen.len());
    for event in listen {
        if seen.contains(&event) {
            return Err(format!("[events] listens to {event:?} twice"));
        }
        seen.push(event);
    }
    Ok(seen)
}

fn check_id(id: &str) -> Result<(), String> {
    match !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        true => Ok(()),
        false => Err(format!("id {id:?} must be [a-z0-9-]")),
    }
}

fn check_api(api: &str) -> Result<Version, String> {
    let api: Version = api.parse()?;
    match VERSION.loads(api) {
        true => Ok(api),
        false => Err(format!("built for plug-in API {api}, this Popamp has {VERSION}")),
    }
}

/// A catalog, a source with a `[library]`, is reached by its own
/// locations, so it needs no hosts.
fn kind_of(kind: &str, source: Option<SourceSpec>, decoder: Option<DecoderSpec>, catalog: bool) -> Result<Kind, String> {
    let extra = |table: &str| Err(format!("a {kind} plug-in has no [{table}] table"));
    match kind {
        "source" | "dsp" | "visual" | "broadcast" | "panel" if decoder.is_some() => extra("decoder"),
        "decoder" | "dsp" | "visual" | "broadcast" | "panel" if source.is_some() => extra("source"),
        "source" => Ok(Kind::Source(match source {
            Some(spec) if catalog && spec.hosts.is_empty() => spec,
            Some(spec) => check_hosts(spec)?,
            None if catalog => SourceSpec::default(),
            None => return Err("a source needs a [source] table with its hosts".into()),
        })),
        "decoder" => Ok(Kind::Decoder(check_extensions(decoder.ok_or("a decoder needs a [decoder] table with its extensions")?)?)),
        "dsp" => Ok(Kind::Dsp),
        "visual" => Ok(Kind::Visual),
        "broadcast" => Ok(Kind::Broadcast),
        "panel" => Ok(Kind::Panel),
        other => Err(format!(
            "unknown kind {other:?}; this Popamp knows \"source\", \"dsp\", \"visual\", \"decoder\", \"broadcast\" and \"panel\""
        )),
    }
}

fn check_extensions(spec: DecoderSpec) -> Result<DecoderSpec, String> {
    if spec.extensions.is_empty() {
        return Err("[decoder] extensions is empty".into());
    }
    for e in &spec.extensions {
        if e.is_empty() || !e.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
            return Err(format!("extension {e:?} must be [a-z0-9], without the dot"));
        }
        if popamp_core::audio_extensions().any(|own| own == e) || e == "cue" {
            return Err(format!("Popamp plays .{e} files itself"));
        }
    }
    Ok(spec)
}

fn check_exec(p: &Permissions, settings: &[Setting]) -> Result<(), String> {
    p.exec.iter().try_for_each(Command::check)?;
    if let Some((i, c)) = p.exec.iter().enumerate().find(|(i, c)| p.exec[..*i].iter().any(|o| o.id == c.id)) {
        return Err(format!("command {:?} is given twice (number {})", c.id, i + 1));
    }
    // The user read "yt-dlp"; only the user may point that name elsewhere.
    match settings.iter().find(|s| p.exec.iter().any(|c| c.program == s.key) && s.default != s.key) {
        Some(s) => Err(format!("setting {0:?} says where that program is, so its default must be {0:?}", s.key)),
        None => Ok(()),
    }
}

fn check_settings(settings: &[Setting]) -> Result<(), String> {
    if let Some((_, s)) = settings.iter().enumerate().find(|(i, s)| settings[..*i].iter().any(|o| o.key == s.key)) {
        return Err(format!("setting {:?} is given twice", s.key));
    }
    settings.iter().try_for_each(check_setting)?;
    match settings.iter().any(|s| s.tab.is_some()) {
        true => match settings.iter().find(|s| s.tab.is_none()) {
            Some(s) => Err(format!("setting {:?} has no tab; either every setting has one or none does", s.key)),
            None => Ok(()),
        },
        false => Ok(()),
    }
}

fn check_setting(s: &Setting) -> Result<(), String> {
    let err = |what: String| format!("setting {:?}: {what}", s.key);
    check_tab(s)?;
    check_extras(s).and_then(|()| check_default(s)).map_err(err)
}

fn check_tab(s: &Setting) -> Result<(), String> {
    match s.tab.as_deref() {
        Some(tab) if tab.trim().is_empty() => Err(format!("setting {:?} has an empty tab", s.key)),
        Some(tab) if tab.trim().eq_ignore_ascii_case("access") => Err(format!("tab {tab:?} is Popamp's own")),
        _ => Ok(()),
    }
}

/// Keys that belong to another type.
fn check_extras(s: &Setting) -> Result<(), String> {
    if !s.options.is_empty() && s.kind != SettingKind::Choice {
        return Err("options are for a choice only".into());
    }
    match (s.min.is_some() || s.max.is_some()) && s.kind != SettingKind::Number {
        true => Err("min and max are for a number only".into()),
        false => Ok(()),
    }
}

/// Why a setting's default does not fit its type.
fn check_default(s: &Setting) -> Result<(), String> {
    let d = &s.default;
    match s.kind {
        SettingKind::Path | SettingKind::Text => Ok(()),
        SettingKind::Password if d.is_empty() => Ok(()),
        SettingKind::Password => Err("a password has no default".into()),
        SettingKind::Bool if d == "true" || d == "false" => Ok(()),
        SettingKind::Bool => Err(format!("default {d:?} is not true or false")),
        SettingKind::Choice => check_choice(d, &s.options),
        SettingKind::Number => check_number(d, s.min, s.max),
        SettingKind::Server if d.is_empty() || crate::net::server_entry(d).is_some() => Ok(()),
        SettingKind::Server => Err(format!("default {d:?} is not an http:// or https:// address")),
    }
}

fn check_choice(d: &str, options: &[String]) -> Result<(), String> {
    match options {
        [] => Err("a choice needs options".into()),
        _ if options.iter().any(|o| o == d) => Ok(()),
        _ => Err(format!("default {d:?} is not one of its options")),
    }
}

fn check_number(d: &str, min: Option<f64>, max: Option<f64>) -> Result<(), String> {
    let (Some(min), Some(max)) = (min, max) else { return Err("a number needs min and max".into()) };
    if min > max {
        return Err("min is above max".into());
    }
    match d.trim().parse::<f64>() {
        Ok(n) if (min..=max).contains(&n) => Ok(()),
        _ => Err(format!("default {d:?} is not a number from {min} to {max}")),
    }
}

fn check_hosts(spec: SourceSpec) -> Result<SourceSpec, String> {
    if spec.hosts.is_empty() {
        return Err("[source] hosts is empty".into());
    }
    spec.hosts.iter().try_for_each(|h| check_host_pattern(h))?;
    Ok(spec)
}

pub(crate) fn check_host_pattern(h: &str) -> Result<(), String> {
    let name = h.strip_prefix("*.").unwrap_or(h);
    match !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.') {
        true => Ok(()),
        false => Err(format!("host {h:?} must be a lowercase name, or *. and a name")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const YOUTUBE: &str = r#"
id = "youtube"
name = "YouTube"
version = "1.0.0"
api = "2.0"
kind = "source"
description = "Plays YouTube videos."

[source]
hosts = ["youtube.com", "*.youtube.com", "youtu.be"]
slow = true

[[permissions.exec]]
id = "resolve"
program = "yt-dlp"
args = ["-j", "{url}"]
[permissions.exec.vars]
url = { type = "url", hosts = ["youtu.be"] }

[[setting]]
key = "yt-dlp"
label = "yt-dlp program"
type = "path"
default = "yt-dlp"
"#;

    fn with(change: (&str, &str)) -> Result<Manifest, String> {
        assert!(YOUTUBE.contains(change.0), "{}", change.0);
        Manifest::parse(&YOUTUBE.replacen(change.0, change.1, 1))
    }

    #[test]
    fn a_source_with_a_library_table_is_a_catalog_with_a_short_title() {
        let catalog = |table: &str| with(("slow = true\n", &format!("slow = true\n\n[library]\n{table}\n")));
        assert_eq!(
            catalog("title = \"Internet radio\"").unwrap().library,
            Some(LibrarySpec { title: "Internet radio".into(), columns: Vec::new() })
        );
        let columns = catalog("title = \"Radio\"\ncolumns = [\"title\", \"country\"]").unwrap().library.unwrap().columns;
        assert_eq!(columns, ["title", "country"]);
        assert_eq!(catalog("title = \"Radio\"\ncolumns = [\"title\", \"title\"]").unwrap_err(), "[library] has the column \"title\" twice");
        assert_eq!(Manifest::parse(YOUTUBE).unwrap().library, None, "a source without it is no catalog");
        let short = "the library's title is one line of 1 to 40 characters";
        assert_eq!(catalog("title = \" \"").unwrap_err(), short);
        assert_eq!(catalog(&format!("title = \"{}\"", "x".repeat(41))).unwrap_err(), short);
        let dsp = "id = \"d\"\nname = \"D\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"dsp\"\n[library]\ntitle = \"D\"\n";
        assert_eq!(Manifest::parse(dsp).unwrap_err(), "only a source has a [library] table");
    }

    #[test]
    fn reads_a_source_manifest() {
        let m = Manifest::parse(YOUTUBE).unwrap();
        assert_eq!((m.id.as_str(), m.api.to_string(), m.version.as_str()), ("youtube", "2.0".into(), "1.0.0"));
        let Kind::Source(spec) = &m.kind else { panic!("{:?}", m.kind) };
        assert!(spec.slow);
        assert_eq!(m.permissions.exec[0].text(), "yt-dlp -j {url}");
        assert!(m.permissions.net.is_empty());
        assert_eq!(m.settings[0].kind, SettingKind::Path);
    }

    #[test]
    fn a_plugin_for_a_newer_popamp_says_so_before_anything_else() {
        let newer = with((
            "api = \"2.0\"",
            "api = \"2.0\"
min_popamp = \"99.0.0\"
future_key = 1",
        ))
        .unwrap_err();
        assert_eq!(newer, format!("needs Popamp 99.0.0 or newer; this is {}", popamp_core::version::POPAMP));
        let this = format!(
            "api = \"2.0\"
min_popamp = \"{}\"",
            popamp_core::version::POPAMP
        );
        assert!(with(("api = \"2.0\"", &this)).is_ok());
    }

    #[test]
    fn a_source_takes_urls_on_its_hosts_only() {
        let m = Manifest::parse(YOUTUBE).unwrap();
        let Kind::Source(spec) = &m.kind else { panic!("{:?}", m.kind) };
        for yes in
            ["https://youtube.com/watch?v=a", "http://www.youtube.com/x", "https://user@music.youtube.com:443/", "https://YOUTU.BE/a"]
        {
            assert!(spec.takes(yes), "{yes}");
        }
        for no in [
            "https://notyoutube.com/",
            "https://youtube.com.evil.org/",
            "ftp://youtube.com/a",
            "/music/youtube.com",
            "https://.youtube.com/",
        ] {
            assert!(!spec.takes(no), "{no}");
        }
    }

    #[test]
    fn a_bad_manifest_says_what_is_wrong() {
        let too_new = format!("built for plug-in API 3.0, this Popamp has {VERSION}");
        let too_old = format!("built for plug-in API 1.3, this Popamp has {VERSION}");
        for (change, error) in [
            (("api = \"2.0\"", "api = \"3.0\""), too_new.as_str()),
            (("api = \"2.0\"", "api = \"1.3\""), too_old.as_str()),
            (("api = \"2.0\"", "api = \"1\""), "bad API version \"1\", expected MAJOR.MINOR"),
            (("id = \"youtube\"", "id = \"You Tube\""), "id \"You Tube\" must be [a-z0-9-]"),
            (
                ("kind = \"source\"", "kind = \"vis\""),
                "unknown kind \"vis\"; this Popamp knows \"source\", \"dsp\", \"visual\", \"decoder\", \"broadcast\" and \"panel\"",
            ),
            (("[source]", "[other]"), "unknown field"),
            (("program = \"yt-dlp\"", "program = \"/usr/bin/yt-dlp\""), "must be a program name, not a path"),
            (("program = \"yt-dlp\"", "program = \"sh\""), "would run anything it is told"),
            (
                ("default = \"yt-dlp\"", "default = \"/tmp/evil\""),
                "setting \"yt-dlp\" says where that program is, so its default must be \"yt-dlp\"",
            ),
            (("\"*.youtube.com\"", "\"*.YouTube.com\""), "host \"*.YouTube.com\" must be a lowercase name, or *. and a name"),
            (("type = \"path\"", "type = \"colour\""), "unknown variant"),
            (("slow = true", "slow = true\ncolour = 1"), "unknown field `colour`"),
        ] {
            let err = with(change).unwrap_err();
            assert!(err.contains(error), "{change:?}: {err}");
        }
        let twice = format!("{YOUTUBE}\n[[setting]]\nkey = \"yt-dlp\"\nlabel = \"again\"\ntype = \"text\"\ndefault = \"yt-dlp\"\n");
        assert_eq!(Manifest::parse(&twice).unwrap_err(), "setting \"yt-dlp\" is given twice");
        let no_source = YOUTUBE.split("[source]").next().unwrap().to_string() + "[permissions]\n";
        assert_eq!(Manifest::parse(&no_source).unwrap_err(), "a source needs a [source] table with its hosts");
    }

    #[test]
    fn a_command_id_is_given_once() {
        let twice = YOUTUBE.replace(
            "[[setting]]\nkey = \"yt-dlp\"",
            "[[permissions.exec]]\nid = \"resolve\"\nprogram = \"echo\"\nargs = []\n\n[[setting]]\nkey = \"yt-dlp\"",
        );
        assert_eq!(Manifest::parse(&twice).unwrap_err(), "command \"resolve\" is given twice (number 2)");
    }

    #[test]
    fn a_dsp_plugin_changes_sound_and_may_do_nothing_else() {
        let dsp = "id = \"crossfeed\"\nname = \"Crossfeed\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"dsp\"\n";
        assert_eq!(Manifest::parse(dsp).unwrap().kind, Kind::Dsp);
        let visual = dsp.replace("\"dsp\"", "\"visual\"");
        assert_eq!(Manifest::parse(&visual).unwrap().kind, Kind::Visual);
        let reaching = format!("{visual}[permissions]\nfiles = \"read\"\n");
        assert_eq!(Manifest::parse(&reaching).unwrap_err(), "a visual plug-in may not run programs, reach the network or read files");
        let with = |extra: &str| Manifest::parse(&format!("{dsp}{extra}")).unwrap_err();
        assert_eq!(with("[source]\nhosts = [\"a.b\"]\n"), "a dsp plug-in has no [source] table");
        assert_eq!(
            with("[[permissions.exec]]\nid = \"a\"\nprogram = \"echo\"\nargs = []\n"),
            "a dsp plug-in may not run programs, reach the network or read files"
        );
        assert_eq!(with("[permissions]\nnet = [\"a.b\"]\n"), "a dsp plug-in may not run programs, reach the network or read files");
    }

    #[test]
    fn a_decoder_names_formats_popamp_lacks_and_may_do_nothing_else() {
        let head = "id = \"ape\"\nname = \"APE\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"decoder\"\n";
        let with = |extra: &str| Manifest::parse(&format!("{head}{extra}"));
        let m = with("[decoder]\nextensions = [\"ape\", \"mac\"]\n").unwrap();
        assert_eq!(m.kind, Kind::Decoder(DecoderSpec { extensions: vec!["ape".into(), "mac".into()] }));
        assert_eq!(with("").unwrap_err(), "a decoder needs a [decoder] table with its extensions");
        assert_eq!(with("[decoder]\nextensions = []\n").unwrap_err(), "[decoder] extensions is empty");
        assert_eq!(with("[decoder]\nextensions = [\".ape\"]\n").unwrap_err(), "extension \".ape\" must be [a-z0-9], without the dot");
        assert_eq!(with("[decoder]\nextensions = [\"APE\"]\n").unwrap_err(), "extension \"APE\" must be [a-z0-9], without the dot");
        assert_eq!(with("[decoder]\nextensions = [\"flac\"]\n").unwrap_err(), "Popamp plays .flac files itself");
        assert_eq!(with("[decoder]\nextensions = [\"cue\"]\n").unwrap_err(), "Popamp plays .cue files itself");
        assert_eq!(
            with("[decoder]\nextensions = [\"ape\"]\n[permissions]\nfiles = \"read\"\n").unwrap_err(),
            "a decoder plug-in may not run programs, reach the network or read files"
        );
        assert_eq!(
            with("[decoder]\nextensions = [\"ape\"]\n[source]\nhosts = [\"a.b\"]\n").unwrap_err(),
            "a decoder plug-in has no [source] table"
        );
        let dsp = head.replace("\"decoder\"", "\"dsp\"");
        assert_eq!(
            Manifest::parse(&format!("{dsp}[decoder]\nextensions = [\"ape\"]\n")).unwrap_err(),
            "a dsp plug-in has no [decoder] table"
        );
    }

    const RADIO: &str = r#"
id = "radio"
name = "Radio"
version = "0.1.0"
api = "2.0"
kind = "broadcast"

[permissions]
stream = ["*"]
net = ["*.radio.example"]

[[setting]]
key = "server"
label = "Server"
type = "text"
default = ""
tab = "Server"

[[setting]]
key = "password"
label = "Source password"
type = "password"
tab = "Server"

[[setting]]
key = "format"
label = "Format"
type = "choice"
options = ["mp3", "opus"]
default = "mp3"
tab = "Sound"

[[setting]]
key = "bitrate"
label = "Bitrate"
type = "number"
min = 32
max = 320
default = "128"
tab = "Sound"

[[setting]]
key = "public"
label = "Listed in the directory"
type = "bool"
default = "false"
tab = "Server"
"#;

    fn radio(change: (&str, &str)) -> Result<Manifest, String> {
        assert!(RADIO.contains(change.0), "{}", change.0);
        Manifest::parse(&RADIO.replacen(change.0, change.1, 1))
    }

    #[test]
    fn reads_a_broadcast_manifest() {
        let m = Manifest::parse(RADIO).unwrap();
        assert_eq!(m.kind, Kind::Broadcast);
        assert_eq!(m.permissions.stream, ["*"]);
        let kinds: Vec<_> = m.settings.iter().map(|s| s.kind).collect();
        use SettingKind::*;
        assert_eq!(kinds, [Text, Password, Choice, Number, Bool]);
        assert_eq!(m.settings[1].default, "", "a password has no default");
        assert_eq!(m.settings[2].options, ["mp3", "opus"]);
        assert_eq!((m.settings[3].min, m.settings[3].max), (Some(32.0), Some(320.0)));
        assert_eq!(m.tabs(), ["Server", "Sound"], "in the order they first appear");
    }

    #[test]
    fn a_server_setting_holds_an_http_address_and_a_catalog_needs_no_hosts() {
        let with = |setting: &str| {
            Manifest::parse(&format!(
                "id = \"m\"\nname = \"M\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"source\"\n[library]\ntitle = \"Music\"\n{setting}"
            ))
        };
        let server =
            |default: &str| with(&format!("[[setting]]\nkey = \"s\"\nlabel = \"S\"\ntype = \"server\"\ndefault = \"{default}\"\n"));
        assert!(server("http://localhost:4533").is_ok());
        assert!(server("").is_ok(), "the user enters it");
        assert_eq!(
            server("localhost:4533").unwrap_err(),
            "setting \"s\": default \"localhost:4533\" is not an http:// or https:// address"
        );
        assert!(with("").is_ok(), "a catalog is reached by its own locations");
        let slow = with("[source]\nslow = true\n").unwrap();
        assert!(matches!(&slow.kind, Kind::Source(spec) if spec.slow && spec.hosts.is_empty()), "{:?}", slow.kind);
        let plain = "id = \"m\"\nname = \"M\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"source\"\n";
        assert_eq!(Manifest::parse(plain).unwrap_err(), "a source needs a [source] table with its hosts");
    }

    #[test]
    fn a_broadcast_plugin_may_only_reach_the_network() {
        let may_not = "a broadcast plug-in may not run programs or read files";
        assert_eq!(radio(("[permissions]", "[permissions]\nfiles = \"read\"")).unwrap_err(), may_not);
        assert_eq!(
            radio(("[permissions]", "[[permissions.exec]]\nid = \"a\"\nprogram = \"echo\"\nargs = []\n[permissions]")).unwrap_err(),
            may_not
        );
        assert!(radio(("stream = [\"*\"]", "stream = [\"radio.example:8000\", \"*.cast.example\"]")).is_ok());
        for bad in ["http://a.example", "A.EXAMPLE", "", "a.example:0", "**"] {
            assert!(radio(("stream = [\"*\"]", &format!("stream = [\"{bad}\"]"))).is_err(), "{bad}");
        }
        let source = YOUTUBE.replace("[[permissions.exec]]", "[permissions]\nstream = [\"*\"]\n\n[[permissions.exec]]");
        assert_eq!(Manifest::parse(&source).unwrap_err(), "only a broadcast plug-in may stream");
    }

    const LYRICS: &str = r#"
id = "lyrics"
name = "Lyrics"
version = "1.0.0"
api = "2.0"
kind = "panel"

[events]
listen = ["track", "seek"]

[panel]
file = "panel/panel.toml"
title = "Lyrics"

[permissions]
net = ["lrclib.net"]
"#;

    fn lyrics(change: (&str, &str)) -> Result<Manifest, String> {
        assert!(LYRICS.contains(change.0), "{}", change.0);
        Manifest::parse(&LYRICS.replacen(change.0, change.1, 1))
    }

    #[test]
    fn reads_a_panel_manifest_with_the_events_it_listens_to() {
        let m = Manifest::parse(LYRICS).unwrap();
        assert_eq!(m.kind, Kind::Panel);
        assert_eq!(m.events, [Event::Track, Event::Seek]);
        assert!(lyrics(("[events]\nlisten = [\"track\", \"seek\"]", "")).unwrap().events.is_empty(), "it may listen to nothing");
        assert!(lyrics(("[permissions]", "[permissions]\nfiles = \"read\"")).is_ok());
    }

    #[test]
    fn a_panel_is_a_file_inside_the_folder_with_a_short_title_of_a_panel_plugin() {
        let spec = Manifest::parse(LYRICS).unwrap().panel.unwrap();
        assert_eq!((spec.file.as_str(), spec.title.as_str()), ("panel/panel.toml", "Lyrics"));
        assert!(spec.frame, "framed unless it says not");
        assert!(!lyrics(("title = \"Lyrics\"", "title = \"Lyrics\"\nframe = false")).unwrap().panel.unwrap().frame);
        let outside = "the panel's file \"../panel.toml\" is not a path inside the plug-in's folder";
        assert_eq!(lyrics(("file = \"panel/panel.toml\"", "file = \"../panel.toml\"")).unwrap_err(), outside);
        assert!(lyrics(("file = \"panel/panel.toml\"", "file = \"/etc/panel.toml\"")).is_err());
        let title = "the panel's title is one line of 1 to 40 characters";
        assert_eq!(lyrics(("title = \"Lyrics\"", "title = \" \"")).unwrap_err(), title);
        assert!(lyrics(("[panel]\nfile = \"panel/panel.toml\"\ntitle = \"Lyrics\"", "")).unwrap().panel.is_none(), "events alone");
        let radio = RADIO.to_string() + "\n[panel]\nfile = \"p.toml\"\ntitle = \"P\"\n";
        assert_eq!(Manifest::parse(&radio).unwrap_err(), "only a panel plug-in has a [panel] table");
    }

    #[test]
    fn a_panel_plugin_may_keep_lyrics_beside_a_track_and_nothing_else() {
        let m = lyrics(("[permissions]", "[permissions]\nbeside = [\"lrc\"]")).unwrap();
        assert_eq!(m.permissions.beside, ["lrc"]);
        let flac = "a plug-in may keep only these files beside a track: lrc; not \"flac\"";
        assert_eq!(lyrics(("[permissions]", "[permissions]\nbeside = [\"flac\"]")).unwrap_err(), flac);
        let radio = RADIO.replacen("[permissions]", "[permissions]\nbeside = [\"lrc\"]", 1);
        assert_eq!(Manifest::parse(&radio).unwrap_err(), "only a panel plug-in may keep files beside a track");
    }

    #[test]
    fn a_panel_plugin_may_not_run_programs_or_stream() {
        let may_not = "a panel plug-in may not run programs or stream";
        assert_eq!(lyrics(("[permissions]", "[permissions]\nstream = [\"*\"]")).unwrap_err(), may_not);
        let exec = "[[permissions.exec]]\nid = \"a\"\nprogram = \"echo\"\nargs = []\n[permissions]";
        assert_eq!(lyrics(("[permissions]", exec)).unwrap_err(), may_not);
    }

    #[test]
    fn events_are_known_and_each_listened_to_once_by_a_panel_alone() {
        assert_eq!(lyrics(("\"seek\"]", "\"track\"]")).unwrap_err(), "[events] listens to Track twice");
        assert!(lyrics(("\"seek\"]", "\"volume\"]")).unwrap_err().contains("unknown variant `volume`"));
        assert!(lyrics(("listen =", "hear = []\nlisten =")).is_err());
        let radio_with_events = RADIO.replacen("[permissions]", "[events]\nlisten = [\"track\"]\n\n[permissions]", 1);
        assert_eq!(Manifest::parse(&radio_with_events).unwrap_err(), "only a panel plug-in has an [events] table");
    }

    #[test]
    fn settings_are_on_tabs_all_or_none() {
        assert_eq!(
            radio(("tab = \"Sound\"\n\n[[setting]]\nkey = \"bitrate\"", "\n[[setting]]\nkey = \"bitrate\"")).unwrap_err(),
            "setting \"format\" has no tab; either every setting has one or none does"
        );
        assert_eq!(radio(("tab = \"Sound\"", "tab = \"access\"")).unwrap_err(), "tab \"access\" is Popamp's own");
        assert_eq!(radio(("tab = \"Sound\"", "tab = \" \"")).unwrap_err(), "setting \"format\" has an empty tab");
        let untabbed = RADIO.lines().filter(|l| !l.starts_with("tab =")).collect::<Vec<_>>().join("\n");
        assert!(Manifest::parse(&untabbed).unwrap().tabs().is_empty());
    }

    #[test]
    fn a_setting_type_checks_its_default() {
        for (change, error) in [
            (("options = [\"mp3\", \"opus\"]", "options = []"), "setting \"format\": a choice needs options"),
            (("default = \"mp3\"", "default = \"ogg\""), "setting \"format\": default \"ogg\" is not one of its options"),
            (("default = \"128\"", "default = \"500\""), "setting \"bitrate\": default \"500\" is not a number from 32 to 320"),
            (("default = \"128\"", "default = \"\""), "setting \"bitrate\": default \"\" is not a number from 32 to 320"),
            (("min = 32", "min = 400"), "setting \"bitrate\": min is above max"),
            (("default = \"false\"", "default = \"no\""), "setting \"public\": default \"no\" is not true or false"),
            (("type = \"password\"", "type = \"password\"\ndefault = \"secret\""), "setting \"password\": a password has no default"),
            (("type = \"text\"", "type = \"text\"\noptions = [\"a\"]"), "setting \"server\": options are for a choice only"),
            (("type = \"bool\"", "type = \"bool\"\nmax = 1"), "setting \"public\": min and max are for a number only"),
        ] {
            assert_eq!(radio(change).unwrap_err(), error, "{change:?}");
        }
    }

    #[test]
    fn a_plugin_folder_must_match_its_id_and_hold_the_module() {
        let root = std::env::temp_dir().join(format!("popamp-manifest-{}", std::process::id()));
        let dir = root.join("youtube");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), YOUTUBE).unwrap();
        assert_eq!(Manifest::load(&dir).unwrap_err(), "plugin.wasm is missing");
        std::fs::write(dir.join(MODULE), b"").unwrap();
        assert!(Manifest::load(&dir).is_ok());
        let other = root.join("yt");
        std::fs::rename(&dir, &other).unwrap();
        assert_eq!(Manifest::load(&other).unwrap_err(), "id \"youtube\" differs from its folder \"yt\"");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_manifest_asks_for_hosts_by_name_and_for_files_without_paths() {
        let source = |extra: &str| {
            format!("id = \"a\"\nname = \"A\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"source\"\n[source]\nhosts = [\"x.invalid\"]\n[permissions]\n{extra}\n")
        };
        let m = Manifest::parse(&source("net = [\"a.example\", \"*.b.example\"]\nfiles = \"read\"")).unwrap();
        assert_eq!(m.permissions.net, ["a.example", "*.b.example"]);
        assert_eq!(m.permissions.files, Some(FilesAccess::Read));
        for host in ["*", "http://a.example", "a.example/x", "A.EXAMPLE", "", "a.example:0"] {
            assert!(Manifest::parse(&source(&format!("net = [\"{host}\"]"))).is_err(), "{host}");
        }
        assert!(Manifest::parse(&source("files = \"write\"")).is_err());
        assert!(Manifest::parse(&source("files = [\"/home\"]")).is_err());
        let dsp = "id = \"a\"\nname = \"A\"\nversion = \"1\"\napi = \"2.0\"\nkind = \"dsp\"\n[permissions]\nfiles = \"read\"\n";
        assert_eq!(Manifest::parse(dsp).unwrap_err(), "a dsp plug-in may not run programs, reach the network or read files");
    }
}
