//! Plug-in windows in a build without plug-ins: there are none. It stands
//! in for `plugin_windows.rs`, so that the player's windows ask the same
//! things in both builds and need not know which one they are in.

use crate::canvas::Canvas;
use crate::font::Fonts;
use crate::menu::MenuItem;
use crate::model::Model;
use crate::skinwin::SkinWin;
use crate::ui::{Input, Out};
use popamp_skin::layout::View;
use popamp_skin::sprites::Rect;

/// No plug-in window can be open.
pub const WINDOWS: usize = 0;

/// A plug-in window's menu item: there is none.
#[derive(Debug, Clone, PartialEq)]
pub enum PluginMenu {}

impl Model {
    pub fn plugin_window_items(&self) -> Vec<MenuItem> {
        Vec::new()
    }

    pub fn plugin_menu(&mut self, item: PluginMenu) {
        match item {}
    }

    pub fn plugin_window_def(&self, _: usize) -> Option<&popamp_skin::layout::WindowDef> {
        None
    }

    pub fn plugin_window_title(&self, _: usize) -> Option<String> {
        None
    }

    pub fn plugin_window_pos(&self, _: usize) -> Option<(i32, i32)> {
        None
    }

    pub fn plugin_window_size(&self, _: usize) -> Option<(i32, i32)> {
        None
    }

    pub fn set_plugin_window_pos(&mut self, _: usize, _: (i32, i32)) {}

    pub fn set_plugin_window_size(&mut self, _: usize, _: (i32, i32)) -> bool {
        false
    }

    pub fn hold_plugin_window(&mut self, _: usize, _: crate::screen_fit::Placed) {}

    pub fn close_plugin_window(&mut self, _: usize) {}

    pub fn scene_window(&self) -> Option<(usize, &str)> {
        None
    }
}

/// A window of the player's has no `content`.
impl SkinWin {
    pub(crate) fn draw_content(&self, _: &Model, _: &mut Fonts, _: &mut Canvas, _: Rect) {}

    pub(crate) fn content_down(&mut self, _: &mut Model, _: Rect, _: &Input, _: (View, usize)) -> Out {
        Out::None
    }

    pub(crate) fn content_up(&mut self, _: &mut Model, _: Rect, _: &Input) {}

    pub(crate) fn content_wheel(&mut self, _: &Model, _: (i32, i32), _: i32, _: bool) -> bool {
        false
    }

    pub(crate) fn content_move(&mut self, _: &Model, _: i32) -> bool {
        false
    }

    pub(crate) fn content_rect(&self, _: &Model) -> Option<Rect> {
        None
    }
}

#[cfg(test)]
mod tests {
    use crate::win_slot::WinSlot;

    #[test]
    fn without_plugins_there_are_only_the_players_windows_and_the_skins() {
        let own = (0..popamp_skin::layout::WindowKey::OWN).map(WinSlot::own);
        assert!(WinSlot::every().eq(WinSlot::ALL.into_iter().chain(own)), "and the skin's own");
    }
}
