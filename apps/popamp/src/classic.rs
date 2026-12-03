//! What only classic (`.wsz`) skins need from the player. Drop this module
//! with classic skin support.

use crate::scale::Scale;
use popamp_core::config::Scaling;

/// The scale a classic skin's window is drawn at before it is shown at
/// `shown`: the whole part of it. Its bitmaps blown up by a whole number
/// look the same drawn as scaled afterwards, while its text (the playlist,
/// the menus' fonts) is laid out at screen size instead of being blown up
/// blurry; the fraction left is scaled on showing, as before.
pub fn drawn(shown: Scale) -> Scale {
    Scale::new(shown.pct() / 100 * 100, Scaling::Integer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_classic_skin_is_drawn_at_the_whole_part_of_its_scale() {
        for (shown, drawn_pct) in [(100, 100), (150, 100), (200, 200), (250, 200), (300, 300)] {
            for mode in [Scaling::Nearest, Scaling::Sharp] {
                assert_eq!(drawn(Scale::new(shown, mode)).pct(), drawn_pct, "{shown}% {mode:?}");
            }
        }
    }
}
