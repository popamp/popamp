//! Visualizer plug-ins, in a build without them: the same functions as
//! `visualizer.rs`, doing nothing. No window opens and the menu offers
//! none.

use crate::menu::MenuItem;
use crate::model::Model;
use crate::scale::Scale;
use crate::win_slot::WinSlot;
use popamp_skin::sprites::Rect;
use popamp_skin::Bitmap;
use std::sync::Arc;
use winit::event::WindowEvent;
use winit::window::{Window, WindowId};

/// A visual plug-in: there are none.
#[derive(Debug, Clone, PartialEq)]
pub enum VisualId {}

/// A visualizer that stopped: there are none.
#[derive(Debug)]
pub enum VisualEvent {}

impl Model {
    pub fn visualizer_items(&self) -> Vec<MenuItem> {
        Vec::new()
    }

    pub fn open_visualizer(&mut self, id: VisualId) {
        match id {}
    }
}

/// What the visualizer's window does with an event: there is no window.
#[derive(Debug, PartialEq)]
pub enum Took {
    Pass,
    #[allow(dead_code)]
    Used,
    #[allow(dead_code)]
    Close,
}

/// The visualizer's drawing: never there.
#[derive(Default)]
pub struct Visualizer;

impl Visualizer {
    pub fn follow(&mut self, _model: &mut Model, _window_of: impl Fn(WinSlot) -> Option<Arc<Window>>) {}

    pub fn owns(&self, _id: WindowId) -> bool {
        false
    }

    pub fn slot(&self) -> Option<WinSlot> {
        None
    }

    pub fn full(&self) -> bool {
        false
    }

    pub fn toggle_full(&mut self) {}

    pub fn event(&mut self, _ev: &WindowEvent) -> Took {
        Took::Pass
    }

    pub fn present(&self, _: WinSlot, _: &Bitmap, _: Scale, _: (u32, u32), _: (i32, i32), _: Option<Rect>) -> bool {
        false
    }

    pub fn stopped(&mut self, ev: VisualEvent, _model: &mut Model) {
        match ev {}
    }
}
