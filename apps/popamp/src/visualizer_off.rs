//! Visualizer plug-ins, in a build without them: the same functions as
//! `visualizer.rs`, doing nothing. No window opens and the menu offers
//! none.

use crate::menu::MenuItem;
use crate::model::Model;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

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
}

/// The visualizer's window: never open.
#[derive(Default)]
pub struct Visualizer;

impl Visualizer {
    pub fn open(&mut self, _el: &ActiveEventLoop, _model: &mut Model, id: VisualId) {
        match id {}
    }

    pub fn owns(&self, _id: WindowId) -> bool {
        false
    }

    pub fn event(&mut self, _ev: WindowEvent) {}

    pub fn stopped(&mut self, ev: VisualEvent, _model: &mut Model) {
        match ev {}
    }
}
