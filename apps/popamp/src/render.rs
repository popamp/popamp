//! Skin drawing helpers shared by the windows.

use crate::canvas::Canvas;
use crate::font::Fonts;
use popamp_skin::layout::{Align, Fill, Look, Paint, Title};
use popamp_skin::sprites::{main, Rect};
use popamp_skin::textcfg::{glyph, glyph_cell, text_ink, GLYPH_H, GLYPH_W};
use popamp_skin::{Picture, Sheet, Skin, TitleFont};

pub fn sprite(b: &mut Canvas, skin: &Skin, sheet: Sheet, src: Rect, x: i32, y: i32) {
    picture(b, skin, Picture::Sheet(sheet), src, Rect { x, y, w: src.w, h: src.h });
}

/// Draws area `src` of a picture at `(clip.x, clip.y)`, cut to `clip`'s size.
/// A sheet a vector skin has drawn comes from its SVG.
pub fn picture(b: &mut Canvas, skin: &Skin, pic: Picture, src: Rect, clip: Rect) {
    let pic = match pic {
        Picture::Sheet(s) => skin.sheet_svgs.get(&s).map_or(pic, |&id| Picture::Svg(id)),
        svg => svg,
    };
    match pic {
        Picture::Sheet(s) => b.blit(skin.sheet(s), src.x, src.y, clip.w.min(src.w), clip.h.min(src.h), clip.x, clip.y),
        Picture::Svg(id) => {
            let at = Rect { x: clip.x, y: clip.y, w: src.w, h: src.h };
            if let Some(r) = skin.svgs.raster_placed(id, src, b.placement(at)) {
                b.overlay(&r, at, clip);
            }
        }
    }
}

/// Draws paint `p` at `r`'s corner, or repeated across `r`.
pub fn draw_paint(b: &mut Canvas, skin: &Skin, p: Paint, r: Rect, fill: Fill) {
    match fill {
        Fill::Once => picture(b, skin, p.picture, p.src, Rect { x: r.x + p.dx, y: r.y + p.dy, ..p.src }),
        Fill::Tile => {
            let (tw, th) = (p.src.w.max(1), p.src.h.max(1));
            let mut y = r.y;
            while y < r.y + r.h {
                let mut x = r.x;
                while x < r.x + r.w {
                    let (w, h) = (tw.min(r.x + r.w - x), th.min(r.y + r.h - y));
                    picture(b, skin, p.picture, p.src, Rect { x, y, w, h });
                    x += tw;
                }
                y += th;
            }
        }
    }
}

/// A window's title bar, its nine pieces across `area` (the title
/// element): the corners at its ends, the button fields beside them where
/// the buttons reach past the corners, the title in the middle between its
/// two edges, and the fills between. The title is as wide as the title's
/// picture of letters, or else `name` written in the skin's title font
/// (the playlist's when it has none), with its back tiled under it.
pub fn title(b: &mut Canvas, skin: &Skin, fonts: &mut Fonts, area: Rect, name: Option<&str>, t: &Title, active: bool) {
    let (letters, name) = if t.named { (t.letters.pick(false, false, active), name) } else { (None, None) };
    let inner = match (letters, name) {
        (Some(p), _) => p.src.w,
        (None, Some(name)) => title_width(b, skin, fonts, name),
        (None, None) => 0,
    };
    let middle = bar(b, skin, area, t, inner, active);
    match (letters, name) {
        (Some(p), _) => draw_paint(b, skin, p, middle, Fill::Once),
        (None, Some(name)) => write_title(b, skin, fonts, middle, name, active),
        (None, None) => {}
    }
}

/// A title bar's pieces across `area`, its title `inner` wide, without
/// the title; gives where the title goes. A see-through window's shape
/// takes its bar from here.
pub fn bar(b: &mut Canvas, skin: &Skin, area: Rect, t: &Title, inner: i32, active: bool) -> Rect {
    let pick = |l: &Look| l.pick(false, false, active);
    let width = |l: &Look| pick(l).map_or(0, |p| p.src.w);
    let end = |corner: &Look, field: &Look, reach: i32| BarEnd { corner: width(corner), reach, field: pick(field).is_some() };
    let ends = [end(&t.left, &t.left_buttons, t.reach[0]), end(&t.right, &t.right_buttons, t.reach[1])];
    let title = t.named.then(|| [width(&t.title_left), inner, width(&t.title_right)]);
    let spans = bar_spans(area, ends, title);
    let pieces = [
        (&t.left, Fill::Once),
        (&t.left_buttons, Fill::Tile),
        (&t.left_fill, Fill::Tile),
        (&t.title_left, Fill::Once),
        (&t.back, Fill::Tile),
        (&t.title_right, Fill::Once),
        (&t.right_fill, Fill::Tile),
        (&t.right_buttons, Fill::Tile),
        (&t.right, Fill::Once),
    ];
    for ((look, fill), r) in pieces.into_iter().zip(spans) {
        if let Some(p) = pick(look) {
            draw_paint(b, skin, p, r, fill);
        }
    }
    spans[4]
}

/// One end of a title bar: its corner's width, how far from the end the
/// buttons there reach, and whether it has a button field to lay under
/// them past the corner; without one the fill goes on under them.
#[derive(Clone, Copy)]
struct BarEnd {
    corner: i32,
    reach: i32,
    field: bool,
}

impl BarEnd {
    /// How far from the end the title keeps away.
    fn clear(self) -> i32 {
        self.corner.max(self.reach)
    }

    /// How far from the end the fill starts.
    fn fill_from(self) -> i32 {
        if self.field {
            self.clear()
        } else {
            self.corner
        }
    }
}

/// Where a title bar's nine pieces go in `area`, from its two ends and the
/// widths of the title's edges and the title: the title's block centred in
/// the bar but clear of the corners and their buttons, and cut to the room
/// between them. A bar without a title has its left fill all the way
/// across, and nothing of the title or the right fill.
fn bar_spans(area: Rect, [l, r]: [BarEnd; 2], title: Option<[i32; 3]>) -> [Rect; 9] {
    let end = area.x + area.w;
    let (from, to) = (area.x + l.clear(), end - r.clear());
    let [title_left, inner, title_right] = title.unwrap_or_default();
    let inner = inner.min((to - from - title_left - title_right).max(0));
    let block = title_left + inner + title_right;
    let x = match title {
        Some(_) => (area.x + (area.w - block) / 2).min(to - block).max(from),
        None => to.max(from),
    };
    let span = |x0: i32, x1: i32| Rect { x: x0, w: (x1 - x0).max(0), ..area };
    [
        span(area.x, area.x + l.corner),
        span(area.x + l.corner, area.x + l.fill_from()),
        span(area.x + l.fill_from(), x),
        span(x, x + title_left),
        span(x + title_left, x + title_left + inner),
        span(x + title_left + inner, x + block),
        span(x + block, end - r.fill_from()),
        span(end - r.fill_from(), end - r.corner),
        span(end - r.corner, end),
    ]
}

/// How the skin writes `text` in a title.
enum TitleInk<'a> {
    Font(&'a mut crate::font::Font, u32, u32),
    Letters(u16),
}

fn title_ink<'a>(skin: &Skin, fonts: &'a mut Fonts, text: &str, active: bool) -> TitleInk<'a> {
    match (&skin.title, fonts.title.as_mut()) {
        (Some(TitleFont::Style(st)), Some(font)) => TitleInk::Font(font, st.size as u32, st.color),
        (Some(TitleFont::Letters { normal, inactive }), _) if in_skin_font(text) => {
            TitleInk::Letters(if active { *normal } else { *inactive })
        }
        _ => TitleInk::Font(&mut fonts.list, SYSTEM_TEXT_SIZE, skin.pl.normal),
    }
}

fn title_width(b: &Canvas, skin: &Skin, fonts: &mut Fonts, text: &str) -> i32 {
    match title_ink(skin, fonts, text, true) {
        TitleInk::Font(font, size, _) => b.text_width(font, text, size),
        TitleInk::Letters(_) => skin_text_width(text),
    }
}

/// Writes `text` from `area`'s left edge, centred from top to bottom.
fn write_title(b: &mut Canvas, skin: &Skin, fonts: &mut Fonts, area: Rect, text: &str, active: bool) {
    match title_ink(skin, fonts, text, active) {
        TitleInk::Font(font, size, color) => b.text_line(font, area.x, area, text, size, color),
        TitleInk::Letters(id) => {
            let y = area.y + (area.h - GLYPH_H) / 2;
            for (i, c) in text.chars().enumerate() {
                let (cx, cy) = glyph_cell(c);
                let at = Rect { x: area.x + i as i32 * GLYPH_W, y, w: GLYPH_W, h: GLYPH_H };
                if at.x + GLYPH_W > area.x + area.w {
                    break;
                }
                picture(b, skin, Picture::Svg(id), Rect { x: cx * GLYPH_W, y: cy * GLYPH_H, w: GLYPH_W, h: GLYPH_H }, at);
            }
        }
    }
}

/// Draws `text` with the skin's `text.bmp` font, clipped to `area`, starting
/// `offset` pixels into the text (for scrolling).
pub fn skin_text(b: &mut Canvas, skin: &Skin, area: Rect, text: &str, offset: i32) {
    let font = skin.sheet(Sheet::Text);
    let chars: Vec<char> = text.chars().collect();
    let first = (offset / GLYPH_W).max(0) as usize;
    let shift = offset.rem_euclid(GLYPH_W);
    let visible = (area.w / GLYPH_W + 2) as usize;
    for i in 0..visible {
        let c = chars.get(first + i).copied().unwrap_or(' ');
        let (cx, cy) = glyph_cell(c);
        let dx = area.x + i as i32 * GLYPH_W - shift;
        for row in 0..GLYPH_H.min(area.h) {
            for col in 0..GLYPH_W {
                let x = dx + col;
                if x < area.x || x >= area.x + area.w {
                    continue;
                }
                if let Some(p) = font.get(cx * GLYPH_W + col, cy * GLYPH_H + row) {
                    b.set(x, area.y + row, p);
                }
            }
        }
    }
}

pub fn skin_text_width(text: &str) -> i32 {
    text.chars().count() as i32 * GLYPH_W
}

/// How tall, in skin pixels, a text the skin font cannot write is drawn
/// instead: its capitals then stand as tall as the skin font's letters.
const SYSTEM_TEXT_SIZE: u32 = 8;

/// Draws a small text into `area`, `offset` pixels into it (for
/// scrolling): in a vector skin's font, with the classic `text.bmp`, or,
/// when that has not all its letters (Cyrillic, say), in the playlist's
/// font in the colour of the skin font's.
pub fn text(b: &mut Canvas, skin: &Skin, fonts: &mut Fonts, area: Rect, text: &str, offset: i32) {
    match (&skin.text, fonts.text.as_mut()) {
        (Some(st), Some(font)) => {
            let y = area.y + (area.h - st.size) / 2;
            b.text(font, area.x - offset, y, text, st.size as u32, st.color, area);
        }
        _ if in_skin_font(text) => skin_text(b, skin, area, text, offset),
        _ => b.text_line(&mut fonts.list, area.x - offset, area, text, SYSTEM_TEXT_SIZE, text_ink(skin.sheet(Sheet::Text))),
    }
}

/// The width of a small text in skin pixels.
pub fn text_width(skin: &Skin, fonts: &mut Fonts, text: &str) -> i32 {
    match (&skin.text, fonts.text.as_mut()) {
        (Some(st), Some(font)) => font.width(text, st.size as u32),
        _ if in_skin_font(text) => skin_text_width(text),
        _ => fonts.list.width(text, SYSTEM_TEXT_SIZE),
    }
}

fn in_skin_font(text: &str) -> bool {
    text.chars().all(|c| glyph(c).is_some())
}

/// The play time as a vector skin writes it: `-m:ss` or ` m:ss`.
fn clock_text(secs: u64, negative: bool) -> String {
    let m = (secs / 60).min(99);
    format!("{}{m:02}:{:02}", if negative { '-' } else { ' ' }, secs % 60)
}

/// The big play time in `r` (the clock element), from a vector skin's
/// font, placed across `r` by `align` at the element's own size if it has
/// one, or the classic digit bitmaps.
pub fn clock(b: &mut Canvas, skin: &Skin, fonts: &mut Fonts, r: Rect, secs: u64, negative: bool, (align, size): (Align, Option<i32>)) {
    match (&skin.clock, fonts.clock.as_mut()) {
        // Centred on its digits: fonts leave different room above them.
        (Some(st), Some(font)) => {
            let size = size.unwrap_or(st.size) as u32;
            b.text_centred(font, r, &clock_text(secs, negative), "0123456789", size, st.color, align)
        }
        _ => time_digits(b, skin, Some(secs), negative, r.x - main::TIME_AREA.x, r.y - main::TIME_AREA.y),
    }
}

/// Draws the big `m:ss` time display; `negative` shows a minus sign.
pub fn time_digits(b: &mut Canvas, skin: &Skin, secs: Option<u64>, negative: bool, ox: i32, oy: i32) {
    let sheet = if skin.has_nums_ex() { Sheet::NumsEx } else { Sheet::Numbers };
    let blank = Rect { x: main::NUMBERS_BLANK_X, y: 0, w: main::DIGIT_W, h: main::DIGIT_H };
    let digits: [Option<u64>; 4] = match secs {
        Some(s) => {
            let m = (s / 60).min(99);
            [Some(m / 10), Some(m % 10), Some((s % 60) / 10), Some(s % 10)]
        }
        None => [None; 4],
    };
    for (i, d) in digits.iter().enumerate() {
        let (x, y) = main::AT_DIGITS[i];
        let src = match d {
            Some(d) => Rect { x: *d as i32 * main::DIGIT_W, y: 0, w: main::DIGIT_W, h: main::DIGIT_H },
            None => blank,
        };
        sprite(b, skin, sheet, src, ox + x, oy + y);
    }
    let (mx, my) = main::AT_MINUS;
    if skin.has_nums_ex() {
        let src = if negative { main::NUMS_EX_MINUS } else { Rect { x: 90, y: 0, w: 9, h: 13 } };
        sprite(b, skin, sheet, src, ox + mx, oy + my);
    } else if negative {
        sprite(b, skin, Sheet::Numbers, main::NUMBERS_MINUS, ox + mx + 2, oy + my + 6);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ends(left: i32, right: i32) -> [BarEnd; 2] {
        [BarEnd { corner: left, reach: 0, field: true }, BarEnd { corner: right, reach: 0, field: true }]
    }

    fn xs(spans: [Rect; 9]) -> [(i32, i32); 9] {
        spans.map(|r| (r.x, r.w))
    }

    #[test]
    fn a_title_bar_centres_its_title_between_its_edges_and_fills_up_to_its_corners() {
        let area = Rect { x: 10, y: 0, w: 100, h: 14 };
        assert_eq!(
            xs(bar_spans(area, ends(6, 25), Some([3, 20, 4]))),
            [(10, 6), (16, 0), (16, 30), (46, 3), (49, 20), (69, 4), (73, 12), (85, 0), (85, 25)],
            "the title's block, 27 wide, centred in the bar"
        );
        assert_eq!(
            xs(bar_spans(area, ends(6, 25), Some([3, 90, 4]))),
            [(10, 6), (16, 0), (16, 0), (16, 3), (19, 62), (81, 4), (85, 0), (85, 0), (85, 25)],
            "a long title is cut to the room between the corners"
        );
        assert_eq!(
            xs(bar_spans(area, ends(6, 70), Some([3, 10, 4]))),
            [(10, 6), (16, 0), (16, 7), (23, 3), (26, 10), (36, 4), (40, 0), (40, 0), (40, 70)],
            "with a wide corner the title keeps clear of it"
        );
    }

    #[test]
    fn buttons_past_a_corner_get_its_button_field_under_them_and_the_title_keeps_clear() {
        let area = Rect { x: 0, y: 0, w: 100, h: 14 };
        let [left, right] = ends(6, 10);
        let fielded = [BarEnd { reach: 4, ..left }, BarEnd { reach: 40, ..right }];
        assert_eq!(
            xs(bar_spans(area, fielded, Some([2, 30, 2]))),
            [(0, 6), (6, 0), (6, 20), (26, 2), (28, 30), (58, 2), (60, 0), (60, 30), (90, 10)],
            "a button inside its corner needs no field; the right one's 30 past the corner, the title pushed left"
        );
        let bare = [left, BarEnd { reach: 40, field: false, ..right }];
        assert_eq!(
            xs(bar_spans(area, bare, Some([2, 30, 2])))[6..],
            [(60, 30), (90, 0), (90, 10)],
            "without a field picture the fill goes on under the buttons"
        );
        assert_eq!(
            xs(bar_spans(area, fielded, None)),
            [(0, 6), (6, 0), (6, 54), (60, 0), (60, 0), (60, 0), (60, 0), (60, 30), (90, 10)],
            "a shade bar's fill runs from its left end to the right buttons' field"
        );
    }

    /// Pixels of `text` drawn in a classic skin's title.
    fn drawn(text: &str) -> Vec<u32> {
        let skin = Skin::builtin();
        let mut fonts = Fonts::for_skin(&skin);
        let mut b = popamp_skin::Bitmap::new(60, 12, 0);
        super::text(&mut Canvas::new(&mut b, crate::scale::Scale::ONE), &skin, &mut fonts, Rect { x: 0, y: 3, w: 60, h: 6 }, text, 0);
        b.px
    }

    #[test]
    fn a_title_the_skin_font_lacks_is_written_in_a_system_font() {
        assert!(drawn("Без любви") != drawn("         "), "not blanks");
        let skin = Skin::builtin();
        let mut fonts = Fonts::for_skin(&skin);
        assert_eq!(text_width(&skin, &mut fonts, "Love"), 4 * GLYPH_W, "the skin font when it has every letter");
        assert!(text_width(&skin, &mut fonts, "Любовь") > 0);
    }

    #[test]
    fn vector_clocks_write_minutes_and_seconds() {
        assert_eq!(clock_text(65, false), " 01:05");
        assert_eq!(clock_text(600, true), "-10:00");
        assert_eq!(clock_text(100 * 60 + 40, false), " 99:40", "minutes stop at 99");
    }
}
