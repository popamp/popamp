//! The window of a visualizer plug-in, in a build with the `visualizers`
//! feature. Drawing happens on a thread of its own (see `popamp_visual`).
//! A build without them has `visualizer_off.rs` in its place, which opens
//! nothing.

mod keep_awake;

use crate::menu::{MenuAction, MenuItem};
use crate::model::{AppEvent, Events, Model};
use popamp_audio::{PlayState, Shared};
use popamp_plugins::host::{Plugin, Visual};
use popamp_visual::{Control, Feed, SPECTRUM_LEN, WAVE_LEN};
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowHandle,
};
use winit::window::{Fullscreen, Window, WindowId};

const FLOOR_DB: f32 = -70.0;

/// A visual plug-in, by its id: what its menu item opens.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualId(pub String);

/// A visualizer's window has to close: the plug-in's id, and why.
#[derive(Debug)]
pub struct VisualEvent {
    id: String,
    why: String,
}

impl Model {
    /// The visual plug-ins that are on, to open from the menu.
    pub fn visualizer_items(&self) -> Vec<MenuItem> {
        let plugins = popamp_plugins::installed::visuals(&self.plugins.list);
        let open =
            plugins.iter().map(|p| MenuItem::action(&p.manifest().name, "", MenuAction::Visualizer(VisualId(p.manifest().id.clone()))));
        plugins.first().map(|_| MenuItem::sep()).into_iter().chain(open).collect()
    }

    /// The visual plug-in with this id, if it is on.
    fn visual_plugin(&self, id: &str) -> Option<Arc<Plugin>> {
        popamp_plugins::installed::visuals(&self.plugins.list).into_iter().find(|p| p.manifest().id == id)
    }
}

/// The visualizer's window, when one is open; one at a time.
#[derive(Default)]
pub struct Visualizer(Option<VisualizerWindow>);

impl Visualizer {
    /// Opens visual plug-in `id` in place of the one open.
    pub fn open(&mut self, el: &ActiveEventLoop, model: &mut Model, VisualId(id): VisualId) {
        self.close();
        let Some(plugin) = model.visual_plugin(&id) else { return };
        let (shared, events) = (model.engine.shared().clone(), model.events().clone());
        match VisualizerWindow::open(el, &plugin, shared, events) {
            Ok(v) => self.0 = Some(v),
            Err(why) => model.on_plugin_stopped(&id, &why),
        }
    }

    pub fn close(&mut self) {
        if let Some(v) = self.0.take() {
            v.close();
        }
    }

    /// Whether `id` is the visualizer's window.
    pub fn owns(&self, id: WindowId) -> bool {
        self.0.as_ref().is_some_and(|v| v.window.id() == id)
    }

    /// An event of its window; the window closes when it asks to.
    pub fn event(&mut self, ev: WindowEvent) {
        if !self.0.as_ref().is_some_and(|v| v.event(ev)) {
            self.close();
        }
    }

    /// Its drawing stopped: closes the window and says why.
    pub fn stopped(&mut self, ev: VisualEvent, model: &mut Model) {
        self.close();
        model.on_plugin_stopped(&ev.id, &ev.why);
    }
}

struct VisualizerWindow {
    window: Arc<Window>,
    control: Arc<Control>,
    full: Arc<AtomicBool>,
}

impl VisualizerWindow {
    fn open(el: &ActiveEventLoop, plugin: &Arc<Plugin>, shared: Arc<Shared>, events: Events) -> Result<VisualizerWindow, String> {
        let visual = plugin.visual()?;
        let attrs = Window::default_attributes().with_title(plugin.manifest().name.clone()).with_inner_size(LogicalSize::new(960, 540));
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let control = Control::new(pixels(window.inner_size()));
        let id = plugin.manifest().id.clone();
        let full = Arc::new(AtomicBool::new(false));
        keep_screen_on_while_watched(&control, &full, shared.clone());
        let feed = Box::new(Player { visual, shared, sound: Sound::new() });
        let (for_thread, control_there) = (Arc::new(Handles::of(&window)?), control.clone());
        std::thread::Builder::new()
            .name("popamp-visualizer".into())
            .spawn(move || {
                if let Err(why) = popamp_visual::run(for_thread, feed, control_there) {
                    events.send(AppEvent::Visual(VisualEvent { id, why }));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(VisualizerWindow { window, control, full })
    }

    /// The thread is told to stop and not waited for: a stuck GPU must not stop the player.
    fn close(&self) {
        self.control.stop.store(true, Ordering::Relaxed);
    }

    /// False when the window is to be closed.
    fn event(&self, ev: WindowEvent) -> bool {
        match ev {
            WindowEvent::CloseRequested => return false,
            WindowEvent::Resized(size) => *self.control.size.lock() = pixels(size),
            WindowEvent::KeyboardInput { event, .. } => return self.key(&event),
            _ => {}
        }
        true
    }

    /// F toggles full screen; Esc leaves it, or closes the window when not in it.
    fn key(&self, event: &KeyEvent) -> bool {
        if event.state != ElementState::Pressed || event.repeat {
            return true;
        }
        let full = self.window.fullscreen().is_some();
        match event.physical_key {
            PhysicalKey::Code(KeyCode::KeyF) => self.set_full(!full),
            PhysicalKey::Code(KeyCode::Escape) if full => self.set_full(false),
            PhysicalKey::Code(KeyCode::Escape) => return false,
            _ => {}
        }
        true
    }

    fn set_full(&self, on: bool) {
        self.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
        self.full.store(on, Ordering::Relaxed);
    }
}

/// Full screen with music playing is being watched; a paused player left
/// in full screen may still let the monitor sleep.
fn keep_screen_on_while_watched(control: &Arc<Control>, full: &Arc<AtomicBool>, shared: Arc<Shared>) {
    let (control, full) = (control.clone(), full.clone());
    keep_awake::spawn(
        move || full.load(Ordering::Relaxed) && shared.state() == PlayState::Playing,
        move || control.stop.load(Ordering::Relaxed),
    );
}

/// The window for the drawing thread: its handles, taken on the UI thread.
/// winit gives out a window's handle on Windows only on the thread of the
/// event loop, while the GPU may draw on the window from any thread.
#[derive(Debug)]
struct Handles {
    /// Keeps the window, and so the handles, alive while the thread draws.
    _window: Arc<Window>,
    window: RawWindowHandle,
    display: RawDisplayHandle,
}

impl Handles {
    fn of(window: &Arc<Window>) -> Result<Handles, String> {
        let err = |e: HandleError| format!("no window to draw on: {e}");
        Ok(Handles {
            _window: window.clone(),
            window: window.window_handle().map_err(err)?.as_raw(),
            display: window.display_handle().map_err(err)?.as_raw(),
        })
    }
}

// SAFETY: the handles are plain identifiers of a window (an HWND, an X11
// window id) that `_window` keeps open; Win32, X11 and Wayland let a swap
// chain or surface be made for them on any thread.
unsafe impl Send for Handles {}
unsafe impl Sync for Handles {}

impl HasWindowHandle for Handles {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the window lives as long as `self` (see above).
        Ok(unsafe { WindowHandle::borrow_raw(self.window) })
    }
}

impl HasDisplayHandle for Handles {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: the display connection lives as long as the window.
        Ok(unsafe { DisplayHandle::borrow_raw(self.display) })
    }
}

fn pixels(size: PhysicalSize<u32>) -> (u32, u32) {
    (size.width, size.height)
}

struct Player {
    visual: Visual,
    shared: Arc<Shared>,
    sound: Sound,
}

impl Feed for Player {
    fn scene(&mut self) -> Result<Vec<u8>, String> {
        self.visual.scene()
    }

    fn data(&mut self, frame: &[u8]) -> Result<Vec<u8>, String> {
        self.visual.frame(frame)
    }

    fn sound(&mut self, wave: &mut [f32; WAVE_LEN], spectrum: &mut [f32; SPECTRUM_LEN]) {
        if self.shared.state() == PlayState::Playing {
            let played = self.shared.played_frames();
            self.shared.vis.lock().read(played, wave);
        } else {
            wave.fill(0.0);
        }
        self.sound.spectrum(wave, spectrum);
    }
}

/// Turns the last samples into levels from 0 (silence) to 1 (full scale).
struct Sound {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    scratch: Vec<Complex<f32>>,
}

impl Sound {
    fn new() -> Sound {
        let window = (0..WAVE_LEN).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / WAVE_LEN as f32).cos()).collect();
        Sound { fft: FftPlanner::new().plan_fft_forward(WAVE_LEN), window, scratch: vec![Complex::default(); WAVE_LEN] }
    }

    fn spectrum(&mut self, wave: &[f32; WAVE_LEN], out: &mut [f32; SPECTRUM_LEN]) {
        for ((c, s), w) in self.scratch.iter_mut().zip(wave).zip(&self.window) {
            *c = Complex::new(s * w, 0.0);
        }
        self.fft.process(&mut self.scratch);
        // A Hann window halves a full-scale sine's peak, which sits at a quarter of the length.
        let full_scale = WAVE_LEN as f32 / 4.0;
        for (o, c) in out.iter_mut().zip(&self.scratch) {
            let db = 20.0 * (c.norm() / full_scale + 1e-9).log10();
            *o = (1.0 - db / FLOOR_DB).clamp(0.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_scale_tone_peaks_at_its_bin_and_silence_is_zero() {
        const BIN: usize = 40;
        let mut wave = [0.0; WAVE_LEN];
        for (i, s) in wave.iter_mut().enumerate() {
            *s = (2.0 * std::f32::consts::PI * BIN as f32 * i as f32 / WAVE_LEN as f32).sin();
        }
        let mut sound = Sound::new();
        let mut levels = [0.0; SPECTRUM_LEN];
        sound.spectrum(&wave, &mut levels);
        assert!((levels[BIN] - 1.0).abs() < 0.01, "{}", levels[BIN]);
        assert!(levels[BIN + 10] < 0.2, "{}", levels[BIN + 10]);
        sound.spectrum(&[0.0; WAVE_LEN], &mut levels);
        assert!(levels.iter().all(|l| *l == 0.0));
    }
}
