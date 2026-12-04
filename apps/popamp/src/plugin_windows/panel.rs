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
    /// How far a panel larger than its window is scrolled, in skin pixels.
    shift: (i32, i32),
    /// How far each lines element is moved across, by its index; none
    /// where the user has not moved it, which shows it as aligned.
    across: Vec<Option<i32>>,
    /// The bar under each lines element whose widest line is too wide, as
    /// last drawn.
    bars: Vec<Option<Across>>,
    /// The lines element whose bar the mouse holds.
    sliding: Option<usize>,
}

/// A lines element's bar across: its track, how wide its text is, and
/// how far the text can move.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Across {
    track: Rect,
    whole: i32,
    room: i32,
}

impl Across {
    fn thumb_w(self) -> i32 {
        (self.track.w * self.track.w / self.whole.max(1)).clamp(4, self.track.w)
    }

    /// How far the text is moved when the thumb's middle is at `x`.
    fn at(self, x: i32) -> i32 {
        let free = (self.track.w - self.thumb_w()).max(1);
        (x - self.track.x - self.thumb_w() / 2).clamp(0, free) * self.room / free
    }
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
        Kind::Lines { .. } => match view.bar(i).filter(|b| y >= b.track.y) {
            Some(bar) => {
                view.sliding = Some(i);
                view.move_across(i, bar.at(x), bar);
                Press::Held
            }
            None => Press::Nothing,
        },
        Kind::Text { .. } | Kind::Cover | Kind::Busy => Press::Nothing,
    }
}

/// The mouse was let go at `(x, y)`: what the button held runs, when it
/// is let go over it.
pub fn release(panel: &Panel, view: &mut View, area: Rect, x: i32, y: i32) -> Option<Bound<Command>> {
    view.sliding = None;
    let held = view.pressed.take()?;
    match &panel.elements[held].kind {
        Kind::Button { click, .. } if hit(panel, area, x, y) == Some(held) => Some(click.clone()),
        _ => None,
    }
}

/// The wheel turned `steps` at `(x, y)`: lines under it scroll three a
/// step. False when nothing there scrolls.
pub fn wheel(panel: &Panel, view: &mut View, area: Rect, (x, y): (i32, i32), steps: i32, across: bool) -> bool {
    let Some(i) = hit(panel, area, x, y).filter(|&i| matches!(panel.elements[i].kind, Kind::Lines { .. })) else { return false };
    if across {
        let Some(bar) = view.bar(i) else { return false };
        let now = view.across.get(i).copied().flatten().unwrap_or(bar.room / 2);
        view.move_across(i, now - steps * SCROLL_STEP, bar);
        return true;
    }
    let top = view.top.get(i).copied().unwrap_or(0);
    view.scroll(i, -steps * 3, top);
    true
}

/// The mouse, held on a lines element's bar across, moved to `x`: the
/// text follows it. False when no bar is held.
pub fn slide(panel: &Panel, view: &mut View, x: i32) -> bool {
    let Some((i, bar)) = view.sliding.and_then(|i| Some((i, view.bar(i)?))) else { return false };
    let _ = panel;
    view.move_across(i, bar.at(x), bar);
    true
}

/// Where the panel lies for a window whose content is `r`: on `r`, or,
/// when the panel at its least is larger, that large and moved by how far
/// it is scrolled.
pub fn laid(panel: &Panel, view: &View, r: Rect) -> Rect {
    let (w, h) = (r.w.max(panel.size.0), r.h.max(panel.size.1));
    let (x, y) = (view.shift.0.clamp(0, w - r.w), view.shift.1.clamp(0, h - r.h));
    Rect { x: r.x - x, y: r.y - y, w, h }
}

/// How far the wheel scrolls a panel a step, in skin pixels.
const SCROLL_STEP: i32 = 16;

/// The wheel turned `steps` over a panel larger than its window's content
/// `r`: it scrolls down and up, or across when it is only too wide. False
/// when the panel fits.
pub fn scroll(panel: &Panel, view: &mut View, r: Rect, steps: i32) -> bool {
    let all = laid(panel, view, r);
    let now = (r.x - all.x, r.y - all.y);
    let by = -steps * SCROLL_STEP;
    match (all.w - r.w, all.h - r.h) {
        (_, over) if over > 0 => view.shift = (now.0, (now.1 + by).clamp(0, over)),
        (over, _) if over > 0 => view.shift = ((now.0 + by).clamp(0, over), now.1),
        _ => return false,
    }
    true
}

/// Draws the panel in the window's content `r`: on it, or, when it is
/// larger, the part scrolled into sight, with a bar along each side it
/// scrolls on.
pub fn show(b: &mut Canvas, font: &mut Font, r: Rect, shown: &Shown, view: &mut View, look: Look) {
    let all = laid(shown.panel, view, r);
    if all == r {
        return draw(b, font, r, shown, view, look);
    }
    // Drawn whole out of sight, then the part in the window copied in.
    let s = b.scale;
    let mut whole = popamp_skin::Bitmap::new(s.px(all.w), s.px(all.h), look.colors.normal_bg);
    draw(&mut Canvas::new(&mut whole, s), font, Rect { x: 0, y: 0, w: all.w, h: all.h }, shown, view, look);
    // Its bars were drawn out of sight: the mouse finds them in the window.
    for bar in view.bars.iter_mut().flatten() {
        (bar.track.x, bar.track.y) = (bar.track.x + all.x, bar.track.y + all.y);
    }
    let (x0, y0) = (s.px(r.x), s.px(r.y));
    let (w, h) = (s.px(r.x + r.w) - x0, s.px(r.y + r.h) - y0);
    b.bitmap.blit(&whole, s.px(r.x - all.x), s.px(r.y - all.y), w, h, x0, y0);
    let thumb = |seen: i32, whole: i32, at: i32| {
        let len = (seen * seen / whole).max(4);
        (len, (seen - len) * at / (whole - seen).max(1))
    };
    if all.h > r.h {
        let (len, at) = thumb(r.h, all.h, r.y - all.y);
        b.fill(r.x + r.w - BAR_W, r.y + at, BAR_W, len, look.colors.selected_bg);
    }
    if all.w > r.w {
        let (len, at) = thumb(r.w, all.w, r.x - all.x);
        b.fill(r.x + at, r.y + r.h - BAR_W, len, BAR_W, look.colors.selected_bg);
    }
}

impl View {
    /// The bar under lines element `i`, when its text is too wide.
    fn bar(&self, i: usize) -> Option<Across> {
        self.bars.get(i).copied().flatten()
    }

    fn move_across(&mut self, i: usize, to: i32, bar: Across) {
        self.across.resize(self.across.len().max(i + 1), None);
        self.across[i] = Some(to.clamp(0, bar.room));
    }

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
        self.across.iter_mut().for_each(|a| *a = None);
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
    let widest = lines.iter().map(|l| b.text_width(font, &l.text, look.px)).max().unwrap_or(0) + 4;
    let fits = |h: i32| {
        let rows = (h / look.row_h()).max(1) as usize;
        let text_w = if lines.len() > rows { r.w - BAR_W - 1 } else { r.w };
        (rows, text_w)
    };
    // A text too wide takes a bar under it, so fewer rows show.
    let wide = widest > fits(r.h).1;
    let (rows, text_w) = fits(if wide { r.h - BAR_W - 1 } else { r.h });
    let bar =
        wide.then_some(Across { track: Rect { x: r.x, y: r.y + r.h - BAR_W, w: text_w, h: BAR_W }, whole: widest, room: widest - text_w });
    let whole = if wide { widest } else { text_w };
    let start = match (bar, align) {
        (None, _) => 0,
        (Some(bar), _) if view.across.get(i).copied().flatten().is_some() => view.across[i].unwrap_or(0).clamp(0, bar.room),
        (Some(_), Align::Left) => 0,
        (Some(bar), Align::Center) => bar.room / 2,
        (Some(bar), Align::Right) => bar.room,
    };
    let lit = lit(lines, ms);
    let held = view.first(i, lines.len(), rows, None, false);
    view.caught_up(i, lit.map(|l| l.0), held, rows);
    let top = view.first(i, lines.len(), rows, lit.map(|l| l.0), follow);
    let scrolls = lines.len() > rows;
    for (row, (n, line)) in lines.iter().enumerate().skip(top).take(rows).enumerate() {
        let at = Rect { x: r.x, y: r.y + row as i32 * look.row_h(), w: text_w, h: look.row_h() };
        let width = b.text_width(font, &line.text, look.px);
        let x = at.x - start
            + match align {
                Align::Left => 2,
                Align::Center => (whole - width) / 2,
                Align::Right => whole - width - 2,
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
        let (bar_x, track) = (r.x + r.w - BAR_W, rows as i32 * look.row_h());
        let thumb_h = (track * rows as i32 / lines.len() as i32).max(4);
        let thumb_y = (track - thumb_h) * top as i32 / lines.len().saturating_sub(rows).max(1) as i32;
        b.fill(bar_x, r.y + thumb_y, BAR_W, thumb_h, look.colors.selected_bg);
    }
    if let Some(bar) = bar {
        let at = (bar.track.w - bar.thumb_w()) * start / bar.room.max(1);
        b.fill(bar.track.x + at, bar.track.y, bar.thumb_w(), BAR_W, look.colors.selected_bg);
    }
    view.top.resize(view.top.len().max(i + 1), 0);
    view.by_hand.resize(view.top.len(), false);
    view.top[i] = top;
    view.bars.resize(view.bars.len().max(i + 1), None);
    view.bars[i] = bar;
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
        assert!(wheel(&p, &mut view, area, (50, 50), -2, false) && view.by_hand[2] && view.top[2] == 6);
        assert!(!wheel(&p, &mut view, area, (50, 5), 1, false));
    }

    #[test]
    fn the_last_element_under_the_mouse_takes_it() {
        let p = panel();
        let area = Rect { x: 10, y: 20, w: 200, h: 100 };
        assert_eq!(hit(&p, area, 175, 25), Some(1));
        assert_eq!(hit(&p, area, 50, 80), Some(2));
        assert_eq!(hit(&p, area, 5, 25), None, "outside the content");
    }

    #[test]
    fn a_panel_too_big_for_its_window_lies_at_its_least_and_scrolls_to_its_ends() {
        let p = panel();
        let mut view = View::default();
        let fits = Rect { x: 5, y: 5, w: 300, h: 150 };
        assert_eq!(laid(&p, &view, fits), fits, "a window larger than the panel's least holds it");
        assert!(!scroll(&p, &mut view, fits, -1), "nothing to scroll");
        let short = Rect { x: 5, y: 5, w: 200, h: 60 };
        assert_eq!(laid(&p, &view, short), Rect { x: 5, y: 5, w: 200, h: 100 });
        assert!(scroll(&p, &mut view, short, -1));
        assert_eq!(laid(&p, &view, short).y, 5 - 16, "a step down");
        for _ in 0..9 {
            scroll(&p, &mut view, short, -1);
        }
        assert_eq!(laid(&p, &view, short).y, 5 - 40, "its bottom on the window's");
        scroll(&p, &mut view, short, 9);
        assert_eq!(laid(&p, &view, short).y, 5, "back at its top");
        let narrow = Rect { x: 0, y: 0, w: 100, h: 100 };
        scroll(&p, &mut view, narrow, -9);
        assert_eq!(laid(&p, &view, narrow), Rect { x: -100, y: 0, w: 200, h: 100 }, "only too wide: across");
    }

    #[test]
    fn the_mouse_finds_what_is_scrolled_under_it() {
        let p = panel();
        let mut view = View::default();
        let narrow = Rect { x: 0, y: 0, w: 100, h: 100 };
        scroll(&p, &mut view, narrow, -9);
        let at = laid(&p, &view, narrow);
        assert!(matches!(press(&p, &mut view, at, 65, 5), Press::Held), "the button at 160 is at 60 now");
        assert_eq!(release(&p, &mut view, at, 65, 5), Some(Bound::Plugin("reload".into())));
    }

    #[test]
    fn a_scrolled_panel_stays_inside_its_window_with_its_bars() {
        let p = panel();
        let words = Publish::default().text("status", "Searching");
        let cover = crate::fileinfo::OneCover::default();
        let shown =
            Shown { panel: &p, words: Some(&words), player_text: &|_| None, position_ms: 0, playing: None, cover: &cover, busy: None };
        let mut bitmap = Bitmap::new(200, 100, 0x123456);
        let r = Rect { x: 10, y: 10, w: 120, h: 60 };
        let look = Look { colors: &COLORS, px: 10 };
        show(&mut Canvas::new(&mut bitmap, Scale::ONE), &mut Font::load("sans-serif"), r, &shown, &mut View::default(), look);
        assert_eq!(bitmap.get(5, 5), Some(0x123456), "above and left of it");
        assert_eq!(bitmap.get(150, 80), Some(0x123456), "past its other corner");
        assert_eq!(bitmap.get(60, 40), Some(0), "the panel's ground inside");
        assert_eq!(colours(&bitmap, 10, 40, 128..130), vec![0, 0x0000ff], "the bar it scrolls down by");
        assert_eq!(colours(&bitmap, 68, 2, 10..60), vec![0x0000ff], "the bar it scrolls across by");
    }

    /// The panel drawn with one plain line, `text`.
    fn one_line(text: &str, view: &mut View) -> Bitmap {
        let p = panel();
        let words = Publish::default().lines("lyrics", vec![line(text, None)]);
        let cover = crate::fileinfo::OneCover::default();
        let shown =
            Shown { panel: &p, words: Some(&words), player_text: &|_| None, position_ms: 0, playing: None, cover: &cover, busy: None };
        let mut bitmap = Bitmap::new(200, 100, 0x123456);
        let look = Look { colors: &COLORS, px: 10 };
        let area = Rect { x: 0, y: 0, w: 200, h: 100 };
        draw(&mut Canvas::new(&mut bitmap, Scale::ONE), &mut Font::load("sans-serif"), area, &shown, view, look);
        bitmap
    }

    #[test]
    fn a_line_too_wide_shows_as_before_with_a_bar_under_it_only_then() {
        let mut view = View::default();
        let short = one_line("short", &mut view);
        assert!(!colours(&short, 96, 4, 0..200).contains(&0x0000ff), "no bar when it fits");
        let long = one_line(&"W".repeat(40), &mut view);
        assert!(colours(&long, 96, 4, 0..200).contains(&0x0000ff), "the bar along the bottom");
        let near = |x: std::ops::Range<i32>| colours(&long, 14, 12, x).iter().any(|&c| c & 0x00ff00 != 0);
        assert!(near(0..10) && near(190..200), "centred as before, cut at both ends");
    }

    #[test]
    fn shift_and_the_wheel_or_the_bar_move_a_wide_line_across() {
        let (p, area) = (panel(), Rect { x: 0, y: 0, w: 200, h: 100 });
        let mut view = View::default();
        let wide = "W".repeat(40);
        let before = one_line(&wide, &mut view);
        assert!(wheel(&p, &mut view, area, (100, 50), -1, true), "shift and the wheel");
        assert_ne!(before.px, one_line(&wide, &mut view).px, "moved");
        for _ in 0..50 {
            wheel(&p, &mut view, area, (100, 50), 9, true);
        }
        let start = one_line(&wide, &mut view);
        assert!(!colours(&start, 14, 12, 0..2).contains(&0x00ff00), "its start in sight, after the margin");
        assert!(matches!(press(&p, &mut view, area, 5, 98), Press::Held), "the bar");
        assert!(slide(&p, &mut view, 400));
        assert_eq!(release(&p, &mut view, area, 400, 98), None);
        let end = one_line(&wide, &mut view);
        assert!(!colours(&end, 14, 12, 198..200).contains(&0x00ff00), "its end in sight");
        assert!(!slide(&p, &mut view, 0), "let go");
    }

    #[test]
    fn the_bar_of_a_panel_scrolled_in_its_window_is_where_it_shows() {
        let p = panel();
        let words = Publish::default().lines("lyrics", vec![line(&"W".repeat(40), None)]);
        let cover = crate::fileinfo::OneCover::default();
        let shown =
            Shown { panel: &p, words: Some(&words), player_text: &|_| None, position_ms: 0, playing: None, cover: &cover, busy: None };
        let mut view = View::default();
        let r = Rect { x: 10, y: 10, w: 200, h: 60 };
        for _ in 0..9 {
            scroll(&p, &mut view, r, -1);
        }
        let mut bitmap = Bitmap::new(220, 80, 0x123456);
        let look = Look { colors: &COLORS, px: 10 };
        show(&mut Canvas::new(&mut bitmap, Scale::ONE), &mut Font::load("sans-serif"), r, &shown, &mut view, look);
        assert!(colours(&bitmap, 66, 4, 10..210).contains(&0x0000ff), "the bar at the window's bottom");
        let at = laid(&p, &view, r);
        assert!(matches!(press(&p, &mut view, at, 15, 67), Press::Held), "and the mouse finds it there");
    }
}
