//! The wheel's turns as whole notches. A smooth wheel (X11's XInput2,
//! Wayland) and a touchpad send parts of a notch; rounding each part on
//! its own lost the small ones, and then a list jumped: it scrolled in
//! jerks. The parts add up here, and a whole notch goes on when they make
//! one.

use winit::event::MouseScrollDelta;

/// The pixels a touchpad moves for one notch.
const PIXELS_PER_NOTCH: f64 = 20.0;

#[derive(Debug, Default)]
pub struct Notches {
    /// The part of a notch turned and not yet given.
    left: f64,
}

impl Notches {
    /// The whole notches `delta` completes, up positive.
    pub fn turned(&mut self, delta: MouseScrollDelta) -> i32 {
        let part = match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(p) => p.y / PIXELS_PER_NOTCH,
        };
        // Turning back starts afresh, so it answers at once.
        if part * self.left < 0.0 {
            self.left = 0.0;
        }
        self.left += part;
        let whole = self.left.trunc();
        self.left -= whole;
        whole as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;

    fn lines(n: &mut Notches, parts: &[f32]) -> Vec<i32> {
        parts.iter().map(|&y| n.turned(MouseScrollDelta::LineDelta(0.0, y))).collect()
    }

    #[test]
    fn parts_of_a_notch_add_up_to_one() {
        let mut n = Notches::default();
        assert_eq!(lines(&mut n, &[0.4, 0.4, 0.4, 0.4, 0.4]), [0, 0, 1, 0, 1]);
        assert_eq!(lines(&mut n, &[-0.4, -0.4, -0.4]), [0, 0, -1], "turning back forgets the part left");
    }

    #[test]
    fn a_plain_wheel_gives_its_notches_at_once() {
        let mut n = Notches::default();
        assert_eq!(lines(&mut n, &[1.0, 1.0, -2.0, 3.0]), [1, 1, -2, 3]);
    }

    #[test]
    fn a_touchpad_scrolls_by_its_pixels() {
        let mut n = Notches::default();
        let px = |n: &mut Notches, y: f64| n.turned(MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, y)));
        assert_eq!([px(&mut n, 7.0), px(&mut n, 7.0), px(&mut n, 7.0), px(&mut n, 45.0)], [0, 0, 1, 2]);
    }
}
