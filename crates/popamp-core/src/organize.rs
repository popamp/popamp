//! Organize files, as Strawberry does it: the name a track gets in a
//! collection folder from a format such as
//! `%albumartist/%album{ (Disc %disc)}/{%track - }%title.%extension`,
//! and names made unique among the tracks organized together. A port of
//! Strawberry's `OrganizeFormat`, `OrganizeFormatValidator` and
//! `Organize::UniqueFilenames`.

use crate::meta::TrackMeta;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Strawberry's default format.
pub const DEFAULT_FORMAT: &str = "%albumartist/%album{ (Disc %disc)}/{%track - }{%albumartist - }%album{ (Disc %disc)} - %title.%extension";

/// The tags a format may hold, as Strawberry's `kKnownTags`.
pub const KNOWN_TAGS: [&str; 20] = [
    "title",
    "album",
    "artist",
    "artistinitial",
    "albumartist",
    "composer",
    "track",
    "disc",
    "year",
    "originalyear",
    "genre",
    "comment",
    "length",
    "bitrate",
    "samplerate",
    "bitdepth",
    "extension",
    "performer",
    "grouping",
    "lyrics",
];

/// The tags that tell one track from another, so a name with one of them
/// is made unique among the tracks organized.
const UNIQUE_TAGS: [&str; 2] = ["title", "track"];

/// Removed by "Remove problematic characters from filenames".
const PROBLEMATIC: &str = ":?*\"<>|";
/// Strawberry puts this in place of a slash a transliteration made.
const REMOVED: char = '\u{E000}';

/// A track as the format reads it: its tags and its file.
pub struct Song<'a> {
    pub meta: &'a TrackMeta,
    pub path: &'a Path,
}

impl Song<'_> {
    /// The file's name with its extension, Strawberry's `basefilename`.
    fn basefilename(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn suffix(&self) -> String {
        suffix(&self.basefilename()).to_string()
    }

    fn text(&self, key: &str) -> String {
        let m = self.meta;
        let field = match key {
            "title" => &m.title,
            "album" => &m.album,
            "artist" => &m.artist,
            "composer" => &m.composer,
            "grouping" => &m.grouping,
            "genre" => &m.genre,
            "comment" => &m.comment,
            _ => return self.meta.extra.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string(),
        };
        field.clone().unwrap_or_default()
    }

    fn effective_albumartist(&self) -> String {
        let album_artist = self.meta.album_artist.clone().unwrap_or_default();
        if album_artist.is_empty() {
            self.meta.artist.clone().unwrap_or_default()
        } else {
            album_artist
        }
    }

    fn is_compilation(&self) -> bool {
        self.meta.extra.get("compilation").is_some_and(|v| v.as_str() == Some("1") || v.as_bool() == Some(true) || v.as_i64() == Some(1))
    }
}

/// The leading number of a tag, as Strawberry keeps it: 0 for none.
fn number(tag: &Option<String>) -> i64 {
    let t = tag.as_deref().unwrap_or("").trim();
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().unwrap_or(0)
}

/// What comes after the last dot of a file name, Qt's `suffix`.
fn suffix(name: &str) -> &str {
    name.rfind('.').map_or("", |i| &name[i + 1..])
}

/// The file name without its last suffix, Qt's `completeBaseName`.
fn complete_base_name(name: &str) -> &str {
    name.rfind('.').map_or(name, |i| &name[..i])
}

/// Qt's `QFileInfo::path`: what is before the last slash, `.` for none.
fn dir_part(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(i) => &path[..i],
        None => ".",
    }
}

fn file_part(path: &str) -> &str {
    path.rfind('/').map_or(path, |i| &path[i + 1..])
}

/// Qt's `QString::simplified`: trimmed, each run of white space one space.
fn simplified(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Strawberry's `Utilities::RemoveInvalidFilenamePrefix`: no leading
/// white space or dots.
fn remove_invalid_prefix(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_whitespace() || c == '.')
}

/// Allowed on FAT, as Strawberry's `kInvalidFatCharactersRegex` keeps.
fn fat_allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'()-@^_`{}~/. ".contains(c)
}

/// The format and its options, Strawberry's `OrganizeFormat`.
#[derive(Debug, Clone, PartialEq)]
pub struct Format {
    pub format: String,
    pub remove_problematic: bool,
    pub remove_non_fat: bool,
    pub remove_non_ascii: bool,
    pub allow_ascii_ext: bool,
    pub replace_spaces: bool,
}

impl Format {
    /// `format` with the options as a new `OrganizeFormat` has them.
    pub fn new(format: &str) -> Format {
        Format {
            format: format.replace('\\', "/"),
            remove_problematic: false,
            remove_non_fat: false,
            remove_non_ascii: false,
            allow_ascii_ext: false,
            replace_spaces: true,
        }
    }

    /// Whether the braces pair, one level deep, and every tag is known:
    /// Strawberry's `OrganizeFormatValidator`.
    pub fn is_valid(&self) -> bool {
        let mut level = 0;
        for c in self.format.chars() {
            match c {
                '{' => level += 1,
                '}' => level -= 1,
                _ => {}
            }
            if !(0..=1).contains(&level) {
                return false;
            }
        }
        level == 0 && tags(&self.format).all(|t| KNOWN_TAGS.contains(&t))
    }

    /// The name, under the collection folder, for `song`, and whether it
    /// is to be made unique; none when the format gives no usable name.
    /// `extension` takes the place of the file's own when given.
    pub fn filename_for(&self, song: &Song, extension: &str) -> Option<(String, bool)> {
        let mut unique = false;
        let mut filepath = self.parse_block(&self.format, song, &mut unique).0;
        if filepath.is_empty() {
            filepath = song.basefilename();
        }
        if complete_base_name(file_part(&filepath)).is_empty() {
            let path = dir_part(&filepath).to_string();
            filepath.clear();
            if !path.is_empty() {
                filepath.push_str(&path);
                if !path.ends_with('/') {
                    filepath.push('/');
                }
            }
            filepath.push_str(&song.basefilename());
        }
        if filepath.is_empty() || (filepath.contains('/') && (dir_section(&filepath).is_empty() || file_part(&filepath).is_empty())) {
            return None;
        }
        let filepath = self.remove_characters(&filepath);
        let mut extension = extension.to_string();
        if extension.is_empty() {
            let own = suffix(file_part(&filepath));
            extension = if own.is_empty() { song.suffix() } else { own.to_string() };
        }
        let dir = dir_part(&filepath);
        let mut path = String::new();
        if !dir.is_empty() && dir != "." {
            path.push_str(dir);
            path.push('/');
        }
        path.push_str(complete_base_name(file_part(&filepath)));
        let old: Vec<&str> = path.split('/').collect();
        let mut parts = Vec::new();
        for (i, part) in old.iter().enumerate() {
            let mut part = remove_invalid_prefix(part).trim().to_string();
            if part.is_empty() {
                if i < old.len() - 1 {
                    continue;
                }
                let base = song.basefilename();
                part = remove_invalid_prefix(&self.remove_characters(complete_base_name(&base))).trim().to_string();
                if part.is_empty() {
                    return None;
                }
            }
            parts.push(part);
        }
        let mut path = parts.join("/");
        if self.replace_spaces {
            path = path.chars().map(|c| if c.is_whitespace() { '_' } else { c }).collect();
        }
        if !extension.is_empty() {
            path.push('.');
            path.push_str(&extension);
        }
        Some((path, unique))
    }

    fn remove_characters(&self, path: &str) -> String {
        let mut path: String = path.to_string();
        if self.remove_problematic {
            path.retain(|c| !PROBLEMATIC.contains(c));
        }
        path = self.replace_non_ascii(&path);
        if self.remove_non_fat {
            path.retain(fat_allowed);
        }
        simplified(&path)
    }

    /// `block` with its tags and its `{…}` blocks filled in, and whether a
    /// tag of it was empty; a block with an empty tag is left out.
    fn parse_block(&self, block: &str, song: &Song, unique: &mut bool) -> (String, bool) {
        let mut out = String::new();
        let mut empty = false;
        let mut rest = block;
        loop {
            let brace = find_block(rest);
            let tag = rest.find('%');
            let (start, len, value) = match (brace, tag) {
                (Some((b, inner_len)), t) if t.is_none_or(|t| b < t) => {
                    let inner = &rest[b + 1..b + 1 + inner_len];
                    let (value, block_empty) = self.parse_block(inner, song, unique);
                    (b, inner_len + 2, if block_empty { String::new() } else { value })
                }
                (_, Some(t)) => {
                    let name: String = rest[t + 1..].chars().take_while(|c| c.is_ascii_alphabetic()).collect();
                    let value = self.tag_value(&name, song);
                    if value.is_empty() {
                        empty = true;
                    } else if UNIQUE_TAGS.contains(&name.as_str()) {
                        *unique = true;
                    }
                    (t, 1 + name.len(), value)
                }
                _ => break,
            };
            out.push_str(&rest[..start]);
            out.push_str(&value);
            rest = &rest[start + len..];
        }
        out.push_str(rest);
        (out, empty)
    }

    fn tag_value(&self, tag: &str, song: &Song) -> String {
        let m = song.meta;
        let mut value = match tag {
            "title" | "album" | "artist" | "composer" | "performer" | "grouping" | "lyrics" | "genre" | "comment" => song.text(tag),
            "year" => number(&m.year).to_string(),
            "originalyear" => match number(&m.original_date) {
                0 => number(&m.year),
                y => y,
            }
            .to_string(),
            "track" => number(&m.track).to_string(),
            "disc" => number(&m.disc).to_string(),
            "length" => m.length_ms.map_or(0, |ms| ms / 1000).to_string(),
            "bitrate" => m.bitrate_kbps.unwrap_or(0).to_string(),
            "samplerate" => m.sample_rate.unwrap_or(0).to_string(),
            "bitdepth" => m.bits_per_sample.unwrap_or(0).to_string(),
            "extension" => song.suffix(),
            "artistinitial" => {
                let artist = song.effective_albumartist();
                let artist = artist.trim();
                let bare = strip_the(artist);
                bare.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default()
            }
            "albumartist" if song.is_compilation() => "Various Artists".to_string(),
            "albumartist" => song.effective_albumartist(),
            _ => String::new(),
        };
        if value == "0" || value == "-1" {
            value.clear();
        }
        if tag == "track" && value.chars().count() == 1 {
            value.insert(0, '0');
        }
        if self.remove_non_fat || self.remove_non_ascii {
            value = value
                .chars()
                .map(|c| {
                    if (c as u32) < 128 {
                        return c.to_string();
                    }
                    let replaced = self.replace_non_ascii(&c.to_string());
                    if replaced.contains('/') || replaced.contains('\\') {
                        replaced.replace(['/', '\\'], &REMOVED.to_string())
                    } else {
                        c.to_string()
                    }
                })
                .collect();
        }
        value.retain(|c| c != '/' && c != '\\');
        if self.remove_problematic {
            value.retain(|c| c != '.');
        }
        value.trim().to_string()
    }

    /// Strawberry's `ReplaceNonAsciiCharacters`.
    fn replace_non_ascii(&self, text: &str) -> String {
        let mut text = text.to_string();
        if self.remove_non_fat || (self.remove_non_ascii && !self.allow_ascii_ext) {
            text = transliterate(&text);
        }
        if self.remove_non_ascii {
            let limit = if self.allow_ascii_ext { 255 } else { 128 };
            let nfd = icu_normalizer::DecomposingNormalizerBorrowed::new_nfd();
            text = text
                .chars()
                .filter_map(|c| {
                    if (c as u32) < limit {
                        return Some(c);
                    }
                    let first = nfd.normalize(&c.to_string()).chars().next()?;
                    let decomposed = first != c;
                    (decomposed && (first as u32) < limit).then_some(first)
                })
                .collect();
        }
        text
    }
}

/// Strawberry's `Utilities::Transliterate`, "Any-Latin; Latin-ASCII": ASCII
/// stays as it is.
fn transliterate(text: &str) -> String {
    if text.is_ascii() {
        return text.to_string();
    }
    deunicode::deunicode(text)
}

/// `name` without a leading "the " in any case.
fn strip_the(name: &str) -> &str {
    let lower = name.get(..3).map(str::to_lowercase);
    if lower.as_deref() == Some("the") && name[3..].starts_with(char::is_whitespace) {
        name[3..].trim_start()
    } else {
        name
    }
}

/// What is before the last slash, Qt's `section('/', 0, -2)`.
fn dir_section(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..i])
}

/// The first `{…}` holding no braces in `s`: where it starts and how long
/// its inside is; Strawberry's `\{([^{}]+)\}`.
fn find_block(s: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(open) = s[from..].find('{').map(|i| i + from) {
        let inner = &s[open + 1..];
        match inner.find(['{', '}']) {
            Some(end) if end > 0 && inner[end..].starts_with('}') => return Some((open, end)),
            _ => from = open + 1,
        }
    }
    None
}

/// The tag names in `format`, each `%` with the letters after it.
fn tags(format: &str) -> impl Iterator<Item = &str> {
    format.match_indices('%').map(move |(i, _)| {
        let rest = &format[i + 1..];
        let end = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
        &rest[..end]
    })
}

/// Names made unique among the tracks organized together, as Strawberry's
/// `Organize::UniqueFilenames`: a taken name gets ` (2)`, ` (3)`… before
/// its extension; a track keeps the name it has already.
#[derive(Debug, Default)]
pub struct UniqueNames {
    root: String,
    root_key: String,
    reserved: HashMap<String, usize>,
    used: HashSet<String>,
    next_number: HashMap<String, u32>,
}

impl UniqueNames {
    /// For names under `root`, where the tracks at `sources` may already be.
    pub fn new(root: &str, sources: &[&str]) -> UniqueNames {
        let mut u = UniqueNames::default();
        if !root.is_empty() {
            u.root = clean_path(root);
            u.root_key = key(&u.root);
            if !u.root_key.ends_with('/') {
                u.root_key.push('/');
            }
        }
        for s in sources {
            let k = u.root_relative_key(s);
            if !k.is_empty() {
                *u.reserved.entry(k).or_default() += 1;
            }
        }
        u
    }

    fn root_relative_key(&self, source: &str) -> String {
        if self.root_key.is_empty() || source.is_empty() {
            return String::new();
        }
        let k = key(&clean_path(source));
        k.strip_prefix(&self.root_key).map(str::to_string).unwrap_or_default()
    }

    /// The track at `source` was moved away: its name is free.
    pub fn release(&mut self, source: &str) {
        let k = self.root_relative_key(source);
        if let Some(n) = self.reserved.get_mut(&k) {
            *n -= 1;
            if *n == 0 {
                self.reserved.remove(&k);
            }
        }
    }

    fn is_available(&self, name: &str, k: &str, source: &str, source_key: &str) -> bool {
        if self.used.contains(k) {
            return false;
        }
        if !self.reserved.contains_key(k) {
            return true;
        }
        let own_file = !self.root.is_empty() && !source.is_empty() && clean_path(&format!("{}/{name}", self.root)) == clean_path(source);
        let only_own = source_key == k && self.reserved.get(k) == Some(&1);
        own_file || only_own
    }

    /// `name`, or a numbered one when it is taken, for the track at `source`.
    pub fn make(&mut self, name: &str, source: &str) -> String {
        let source_key = self.root_relative_key(source);
        let k = key(name);
        if self.is_available(name, &k, source, &source_key) {
            self.used.insert(k);
            return name.to_string();
        }
        let file = file_part(name);
        let ext = suffix(file);
        let without = if ext.is_empty() { name } else { &name[..name.len() - ext.len() - 1] };
        let dot_ext = if ext.is_empty() { String::new() } else { format!(".{ext}") };
        let prefix_key = key(&format!("{without}("));
        let suffix_key = key(&format!("){dot_ext}"));
        if source_key.len() > prefix_key.len() + suffix_key.len()
            && source_key.starts_with(&prefix_key)
            && source_key.ends_with(&suffix_key)
        {
            if let Ok(n) = source_key[prefix_key.len()..source_key.len() - suffix_key.len()].parse::<u32>() {
                let own = format!("{without}({n}){dot_ext}");
                let own_key = key(&own);
                if n >= 2 && self.is_available(&own, &own_key, source, &source_key) {
                    self.used.insert(own_key);
                    return own;
                }
            }
        }
        let mut n = self.next_number.get(&k).copied().unwrap_or(2);
        let (unique, unique_key) = loop {
            let candidate = format!("{without}({n}){dot_ext}");
            let ck = key(&candidate);
            n += 1;
            if self.is_available(&candidate, &ck, source, &source_key) {
                break (candidate, ck);
            }
        };
        self.next_number.insert(k, n);
        self.used.insert(unique_key);
        unique
    }
}

/// Strawberry's key of a name: NFC and case folded.
fn key(name: &str) -> String {
    icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(name).to_lowercase()
}

/// Qt's `QDir::cleanPath`: no doubled slashes, `.` or `..` parts, no
/// trailing slash.
pub fn clean_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            ".." if absolute => {}
            p => parts.push(p),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

// --- moving and copying, Strawberry's FilesystemMusicStorage -------------------

/// A track to organize and the name it gets under the folder.
#[derive(Debug, Clone, PartialEq)]
pub struct NewSong {
    pub source: String,
    pub new_filename: String,
    /// Whether the name is made unique among the tracks organized; a name
    /// that cannot be leaves the dialog's OK off.
    pub unique: bool,
}

/// Why a track was not organized, with Strawberry's message for each.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// "The tracks of the CUE sheet %1 were not organized, the tracks of a
    /// CUE sheet can't be organized."
    Cue(String),
    /// "File %1 does not exist."
    NotThere(String),
    /// "Destination %1 is outside of %2."
    Outside(String, String),
    /// "Failed to create directory %1."
    NoFolder(String),
    /// "Destination file %1 exists, but not allowed to overwrite."
    Exists(String),
    /// "Could not move file %1 to %2."
    CannotMove(String, String),
    /// "Could not copy file %1 to %2."
    CannotCopy(String, String),
}

/// What organizing did: each moved or copied track's old and new path,
/// the names of those that failed and why.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Outcome {
    pub done: Vec<(String, String)>,
    pub failed: Vec<String>,
    pub log: Vec<Problem>,
}

/// How to organize, as the dialog's options say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub copy: bool,
    pub overwrite: bool,
    pub albumcover: bool,
    /// Popamp's own, beyond Strawberry: a moved track's folder outside the
    /// collection goes too when it is left empty.
    pub remove_empty: bool,
}

/// Organizes `songs` into the folder `root`, Strawberry's
/// `Organize::ProcessSomeFiles`: a track whose new file is there already
/// is skipped unless overwriting; a moved track's folder, left empty, goes
/// up to the collection folder (of `roots`) it was in. `cover_of` finds a
/// track's album cover file, which goes along with
/// "Copy album cover artwork". `cue` tells a CUE sheet's track: its sheet.
pub fn organize(
    root: &str,
    songs: &[NewSong],
    options: Options,
    roots: &[String],
    cover_of: &dyn Fn(&Path) -> Option<std::path::PathBuf>,
    cue: &dyn Fn(&str) -> Option<String>,
) -> Outcome {
    let sources: Vec<&str> = songs.iter().map(|s| s.source.as_str()).collect();
    let mut unique = UniqueNames::new(root, &sources);
    let mut out = Outcome::default();
    let mut cues_skipped = HashSet::new();
    for song in songs {
        if let Some(sheet) = cue(&song.source) {
            if cues_skipped.insert(sheet.clone()) {
                out.failed.push(song.source.clone());
                out.log.push(Problem::Cue(sheet));
            }
            continue;
        }
        let new = if song.unique { unique.make(&song.new_filename, &song.source) } else { song.new_filename.clone() };
        let dest = Path::new(root).join(&new);
        if !options.overwrite && dest.exists() {
            continue;
        }
        let src = Path::new(&song.source);
        let cover = cover_of(src).filter(|_| options.albumcover).and_then(|c| Some((dest.parent()?.join(c.file_name()?), c)));
        let original_root = (!options.copy).then(|| original_root(roots, src)).flatten();
        match copy_to_storage(src, Path::new(root), &dest, options, cover, (original_root.as_deref(), roots)) {
            Ok(()) => {
                if !options.copy {
                    unique.release(&song.source);
                }
                out.done.push((song.source.clone(), dest.to_string_lossy().into_owned()));
            }
            Err(p) => {
                out.failed.push(src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                out.log.push(p);
            }
        }
    }
    out
}

/// The deepest of `roots` the file at `file` is in, Strawberry's
/// `Organize::OriginalRoot`.
fn original_root(roots: &[String], file: &Path) -> Option<String> {
    let dir = clean_path(&file.parent()?.to_string_lossy());
    roots
        .iter()
        .map(|r| clean_path(r))
        .filter(|r| dir == *r || dir.starts_with(&format!("{}/", r.trim_end_matches('/'))))
        .max_by_key(String::len)
}

/// Whether `dir` is one of the collection's folders, which stay even empty.
fn roots_have(roots: &[String], dir: &Path) -> bool {
    let dir = clean_path(&dir.to_string_lossy());
    roots.iter().any(|r| clean_path(r) == dir)
}

fn copy_to_storage(
    src: &Path,
    root: &Path,
    dest: &Path,
    options: Options,
    cover: Option<(std::path::PathBuf, std::path::PathBuf)>,
    (original_root, roots): (Option<&str>, &[String]),
) -> Result<(), Problem> {
    let shown = |p: &Path| p.to_string_lossy().into_owned();
    if clean_path(&shown(src)) == clean_path(&shown(dest)) {
        return Ok(());
    }
    if !src.exists() {
        return Err(Problem::NotThere(shown(src)));
    }
    let root_path = clean_path(&shown(root));
    if !clean_path(&shown(dest)).starts_with(&format!("{}/", root_path.trim_end_matches('/'))) {
        return Err(Problem::Outside(clean_path(&shown(dest)), root_path));
    }
    let dir = dest.parent().unwrap_or(root);
    if std::fs::create_dir_all(dir).is_err() {
        return Err(Problem::NoFolder(shown(dir)));
    }
    let cover = cover.filter(|(cover_dest, cover_src)| clean_path(&shown(cover_dest)) != clean_path(&shown(cover_src)));
    let replace = options.overwrite && dest.exists();
    if dest.exists() && !options.overwrite {
        return Err(Problem::Exists(shown(dest)));
    }
    if options.copy {
        copy_staged(src, dest, replace).map_err(|_| Problem::CannotCopy(shown(src), shown(dest)))?;
        copy_optional_cover(cover.as_ref(), options.overwrite);
        return Ok(());
    }
    move_file(src, dest, replace).map_err(|_| Problem::CannotMove(shown(src), shown(dest)))?;
    copy_optional_cover(cover.as_ref(), options.overwrite);
    let original_dir = src.parent().unwrap_or(Path::new("."));
    if let Some((cover_dest, cover_src)) = &cover {
        let only_cover = std::fs::read_dir(original_dir)
            .map(|d| d.filter_map(Result::ok).map(|e| e.file_name()).collect::<Vec<_>>())
            .is_ok_and(|left| left.len() == 1 && Some(left[0].as_os_str()) == cover_src.file_name());
        if cover_src.parent() == Some(original_dir) && only_cover && same_contents(cover_src, cover_dest) {
            let _ = std::fs::remove_file(cover_src);
        }
    }
    let emptied = std::fs::read_dir(original_dir).is_ok_and(|mut d| d.next().is_none());
    if original_root.is_none() && options.remove_empty && !roots_have(roots, original_dir) && emptied {
        let _ = std::fs::remove_dir(original_dir);
    }
    if let Some(root) = original_root {
        let mut dir = original_dir.to_path_buf();
        while clean_path(&shown(&dir)).starts_with(&format!("{}/", root.trim_end_matches('/')))
            && std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_none())
        {
            if std::fs::remove_dir(&dir).is_err() {
                break;
            }
            if !dir.pop() {
                break;
            }
        }
    }
    Ok(())
}

/// Copies the album cover beside the new file once the track is there: a
/// cover there already is replaced only when overwriting.
fn copy_optional_cover(cover: Option<&(std::path::PathBuf, std::path::PathBuf)>, overwrite: bool) {
    let Some((dest, src)) = cover else { return };
    if dest.exists() && !overwrite {
        return;
    }
    if let Err(e) = copy_staged(src, dest, dest.exists()) {
        log::warn!("could not copy the album cover {} to {}: {e}", src.display(), dest.display());
    }
}

fn same_contents(a: &Path, b: &Path) -> bool {
    matches!((std::fs::read(a), std::fs::read(b)), (Ok(x), Ok(y)) if x == y)
}

/// Copies `src` to a hidden file beside `dest`, then puts it in its place:
/// `dest` never shows half written. Without `replace`, a file there stays.
fn copy_staged(src: &Path, dest: &Path, replace: bool) -> std::io::Result<()> {
    let dir = dest.parent().unwrap_or(Path::new("."));
    let temp = dir.join(format!(".popamp-{}-{}", std::process::id(), fastrand::u64(..)));
    let staged = std::fs::copy(src, &temp).and_then(|_| {
        if !replace && dest.exists() {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "the file is there"));
        }
        std::fs::rename(&temp, dest)
    });
    if staged.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    staged
}

/// Moves `src` to `dest`: renamed on one disk, else copied and removed.
fn move_file(src: &Path, dest: &Path, replace: bool) -> std::io::Result<()> {
    if !replace && dest.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "the file is there"));
    }
    match std::fs::rename(src, dest) {
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {}
        done => return done,
    }
    copy_staged(src, dest, replace)?;
    std::fs::remove_file(src).inspect_err(|_| {
        let _ = std::fs::remove_file(dest);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(pairs: &[(&str, &str)]) -> TrackMeta {
        let mut m = TrackMeta::default();
        for (k, v) in pairs {
            let v = Some(v.to_string());
            match *k {
                "title" => m.title = v,
                "artist" => m.artist = v,
                "albumartist" => m.album_artist = v,
                "album" => m.album = v,
                "track" => m.track = v,
                "disc" => m.disc = v,
                "year" => m.year = v,
                _ => unreachable!(),
            }
        }
        m
    }

    fn name(format: &Format, m: &TrackMeta, file: &str) -> Option<(String, bool)> {
        format.filename_for(&Song { meta: m, path: Path::new(file) }, "")
    }

    #[test]
    fn the_default_format_names_a_track_as_strawberry_does() {
        let f = Format { remove_problematic: true, ..Format::new(DEFAULT_FORMAT) };
        let m = meta(&[("title", "Bohemian Rhapsody"), ("artist", "Queen"), ("album", "A Night at the Opera"), ("track", "11/12")]);
        let want = "Queen/A_Night_at_the_Opera/11_-_Queen_-_A_Night_at_the_Opera_-_Bohemian_Rhapsody.flac";
        assert_eq!(name(&f, &m, "/in/x.flac"), Some((want.into(), true)));
        let m = meta(&[("title", "Song"), ("artist", "A"), ("album", "B"), ("track", "3"), ("disc", "2")]);
        assert_eq!(name(&f, &m, "/in/x.mp3").unwrap().0, "A/B_(Disc_2)/03_-_A_-_B_(Disc_2)_-_Song.mp3");
    }

    #[test]
    fn a_block_with_an_empty_tag_is_left_out() {
        let f = Format { replace_spaces: false, ..Format::new("%artist/{%track - }%title{ (%year)}") };
        let m = meta(&[("title", "T"), ("artist", "A")]);
        assert_eq!(name(&f, &m, "/in/x.ogg"), Some(("A/T.ogg".into(), true)));
    }

    #[test]
    fn without_tags_the_file_keeps_its_name_and_is_not_made_unique() {
        let f = Format::new("%artist/%album/%title.%extension");
        let m = TrackMeta::default();
        assert_eq!(name(&f, &m, "/in/My Song.mp3"), None, "an empty folder part leaves no name");
        let f = Format::new("%title.%extension");
        assert_eq!(name(&f, &m, "/in/My Song.mp3"), Some(("My_Song.mp3".into(), false)));
    }

    #[test]
    fn slashes_in_tags_and_problematic_characters_go() {
        let f = Format { remove_problematic: true, replace_spaces: false, ..Format::new("%artist/%title") };
        let m = meta(&[("title", "What? <Live>"), ("artist", "AC/DC")]);
        assert_eq!(name(&f, &m, "/in/x.mp3").unwrap().0, "ACDC/What Live.mp3");
    }

    #[test]
    fn ascii_and_fat_options_transliterate() {
        let m = meta(&[("title", "Привет мир"), ("artist", "Björk")]);
        let ascii = Format { remove_non_ascii: true, replace_spaces: false, ..Format::new("%artist/%title") };
        assert_eq!(name(&ascii, &m, "/in/x.mp3").unwrap().0, "Bjork/Privet mir.mp3");
        let ext = Format { allow_ascii_ext: true, ..ascii.clone() };
        assert_eq!(name(&ext, &m, "/in/x.mp3").unwrap().0, "Björk/x.mp3", "no Cyrillic in extended ASCII: the file's own name");
    }

    #[test]
    fn a_format_is_valid_with_known_tags_and_one_level_of_braces() {
        assert!(Format::new(DEFAULT_FORMAT).is_valid());
        assert!(!Format::new("%artist/%nope").is_valid());
        assert!(!Format::new("{%artist{%album}}").is_valid());
        assert!(!Format::new("{%artist").is_valid());
        assert!(!Format::new("%").is_valid(), "an empty tag is unknown");
    }

    #[test]
    fn taken_names_are_numbered_and_a_track_keeps_its_own() {
        let mut u = UniqueNames::new("/music", &["/music/A/x.mp3"]);
        assert_eq!(u.make("A/y.mp3", "/in/1.mp3"), "A/y.mp3");
        assert_eq!(u.make("A/y.mp3", "/in/2.mp3"), "A/y(2).mp3");
        assert_eq!(u.make("A/Y.mp3", "/in/3.mp3"), "A/Y(3).mp3", "case does not tell names apart");
        assert_eq!(u.make("A/x.mp3", "/music/A/x.mp3"), "A/x.mp3", "its own name");
        assert_eq!(u.make("A/x.mp3", "/in/4.mp3"), "A/x(2).mp3");
    }

    #[test]
    fn paths_are_cleaned_as_qt_does() {
        assert_eq!(clean_path("/a//b/./c/../d/"), "/a/b/d");
        assert_eq!(clean_path("a\\b"), "a/b");
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("popamp-organize-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn song(source: &Path, new: &str) -> NewSong {
        NewSong { source: source.to_string_lossy().into_owned(), new_filename: new.into(), unique: true }
    }

    const MOVE: Options = Options { copy: false, overwrite: false, albumcover: true, remove_empty: false };

    #[test]
    fn moving_takes_the_cover_and_leaves_no_empty_folder() {
        let d = scratch("move");
        let (lib, old) = (d.join("lib"), d.join("lib/old/album"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("1.mp3"), "one").unwrap();
        std::fs::write(old.join("cover.jpg"), "art").unwrap();
        let roots = [lib.to_string_lossy().into_owned()];
        let cover = |p: &Path| Some(p.with_file_name("cover.jpg")).filter(|c| c.exists());
        let out = organize(&roots[0], &[song(&old.join("1.mp3"), "A/B/01.mp3")], MOVE, &roots, &cover, &|_| None);
        assert_eq!(out.log, []);
        assert_eq!(std::fs::read(lib.join("A/B/01.mp3")).unwrap(), b"one");
        assert_eq!(std::fs::read(lib.join("A/B/cover.jpg")).unwrap(), b"art");
        assert!(!lib.join("old").exists(), "the emptied folders went, up to the collection folder");
        assert!(lib.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn copying_keeps_the_original_skips_one_there_and_numbers_twins() {
        let d = scratch("copy");
        let lib = d.join("lib");
        std::fs::write(d.join("a.mp3"), "a").unwrap();
        std::fs::write(d.join("b.mp3"), "b").unwrap();
        let copy = Options { copy: true, ..MOVE };
        let root = lib.to_string_lossy().into_owned();
        let songs = [song(&d.join("a.mp3"), "X/t.mp3"), song(&d.join("b.mp3"), "X/t.mp3")];
        let out = organize(&root, &songs, copy, &[], &|_| None, &|_| None);
        assert_eq!(out.done.len(), 2);
        assert_eq!(
            (std::fs::read(lib.join("X/t.mp3")).unwrap(), std::fs::read(lib.join("X/t(2).mp3")).unwrap()),
            (b"a".to_vec(), b"b".to_vec())
        );
        assert!(d.join("a.mp3").exists());
        std::fs::write(d.join("c.mp3"), "c").unwrap();
        let out = organize(&root, &[song(&d.join("c.mp3"), "X/t.mp3")], copy, &[], &|_| None, &|_| None);
        assert_eq!(out, Outcome::default(), "a file there is skipped without overwrite, not numbered");
        assert_eq!(std::fs::read(lib.join("X/t.mp3")).unwrap(), b"a");
        let out = organize(&root, &[song(&d.join("c.mp3"), "X/t.mp3")], Options { overwrite: true, ..copy }, &[], &|_| None, &|_| None);
        assert_eq!((out.done.len(), std::fs::read(lib.join("X/t.mp3")).unwrap()), (1, b"c".to_vec()), "overwritten");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_cue_track_and_a_missing_file_are_reported() {
        let d = scratch("fail");
        let root = d.join("lib").to_string_lossy().into_owned();
        let cue = |l: &str| l.contains(".cue#").then(|| "/m/disc.cue".to_string());
        let songs =
            [song(Path::new("/m/disc.cue#1"), "a.flac"), song(Path::new("/m/disc.cue#2"), "b.flac"), song(&d.join("gone.mp3"), "c.mp3")];
        let out = organize(&root, &songs, MOVE, &[], &|_| None, &cue);
        assert_eq!(out.log, [Problem::Cue("/m/disc.cue".into()), Problem::NotThere(d.join("gone.mp3").to_string_lossy().into_owned())]);
        assert_eq!(out.failed.len(), 2, "one for the sheet, one for the file");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_emptied_folder_outside_the_collection_goes_only_when_asked_and_a_collection_folder_stays() {
        let d = scratch("empty");
        let (lib, other) = (d.join("lib"), d.join("other"));
        for dir in [d.join("in1"), d.join("in2"), other.clone()] {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("a.mp3"), "a").unwrap();
        }
        let roots = [lib.to_string_lossy().into_owned(), other.to_string_lossy().into_owned()];
        let go = |dir: &str, n: &str, remove_empty| {
            let s = song(&d.join(dir).join("a.mp3"), &format!("{n}.mp3"));
            organize(&roots[0], &[s], Options { remove_empty, ..MOVE }, &roots, &|_| None, &|_| None)
        };
        go("in1", "1", false);
        assert!(d.join("in1").exists(), "kept, as Strawberry does");
        go("in2", "2", true);
        assert!(!d.join("in2").exists(), "removed when asked");
        go("other", "3", true);
        assert!(other.exists(), "a collection folder stays, empty or not");
        let _ = std::fs::remove_dir_all(&d);
    }
}
