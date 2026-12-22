//! Track metadata as shown in the playlist and fed to title formatting.

use crate::atf::Fields;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A track's tags and what reading it measured. Saved under the names
/// Vorbis comments and MusicBrainz Picard give them (`albumartist`,
/// `tracknumber`, `date`...), plus a few of Popamp's own (`length_ms`,
/// `bitrate` in kbit/s); a value that is not there is not written. Any
/// other key, such as one a plug-in sends, is kept in `extra` as it came.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(rename = "albumartist", skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(rename = "date", skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    /// `3` or `3/12`.
    #[serde(rename = "tracknumber", skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    /// `1` or `1/2`.
    #[serde(rename = "discnumber", skip_serializing_if = "Option::is_none")]
    pub disc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length_ms: Option<u64>,
    #[serde(rename = "bitrate", skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
    #[serde(rename = "samplerate", skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaygain_track_gain: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaygain_album_gain: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaygain_track_peak: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaygain_album_peak: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bpm: Option<String>,
    #[serde(rename = "originaldate", skip_serializing_if = "Option::is_none")]
    pub original_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grouping: Option<String>,
    #[serde(rename = "musicbrainz_trackid", skip_serializing_if = "Option::is_none")]
    pub musicbrainz_track_id: Option<String>,
    #[serde(rename = "bitspersample", skip_serializing_if = "Option::is_none")]
    pub bits_per_sample: Option<u32>,
    /// Every other key, as it came.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Field provider combining a location with its (optional) metadata.
pub struct TrackFields<'a> {
    pub location: &'a str,
    pub meta: Option<&'a TrackMeta>,
}

impl Fields for TrackFields<'_> {
    fn field(&self, name: &str) -> Option<String> {
        let m = self.meta;
        let get = |f: fn(&TrackMeta) -> &Option<String>| m.and_then(|m| f(m).clone());
        match name {
            "filename" => Some(self.location.to_string()),
            "folder" => {
                let trimmed = self.location.trim_end_matches('/');
                trimmed.rfind('/').map(|i| trimmed[..i].to_string())
            }
            "title" => get(|m| &m.title),
            "artist" => get(|m| &m.artist),
            "album" => get(|m| &m.album),
            "albumartist" => get(|m| &m.album_artist).or_else(|| get(|m| &m.artist)),
            "year" | "date" => get(|m| &m.year),
            "genre" => get(|m| &m.genre),
            "track" | "tracknumber" => get(|m| &m.track).map(|t| t.split('/').next().unwrap_or("").to_string()),
            "disc" | "discnumber" => get(|m| &m.disc),
            "comment" => get(|m| &m.comment),
            "composer" => get(|m| &m.composer),
            "length" => m.and_then(|m| m.length_ms).map(crate::text::format_duration_ms),
            "length_seconds" => m.and_then(|m| m.length_ms).map(|l| (l / 1000).to_string()),
            "bitrate" => m.and_then(|m| m.bitrate_kbps).map(|b| b.to_string()),
            "samplerate" => m.and_then(|m| m.sample_rate).map(|s| s.to_string()),
            "channels" => m.and_then(|m| m.channels).map(|c| c.to_string()),
            "type" | "codec" => get(|m| &m.codec),
            "bpm" => get(|m| &m.bpm),
            "originaldate" => get(|m| &m.original_date),
            "label" => get(|m| &m.label),
            "grouping" => get(|m| &m.grouping),
            "musicbrainz_trackid" => get(|m| &m.musicbrainz_track_id),
            "bitspersample" => m.and_then(|m| m.bits_per_sample).map(|b| b.to_string()),
            "replaygain_track_gain" => m.and_then(|m| m.replaygain_track_gain).map(|g| g.to_string()),
            "replaygain_album_gain" => m.and_then(|m| m.replaygain_album_gain).map(|g| g.to_string()),
            "replaygain_track_peak" => m.and_then(|m| m.replaygain_track_peak).map(|g| g.to_string()),
            "replaygain_album_peak" => m.and_then(|m| m.replaygain_album_peak).map(|g| g.to_string()),
            other => m.and_then(|m| m.extra.get(other)).map(|v| match v {
                serde_json::Value::String(s) => s.clone(),
                v => v.to_string(),
            }),
        }
    }
}

/// Parses ReplayGain values such as "-6.54 dB".
pub fn parse_gain(s: &str) -> Option<f32> {
    let t = s.trim().trim_end_matches(|c: char| c.is_alphabetic() || c.is_whitespace());
    t.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_parse() {
        assert_eq!(parse_gain("-6.54 dB"), Some(-6.54));
        assert_eq!(parse_gain("+1.5dB"), Some(1.5));
        assert_eq!(parse_gain("0.98"), Some(0.98));
        assert_eq!(parse_gain("junk"), None);
    }

    #[test]
    fn fields() {
        let meta = TrackMeta { artist: Some("A".into()), track: Some("4/12".into()), length_ms: Some(65_000), ..Default::default() };
        let f = TrackFields { location: "/x/y/z.mp3", meta: Some(&meta) };
        assert_eq!(f.field("track").as_deref(), Some("4"));
        assert_eq!(f.field("albumartist").as_deref(), Some("A"));
        assert_eq!(f.field("length").as_deref(), Some("1:05"));
        assert_eq!(f.field("folder").as_deref(), Some("/x/y"));
    }

    #[test]
    fn tags_are_saved_under_their_standard_names_and_unknown_keys_come_back() {
        let line =
            r#"{"title":"Song","albumartist":"Various","tracknumber":"3/12","date":"1999","bitrate":320,"country":"US","popularity":7}"#;
        let meta: TrackMeta = serde_json::from_str(line).unwrap();
        assert_eq!((meta.album_artist.as_deref(), meta.track.as_deref(), meta.bitrate_kbps), (Some("Various"), Some("3/12"), Some(320)));
        let f = TrackFields { location: "radio:/x", meta: Some(&meta) };
        assert_eq!(
            (f.field("country").as_deref(), f.field("popularity").as_deref()),
            (Some("US"), Some("7")),
            "a plug-in's own key shows like a tag"
        );
        let back: serde_json::Value = serde_json::from_str(&serde_json::to_string(&meta).unwrap()).unwrap();
        assert_eq!(back, serde_json::from_str::<serde_json::Value>(line).unwrap(), "nothing added, nothing lost");
    }
}
