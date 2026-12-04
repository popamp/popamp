//! Keeps a window no bigger than the screen it is on: a plug-in may ask
//! for a panel, or keep a size, that a small screen cannot hold.

use crate::bar::Screen;
use crate::scale::Scale;
use popamp_skin::layout::Dim;

/// A window's size in skin pixels and its place on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub size: (i32, i32),
    pub pos: (i32, i32),
}

/// The window `want` at `pos`, both sides no longer than `area` holds:
/// each side too long for it goes down in the side's steps; a window cut
/// so moves inside the area. A side the layout fixes, or one that holds
/// the area at its least, stays, and its content scrolls.
pub fn fit(dims: (Dim, Dim), want: Placed, area: Screen, scale: Scale) -> Placed {
    let (w, x) = side(dims.0, want.size.0, want.pos.0, (area.x, area.w), scale);
    let (h, y) = side(dims.1, want.size.1, want.pos.1, (area.y, area.h), scale);
    Placed { size: (w, h), pos: (x, y) }
}

/// One side, `want` long from `start`, in an area from `lo`, `room`
/// screen pixels long: its length and where it starts.
fn side(dim: Dim, want: i32, start: i32, (lo, room): (i32, i32), scale: Scale) -> (i32, i32) {
    let len = longest(dim, want, room, scale);
    match len == want {
        true => (want, start),
        false => (len, start.min(lo + room - scale.px(len)).max(lo)),
    }
}

/// `want` when `room` holds it; else the longest length the side allows
/// that it holds, at least the side's least. A fixed side is cut to it.
fn longest(dim: Dim, want: i32, room: i32, scale: Scale) -> i32 {
    if scale.px(want) <= room {
        return want;
    }
    match dim {
        Dim::Fixed(_) => scale.skin(room),
        Dim::Free { min, step } => {
            let step = step.max(1);
            let steps = (min..want).step_by(step as usize).rev().find(|&n| scale.px(n) <= room);
            steps.unwrap_or(min)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use popamp_core::config::Scaling;

    /// 1360×768 less a 32-pixel panel along its top.
    const SMALL: Screen = Screen { x: 0, y: 32, w: 1360, h: 736 };
    const PANEL: (Dim, Dim) = (Dim::Free { min: 260, step: 25 }, Dim::Free { min: 312, step: 29 });

    fn at(size: (i32, i32), pos: (i32, i32)) -> Placed {
        Placed { size, pos }
    }

    #[test]
    fn a_window_that_fits_keeps_its_size_and_place() {
        let w = at((285, 341), (900, 700));
        assert_eq!(fit(PANEL, w, SMALL, Scale::ONE), w, "partly off the screen is the user's choice");
    }

    #[test]
    fn a_window_taller_than_the_screen_goes_down_in_its_steps_and_moves_inside() {
        let x15 = Scale::new(150, Scaling::Sharp);
        // 580 high is 870 screen pixels at 150%: the screen holds 736.
        let got = fit(PANEL, at((260, 580), (495, 53)), SMALL, x15);
        assert_eq!(got.size, (260, 486), "312 + 6 steps of 29 is 729 screen pixels");
        assert!(x15.px(got.size.1) <= SMALL.h);
        assert_eq!(got.pos, (495, 32 + 736 - x15.px(486)), "its bottom on the area's");
    }

    #[test]
    fn both_sides_are_checked() {
        let got = fit(PANEL, at((2000, 900), (100, 100)), SMALL, Scale::ONE);
        assert_eq!(got.size, (1360, 718), "260 + 44 steps of 25; 312 + 14 steps of 29");
        assert_eq!(got.pos, (0, 32 + 736 - got.size.1), "moved in from the right and the bottom");
    }

    #[test]
    fn a_window_whose_least_is_too_big_keeps_its_least() {
        let tiny = Screen { x: 0, y: 0, w: 200, h: 200 };
        let got = fit(PANEL, at((400, 400), (50, 50)), tiny, Scale::ONE);
        assert_eq!(got.size, (260, 312), "the panel scrolls in it");
        assert_eq!(got.pos, (0, 0), "its top-left corner in sight");
    }

    #[test]
    fn a_fixed_side_shrinks_to_the_area_its_content_scrolls() {
        let fixed = (Dim::Fixed(300), Dim::Fixed(900));
        let got = fit(fixed, at((300, 900), (10, 10)), SMALL, Scale::ONE);
        assert_eq!(got.size, (300, 736), "no taller than the screen");
        assert_eq!(got.pos, (10, 32));
    }
}
