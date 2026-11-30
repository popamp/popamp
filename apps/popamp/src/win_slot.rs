//! Which window on screen: one of the player's own four, one of the
//! skin's own windows, or, in a build with plug-ins, one of the plug-in
//! windows, each framed by the skin's `plugin` window. A skin describes
//! windows by [`WindowKey`]; every plug-in window takes the description of
//! the frame.

use crate::plugin_windows::WINDOWS as PLUGIN_WINDOWS;
use popamp_skin::layout::WindowKey;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WinSlot(u8);

#[allow(non_upper_case_globals)]
impl WinSlot {
    pub const Main: WinSlot = WinSlot(0);
    pub const Eq: WinSlot = WinSlot(1);
    pub const Playlist: WinSlot = WinSlot(2);
    pub const Library: WinSlot = WinSlot(3);
    /// The player's own windows.
    pub const ALL: [WinSlot; 4] = [WinSlot::Main, WinSlot::Eq, WinSlot::Playlist, WinSlot::Library];
    /// Where the plug-in windows start: after the player's and the skin's own.
    const PLUGINS: usize = 4 + WindowKey::OWN;
    /// Every window there can be, the skin's own after the player's and
    /// plug-in windows last; a build without plug-ins has none of those.
    pub const COUNT: usize = WinSlot::PLUGINS + PLUGIN_WINDOWS;

    /// Plug-in window `n`, from 0.
    pub fn plugin(n: usize) -> WinSlot {
        assert!(WinSlot::PLUGINS + n < WinSlot::COUNT, "plug-in window {n} of {PLUGIN_WINDOWS}");
        WinSlot((WinSlot::PLUGINS + n) as u8)
    }

    /// The skin's own window `n`, from 0.
    pub fn own(n: usize) -> WinSlot {
        assert!(n < WindowKey::OWN, "own window {n} of {}", WindowKey::OWN);
        WinSlot(4 + n as u8)
    }

    /// Every window there can be.
    pub fn every() -> impl DoubleEndedIterator<Item = WinSlot> {
        (0..WinSlot::COUNT as u8).map(WinSlot)
    }

    /// The number of a plug-in window.
    pub fn plugin_index(self) -> Option<usize> {
        self.is_plugin().then(|| self.0 as usize - WinSlot::PLUGINS)
    }

    /// Whether it is a plug-in window.
    pub fn is_plugin(self) -> bool {
        self.0 as usize >= WinSlot::PLUGINS
    }

    /// The number of one of the skin's own windows.
    pub fn own_index(self) -> Option<usize> {
        (4..WinSlot::PLUGINS).contains(&(self.0 as usize)).then(|| self.0 as usize - 4)
    }

    /// Whether the window is there only while it is open, as a plug-in's
    /// or one of the skin's own, not made with the player's.
    pub fn comes_and_goes(self) -> bool {
        self.0 >= 4
    }

    /// Its place among every window, as in [`WinSlot::every`].
    pub fn index(self) -> usize {
        self.0 as usize
    }

    /// The window of the skin that describes it.
    pub fn def(self) -> WindowKey {
        match self.0 {
            0 => WindowKey::Main,
            1 => WindowKey::Eq,
            2 => WindowKey::Playlist,
            3 => WindowKey::Library,
            _ => match self.own_index() {
                Some(n) => WindowKey::Own(n as u8),
                None => WindowKey::Plugin,
            },
        }
    }
}

impl From<WindowKey> for WinSlot {
    /// The player's window a skin describes; the frame of plug-in windows
    /// is the first of them.
    fn from(k: WindowKey) -> WinSlot {
        match k {
            WindowKey::Main => WinSlot::Main,
            WindowKey::Eq => WinSlot::Eq,
            WindowKey::Playlist => WinSlot::Playlist,
            WindowKey::Library => WinSlot::Library,
            WindowKey::Plugin => WinSlot::plugin(0),
            WindowKey::Own(n) => WinSlot::own(n as usize),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_players_windows_come_first() {
        assert_eq!(WinSlot::ALL.map(WinSlot::def), WindowKey::ALL);
        assert_eq!(WinSlot::ALL.map(WinSlot::index), [0, 1, 2, 3]);
        assert_eq!(WinSlot::from(WindowKey::Playlist), WinSlot::Playlist);
    }

    #[test]
    fn the_skins_own_windows_come_after_the_players() {
        let own: Vec<WinSlot> = WinSlot::every().skip(4).take(WindowKey::OWN).collect();
        assert_eq!(own.iter().map(|k| k.def()).collect::<Vec<_>>(), (0..8).map(WindowKey::Own).collect::<Vec<_>>());
        assert!(own.iter().all(|&k| k.comes_and_goes() && !k.is_plugin() && WinSlot::from(k.def()) == k));
        assert!(WinSlot::ALL.iter().all(|k| !k.comes_and_goes() && k.own_index().is_none()));
    }

    #[test]
    fn plugin_windows_come_after_the_players_and_share_one_frame() {
        let plugins: Vec<WinSlot> = WinSlot::every().skip(WinSlot::ALL.len() + WindowKey::OWN).collect();
        assert_eq!(plugins.len(), PLUGIN_WINDOWS);
        assert!(plugins.iter().all(|k| k.is_plugin() && k.comes_and_goes() && k.own_index().is_none() && k.def() == WindowKey::Plugin));
        let numbers: Vec<Option<usize>> = plugins.iter().map(|k| k.plugin_index()).collect();
        assert_eq!(numbers, (0..PLUGIN_WINDOWS).map(Some).collect::<Vec<_>>());
        assert!(WinSlot::ALL.iter().all(|k| !k.is_plugin() && k.plugin_index().is_none()));
    }
}
