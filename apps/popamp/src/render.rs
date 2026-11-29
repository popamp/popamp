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

/// Room on each side of a written name, over the title's back.
const TITLE_PAD: i32 = 3;

/// A window's name in its title bar, centred in `area` (the title
/// element): the title's picture of letters, or else `name` written in
/// the skin's title font (the playlist's when it has none), over the
/// title's back between its ends. Without either nothing is drawn.
pub fn title(b: &mut Canvas, skin: &Skin, fonts: &mut Fonts, area: Rect, name: Option<&str>, t: &Title, active: bool) {
    let pick = |l: &Look| l.pick(false, false, active);
    let letters = pick(&t.letters);
    let inner = match (letters, name) {
        (Some(p), _) => p.src.w,
        (None, Some(name)) => title_width(b, skin, fonts, name) + 2 * TITLE_PAD,
        (None, None) => return,
    };
    let (left, right) = (pick(&t.left), pick(&t.right));
    let (lw, rw) = (left.map_or(0, |p| p.src.w), right.map_or(0, |p| p.src.w));
    let w = (lw + inner + rw).min(area.w);
    let x = area.x + (area.w - w) / 2;
    let middle = Rect { x: x + lw, w: (w - lw - rw).max(0), ..area };
    if let Some(p) = pick(&t.back) {
        draw_paint(b, skin, p, middle, Fill::Tile);
    }
    if let Some(p) = left {
        draw_paint(b, skin, p, Rect { x, ..area }, Fill::Once);
    }
    if let Some(p) = right {
        draw_paint(b, skin, p, Rect { x: x + w - rw, ..area }, Fill::Once);
    }
    match (letters, name) {
        (Some(p), _) => draw_paint(b, skin, p, middle, Fill::Once),
        (None, Some(name)) => {
            write_title(b, skin, fonts, Rect { x: middle.x + TITLE_PAD, w: middle.w - 2 * TITLE_PAD, ..middle }, name, active)
        }
        (None, None) => {}
    }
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
