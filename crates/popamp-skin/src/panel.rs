//! A plug-in's panel: `panel.toml`, one window in the language of a
//! skin's own windows, which the player draws in the skin's playlist font
//! and colours. Its elements bind to the player's words (`title`,
//! `play`) and to the plug-in's own, written `plugin:<word>` and
//! declared under `[words]`. See docs/plugin-panels.md.
//!
//! It is checked as strictly as a skin: an unknown key, a word not
//! declared or a key that does not apply to an element type stops the
//! plug-in from loading, saying where.

use crate::layout::{Align, Place, Text};
use crate::names::N;
use crate::vector::{place_of, PosFile};
use popamp_core::Command;
use serde::de::Deserializer;
use serde::Deserialize;
use std::collections::BTreeSet;
use toml::Spanned;

/// The largest panel, in skin pixels.
const MAX_SIZE: i32 = 4000;

#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    /// Its size, and its smallest when it can be resized.
    pub size: (i32, i32),
    /// Resizable in these steps.
    pub resize_step: Option<(i32, i32)>,
    pub words: Words,
    /// Drawn in this order; the mouse goes to the last one under it.
    pub elements: Vec<Element>,
}

/// The plug-in's words, by what they carry.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Words {
    pub texts: BTreeSet<String>,
    pub flags: BTreeSet<String>,
    pub values: BTreeSet<String>,
    pub lines: BTreeSet<String>,
    pub commands: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub at: Place,
    pub kind: Kind,
    pub tip: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// Moves the panel and what is docked to it.
    Drag,
    /// One line of text.
    Text { text: Bound<Text>, align: Align },
    /// A button with a label, drawn by the player.
    Button { label: String, click: Bound<Command> },
    /// Text lines with a scroll bar; the line at the play position is lit.
    Lines {
        /// The plug-in's word.
        lines: String,
        align: Align,
        /// Scrolls to the lit line.
        follow: bool,
    },
    /// Resizes the panel.
    Resize,
    /// The cover of the track that plays, drawn by the player as large as
    /// it fits; nothing when it has none.
    Cover,
    /// A spinner the player turns while the plug-in works on something,
    /// such as a search; nothing when it is idle.
    Busy,
}

/// A player's word, or one of the plug-in's.
#[derive(Debug, Clone, PartialEq)]
pub enum Bound<T> {
    Player(T),
    Plugin(String),
}

/// Reads a panel file; `name` is how its mistakes call it.
pub fn parse(name: &str, text: &str) -> Result<Panel, String> {
    let at = |span: Option<std::ops::Range<usize>>, msg: &str| match span {
        Some(s) => format!("{name}, line {}: {msg}", text[..s.start.min(text.len())].matches('\n').count() + 1),
        None => format!("{name}: {msg}"),
    };
    let file: PanelFile = toml::from_str(text).map_err(|e| at(e.span(), e.message()))?;
    let size = check_size(file.size, "size").map_err(|m| at(None, &m))?;
    let resize_step = file.resize_step.map(|s| check_size(s, "resize_step")).transpose().map_err(|m| at(None, &m))?;
    let words = file.words.check().map_err(|m| at(None, &m))?;
    let elements = file
        .elements
        .iter()
        .map(|e| element(e.get_ref(), &words, resize_step.is_some()).map_err(|m| at(Some(e.span()), &m)))
        .collect::<Result<_, _>>()?;
    Ok(Panel { size, resize_step, words, elements })
}

fn check_size([w, h]: [i32; 2], what: &str) -> Result<(i32, i32), String> {
    match (1..=MAX_SIZE).contains(&w) && (1..=MAX_SIZE).contains(&h) {
        true => Ok((w, h)),
        false => Err(format!("`{what}` is a width and a height from 1 to {MAX_SIZE}")),
    }
}

// --- the file -------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelFile {
    size: [i32; 2],
    resize_step: Option<[i32; 2]>,
    #[serde(default)]
    words: WordsFile,
    #[serde(default, rename = "element")]
    elements: Vec<Spanned<ElementFile>>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct WordsFile {
    #[serde(default)]
    texts: Vec<String>,
    #[serde(default)]
    flags: Vec<String>,
    #[serde(default)]
    values: Vec<String>,
    #[serde(default)]
    lines: Vec<String>,
    #[serde(default)]
    commands: Vec<String>,
}

impl WordsFile {
    /// Each word is a name of lower-case letters, digits and dashes,
    /// declared once.
    fn check(self) -> Result<Words, String> {
        let mut seen = BTreeSet::new();
        let lists = [self.texts, self.flags, self.values, self.lines, self.commands];
        for word in lists.iter().flatten() {
            let good =
                !word.is_empty() && word.len() <= 40 && word.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !good {
                return Err(format!("the word `{word}` is not up to 40 lower-case letters, digits and dashes"));
            }
            if !seen.insert(word.clone()) {
                return Err(format!("the word `{word}` is declared twice"));
            }
        }
        let [texts, flags, values, lines, commands] = lists.map(|l| l.into_iter().collect());
        Ok(Words { texts, flags, values, lines, commands })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ElementFile {
    #[serde(rename = "type")]
    kind: String,
    rect: Option<[i32; 4]>,
    edges: Option<[PosFile; 4]>,
    text: Option<Word<Text>>,
    label: Option<String>,
    click: Option<Word<Command>>,
    lines: Option<String>,
    align: Option<N<Align>>,
    follow: Option<bool>,
    tip: Option<String>,
}

impl ElementFile {
    /// The fields that are set, besides `type`, `rect`, `edges` and `tip`.
    fn set_fields(&self) -> Vec<&'static str> {
        let fields = [
            ("text", self.text.is_some()),
            ("label", self.label.is_some()),
            ("click", self.click.is_some()),
            ("lines", self.lines.is_some()),
            ("align", self.align.is_some()),
            ("follow", self.follow.is_some()),
        ];
        fields.into_iter().filter(|f| f.1).map(|f| f.0).collect()
    }
}

/// The fields each element type uses.
const KINDS: &[(&str, &[&str])] = &[
    ("drag", &[]),
    ("text", &["text", "align"]),
    ("button", &["label", "click"]),
    ("lines", &["lines", "align", "follow"]),
    ("resize", &[]),
    ("cover", &[]),
    ("busy", &[]),
];

/// A word as written: `plugin:<word>`, or one of the player's.
enum Word<T> {
    Player(T),
    Plugin(String),
}

impl<'de, T: crate::names::Named> Deserialize<'de> for Word<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let word = String::deserialize(d)?;
        match word.strip_prefix("plugin:") {
            Some(own) => Ok(Word::Plugin(own.to_string())),
            None => N::<T>::deserialize(serde::de::value::StrDeserializer::<D::Error>::new(&word)).map(|n| Word::Player(n.0)),
        }
    }
}

fn element(f: &ElementFile, words: &Words, resizable: bool) -> Result<Element, String> {
    let Some((name, allowed)) = KINDS.iter().find(|k| k.0 == f.kind) else {
        let names: Vec<_> = KINDS.iter().map(|k| k.0).collect();
        return Err(format!("unknown element type `{}`; it can be one of: {}", f.kind, names.join(", ")));
    };
    if let Some(extra) = f.set_fields().into_iter().find(|n| !allowed.contains(n)) {
        return Err(format!("`{extra}` does not apply to type `{name}`"));
    }
    let align = f.align.map_or(Align::Left, |a| a.0);
    let kind = match *name {
        "drag" => Kind::Drag,
        "text" => Kind::Text { text: bound(f.text.as_ref().ok_or("a text needs `text`: what it shows")?, &words.texts, "text")?, align },
        "button" => Kind::Button {
            label: f.label.clone().ok_or("a button needs a `label`")?,
            click: bound(f.click.as_ref().ok_or("a button needs `click`: what it does")?, &words.commands, "command")?,
        },
        "lines" => {
            let word = f.lines.as_deref().ok_or("lines need `lines`: the plug-in's word they show")?;
            let own = word.strip_prefix("plugin:").ok_or_else(|| format!("`{word}`: lines show a word of the plug-in, `plugin:<word>`"))?;
            declared(own, &words.lines, "lines")?;
            Kind::Lines { lines: own.to_string(), align, follow: f.follow.unwrap_or(true) }
        }
        "resize" if !resizable => return Err("a panel without `resize_step` cannot be resized".into()),
        "resize" => Kind::Resize,
        "busy" => Kind::Busy,
        _ => Kind::Cover,
    };
    Ok(Element { at: place_of(f.rect, f.edges.as_ref())?, kind, tip: f.tip.clone() })
}

fn bound<T: Clone>(word: &Word<T>, declared_ones: &BTreeSet<String>, what: &str) -> Result<Bound<T>, String> {
    match word {
        Word::Player(t) => Ok(Bound::Player(t.clone())),
        Word::Plugin(own) => declared(own, declared_ones, what).map(|_| Bound::Plugin(own.clone())),
    }
}

fn declared(word: &str, list: &BTreeSet<String>, what: &str) -> Result<(), String> {
    match list.contains(word) {
        true => Ok(()),
        false if list.is_empty() => Err(format!("`plugin:{word}` is not declared: [words] has no {what}s")),
        false => {
            let known: Vec<_> = list.iter().map(String::as_str).collect();
            Err(format!("`plugin:{word}` is not declared; the {what}s in [words] are: {}", known.join(", ")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Pos;

    const LYRICS: &str = r#"
size = [275, 232]
resize_step = [25, 29]

[words]
lines = ["lyrics"]
texts = ["status"]
commands = ["reload"]

[[element]]
type = "drag"
rect = [0, 0, 275, 14]

[[element]]
type = "text"
rect = [6, 2, 200, 10]
text = "plugin:status"

[[element]]
type = "button"
rect = [250, 2, 20, 10]
label = "R"
click = "plugin:reload"
tip = "Search again"

[[element]]
type = "lines"
edges = [4, 16, "end-4", "end-4"]
lines = "plugin:lyrics"
align = "center"

[[element]]
type = "text"
rect = [6, 220, 200, 10]
text = "title"
"#;

    #[test]
    fn reads_the_lyrics_panel_of_the_plan() {
        let p = parse("panel.toml", LYRICS).unwrap();
        assert_eq!((p.size, p.resize_step), ((275, 232), Some((25, 29))));
        assert!(p.words.lines.contains("lyrics") && p.words.commands.contains("reload"));
        let kinds: Vec<_> = p.elements.iter().map(|e| e.kind.clone()).collect();
        assert_eq!(kinds[1], Kind::Text { text: Bound::Plugin("status".into()), align: Align::Left });
        assert_eq!(kinds[2], Kind::Button { label: "R".into(), click: Bound::Plugin("reload".into()) });
        assert_eq!(kinds[3], Kind::Lines { lines: "lyrics".into(), align: Align::Center, follow: true });
        assert_eq!(kinds[4], Kind::Text { text: Bound::Player(Text::Title), align: Align::Left });
        assert_eq!(p.elements[3].at.right, Pos::end(-4));
        assert_eq!(p.elements[2].tip.as_deref(), Some("Search again"));
    }

    #[test]
    fn a_panel_moves_resizes_and_closes_its_window_by_its_own_elements() {
        let own = "[[element]]\ntype = \"drag\"\nrect = [0, 0, 200, 12]\n\n[[element]]\ntype = \"button\"\nrect = [260, 0, 12, 12]\n\
                   label = \"x\"\nclick = \"close-window\"\n\n[[element]]\ntype = \"resize\"\nrect = [265, 222, 10, 10]\n";
        let p = parse("panel.toml", &format!("{LYRICS}\n{own}")).unwrap();
        let kinds: Vec<_> = p.elements.iter().rev().take(3).map(|e| e.kind.clone()).collect();
        let close = Kind::Button { label: "x".into(), click: Bound::Player(Command::CloseWindow) };
        assert_eq!(kinds, [Kind::Resize, close, Kind::Drag]);
    }

    #[test]
    fn a_cover_shows_the_playing_track_s_and_takes_no_keys() {
        let cover = "[[element]]\ntype = \"cover\"\nrect = [4, 16, 100, 100]\n";
        let p = parse("panel.toml", &format!("{LYRICS}\n{cover}")).unwrap();
        assert_eq!(p.elements.last().map(|e| e.kind.clone()), Some(Kind::Cover));
        let wrong = format!("{LYRICS}\n{cover}lines = \"plugin:lyrics\"\n");
        assert!(parse("panel.toml", &wrong).unwrap_err().ends_with("`lines` does not apply to type `cover`"));
    }

    #[test]
    fn a_spinner_shows_that_the_plugin_works() {
        let busy = "[[element]]\ntype = \"busy\"\nrect = [4, 4, 12, 12]\n";
        let p = parse("panel.toml", &format!("{LYRICS}\n{busy}")).unwrap();
        assert_eq!(p.elements.last().map(|e| e.kind.clone()), Some(Kind::Busy));
    }

    fn fails(from: &str, to: &str) -> String {
        assert!(LYRICS.contains(from), "{from}");
        parse("panel.toml", &LYRICS.replacen(from, to, 1)).unwrap_err()
    }

    #[test]
    fn a_plugin_word_must_be_declared_and_says_which_are() {
        assert_eq!(
            fails("text = \"plugin:status\"", "text = \"plugin:stat\""),
            "panel.toml, line 14: `plugin:stat` is not declared; the texts in [words] are: status"
        );
        assert_eq!(
            fails("click = \"plugin:reload\"", "click = \"plugin:status\""),
            "panel.toml, line 19: `plugin:status` is not declared; the commands in [words] are: reload"
        );
        assert_eq!(
            fails("lines = \"plugin:lyrics\"", "lines = \"lyrics\""),
            "panel.toml, line 26: `lyrics`: lines show a word of the plug-in, `plugin:<word>`"
        );
        assert_eq!(fails("texts = [\"status\"]", ""), "panel.toml, line 14: `plugin:status` is not declared: [words] has no texts");
    }

    #[test]
    fn a_word_is_a_plain_name_declared_once() {
        assert_eq!(fails("texts = [\"status\"]", "texts = [\"lyrics\"]"), "panel.toml: the word `lyrics` is declared twice");
        assert_eq!(
            fails("texts = [\"status\"]", "texts = [\"Status\"]"),
            "panel.toml: the word `Status` is not up to 40 lower-case letters, digits and dashes"
        );
    }

    #[test]
    fn unknown_keys_types_and_player_words_are_refused_with_their_line() {
        assert!(fails("tip = ", "tipp = ").starts_with("panel.toml, line 24: unknown field `tipp`"));
        assert_eq!(
            fails("type = \"drag\"", "type = \"slider\""),
            "panel.toml, line 10: unknown element type `slider`; it can be one of: drag, text, button, lines, resize, cover, busy"
        );
        assert_eq!(
            fails("align = \"center\"", "align = \"center\"\nlabel = \"x\""),
            "panel.toml, line 26: `label` does not apply to type `lines`"
        );
        let titel = fails("text = \"title\"", "text = \"titel\"");
        assert!(titel.starts_with("panel.toml, line 35: unknown text `titel`; it can be one of: kbps,"), "{titel}");
        assert_eq!(fails("label = \"R\"\n", ""), "panel.toml, line 19: a button needs a `label`");
    }

    #[test]
    fn its_size_is_checked_and_only_a_resizable_panel_has_a_resize_element() {
        assert_eq!(fails("size = [275, 232]", "size = [0, 232]"), "panel.toml: `size` is a width and a height from 1 to 4000");
        let fixed = LYRICS.replacen("resize_step = [25, 29]", "", 1) + "[[element]]\ntype = \"resize\"\nrect = [260, 220, 15, 12]\n";
        assert_eq!(parse("panel.toml", &fixed).unwrap_err(), "panel.toml, line 36: a panel without `resize_step` cannot be resized");
        assert!(parse("panel.toml", &(LYRICS.to_string() + "[[element]]\ntype = \"resize\"\nrect = [260, 220, 15, 12]\n")).is_ok());
    }
}
