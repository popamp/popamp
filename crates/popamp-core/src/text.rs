//! Text helpers shared by the parsers.

/// Decodes UTF-8 (with or without BOM); falls back to Windows-1251 for
/// Cyrillic text and to Windows-1252 for the rest.
/// `name` as a file name: no slashes or the other characters a file name
/// cannot have on some systems. `None` when nothing is left of it.
pub fn file_name(name: &str) -> Option<String> {
    let bad = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    let name: String = name.chars().map(|c| if bad(c) { '_' } else { c }).collect();
    let name = name.trim().trim_matches('.').trim();
    (!name.is_empty()).then(|| name.to_string())
}

pub fn decode_lossy(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let legacy = if looks_cyrillic(bytes) { encoding_rs::WINDOWS_1251 } else { encoding_rs::WINDOWS_1252 };
    legacy.decode_without_bom_handling(bytes).0.into_owned()
}

/// Cyrillic words in Windows-1251 are runs of bytes 0xC0..=0xFF (А..я);
/// Western text has an accented letter here and there, seldom three in a row.
fn looks_cyrillic(bytes: &[u8]) -> bool {
    bytes.split(|&b| b < 0xC0).any(|run| run.len() >= 3)
}

/// Decodes `%XX` escapes (as found in `file://` URLs).
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    decode_lossy(&out)
}

/// Encodes a filesystem path as a `file://` URL.
pub fn path_to_file_url(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.find(';') else { break };
        let ent = &rest[1..semi];
        let decoded = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Formats milliseconds as `m:ss` or `h:mm:ss`.
pub fn format_duration_ms(ms: u64) -> String {
    let secs = ms / 1000;
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// Compares strings so that embedded numbers sort numerically ("2" < "10").
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    bi.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                ai.next();
                bi.next();
            }
        }
    }
}

/// Keeps a field of a tab-separated line on its line: backslash, tab and line breaks are escaped.
pub fn escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out
}

/// Undoes [`escape_field`].
pub fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_a_file_can_have() {
        assert_eq!(file_name("  Road / trip?  ").as_deref(), Some("Road _ trip_"));
        assert_eq!(file_name("..."), None);
        assert_eq!(file_name("   "), None);
    }

    #[test]
    fn decodes_cp1252() {
        assert_eq!(decode_lossy(b"caf\xe9 \x93x\x94"), "café “x”");
        assert_eq!(decode_lossy("naïve".as_bytes()), "naïve");
    }

    #[test]
    fn decodes_cyrillic_cp1251() {
        let (bytes, _, _) = encoding_rs::WINDOWS_1251.encode("TITLE \"Тучи\" — Иванушки");
        assert_eq!(decode_lossy(&bytes), "TITLE \"Тучи\" — Иванушки");
        assert_eq!(decode_lossy(b"Gr\xf6\xdfe \xc0 la"), "Größe À la", "short runs stay Western");
    }

    #[test]
    fn percent_round_trip() {
        let p = "/music/A & B/01 – song.mp3";
        let url = path_to_file_url(p);
        assert_eq!(percent_decode(url.trim_start_matches("file://")), p);
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn xml_entities() {
        assert_eq!(xml_unescape("a &amp; b &#65;&#x42; &bogus"), "a & b AB &bogus");
        assert_eq!(xml_unescape(&xml_escape("<a & \"b\">")), "<a & \"b\">");
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["track10", "Track2", "track1"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["track1", "Track2", "track10"]);
    }

    #[test]
    fn durations() {
        assert_eq!(format_duration_ms(61_000), "1:01");
        assert_eq!(format_duration_ms(3_725_000), "1:02:05");
    }
}
