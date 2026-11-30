//! The windows a skin has besides the player's. The skin names each one
//! by its id; the player keeps whether it is open, shaded, where it is and
//! its size under that id, in `popamp.ini`'s `[window.<id>]`, so another
//! skin with a window of the same id finds it the same way.

use crate::menu::{MenuAction, MenuItem};
use crate::model::{Model, UiReq};
use popamp_core::Command;
use popamp_skin::layout::WindowKey;

const OPEN: &str = "open";
const SHADED: &str = "shade";
const PLACE: &str = "place";
const SIZE: &str = "size";

impl Model {
    /// The id of the skin's own window `n`.
    fn own_id(&self, n: usize) -> Option<&str> {
        self.skin.layout.own.get(n).map(|w| w.id.as_str())
    }

    fn own_value(&self, n: usize, key: &str) -> Option<&str> {
        self.config.window_value(self.own_id(n)?, key)
    }

    fn set_own_value(&mut self, n: usize, key: &str, value: &str) {
        if let Some(id) = self.own_id(n).map(str::to_string) {
            self.config.set_window_value(&id, key, value);
        }
    }

    /// What the skin calls its own window `n`.
    pub fn own_window_title(&self, n: usize) -> Option<String> {
        self.skin.layout.own.get(n).map(|w| w.title.clone())
    }

    pub fn own_window_open(&self, n: usize) -> bool {
        self.own_value(n, OPEN) == Some("1")
    }

    pub fn own_window_shaded(&self, n: usize) -> bool {
        self.own_value(n, SHADED) == Some("1")
    }

    /// Where the skin's own window `n` is: where it was last, or at first
    /// beside the main window, each a little lower than the one before.
    pub fn own_window_pos(&self, n: usize) -> (i32, i32) {
        let (wx, wy) = (self.settings().wx, self.settings().wy);
        self.own_value(n, PLACE).and_then(pair).unwrap_or((wx + 275, wy + 20 * n as i32))
    }

    pub fn set_own_window_pos(&mut self, n: usize, (x, y): (i32, i32)) {
        self.set_own_value(n, PLACE, &format!("{x},{y}"));
    }

    /// Its stored size; nothing stored is the skin's smallest.
    pub fn own_window_size(&self, n: usize) -> (i32, i32) {
        self.own_value(n, SIZE).and_then(pair).unwrap_or((0, 0))
    }

    pub fn set_own_window_size(&mut self, n: usize, (w, h): (i32, i32)) {
        self.set_own_value(n, SIZE, &format!("{w},{h}"));
    }

    /// Opens the window `key` or closes it: one of the player's by its
    /// command, one of the skin's own by its id.
    pub fn toggle_window(&mut self, key: WindowKey) {
        let command = match key {
            WindowKey::Eq => Command::ToggleEqWindow,
            WindowKey::Playlist => Command::TogglePlaylistWindow,
            WindowKey::Library => Command::ToggleLibraryWindow,
            WindowKey::Own(n) => {
                let open = self.own_window_open(n as usize);
                self.set_own_value(n as usize, OPEN, if open { "0" } else { "1" });
                self.ui.push(UiReq::Layout);
                return;
            }
            // The main window is always there; plug-in windows open by
            // their plug-ins.
            WindowKey::Main | WindowKey::Plugin => return,
        };
        self.exec(command);
    }

    /// Shades the skin's own window `n`, or shows it whole again.
    pub fn toggle_own_shade(&mut self, n: usize) {
        let shaded = self.own_window_shaded(n);
        self.set_own_value(n, SHADED, if shaded { "0" } else { "1" });
        self.ui.push(UiReq::Layout);
    }

    /// The main menu's items for the skin's own windows, ticked while open.
    pub fn own_window_items(&self) -> Vec<MenuItem> {
        let item = |(n, w): (usize, &popamp_skin::layout::OwnWindow)| {
            MenuItem::action(&w.title, "", MenuAction::Window(WindowKey::Own(n as u8))).checked(self.own_window_open(n))
        };
        let items = self.skin.layout.own.iter().enumerate().map(item);
        self.skin.layout.own.first().map(|_| MenuItem::sep()).into_iter().chain(items).collect()
    }
}

/// `x,y` as the player keeps it.
fn pair(text: &str) -> Option<(i32, i32)> {
    let (a, b) = text.split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bind;
    use crate::win_slot::WinSlot;

    /// A skin with a main window and its own `lyrics` window.
    fn model() -> Model {
        let mut m = Model::for_tests();
        let toml = "[meta]\nname = \"Own\"\nformat_version = 1\nmin_popamp = \"1.4.0\"\n\
            [[window]]\nid = \"main\"\nnormal.size = [275, 116]\n\
            [[window]]\nid = \"lyrics\"\ntitle = \"Lyrics\"\nnormal.size = [200, 100]\nnormal.resize_step = [10, 10]\n\
            shade.size = [200, 14]\n";
        m.skin = popamp_skin::vector::load(&[("skin.toml".to_string(), toml.as_bytes().to_vec())].into(), None).unwrap();
        m
    }

    #[test]
    fn the_skins_own_window_opens_and_closes_by_its_id() {
        let mut m = model();
        let lyrics = WinSlot::own(0);
        assert!(!bind::shown(&m, lyrics) && !bind::flag(&m, WinSlot::Main, popamp_skin::layout::Flag::WindowOpen(WindowKey::Own(0))));
        m.toggle_window(WindowKey::Own(0));
        assert!(bind::shown(&m, lyrics) && bind::flag(&m, WinSlot::Main, popamp_skin::layout::Flag::WindowOpen(WindowKey::Own(0))));
        assert_eq!(m.config.window_value("lyrics", "open"), Some("1"), "kept under its id");
        assert_eq!(bind::title(&m, lyrics), "Lyrics");
        assert!(!bind::shown(&m, WinSlot::own(1)), "a window the skin does not have");
        m.toggle_window(WindowKey::Own(0));
        assert!(!bind::shown(&m, lyrics));
    }

    #[test]
    fn the_skins_own_window_keeps_its_place_size_and_shade() {
        let mut m = model();
        let lyrics = WinSlot::own(0);
        (m.settings_mut().wx, m.settings_mut().wy) = (100, 50);
        assert_eq!(bind::position(&m, lyrics), (375, 50), "at first beside the main window");
        assert_eq!(bind::window_size(&m, lyrics), (200, 100), "at its smallest");
        bind::set_position(&mut m, lyrics, (10, 20));
        assert!(bind::resize(&mut m, lyrics, (200, 100), 23, 27, |d, h| d.snap(h)));
        assert_eq!((bind::position(&m, lyrics), bind::window_size(&m, lyrics)), ((10, 20), (220, 130)));
        m.toggle_own_shade(0);
        assert!(bind::shaded(&m, lyrics));
        assert_eq!(bind::window_size(&m, lyrics), (200, 14));
    }

    /// The skin's own window drawn, with a toggle for the main window's
    /// `lyrics` button: lit green while the window is open, else red.
    fn drawn(open: bool) -> u32 {
        let mut m = Model::for_tests();
        let red = br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#f00"/></svg>"##;
        let green = br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#0f0"/></svg>"##;
        let toml = "[meta]\nname = \"Own\"\nformat_version = 1\nmin_popamp = \"1.4.0\"\n\
            [[window]]\nid = \"main\"\nnormal.size = [275, 116]\n\
            [[window]]\nid = \"lyrics\"\nnormal.size = [200, 100]\n\
            [[window.normal.element]]\ntype = \"toggle\"\nrect = [5, 5, 10, 10]\nnormal = \"red.svg\"\non = \"green.svg\"\nwindow = \"lyrics\"\n";
        let files = [("skin.toml", toml.as_bytes()), ("red.svg", &red[..]), ("green.svg", &green[..])];
        m.skin = popamp_skin::vector::load(&files.map(|(n, d)| (n.to_string(), d.to_vec())).into(), None).unwrap();
        if open {
            m.toggle_window(WindowKey::Own(0));
        }
        let (w, h) = bind::window_size(&m, WinSlot::own(0));
        let mut b = popamp_skin::Bitmap::new(w, h, 0);
        let win = crate::skinwin::SkinWin::new(WinSlot::own(0));
        let mut fonts = crate::font::Fonts::for_skin(&m.skin);
        win.draw(&m, &mut fonts, &mut crate::canvas::Canvas::new(&mut b, crate::scale::Scale::ONE), true);
        b.px[(10 * w + 10) as usize] & 0xffffff
    }

    #[test]
    fn the_skins_own_window_is_drawn_and_lights_what_names_it() {
        assert_eq!(drawn(false), 0xff0000);
        assert_eq!(drawn(true), 0x00ff00);
    }

    #[test]
    fn the_main_menu_lists_the_skins_own_windows() {
        let mut m = model();
        m.toggle_window(WindowKey::Own(0));
        let items = m.own_window_items();
        assert_eq!(items.len(), 2, "a line, then the window");
        assert_eq!((items[1].label.as_str(), items[1].checked), ("Lyrics", true));
        let labels: Vec<String> = m.main_menu().into_iter().map(|i| i.label).collect();
        assert!(labels.iter().any(|l| l == "Lyrics"), "{labels:?}");
        let players = [tr!("menu.main.playlistEditor"), tr!("menu.main.equalizer"), tr!("menu.main.mediaLibrary")];
        assert!(players.iter().all(|p| !labels.iter().any(|l| l == p)), "no window the skin lacks: {labels:?}");
        assert!(labels.iter().any(|l| l == tr!("menu.main.mainWindow")));
    }
}
