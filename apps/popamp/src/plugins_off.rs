//! Plug-ins, in a build without them: the same functions as `plugins.rs`,
//! doing nothing. Nothing is loaded or told, Preferences has no Plug-ins
//! page and the menus no item for it.

use crate::dialogs::Request;
use crate::menu::MenuItem;
use crate::model::Model;
use crate::panels::Act;
use crate::widgets::{Event, Form, PageEntry};
use popamp_audio::PlayState;

/// Whether the build has plug-ins.
pub const ON: bool = false;

/// What is in an installed plug-in's folder: a build without plug-ins
/// cannot tell.
#[cfg(test)]
pub fn id_and_version(_dir: &std::path::Path) -> Option<(String, String)> {
    None
}

/// The plug-ins' state: none.
#[derive(Default)]
pub struct Plugins;

/// What the plug-ins' threads say: there are none to say it.
#[derive(Debug)]
pub enum PluginEvent {}

/// The questions of the plug-ins' pages: there are no pages.
#[derive(Debug, Clone)]
pub enum PluginDialog {}

impl PluginDialog {
    pub fn request(&self) -> Request {
        match *self {}
    }
}

/// The controls of the plug-ins' pages: there are no pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginAct {}

impl Model {
    pub fn load_plugins(&mut self) {}

    pub fn on_plugin_event(&mut self, ev: PluginEvent) -> bool {
        match ev {}
    }

    pub fn answer_plugin_dialog(&mut self, d: PluginDialog, _yes: bool) {
        match d {}
    }

    pub fn open_plugins(&mut self) {}

    pub fn plugin_option_items(&self) -> Vec<MenuItem> {
        Vec::new()
    }

    pub(crate) fn tell_panels(&mut self, _id: u64) {}

    pub(crate) fn tell_panels_state(&mut self, _state: PlayState) {}

    pub(crate) fn tell_panels_seek(&self, _ms: u64) {}

    pub(crate) fn tell_station(&mut self, _id: u64) {}
}

/// The Plug-ins pages of Preferences: none.
pub struct PluginPages;

impl PluginPages {
    pub(crate) fn build(_form: &mut Form<Act>, _entries: &mut Vec<PageEntry>, _place: (i32, i32), _model: &Model) -> (PluginPages, i32) {
        (PluginPages, 0)
    }

    pub(crate) fn show(&self, _form: &mut Form<Act>, _pages: usize) {}

    pub(crate) fn refresh(&mut self, _form: &mut Form<Act>, _pages: usize, _model: &Model) -> bool {
        false
    }

    pub(crate) fn handle(&mut self, _ev: Event<Act>, _form: &mut Form<Act>, _model: &mut Model) -> bool {
        false
    }

    pub(crate) fn apply(&self, _form: &Form<Act>, _model: &mut Model) -> bool {
        false
    }
}
