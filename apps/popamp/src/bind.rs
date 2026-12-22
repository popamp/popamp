//! What the names in a skin layout mean in the player: the flags, values,
//! texts and menus that elements show or change.

use crate::menu::MenuItem;
use crate::model::Model;
use crate::scale::Scale;
use crate::win_slot::WinSlot;
use popamp_audio::PlayState;
use popamp_core::text::format_duration_ms;
use popamp_core::Command;
use popamp_skin::layout::{Cond, Dim, Flag, MenuRef, Placement, Text, Value, View, WindowKey};

/// Whether `f` holds for an element in window `key`.
pub fn flag(model: &Model, key: WinSlot, f: Flag) -> bool {
    let s = model.settings();
    let sh = model.engine.shared();
    let state = sh.state();
    let running = state != PlayState::Stopped;
    match f {
        Flag::Playing => state == PlayState::Playing,
        Flag::Paused => state == PlayState::Paused,
        Flag::Stopped => !running,
        Flag::Seekable => running && sh.length_ms().is_some_and(|l| l > 0),
        Flag::Stereo => running && sh.channels() >= 2,
        Flag::Mono => running && sh.channels() < 2,
        Flag::Shuffle => s.shuffle,
        Flag::Repeat => s.repeat,
        Flag::EqWindow => s.eq_open,
        Flag::PlaylistWindow => s.pe_open,
        Flag::LibraryWindow => s.ml_open,
        Flag::AlwaysOnTop => s.aot,
        Flag::DoubleSize => s.dsize,
        Flag::EqOn => s.use_eq,
        Flag::EqAutoload => s.autoload_eq,
        Flag::Shaded => shaded(model, key),
        Flag::WindowOpen(k) => shown(model, WinSlot::from(k)),
    }
}

pub fn holds(model: &Model, key: WinSlot, c: Cond, width: i32) -> bool {
    match c {
        Cond::Always => true,
        Cond::If(f) => flag(model, key, f),
        Cond::Unless(f) => !flag(model, key, f),
        Cond::MinWidth(w) => width >= w,
    }
}

/// A value with its range, or `None` while it has none (position of a
/// stream of unknown length).
pub fn value(model: &Model, v: Value) -> Option<(i64, i64, i64)> {
    let s = model.settings();
    Some(match v {
        Value::Volume => (s.volume as i64, 0, 255),
        Value::Balance => (s.balance as i64, -127, 127),
        Value::Position => {
            let sh = model.engine.shared();
            let len = sh.length_ms().filter(|&l| l > 0)? as i64;
            (model.engine.position_ms() as i64, 0, len)
        }
        Value::Preamp => (s.preamp as i64, 0, 63),
        Value::EqBand(i) => (s.eq_bands()[i as usize] as i64, 0, 63),
    })
}

pub fn set_value(model: &mut Model, v: Value, x: i64) {
    match v {
        Value::Volume => model.set_volume(x as i32),
        Value::Balance => model.set_balance(x as i32),
        Value::Position => model.seek_to(x.max(0) as u64),
        Value::Preamp => model.set_preamp(x as i32),
        Value::EqBand(i) => model.set_eq_band(i as usize, x as i32),
    }
}

/// The text to show, or `None` to leave the background as it is.
pub fn text(model: &Model, t: Text) -> Option<String> {
    let sh = model.engine.shared();
    let running = sh.state() != PlayState::Stopped;
    match t {
        Text::Kbps => Some(sh.bitrate_kbps()).filter(|&k| running && k > 0).map(|k| format!("{:>3}", k.min(999))),
        Text::Khz => Some(sh.sample_rate()).filter(|&r| running && r > 0).map(|r| format!("{:>2}", (r / 1000).min(99))),
        Text::ShortTime => running.then(|| {
            let secs = model.engine.position_ms() / 1000;
            format!("{:>2}:{:02}", (secs / 60).min(99), secs % 60)
        }),
        Text::Title => Some(model.current_title()),
        Text::PlaylistTime => {
            let (sel_ms, total_ms, unknown) = model.playlist.durations();
            let plus = if unknown { "+" } else { "" };
            Some(format!("{}/{}{}", format_duration_ms(sel_ms), format_duration_ms(total_ms), plus))
        }
        Text::PlaylistClock => running.then(|| {
            let pos = model.engine.position_ms();
            let shown = match (model.settings().timeleftmode, sh.length_ms()) {
                (true, Some(l)) => format!("-{}", format_duration_ms(l.saturating_sub(pos))),
                _ => format_duration_ms(pos),
            };
            format!("{shown:>6}")
        }),
        Text::LibraryTitle => Some(tr!("player.mediaLibrary").into()),
        Text::LibraryStatus => Some(model.library.status().to_uppercase()),
        // The window knows its own name.
        Text::WindowTitle => None,
    }
}

pub fn menu(model: &Model, m: MenuRef) -> Vec<MenuItem> {
    use Command as C;
    let s = model.settings();
    match m {
        MenuRef::Main => model.main_menu(),
        MenuRef::Options => model.options_menu(),
        MenuRef::Vis => model.vis_menu(),
        MenuRef::EqPresets => model.eq_presets_menu(),
        MenuRef::PlaylistRow => model.playlist_row_menu(),
        MenuRef::PlaylistMisc => model.playlist_misc_menu(),
        MenuRef::PlaylistSort => model.sort_menu(),
        MenuRef::Library => model.library_menu(),
        MenuRef::PlaylistRemoveMisc => vec![
            MenuItem::cmd(tr!("menu.buttons.removeMissingFiles"), "Alt+Del", C::RemoveMissing),
            MenuItem::cmd(tr!("menu.buttons.deleteSelectedFiles"), "", C::PhysicallyRemove),
        ],
        MenuRef::Previous => vec![
            MenuItem::cmd(tr!("menu.buttons.previous"), "Click", C::Previous),
            MenuItem::cmd(tr!("menu.buttons.startOfList"), "Ctrl+Click", C::StartOfList),
            MenuItem::cmd(tr!("menu.buttons.rewind5Seconds"), "Shift+Click", C::Back5s),
        ],
        MenuRef::Play => vec![
            MenuItem::cmd(tr!("menu.buttons.playRestart"), "Click", C::Play),
            MenuItem::cmd(tr!("menu.buttons.openURL"), "Ctrl+Click", C::OpenUrl),
            MenuItem::cmd(tr!("menu.buttons.openFile"), "Shift+Click", C::OpenFile),
        ],
        MenuRef::Pause => vec![MenuItem::cmd(tr!("menu.buttons.pauseUnpause"), "Click", C::Pause)],
        MenuRef::Stop => vec![
            MenuItem::cmd(tr!("menu.buttons.stop"), "Click", C::Stop),
            MenuItem::cmd(tr!("menu.buttons.stopWithFadeout"), "Shift+Click", C::StopFadeout),
            MenuItem::cmd(tr!("menu.buttons.stopAfterCurrent"), "Ctrl+Click", C::StopAfterCurrent).checked(model.stop_after_current),
            MenuItem::cmd(tr!("menu.main.recordStream"), "", C::RecordStream)
                .checked(model.record.as_ref().is_some_and(|r| r.to.is_some())),
        ],
        MenuRef::Next => vec![
            MenuItem::cmd(tr!("menu.buttons.next"), "Click", C::Next),
            MenuItem::cmd(tr!("menu.buttons.fastForward5Seconds"), "Shift+Click", C::Fwd5s),
            MenuItem::cmd(tr!("menu.buttons.endOfList"), "Ctrl+Click", C::EndOfList),
        ],
        MenuRef::Eject => vec![
            MenuItem::cmd(tr!("menu.buttons.openFile"), "Click", C::OpenFile),
            MenuItem::cmd(tr!("menu.buttons.openFolder"), "Shift+Click", C::OpenFolder),
            MenuItem::cmd(tr!("menu.buttons.openURL"), "Ctrl+Click", C::OpenUrl),
        ],
        MenuRef::Seek => vec![
            MenuItem::cmd(tr!("menu.buttons.jumpToTime"), "Ctrl+J", C::JumpToTime),
            MenuItem::cmd(tr!("menu.buttons.rewind5Seconds"), "Left", C::Back5s),
            MenuItem::cmd(tr!("menu.buttons.forward5Seconds"), "Right", C::Fwd5s),
        ],
        MenuRef::Repeat => vec![
            MenuItem::cmd(tr!("menu.buttons.repeat"), "R", C::ToggleRepeat).checked(s.repeat),
            MenuItem::cmd(tr!("menu.buttons.manualPlaylistAdvance"), "Shift+R", C::ToggleManualAdvance).checked(!s.pladv),
        ],
        MenuRef::Shuffle => vec![MenuItem::cmd(tr!("menu.buttons.shuffle"), "S", C::ToggleShuffle).checked(s.shuffle)],
        MenuRef::Time => vec![
            MenuItem::cmd(tr!("menu.buttons.timeElapsed"), "Ctrl+T", C::TimeElapsed).checked(!s.timeleftmode),
            MenuItem::cmd(tr!("menu.buttons.timeRemaining"), "Ctrl+T", C::TimeRemaining).checked(s.timeleftmode),
        ],
        MenuRef::SongTitle => vec![
            MenuItem::cmd(tr!("menu.buttons.viewFileInfo"), "Alt+3", C::FileInfo),
            MenuItem::cmd(tr!("menu.buttons.jumpToFile"), "J", C::JumpToFile),
            MenuItem::cmd(tr!("menu.buttons.jumpToTime"), "Ctrl+J", C::JumpToTime),
            MenuItem::cmd(tr!("menu.buttons.autoscrollSongName"), "", C::ToggleAutoscroll).checked(s.autoscrollname),
        ],
    }
}

/// The look the window has on screen.
pub fn view(model: &Model, key: WinSlot) -> View {
    let as_bar = key == WinSlot::Main && model.settings().main_bar && !model.no_bar;
    model.slot_def(key).map_or(View::Normal, |d| d.view(as_bar, shaded(model, key)))
}

/// Where the window goes, for the look it has now.
pub fn placement(model: &Model, key: WinSlot) -> Placement {
    match model.slot_def(key).map_or(Placement::Docked, |d| d.placement_in(view(model, key))) {
        Placement::Bar(_) if model.no_bar => Placement::Free,
        placement => placement,
    }
}

/// Whether the window shows its shade mode.
pub fn shaded(model: &Model, key: WinSlot) -> bool {
    let s = model.settings();
    match key {
        WinSlot::Main => s.windowshade,
        WinSlot::Eq => s.eq_ws,
        WinSlot::Playlist => s.pe_ws,
        _ => key.own_index().is_some_and(|n| model.own_window_shaded(n)),
    }
}

pub fn title(model: &Model, key: WinSlot) -> String {
    match key {
        WinSlot::Main => "Popamp".into(),
        WinSlot::Eq => tr!("window.popampEqualizer").into(),
        WinSlot::Playlist => tr!("window.popampPlaylistEditor").into(),
        WinSlot::Library => tr!("window.popampMediaLibrary").into(),
        // Named by its skin or its plug-in.
        _ => match key.own_index() {
            Some(n) => model.own_window_title(n),
            None => key.plugin_index().and_then(|n| model.plugin_window_title(n)),
        }
        .unwrap_or_else(|| "Popamp".into()),
    }
}

/// Whether the window is on screen: the skin has it and the user opened it.
pub fn shown(model: &Model, key: WinSlot) -> bool {
    let s = model.settings();
    let open = match key {
        WinSlot::Main => true,
        WinSlot::Eq => s.eq_open,
        WinSlot::Playlist => s.pe_open,
        WinSlot::Library => s.ml_open,
        // Opened one by one, by the user or their plug-ins.
        _ => match key.own_index() {
            Some(n) => model.own_window_open(n),
            None => key.plugin_index().and_then(|n| model.plugin_window_title(n)).is_some(),
        },
    };
    open && model.slot_def(key).is_some()
}

pub fn position(model: &Model, key: WinSlot) -> (i32, i32) {
    let s = model.settings();
    match key {
        WinSlot::Main => (s.wx, s.wy),
        WinSlot::Eq => (s.eq_wx, s.eq_wy),
        WinSlot::Playlist => (s.pe_wx, s.pe_wy),
        WinSlot::Library => (s.ml_wx, s.ml_wy),
        // Each of the others keeps its own place.
        _ => match key.own_index() {
            Some(n) => model.own_window_pos(n),
            None => key.plugin_index().and_then(|n| model.plugin_window_pos(n)).unwrap_or((0, 0)),
        },
    }
}

/// Remembers where the window is; not the maximized library's corner, so
/// that it goes back to its own place.
pub fn set_position(model: &mut Model, key: WinSlot, p: (i32, i32)) {
    if maximized_area(model, key).is_some() {
        return;
    }
    if let Some(n) = key.plugin_index() {
        return model.set_plugin_window_pos(n, p);
    }
    if let Some(n) = key.own_index() {
        return model.set_own_window_pos(n, p);
    }
    let s = model.settings_mut();
    match key {
        WinSlot::Main => (s.wx, s.wy) = p,
        WinSlot::Eq => (s.eq_wx, s.eq_wy) = p,
        WinSlot::Playlist => (s.pe_wx, s.pe_wy) = p,
        WinSlot::Library => (s.ml_wx, s.ml_wy) = p,
        _ => {}
    }
}

/// The window's stored size, for resizable dimensions.
pub fn stored_size(model: &Model, key: WinSlot) -> (i32, i32) {
    let s = model.settings();
    match key {
        WinSlot::Playlist => (s.pe_width, s.pe_height),
        WinSlot::Library => (s.ml_width, s.ml_height),
        // A bar covers its monitor's width.
        WinSlot::Main => (model.screen.map_or(0, |m| scale(model, key).skin_up(m.w)), 0),
        WinSlot::Eq => (0, 0),
        _ => match key.own_index() {
            Some(n) => model.own_window_size(n),
            None => key.plugin_index().and_then(|n| model.plugin_window_size(n)).unwrap_or((0, 0)),
        },
    }
}

/// Resizes a window to its size at the start of a drag plus the drag `d`:
/// the width and the height as `fit` gives them from the layout's and the
/// wanted ones. True if the size changed.
pub fn resize<W: Fn(Dim, i32) -> i32, H: Fn(Dim, i32) -> i32>(
    model: &mut Model,
    key: WinSlot,
    start: (i32, i32),
    d: (i32, i32),
    fit: (W, H),
) -> bool {
    let Some(def) = model.slot_def(key) else { return false };
    let size = (fit.0(def.normal.width, start.0 + d.0), fit.1(def.normal.height, start.1 + d.1));
    if size == stored_size(model, key) {
        return false;
    }
    if let Some(n) = key.plugin_index() {
        return model.set_plugin_window_size(n, size);
    }
    if let Some(n) = key.own_index() {
        model.set_own_window_size(n, size);
        return true;
    }
    let s = model.settings_mut();
    match key {
        WinSlot::Playlist => (s.pe_width, s.pe_height) = size,
        WinSlot::Library => (s.ml_width, s.ml_height) = size,
        _ => return false,
    }
    true
}

/// The scale a window is shown at: a bar's own size for a bar, the
/// window size for the rest.
/// In the desktop's units: screen pixels, or points on macOS.
pub fn scale(model: &Model, key: WinSlot) -> Scale {
    let s = model.settings();
    match key {
        WinSlot::Main if crate::bar::edge(model).is_some() => Scale::new(bar_zoom(model), s.wsz_scaling),
        _ => Scale::of(s),
    }
}

/// Whether a bar `pct` percent big fits across its monitor at its
/// narrowest; true while the monitor is not known.
fn bar_fits(model: &Model, pct: i32) -> bool {
    let (Some(screen), Some(def)) = (model.screen, model.window_def(WindowKey::Main)) else { return true };
    let narrowest = match def.mode(View::Bar).width {
        Dim::Fixed(n) | Dim::Free { min: n, .. } => n,
    };
    Scale::new(pct, model.settings().wsz_scaling).px(narrowest) <= screen.w
}

/// The bar sizes offered on its monitor: those that fit across it.
pub fn bar_zooms(model: &Model) -> Vec<i32> {
    popamp_core::config::ZOOMS.into_iter().filter(|&pct| bar_fits(model, pct)).collect()
}

/// The size a bar is shown at: the chosen one, or the biggest smaller one
/// that fits across its monitor, or the smallest when none does.
pub fn bar_zoom(model: &Model) -> i32 {
    let chosen = model.settings().bar_zoom;
    let smaller = popamp_core::config::ZOOMS.into_iter().rev().filter(|&pct| pct < chosen);
    std::iter::once(chosen).chain(smaller).find(|&pct| bar_fits(model, pct)).unwrap_or(popamp_core::config::ZOOMS[0])
}

/// The area the library fills when it is maximized.
pub fn maximized_area(model: &Model, key: WinSlot) -> Option<crate::bar::Screen> {
    let s = model.settings();
    (key == WinSlot::Library && s.ml_max).then_some(model.library_area).flatten()
}

pub fn window_size(model: &Model, key: WinSlot) -> (i32, i32) {
    let Some(def) = model.slot_def(key) else { return (0, 0) };
    if let Some(a) = maximized_area(model, key) {
        let s = scale(model, key);
        return (s.skin(a.w), s.skin(a.h));
    }
    let mode = def.mode(view(model, key));
    let (sw, sh) = stored_size(model, key);
    let len = |d: Dim, stored: i32| match d {
        Dim::Fixed(n) => n,
        Dim::Free { min, .. } => stored.max(min),
    };
    (len(mode.width, sw), len(mode.height, sh))
}

#[cfg(test)]
mod tests {
    use super::*;
    use popamp_core::config::BarEdge;

    #[test]
    fn a_maximized_library_takes_the_area_it_is_given() {
        let mut m = Model::for_tests();
        (m.settings_mut().ml_width, m.settings_mut().ml_height) = (550, 348);
        m.library_area = Some(crate::bar::Screen { x: 0, y: 32, w: 1920, h: 1016 });
        assert_eq!(window_size(&m, WinSlot::Library), (550, 348), "not maximized");
        m.settings_mut().ml_max = true;
        assert_eq!(window_size(&m, WinSlot::Library), (1920, 1016));
        assert_eq!(stored_size(&m, WinSlot::Library), (550, 348), "its own size is kept for later");
        (m.settings_mut().dsize, m.settings_mut().zoom) = (true, 200);
        assert_eq!(window_size(&m, WinSlot::Library), (960, 508), "in skin pixels");
        m.library_area = None;
        assert_eq!(window_size(&m, WinSlot::Library), (550, 348), "until the player knows the area");
    }

    #[test]
    fn a_maximized_library_keeps_its_own_place() {
        let mut m = Model::for_tests();
        (m.settings_mut().ml_wx, m.settings_mut().ml_wy) = (375, 100);
        (m.settings_mut().ml_max, m.library_area) = (true, Some(crate::bar::Screen { x: 0, y: 0, w: 1280, h: 752 }));
        set_position(&mut m, WinSlot::Library, (0, 0));
        assert_eq!(position(&m, WinSlot::Library), (375, 100), "where it goes back to");
        m.settings_mut().ml_max = false;
        set_position(&mut m, WinSlot::Library, (10, 20));
        assert_eq!(position(&m, WinSlot::Library), (10, 20));
    }

    #[test]
    fn sizes_come_from_the_layout_and_settings() {
        let mut m = Model::for_tests();
        assert_eq!(window_size(&m, WinSlot::Main), (275, 120));
        m.settings_mut().windowshade = true;
        assert_eq!(window_size(&m, WinSlot::Main), (275, 14));
        m.settings_mut().pe_width = 450;
        m.settings_mut().pe_height = 290;
        assert_eq!(window_size(&m, WinSlot::Playlist), (450, 290));
        m.settings_mut().pe_ws = true;
        assert_eq!(window_size(&m, WinSlot::Playlist), (450, 14));
        m.settings_mut().ml_width = 500;
        m.settings_mut().ml_height = 300;
        assert_eq!(window_size(&m, WinSlot::Library), (500, 300));
    }

    #[test]
    fn a_bar_is_as_wide_as_its_monitor_at_the_bar_size() {
        let mut m = Model::for_tests();
        m.skin.layout.windows[0].placement = Placement::Bar(BarEdge::Bottom);
        m.skin.layout.windows[0].normal.width = Dim::Free { min: 400, step: 1 };
        assert_eq!(window_size(&m, WinSlot::Main).0, 400, "no monitor yet: the narrowest");
        m.screen = Some(crate::bar::Screen { x: 0, y: 0, w: 1920, h: 1080 });
        m.settings_mut().bar_zoom = 100;
        assert_eq!(window_size(&m, WinSlot::Main).0, 1920);
        m.settings_mut().bar_zoom = 150;
        assert_eq!(window_size(&m, WinSlot::Main).0, 1280);
        m.settings_mut().bar_zoom = 175;
        assert_eq!(window_size(&m, WinSlot::Main).0, 1098, "covers the monitor: 1097 would leave a pixel");
    }

    #[test]
    fn a_bar_too_wide_for_its_monitor_takes_the_biggest_size_that_fits() {
        let mut m = Model::for_tests();
        m.skin.layout.windows[0].bar = None;
        m.skin.layout.windows[0].placement = Placement::Bar(BarEdge::Bottom);
        m.skin.layout.windows[0].normal.width = Dim::Free { min: 400, step: 1 };
        m.settings_mut().bar_zoom = 250;
        assert_eq!(bar_zoom(&m), 250, "no monitor yet: the chosen size");
        assert_eq!(bar_zooms(&m), popamp_core::config::ZOOMS);
        m.screen = Some(crate::bar::Screen { x: 0, y: 0, w: 900, h: 600 });
        assert_eq!(bar_zoom(&m), 200, "1000 pixels at x2.5, 800 at x2");
        assert_eq!(scale(&m, WinSlot::Main).px(14), 28);
        assert_eq!(window_size(&m, WinSlot::Main).0, 450, "the whole monitor");
        assert_eq!(bar_zooms(&m), [100, 125, 150, 175, 200]);
        m.settings_mut().bar_zoom = 150;
        assert_eq!(bar_zoom(&m), 150, "a size that fits stays");
        m.screen = Some(crate::bar::Screen { x: 0, y: 0, w: 300, h: 600 });
        assert_eq!(bar_zoom(&m), 100, "nothing fits: the smallest");
    }

    #[test]
    fn a_bar_has_its_own_size_whatever_size_the_windows_are() {
        let mut m = Model::for_tests();
        assert_eq!(scale(&m, WinSlot::Main).px(14), 14, "no bar: the window size");
        m.skin.layout.windows[0].placement = Placement::Bar(BarEdge::Bottom);
        assert_eq!(scale(&m, WinSlot::Main).px(14), 28, "as thick as jetAudio's bar");
        m.settings_mut().dsize = true;
        m.settings_mut().zoom = 300;
        assert_eq!(scale(&m, WinSlot::Main).px(14), 28);
        assert_eq!(scale(&m, WinSlot::Eq).px(14), 42, "the other windows follow the window size");
        m.settings_mut().bar_zoom = 150;
        assert_eq!(scale(&m, WinSlot::Main).px(14), 21);
    }

    #[test]
    fn windows_show_when_open_and_in_the_skin() {
        let mut m = Model::for_tests();
        m.settings_mut().eq_open = true;
        m.settings_mut().pe_open = false;
        assert!(shown(&m, WinSlot::Main) && shown(&m, WinSlot::Eq) && !shown(&m, WinSlot::Playlist));
        m.skin.layout.windows.retain(|w| w.key == WindowKey::Main);
        assert!(!shown(&m, WinSlot::Eq), "a skin without an equalizer");
        assert_eq!(window_size(&m, WinSlot::Eq), (0, 0));
    }

    #[test]
    fn the_library_window_opens_on_its_command_and_resizes_in_steps() {
        let mut m = Model::for_tests();
        assert!(!shown(&m, WinSlot::Library), "closed until asked for");
        m.exec(Command::ToggleLibraryWindow);
        assert!(shown(&m, WinSlot::Library) && flag(&m, WinSlot::Main, Flag::LibraryWindow));
        let start = window_size(&m, WinSlot::Library);
        assert!(resize(&mut m, WinSlot::Library, start, (30, 0), (Dim::snap, Dim::snap)));
        assert_eq!(window_size(&m, WinSlot::Library), (start.0 + 25, start.1), "in the frame's steps");
        assert_eq!(text(&m, Text::LibraryStatus).as_deref(), Some("0 TRACKS"));
        assert_eq!(menu(&m, MenuRef::Library)[0].label, "Play");
    }

    #[test]
    fn shaded_is_the_state_of_the_window_asking() {
        let mut m = Model::for_tests();
        m.settings_mut().pe_ws = true;
        assert!(flag(&m, WinSlot::Playlist, Flag::Shaded), "the shaded playlist");
        assert!(!flag(&m, WinSlot::Main, Flag::Shaded) && !flag(&m, WinSlot::Eq, Flag::Shaded), "not the others");
        assert!(!flag(&m, WinSlot::Library, Flag::Shaded), "a window without a shade view never is");
    }

    #[test]
    fn stopped_player_shows_no_play_details() {
        let m = Model::for_tests();
        assert!(
            flag(&m, WinSlot::Main, Flag::Stopped)
                && !flag(&m, WinSlot::Main, Flag::Seekable)
                && !flag(&m, WinSlot::Main, Flag::Stereo)
                && !flag(&m, WinSlot::Main, Flag::Mono)
        );
        assert_eq!(text(&m, Text::Kbps), None);
        assert_eq!(text(&m, Text::ShortTime), None);
        assert_eq!(value(&m, Value::Position), None);
        assert_eq!(value(&m, Value::Balance), Some((0, -127, 127)));
    }
}
