//! Which window on screen: one of the player's own four, or, in a build
//! with plug-ins, one of the plug-in windows, each framed by the skin's
//! `plugin` window. A skin describes windows by [`WindowKey`]; every
//! plug-in window takes the description of the frame.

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
    /// Every window there can be, plug-in windows after the player's;
    /// a build without plug-ins has none of those.
    pub const COUNT: usize = 4 + PLUGIN_WINDOWS;

    /// Plug-in window `n`, from 0.
    pub fn plugin(n: usize) -> WinSlot {
        assert!(4 + n < WinSlot::COUNT, "plug-in window {n} of {PLUGIN_WINDOWS}");
        WinSlot(4 + n as u8)
    }

    /// Every window there can be.
    pub fn every() -> impl DoubleEndedIterator<Item = WinSlot> {
        (0..WinSlot::COUNT as u8).map(WinSlot)
    }

    /// The number of a plug-in window.
    pub fn plugin_index(self) -> Option<usize> {
        (self.0 >= 4).then(|| self.0 as usize - 4)
    }

    /// Whether it is a plug-in window.
    pub fn is_plugin(self) -> bool {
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
            _ => WindowKey::Plugin,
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
    fn plugin_windows_come_after_the_players_and_share_one_frame() {
        let plugins: Vec<WinSlot> = WinSlot::every().skip(WinSlot::ALL.len()).collect();
        assert_eq!(plugins.len(), PLUGIN_WINDOWS);
        assert!(plugins.iter().all(|k| k.is_plugin() && k.def() == WindowKey::Plugin));
        let numbers: Vec<Option<usize>> = plugins.iter().map(|k| k.plugin_index()).collect();
        assert_eq!(numbers, (0..PLUGIN_WINDOWS).map(Some).collect::<Vec<_>>());
        assert!(WinSlot::ALL.iter().all(|k| !k.is_plugin() && k.plugin_index().is_none()));
    }
}
