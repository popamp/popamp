//! A plug-in's panel, drawn by the player in the `content` of the skin's
//! frame for plug-in windows, in the playlist's font and colours: its
//! texts, its buttons and its lines, the line at the play position lit.
//! What the plug-in published says what is shown; the player lights and
//! scrolls by itself every frame, and the plug-in is not called for it.

use crate::canvas::Canvas;
use crate::font::Font;
use popamp_core::Command;
use popamp_plugins::api::{Line, Publish};
use popamp_skin::layout::{Align, Text};
use popamp_skin::panel::{Bound, Kind, Panel};
use popamp_skin::textcfg::PlColors;
use popamp_skin::Rect;

/// The width of the scroll bar the player draws beside lines.
const BAR_W: i32 = 4;

/// What the window holds of its panel besides what was published.
#[derive(Debug, Default)]
pub struct View {
    /// The first line in sight, of each `lines` element by its index.
    top: Vec<usize>,
    /// Lines the user scrolled by hand: they stop following until the lit
    /// line is in sight again or the track changes.
    by_hand: Vec<bool>,
    /// The button held down, by element index.
    pub pressed: Option<usize>,
}

/// How the panel looks: the skin's playlist colours and the text size.
#[derive(Clone, Copy)]
pub struct Look<'a> {
    pub colors: &'a PlColors,
    /// The text's height in skin pixels.
    pub px: u32,
}

impl Look<'_> {
    fn row_h(self) -> i32 {
        self.px as i32 + 3
    }
}

/// The line lit at `ms`, and how many of its characters: all of them, or
/// those of its words sung by then. A line with a time is lit until the
/// next line with one; lines without times light nothing.
pub fn lit(lines: &[Line], ms: u64) -> Option<(usize, usize)> {
    let i = lines.iter().rposition(|l| l.at_ms.is_some_and(|at| at <= ms))?;
    let line = &lines[i];
    let whole = line.text.chars().count();
    if line.words.is_empty() {
        return Some((i, whole));
    }
    let sung: u32 = line.words.iter().filter(|w| w.at_ms <= ms).map(|w| w.len).sum();
    Some((i, (sung as usize).min(whole)))
}

/// Where element `i` is in the panel drawn in `area`.
fn place(panel: &Panel, i: usize, area: Rect) -> Rect {
    let r = panel.elements[i].at.resolve(area.w, area.h);
    Rect { x: area.x + r.x, y: area.y + r.y, ..r }
}

/// The element under `(x, y)`: the last one drawn there.
pub fn hit(panel: &Panel, area: Rect, x: i32, y: i32) -> Option<usize> {
    (0..panel.elements.len()).rev().find(|&i| {
        let r = place(panel, i, area);
        x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
    })
}

/// What a press on the panel does.
#[derive(Debug, PartialEq)]
pub enum Press {
    Nothing,
    /// Moves the window, from a `drag`.
    Move,
    Resize,
    /// A button is held down until the mouse is let go.
    Held,
}

/// The mouse went down at `(x, y)` on the panel drawn in `area`.
pub fn press(panel: &Panel, view: &mut View, area: Rect, x: i32, y: i32) -> Press {
    let Some(i) = hit(panel, area, x, y) else { return Press::Nothing };
    match panel.elements[i].kind {
        Kind::Drag => Press::Move,
        Kind::Resize => Press::Resize,
        Kind::Button { .. } => {
            view.pressed = Some(i);
            Press::Held
        }
        Kind::Text { .. } | Kind::Lines { .. } | Kind::Cover | Kind::Busy => Press::Nothing,
    }
}

/// The mouse was let go at `(x, y)`: what the button held runs, when it
/// is let go over it.
pub fn release(panel: &Panel, view: &mut View, area: Rect, x: i32, y: i32) -> Option<Bound<Command>> {
    let held = view.pressed.take()?;
    match &panel.elements[held].kind {
        Kind::Button { click, .. } if hit(panel, area, x, y) == Some(held) => Some(click.clone()),
        _ => None,
    }
}

/// The wheel turned `steps` at `(x, y)`: lines under it scroll three a
/// step. False when nothing there scrolls.
pub fn wheel(panel: &Panel, view: &mut View, area: Rect, (x, y): (i32, i32), steps: i32) -> bool {
    let Some(i) = hit(panel, area, x, y).filter(|&i| matches!(panel.elements[i].kind, Kind::Lines { .. })) else { return false };
    let top = view.top.get(i).copied().unwrap_or(0);
    view.scroll(i, -steps * 3, top);
    true
}

impl View {
    /// The first line in sight of `lines` element `i`, which shows `count`
    /// lines `rows` at a time with line `lit` lit.
    fn first(&self, i: usize, count: usize, rows: usize, lit: Option<usize>, follow: bool) -> usize {
        let last_top = count.saturating_sub(rows);
        let held = self.top.get(i).copied().unwrap_or(0).min(last_top);
        match lit {
            Some(l) if follow && !self.by_hand.get(i).copied().unwrap_or(false) => l.saturating_sub(rows / 2).min(last_top),
            _ => held,
        }
    }

    /// The mouse wheel turned by `rows` over `lines` element `i`: it stops
    /// following the lit line.
    pub fn scroll(&mut self, i: usize, by: i32, now_top: usize) {
        if self.top.len() <= i {
            self.top.resize(i + 1, 0);
            self.by_hand.resize(i + 1, false);
        }
        self.top[i] = (now_top as i64 + by as i64).max(0) as usize;
        self.by_hand[i] = true;
    }

    /// A new track: every lines element follows again.
    pub fn new_track(&mut self) {
        self.by_hand.iter_mut().for_each(|h| *h = false);
        self.top.iter_mut().for_each(|t| *t = 0);
    }

    /// Lines element `i` follows again once its lit line is in sight.
    fn caught_up(&mut self, i: usize, lit: Option<usize>, top: usize, rows: usize) {
        if let (Some(l), Some(hand)) = (lit, self.by_hand.get_mut(i)) {
            if *hand && l >= top && l < top + rows {
                *hand = false;
            }
        }
    }
}

/// What is drawn of a panel: it, what its plug-in published, and the
/// player's own texts and position.
pub struct Shown<'a> {
    pub panel: &'a Panel,
    pub words: Option<&'a Publish>,
    pub player_text: &'a dyn Fn(Text) -> Option<String>,
    pub position_ms: u64,
    /// The track that plays, and its cover.
    pub playing: Option<&'a str>,
    pub cover: &'a crate::fileinfo::OneCover,
    /// How long the plug-in has been working on something, if it is.
    pub busy: Option<std::time::Duration>,
}

/// Draws the panel into `area` of the canvas.
pub fn draw(b: &mut Canvas, font: &mut Font, area: Rect, shown: &Shown, view: &mut View, look: Look) {
    b.fill(area.x, area.y, area.w, area.h, look.colors.normal_bg);
    for (i, el) in shown.panel.elements.iter().enumerate() {
        let r = place(shown.panel, i, area);
        match &el.kind {
            Kind::Text { text, align } => {
                let text = match text {
                    Bound::Player(t) => (shown.player_text)(*t),
                    Bound::Plugin(word) => shown.words.and_then(|w| w.texts.get(word)).cloned(),
                };
                if let Some(text) = text {
                    b.text_centred(font, r, &text, "H", look.px, look.colors.normal, *align);
                }
            }
            Kind::Button { label, .. } => {
                let held = view.pressed == Some(i);
                let (bg, fg) =
                    if held { (look.colors.normal, look.colors.normal_bg) } else { (look.colors.selected_bg, look.colors.normal) };
                b.fill(r.x, r.y, r.w, r.h, bg);
                b.text_centred(font, r, label, "H", look.px, fg, Align::Center);
            }
            Kind::Lines { lines, align, follow } => {
                let lines = shown.words.and_then(|w| w.lines.get(lines)).map_or(&[][..], Vec::as_slice);
                draw_lines(b, font, r, (i, lines, *align, *follow), shown.position_ms, view, look);
            }
            Kind::Cover => {
                let Some(track) = shown.playing else { continue };
                if shown.cover.with(track, b.screen_size(r), |art| art.map(|a| b.picture(a, r))).is_none() {
                    let bg = look.colors.normal_bg;
                    let (logo, caption) = crate::fileinfo::no_cover_parts(r, look.row_h());
                    crate::fileinfo::with_no_cover(b.screen_size(logo).0, bg, |art| b.picture(art, logo));
                    let dim = popamp_skin::bitmap::mix(look.colors.normal, bg, 0.45);
                    b.text_centred(font, caption, tr!("library.noCover"), "H", look.px, dim, Align::Center);
                }
            }
            Kind::Busy => {
                if let Some(busy) = shown.busy.filter(|b| *b >= SPIN_AFTER) {
                    spin(b, r, busy, look);
                }
            }
            Kind::Drag | Kind::Resize => {}
        }
    }
}

/// How long the plug-in works before the spinner shows: an answer that
/// comes sooner would only make it flicker.
const SPIN_AFTER: std::time::Duration = std::time::Duration::from_millis(300);

/// Eight dots on a circle in `r`, the lit one going round once a second
/// with the others fading behind it.
fn spin(b: &mut Canvas, r: Rect, busy: std::time::Duration, look: Look) {
    const DOTS: u32 = 8;
    let side = r.w.min(r.h);
    let dot = (side / 5).max(1);
    let radius = (side - dot) as f32 / 2.0;
    let (cx, cy) = (r.x as f32 + r.w as f32 / 2.0, r.y as f32 + r.h as f32 / 2.0);
    let head = (busy.as_millis() / (1000 / DOTS as u128)) as u32 % DOTS;
    for i in 0..DOTS {
        let angle = std::f32::consts::TAU * i as f32 / DOTS as f32;
        let x = (cx + radius * angle.sin() - dot as f32 / 2.0).round() as i32;
        let y = (cy - radius * angle.cos() - dot as f32 / 2.0).round() as i32;
        let behind = (head + DOTS - i) % DOTS;
        let colour = match behind {
            0 => look.colors.current,
            _ => popamp_skin::bitmap::mix(look.colors.normal, look.colors.normal_bg, behind as f32 / DOTS as f32),
        };
        b.fill(x, y, dot, dot, colour);
    }
}

fn draw_lines(
    b: &mut Canvas,
    font: &mut Font,
    r: Rect,
    (i, lines, align, follow): (usize, &[Line], Align, bool),
    ms: u64,
    view: &mut View,
    look: Look,
) {
    let rows = (r.h / look.row_h()).max(1) as usize;
    let lit = lit(lines, ms);
    let held = view.first(i, lines.len(), rows, None, false);
    view.caught_up(i, lit.map(|l| l.0), held, rows);
    let top = view.first(i, lines.len(), rows, lit.map(|l| l.0), follow);
    let scrolls = lines.len() > rows;
    let text_w = if scrolls { r.w - BAR_W - 1 } else { r.w };
    for (row, (n, line)) in lines.iter().enumerate().skip(top).take(rows).enumerate() {
        let at = Rect { x: r.x, y: r.y + row as i32 * look.row_h(), w: text_w, h: look.row_h() };
        let width = b.text_width(font, &line.text, look.px);
        let x = match align {
            Align::Left => at.x + 2,
            Align::Center => at.x + (at.w - width) / 2,
            Align::Right => at.x + at.w - width - 2,
        };
        // The sung part in the current colour, the rest in the normal one.
        let sung = match lit {
            Some((l, chars)) if l == n => {
                let sung: String = line.text.chars().take(chars).collect();
                (b.text_width(font, &sung, look.px) + (x - at.x)).clamp(0, at.w)
            }
            _ => 0,
        };
        b.text_line(font, x, Rect { w: sung, ..at }, &line.text, look.px, look.colors.current);
        b.text_line(font, x, Rect { x: at.x + sung, w: at.w - sung, ..at }, &line.text, look.px, look.colors.normal);
    }
    if scrolls {
        let (bar_x, track) = (r.x + r.w - BAR_W, r.h);
        let thumb_h = (track * rows as i32 / lines.len() as i32).max(4);
        let thumb_y = (track - thumb_h) * top as i32 / lines.len().saturating_sub(rows).max(1) as i32;
        b.fill(bar_x, r.y + thumb_y, BAR_W, thumb_h, look.colors.selected_bg);
    }
    view.top.resize(view.top.len().max(i + 1), 0);
    view.by_hand.resize(view.top.len(), false);
    view.top[i] = top;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scale::Scale;
    use popamp_plugins::api::WordTime;
    use popamp_skin::Bitmap;

    fn line(text: &str, at_ms: Option<u64>) -> Line {
        Line { text: text.into(), at_ms, words: Vec::new() }
    }

    #[test]
    fn a_line_is_lit_from_its_time_until_the_next_timed_one() {
        let lines = [line("intro", None), line("one", Some(1000)), line("", None), line("two", Some(3000))];
        assert_eq!(lit(&lines, 500), None, "before the first time");
        assert_eq!(lit(&lines, 1000), Some((1, 3)));
        assert_eq!(lit(&lines, 2999), Some((1, 3)), "an untimed line between lights nothing");
        assert_eq!(lit(&lines, 9000), Some((3, 3)));
        assert_eq!(lit(&[line("plain", None)], 9000), None, "lines without times are plain text");
    }

    #[test]
    fn with_words_the_lit_part_grows_word_by_word() {
        let mut l = line("Second line", Some(15500));
        l.words = vec![WordTime { at_ms: 15500, len: 7 }, WordTime { at_ms: 16200, len: 4 }];
        assert_eq!(lit(std::slice::from_ref(&l), 15600), Some((0, 7)));
        assert_eq!(lit(std::slice::from_ref(&l), 16200), Some((0, 11)));
        l.words[1].len = 40;
        assert_eq!(lit(&[l], 17000), Some((0, 11)), "never past the line's end");
    }

    const PANEL: &str = r#"
size = [200, 100]
[words]
texts = ["status"]
lines = ["lyrics"]
commands = ["reload"]

[[element]]
type = "text"
rect = [0, 0, 150, 12]
text = "plugin:status"

[[element]]
type = "button"
rect = [160, 0, 40, 12]
label = "R"
click = "plugin:reload"

[[element]]
type = "lines"
edges = [0, 14, "end", "end"]
lines = "plugin:lyrics"
"#;

    const COLORS: PlColors =
        PlColors { normal: 0x00ff00, current: 0xffffff, normal_bg: 0x000000, selected_bg: 0x0000ff, font: String::new() };

    fn panel() -> Panel {
        popamp_skin::panel::parse("panel.toml", PANEL).unwrap()
    }

    /// Draws the panel with `count` lines a second apart at `ms`.
    fn drawn(count: usize, ms: u64, view: &mut View) -> Bitmap {
        let p = panel();
        let lines = (0..count).map(|n| line("WWWWWW", Some(n as u64 * 1000))).collect();
        let words = Publish::default().text("status", "Searching").lines("lyrics", lines);
        let cover = crate::fileinfo::OneCover::default();
        let shown =
            Shown { panel: &p, words: Some(&words), player_text: &|_| None, position_ms: ms, playing: None, cover: &cover, busy: None };
        let mut bitmap = Bitmap::new(200, 100, 0x123456);
        let mut canvas = Canvas::new(&mut bitmap, Scale::ONE);
        draw(
            &mut canvas,
            &mut Font::load("sans-serif"),
            Rect { x: 0, y: 0, w: 200, h: 100 },
            &shown,
            view,
            Look { colors: &COLORS, px: 10 },
        );
        bitmap
    }

    /// The colours in row band `y..y + h` of the bitmap.
    fn colours(b: &Bitmap, y: i32, h: i32, x: std::ops::Range<i32>) -> Vec<u32> {
        let mut seen: Vec<u32> = (y..y + h).flat_map(|y| x.clone().filter_map(move |x| b.get(x, y))).collect();
        seen.sort_unstable();
        seen.dedup();
        seen
    }

    #[test]
    fn a_cover_element_shows_the_cover_of_the_track_that_plays() {
        let (dir, song) = crate::fileinfo::tests::folder_with_cover("panel-cover");
        let p =
            popamp_skin::panel::parse("panel.toml", "size = [200, 100]\n[[element]]\ntype = \"cover\"\nrect = [0, 0, 100, 100]\n").unwrap();
        let cover = crate::fileinfo::OneCover::default();
        let mut bitmap = Bitmap::new(200, 100, 0x123456);
        for playing in [None, Some(song.as_str())] {
            let shown = Shown { panel: &p, words: None, player_text: &|_| None, position_ms: 0, playing, cover: &cover, busy: None };
            let area = Rect { x: 0, y: 0, w: 200, h: 100 };
            draw(
                &mut Canvas::new(&mut bitmap, Scale::ONE),
                &mut Font::load("sans-serif"),
                area,
                &shown,
                &mut View::default(),
                Look { colors: &COLORS, px: 10 },
            );
            let centre = bitmap.get(50, 50).map(|c| c & 0xff_ffff);
            assert_eq!(centre, Some(if playing.is_some() { 0x11_2233 } else { 0 }), "{playing:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_spinner_turns_while_the_plugin_works_and_only_then() {
        let p = popamp_skin::panel::parse("panel.toml", "size = [40, 40]\n[[element]]\ntype = \"busy\"\nrect = [0, 0, 40, 40]\n").unwrap();
        let cover = crate::fileinfo::OneCover::default();
        let drawn = |busy: Option<u64>| {
            let busy = busy.map(std::time::Duration::from_millis);
            let shown = Shown { panel: &p, words: None, player_text: &|_| None, position_ms: 0, playing: None, cover: &cover, busy };
            let mut bitmap = Bitmap::new(40, 40, 0x123456);
            let mut canvas = Canvas::new(&mut bitmap, Scale::ONE);
            let look = Look { colors: &COLORS, px: 10 };
            draw(&mut canvas, &mut Font::load("sans-serif"), Rect { x: 0, y: 0, w: 40, h: 40 }, &shown, &mut View::default(), look);
            bitmap
        };
        let white = |b: &Bitmap| {
            (0..40).flat_map(|y| (0..40).map(move |x| (x, y))).filter(|&(x, y)| b.get(x, y) == Some(0xffffff)).collect::<Vec<_>>()
        };
        assert!(white(&drawn(None)).is_empty(), "idle");
        assert!(white(&drawn(Some(100))).is_empty(), "not for a quick answer: it would only flicker");
        let (now, later) = (white(&drawn(Some(1000))), white(&drawn(Some(1250))));
        assert!(!now.is_empty(), "turning");
        assert_ne!(now, later, "it turns");
    }

    #[test]
    fn the_lit_line_is_in_the_current_colour_and_the_others_are_not() {
        let b = drawn(3, 1500, &mut View::default());
        // The current colour is white, the normal one green: only lit
        // letters have red in them.
        let red = |c: &u32| c >> 16 > 0x80;
        assert!(colours(&b, 14 + 13, 13, 0..190).iter().any(red), "the second line is lit");
        assert!(!colours(&b, 14, 13, 0..190).iter().any(red), "the first is not");
        assert!(colours(&b, 14, 13, 0..190).iter().any(|c| c >> 8 & 0xff > 0x80), "it is drawn");
        assert!(!colours(&b, 0, 100, 0..200).contains(&0x123456), "the whole content is the playlist's background");
        assert!(colours(&b, 0, 12, 160..200).contains(&COLORS.selected_bg), "a button");
    }

    #[test]
    fn many_lines_follow_the_lit_one_with_a_scroll_bar_until_scrolled_by_hand() {
        let mut view = View::default();
        let b = drawn(40, 30_500, &mut view);
        let top = view.top[2];
        assert!(top > 20 && top <= 30, "scrolled to the lit line: {top}");
        assert!(colours(&b, 14, 86, 196..200).contains(&COLORS.selected_bg), "its thumb");
        view.scroll(2, -20, top);
        drawn(40, 31_500, &mut view);
        assert_eq!(view.top[2], top - 20, "held where the wheel left it");
        view.scroll(2, 20, top - 20);
        drawn(40, 32_500, &mut view);
        assert!(view.top[2] > top, "the lit line in sight again: it follows");
        view.scroll(2, -20, view.top[2]);
        view.new_track();
        drawn(40, 0, &mut view);
        assert_eq!(view.top[2], 0);
    }

    #[test]
    fn a_button_runs_its_command_when_let_go_over_it() {
        let p = panel();
        let (mut view, area) = (View::default(), Rect { x: 0, y: 0, w: 200, h: 100 });
        assert_eq!(press(&p, &mut view, area, 170, 5), Press::Held);
        assert_eq!(release(&p, &mut view, area, 170, 5), Some(Bound::Plugin("reload".into())));
        press(&p, &mut view, area, 170, 5);
        assert_eq!(release(&p, &mut view, area, 50, 50), None, "let go elsewhere");
        assert_eq!(press(&p, &mut view, area, 50, 5), Press::Nothing, "a text");
        assert!(wheel(&p, &mut view, area, (50, 50), -2) && view.by_hand[2] && view.top[2] == 6);
        assert!(!wheel(&p, &mut view, area, (50, 5), 1));
    }

    #[test]
    fn the_last_element_under_the_mouse_takes_it() {
        let p = panel();
        let area = Rect { x: 10, y: 20, w: 200, h: 100 };
        assert_eq!(hit(&p, area, 175, 25), Some(1));
        assert_eq!(hit(&p, area, 50, 80), Some(2));
        assert_eq!(hit(&p, area, 5, 25), None, "outside the content");
    }
}
