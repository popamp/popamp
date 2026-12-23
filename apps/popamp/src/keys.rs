//! The player's keys: what a key with Ctrl, Alt and Shift does in each of
//! its windows, in one table, so the key handler and the check of a skin's
//! window hotkeys read the same one. Typing into the library's search is
//! not here: what it takes is the library's to say as it is typed.

use crate::skinwin::Nav;
use crate::win_slot::WinSlot;
use popamp_core::Command;
use winit::keyboard::KeyCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// What one of the player's keys does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Key {
    Run(Command),
    /// Moves an equalizer band, 0 to 9, up or down a step.
    EqBand(usize, i32),
    /// Moves the preamp a step.
    Preamp(i32),
    EqPresetsMenu,
    MainMenu,
    CycleFocus,
    /// Moves the playlist's selection.
    Nav(Nav),
    LibrarySelectAll,
}

/// What `code` with `m` does in window `w`, if anything.
pub fn player_key(w: WinSlot, code: KeyCode, m: Mods) -> Option<Key> {
    let window = match w {
        WinSlot::Eq => eq_key(code, m),
        WinSlot::Playlist => playlist_key(code, m),
        WinSlot::Library if m.ctrl && code == KeyCode::KeyA => Some(Key::LibrarySelectAll),
        _ => None,
    };
    window.or_else(|| any_window_key(w, code, m))
}

/// Whether some window of the player's has `code` with `m` for a key of
/// its own.
pub fn taken(code: KeyCode, m: Mods) -> bool {
    [WinSlot::Main, WinSlot::Eq, WinSlot::Playlist, WinSlot::Library, WinSlot::own(0)].into_iter().any(|w| player_key(w, code, m).is_some())
}

fn eq_key(code: KeyCode, m: Mods) -> Option<Key> {
    use KeyCode as K;
    const UP: [K; 10] = [K::Digit1, K::Digit2, K::Digit3, K::Digit4, K::Digit5, K::Digit6, K::Digit7, K::Digit8, K::Digit9, K::Digit0];
    const DOWN: [K; 10] = [K::KeyQ, K::KeyW, K::KeyE, K::KeyR, K::KeyT, K::KeyY, K::KeyU, K::KeyI, K::KeyO, K::KeyP];
    if m.ctrl && m.alt && code == K::KeyS {
        return Some(Key::Run(Command::EqPresetLoad));
    }
    if m.ctrl && code == K::KeyW {
        return Some(Key::Run(Command::ToggleEqShade));
    }
    if m.ctrl || m.alt {
        return None;
    }
    if let Some(b) = UP.iter().position(|&c| c == code) {
        return Some(Key::EqBand(b, -1));
    }
    if let Some(b) = DOWN.iter().position(|&c| c == code) {
        return Some(Key::EqBand(b, 1));
    }
    match code {
        K::Backquote => Some(Key::Preamp(-1)),
        K::Tab => Some(Key::Preamp(1)),
        K::KeyN => Some(Key::Run(Command::ToggleEq)),
        K::KeyA => Some(Key::Run(Command::ToggleEqAutoload)),
        K::KeyS => Some(Key::EqPresetsMenu),
        _ => None,
    }
}

fn playlist_key(code: KeyCode, Mods { ctrl, alt, shift }: Mods) -> Option<Key> {
    use Command as C;
    use KeyCode as K;
    let nav = match code {
        K::ArrowUp if !alt => Some(Nav::Up),
        K::ArrowDown if !alt => Some(Nav::Down),
        K::PageUp => Some(Nav::PageUp),
        K::PageDown => Some(Nav::PageDown),
        K::Home => Some(Nav::Home),
        K::End => Some(Nav::End),
        _ => None,
    };
    if let Some(n) = nav {
        return Some(Key::Nav(n));
    }
    let c = match code {
        K::ArrowUp if alt => C::MoveSelectionUp,
        K::ArrowDown if alt => C::MoveSelectionDown,
        K::Enter | K::NumpadEnter => C::PlaySelected,
        K::Delete if ctrl && shift => C::ClearPlaylist,
        K::Delete if ctrl => C::PlCropSelected,
        K::Delete if alt => C::RemoveMissing,
        K::Delete => C::PlRemoveSelected,
        K::KeyA if ctrl && alt => C::ToggleAlwaysOnTop,
        K::KeyA if ctrl => C::SelectAll,
        K::KeyI if ctrl => C::InvertSelection,
        K::KeyN if ctrl => C::ClearPlaylist,
        K::KeyO if ctrl => C::PlaylistOpen,
        K::KeyS if ctrl => C::PlaylistSave,
        K::KeyE if ctrl => C::EditPlaylistEntry,
        K::KeyE if shift && !alt => C::EditSelectionTags,
        K::KeyW if ctrl => C::TogglePlShade,
        K::KeyR if ctrl && shift => C::RandomizeList,
        K::KeyR if ctrl => C::ReverseList,
        K::Digit1 if ctrl && shift => C::SortByTitle,
        K::Digit2 if ctrl && shift => C::SortByFileName,
        K::Digit3 if ctrl && shift => C::SortByPath,
        K::KeyL if ctrl => C::PlAddUrl,
        K::KeyL if shift => C::PlAddFolder,
        K::KeyL if !alt => C::PlAddFiles,
        K::Insert => C::PlAddFolder,
        _ => return None,
    };
    Some(Key::Run(c))
}

fn any_window_key(w: WinSlot, code: KeyCode, Mods { ctrl, alt, shift }: Mods) -> Option<Key> {
    use Command as C;
    use KeyCode as K;
    let c = match code {
        K::F1 => C::About,
        K::KeyA if ctrl => C::ToggleAlwaysOnTop,
        K::KeyW if ctrl => C::ToggleWindowshade,
        K::KeyD if ctrl => C::ToggleDoubleSize,
        K::KeyE if ctrl => C::ToggleEasyMove,
        K::KeyT if ctrl => C::ToggleTimeMode,
        K::KeyJ if ctrl => C::JumpToTime,
        K::KeyH if ctrl => C::History,
        K::KeyP if ctrl => C::Preferences,
        K::KeyK if ctrl && shift => C::ToggleVis,
        K::KeyK if ctrl || alt => C::SelectVisPlugin,
        K::KeyZ if ctrl => C::StartOfList,
        K::KeyB if ctrl => C::EndOfList,
        K::KeyV if ctrl => C::StopAfterCurrent,
        K::KeyL if ctrl => C::OpenUrl,
        K::KeyW if alt => C::ToggleMainWindow,
        K::KeyE if alt => C::TogglePlaylistWindow,
        K::KeyG if alt => C::ToggleEqWindow,
        K::KeyL if alt => C::ToggleLibraryWindow,
        K::KeyS if alt => C::SkinBrowser,
        K::KeyM if alt => C::Minimize,
        K::Digit3 if alt => C::FileInfo,
        K::KeyA if alt => C::AlbumArt,
        K::KeyI if ctrl && alt => C::RemoveBookmark,
        K::KeyI if alt && w == WinSlot::Playlist => C::BookmarkSelected,
        K::KeyF if ctrl && w == WinSlot::Playlist => C::PlExploreFolder,
        K::KeyI if alt => C::AddBookmark,
        K::KeyF if alt => return Some(Key::MainMenu),
        K::Tab if ctrl => return Some(Key::CycleFocus),
        K::ArrowLeft if ctrl && shift => C::ArrangeTopLeft,
        K::ArrowRight if ctrl && shift => C::ArrangeTopRight,
        _ if ctrl || alt => return None,
        K::KeyQ if shift && w == WinSlot::Playlist => C::PlPlayNext,
        K::KeyQ if w == WinSlot::Playlist => C::PlQueueToggle,
        K::KeyZ | K::Numpad4 => C::Previous,
        K::KeyX | K::Numpad5 => C::Play,
        K::KeyC => C::Pause,
        K::KeyV if shift => C::StopFadeout,
        K::KeyV => C::Stop,
        K::KeyB | K::Numpad6 => C::Next,
        K::KeyR if shift => C::ToggleManualAdvance,
        K::KeyR => C::ToggleRepeat,
        K::KeyS => C::ToggleShuffle,
        K::KeyJ | K::NumpadDecimal => C::JumpToFile,
        K::KeyL if shift => C::OpenFolder,
        K::KeyL | K::Numpad0 => C::OpenFile,
        K::Insert => C::OpenFolder,
        K::ArrowLeft | K::Numpad7 => C::Back5s,
        K::ArrowRight | K::Numpad9 => C::Fwd5s,
        K::ArrowUp | K::Numpad8 => C::VolumeUp,
        K::ArrowDown | K::Numpad2 => C::VolumeDown,
        K::Numpad1 => C::TenTracksBack,
        K::Numpad3 => C::TenTracksForward,
        _ => return None,
    };
    Some(Key::Run(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode as K;

    const NONE: Mods = Mods { ctrl: false, alt: false, shift: false };
    const SHIFT: Mods = Mods { ctrl: false, alt: false, shift: true };
    const CTRL: Mods = Mods { ctrl: true, alt: false, shift: false };
    const ALT: Mods = Mods { ctrl: false, alt: true, shift: false };
    const CTRL_ALT: Mods = Mods { ctrl: true, alt: true, shift: false };

    #[test]
    fn a_key_does_what_its_window_says_first_then_what_every_window_says() {
        assert_eq!(player_key(WinSlot::Main, K::KeyW, CTRL), Some(Key::Run(Command::ToggleWindowshade)));
        assert_eq!(player_key(WinSlot::Eq, K::KeyW, CTRL), Some(Key::Run(Command::ToggleEqShade)));
        assert_eq!(player_key(WinSlot::Playlist, K::KeyW, CTRL), Some(Key::Run(Command::TogglePlShade)));
        assert_eq!(player_key(WinSlot::Eq, K::Digit1, NONE), Some(Key::EqBand(0, -1)));
        assert_eq!(player_key(WinSlot::Eq, K::KeyP, NONE), Some(Key::EqBand(9, 1)));
        assert_eq!(player_key(WinSlot::Main, K::Digit1, NONE), None);
        assert_eq!(player_key(WinSlot::Playlist, K::Home, NONE), Some(Key::Nav(Nav::Home)));
        assert_eq!(player_key(WinSlot::Library, K::KeyA, CTRL), Some(Key::LibrarySelectAll));
        assert_eq!(player_key(WinSlot::own(0), K::KeyX, NONE), Some(Key::Run(Command::Play)), "a skin's own window too");
        assert_eq!(player_key(WinSlot::Main, K::KeyF, ALT), Some(Key::MainMenu));
        assert_eq!(player_key(WinSlot::Main, K::KeyX, CTRL), None, "Ctrl with a plain key is nothing");
    }

    #[test]
    fn q_in_the_playlist_queues_and_shift_q_plays_next() {
        assert_eq!(player_key(WinSlot::Playlist, K::KeyQ, NONE), Some(Key::Run(Command::PlQueueToggle)));
        assert_eq!(player_key(WinSlot::Playlist, K::KeyQ, SHIFT), Some(Key::Run(Command::PlPlayNext)));
        assert_eq!(player_key(WinSlot::Main, K::KeyQ, NONE), None, "only the playlist has a selection to queue");
    }

    #[test]
    fn a_key_is_taken_when_any_window_has_it() {
        assert!(taken(K::KeyG, ALT), "the equalizer's");
        assert!(taken(K::KeyS, CTRL_ALT), "the equalizer window's own");
        assert!(taken(K::KeyO, CTRL), "the playlist window's own");
        assert!(!taken(K::KeyY, CTRL_ALT) && !taken(K::Digit7, CTRL) && !taken(K::KeyQ, ALT));
    }
}
