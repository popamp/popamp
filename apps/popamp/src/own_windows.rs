//! The windows a skin has besides the player's. The skin names each one
//! by its id; the player keeps whether it is open, shaded, where it is and
//! its size under that id, in `popamp.ini`'s `[window.<id>]`, so another
//! skin with a window of the same id finds it the same way.

use crate::keys::{taken, Mods};
use crate::menu::{MenuAction, MenuItem};
use crate::model::{Model, UiReq};
use popamp_core::Command;
use popamp_skin::layout::{Hotkey, HotkeyKey, WindowKey};
use winit::keyboard::KeyCode;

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
            let keys = self.own_hotkey(n).map(|h| h.to_string()).unwrap_or_default();
            MenuItem::action(&w.title, &keys, MenuAction::Window(WindowKey::Own(n as u8))).checked(self.own_window_open(n))
        };
        let items = self.skin.layout.own.iter().enumerate().map(item);
        self.skin.layout.own.first().map(|_| MenuItem::sep()).into_iter().chain(items).collect()
    }
}

impl Model {
    /// The keys of the skin's own window `n`, unless they are the player's.
    fn own_hotkey(&self, n: usize) -> Option<Hotkey> {
        self.skin.layout.own.get(n)?.hotkey.filter(|&h| !taken(key_code(h.key), mods(h)))
    }

    /// The skin's own window that `code` with `m` opens and closes.
    pub fn window_of_hotkey(&self, code: KeyCode, m: Mods) -> Option<WindowKey> {
        let theirs = |&n: &usize| self.own_hotkey(n).is_some_and(|h| key_code(h.key) == code && mods(h) == m);
        (0..self.skin.layout.own.len()).find(theirs).map(|n| WindowKey::Own(n as u8))
    }

    /// Says which of the skin's hotkeys are the player's own, and so do
    /// nothing; a skin's author sees it as the skin loads.
    pub fn warn_of_taken_hotkeys(&mut self) {
        let taken: Vec<String> = (self.skin.layout.own.iter())
            .filter_map(|w| {
                w.hotkey.filter(|&h| taken(key_code(h.key), mods(h))).map(|key| tr!("player.skinHotkeyTaken", key, window = &w.title))
            })
            .collect();
        for warning in &taken {
            log::warn!("{warning}");
        }
        if let Some(first) = taken.into_iter().next() {
            self.flash(first);
        }
    }
}

fn mods(h: Hotkey) -> Mods {
    Mods { ctrl: h.ctrl, alt: h.alt, shift: h.shift }
}

/// The key on the keyboard a hotkey names.
fn key_code(key: HotkeyKey) -> KeyCode {
    use KeyCode as K;
    const LETTERS: [K; 26] = [
        K::KeyA,
        K::KeyB,
        K::KeyC,
        K::KeyD,
        K::KeyE,
        K::KeyF,
        K::KeyG,
        K::KeyH,
        K::KeyI,
        K::KeyJ,
        K::KeyK,
        K::KeyL,
        K::KeyM,
        K::KeyN,
        K::KeyO,
        K::KeyP,
        K::KeyQ,
        K::KeyR,
        K::KeyS,
        K::KeyT,
        K::KeyU,
        K::KeyV,
        K::KeyW,
        K::KeyX,
        K::KeyY,
        K::KeyZ,
    ];
    const DIGITS: [K; 10] = [K::Digit0, K::Digit1, K::Digit2, K::Digit3, K::Digit4, K::Digit5, K::Digit6, K::Digit7, K::Digit8, K::Digit9];
    const F: [K; 12] = [K::F1, K::F2, K::F3, K::F4, K::F5, K::F6, K::F7, K::F8, K::F9, K::F10, K::F11, K::F12];
    match key {
        HotkeyKey::Letter(c) => LETTERS[(c as u8 - b'A') as usize],
        HotkeyKey::Digit(d) => DIGITS[d as usize],
        HotkeyKey::F(n) => F[n as usize - 1],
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
        with_hotkeys("Ctrl+Alt+Y", "Alt+G")
    }

    /// The same with the `lyrics` window opened by `hotkey` and a `vis`
    /// window by `vis`.
    fn with_hotkeys(hotkey: &str, vis: &str) -> Model {
        let mut m = Model::for_tests();
        let toml = format!(
            "[meta]\nname = \"Own\"\nformat_version = 1\nmin_popamp = \"1.4.0\"\n\
            [[window]]\nid = \"main\"\nnormal.size = [275, 116]\n\
            [[window]]\nid = \"lyrics\"\ntitle = \"Lyrics\"\nhotkey = \"{hotkey}\"\nnormal.size = [200, 100]\nnormal.resize_step = [10, 10]\n\
            shade.size = [200, 14]\n\
            [[window]]\nid = \"vis\"\ntitle = \"Vis\"\nhotkey = \"{vis}\"\nnormal.size = [200, 100]\n"
        );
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
        assert!(bind::resize(
            &mut m,
            lyrics,
            (200, 100),
            (23, 27),
            (popamp_skin::layout::Dim::snap, |d: popamp_skin::layout::Dim, h| d.snap(h))
        ));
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
    fn the_skins_own_window_closes_by_its_close_button() {
        let mut m = Model::for_tests();
        let red = br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="#f00"/></svg>"##;
        let toml = "[meta]\nname = \"Own\"\nformat_version = 1\nmin_popamp = \"1.4.0\"\n\
            [[window]]\nid = \"main\"\nnormal.size = [275, 116]\n\
            [[window]]\nid = \"lyrics\"\nnormal.size = [200, 100]\n\
            [[window.normal.element]]\ntype = \"button\"\nrect = [5, 5, 10, 10]\nnormal = \"red.svg\"\nclick = \"close-window\"\n";
        let files = [("skin.toml", toml.as_bytes()), ("red.svg", &red[..])];
        m.skin = popamp_skin::vector::load(&files.map(|(n, d)| (n.to_string(), d.to_vec())).into(), None).unwrap();
        m.toggle_window(WindowKey::Own(0));
        let mut win = crate::skinwin::SkinWin::new(WinSlot::own(0));
        let at = crate::ui::Input { x: 8, y: 8, right: false, shift: false, ctrl: false, double: false };
        win.mouse_down(&mut m, &at);
        win.mouse_up(&mut m, &at);
        assert!(!bind::shown(&m, WinSlot::own(0)));
    }

    #[test]
    fn a_hotkey_opens_its_window_unless_the_player_has_the_key() {
        let mut m = model();
        let (ctrl_alt, alt) = (Mods { ctrl: true, alt: true, shift: false }, Mods { alt: true, ..Mods::default() });
        assert_eq!(m.window_of_hotkey(KeyCode::KeyY, ctrl_alt), Some(WindowKey::Own(0)));
        assert_eq!(m.window_of_hotkey(KeyCode::KeyY, alt), None, "with its own modifiers only");
        assert_eq!(m.window_of_hotkey(KeyCode::KeyG, alt), None, "Alt+G is the equalizer's");
        m.warn_of_taken_hotkeys();
        let warning = m.transient.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert_eq!(warning, tr!("player.skinHotkeyTaken", key = "Alt+G", window = "Vis"));
        let mut quiet = with_hotkeys("Ctrl+Alt+Y", "Ctrl+Alt+U");
        quiet.warn_of_taken_hotkeys();
        assert!(quiet.transient.is_none() && quiet.window_of_hotkey(KeyCode::KeyU, ctrl_alt) == Some(WindowKey::Own(1)));
    }

    #[test]
    fn every_hotkey_names_a_key_on_the_keyboard() {
        assert_eq!(key_code(HotkeyKey::Letter('A')), KeyCode::KeyA);
        assert_eq!(key_code(HotkeyKey::Letter('Z')), KeyCode::KeyZ);
        assert_eq!(key_code(HotkeyKey::Digit(0)), KeyCode::Digit0);
        assert_eq!(key_code(HotkeyKey::F(12)), KeyCode::F12);
    }

    #[test]
    fn the_main_menu_lists_the_skins_own_windows() {
        let mut m = model();
        m.toggle_window(WindowKey::Own(0));
        let items = m.own_window_items();
        let shown = |k: &str| if cfg!(target_os = "macos") { crate::mac_keys::label(k) } else { k.to_string() };
        assert_eq!(items.len(), 3, "a line, then the windows");
        assert_eq!((items[1].label.as_str(), items[1].accel.as_str(), items[1].checked), ("Lyrics", shown("Ctrl+Alt+Y").as_str(), true));
        assert_eq!((items[2].label.as_str(), items[2].accel.as_str()), ("Vis", ""), "the player's key is not the skin's");
        let labels: Vec<String> = m.main_menu().into_iter().map(|i| i.label).collect();
        assert!(labels.iter().any(|l| l == "Lyrics"), "{labels:?}");
        let players = [tr!("menu.main.playlistEditor"), tr!("menu.main.equalizer"), tr!("menu.main.mediaLibrary")];
        assert!(players.iter().all(|p| !labels.iter().any(|l| l == p)), "no window the skin lacks: {labels:?}");
        assert!(labels.iter().any(|l| l == tr!("menu.main.mainWindow")));
    }
}
