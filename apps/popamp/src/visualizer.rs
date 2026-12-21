//! The window of a visualizer plug-in, in a build with the `visualizers`
//! feature: a plug-in window in the skin's frame, whose scene a thread of
//! its own draws on the GPU (see `popamp_visual`). A build without them
//! has `visualizer_off.rs` in its place, which opens nothing.

mod keep_awake;

use crate::menu::{MenuAction, MenuItem};
use crate::model::{AppEvent, Events, Model};
use crate::scale::Scale;
use crate::win_slot::WinSlot;
use popamp_audio::heard::HeardClock;
use popamp_audio::{PlayState, Shared};
use popamp_plugins::host::{Plugin, Visual};
use popamp_skin::sprites::Rect;
use popamp_skin::Bitmap;
use popamp_visual::{Control, Feed, Framed, SPECTRUM_LEN, WAVE_LEN};
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowHandle,
};
use winit::window::{Fullscreen, Window, WindowId};

const FLOOR_DB: f32 = -70.0;
/// Two clicks closer than this are a double click, in full screen.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// A visual plug-in, by its id: what its menu item opens.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualId(pub String);

/// A visualizer's drawing stopped: the plug-in's id, and why.
#[derive(Debug)]
pub struct VisualEvent {
    id: String,
    why: String,
}

impl Model {
    /// The visual plug-ins that are on, to open from the menu; the one
    /// open is ticked.
    pub fn visualizer_items(&self) -> Vec<MenuItem> {
        let plugins = popamp_plugins::installed::visuals(&self.plugins.list);
        let open = self.scene_window().map(|(_, id)| id);
        let items = plugins.iter().map(|p| {
            let m = p.manifest();
            MenuItem::action(&m.name, "", MenuAction::Visualizer(VisualId(m.id.clone()))).checked(open == Some(m.id.as_str()))
        });
        plugins.first().map(|_| MenuItem::sep()).into_iter().chain(items).collect()
    }

    /// Opens visual plug-in `id` in its window, in place of the one open.
    pub fn open_visualizer(&mut self, VisualId(id): VisualId) {
        let Some(name) = self.visual_plugin(&id).map(|p| p.manifest().name.clone()) else { return };
        self.open_scene_window(&id, &name);
    }

    /// The visual plug-in with this id, if it is on.
    fn visual_plugin(&self, id: &str) -> Option<Arc<Plugin>> {
        popamp_plugins::installed::visuals(&self.plugins.list).into_iter().find(|p| p.manifest().id == id)
    }
}

/// What the visualizer's window does with an event.
#[derive(Debug, PartialEq)]
pub enum Took {
    /// Done with: the player's window code does not see it.
    Used,
    /// The player's window code goes on with it.
    Pass,
    /// The window is to close.
    Close,
}

/// The drawing in the visualizer's window, while one is open.
#[derive(Default)]
pub struct Visualizer(Option<Drawing>);

impl Visualizer {
    /// Draws in the window the player made for the model's visualizer, and
    /// stops when that window goes or another takes its place.
    pub fn follow(&mut self, model: &mut Model, window_of: impl Fn(WinSlot) -> Option<Arc<Window>>) {
        let wanted = model.scene_window().map(|(n, id)| (WinSlot::plugin(n), id.to_string()));
        let target = wanted.and_then(|(k, id)| window_of(k).map(|w| (k, id, w)));
        let same = |d: &Drawing, (k, id, w): &(WinSlot, String, Arc<Window>)| d.slot == *k && d.id == *id && d.window.id() == w.id();
        if let (Some(d), Some(t)) = (&mut self.0, &target) {
            if same(d, t) {
                d.keep_up(model);
                return;
            }
        }
        self.close();
        let Some((slot, id, window)) = target else { return };
        let Some(plugin) = model.visual_plugin(&id) else { return };
        let (shared, events) = (model.engine.shared().clone(), model.events().clone());
        match Drawing::start(slot, window, &plugin, shared, events) {
            Ok(d) => self.0 = Some(d),
            Err(why) => {
                model.on_plugin_stopped(&id, &why);
                slot.plugin_index().into_iter().for_each(|n| model.close_plugin_window(n));
            }
        }
    }

    fn close(&mut self) {
        if let Some(d) = self.0.take() {
            d.stop();
        }
    }

    /// Whether `id` is the visualizer's window.
    pub fn owns(&self, id: WindowId) -> bool {
        self.0.as_ref().is_some_and(|d| d.window.id() == id)
    }

    /// The visualizer's window, while one draws.
    pub fn slot(&self) -> Option<WinSlot> {
        self.0.as_ref().map(|d| d.slot)
    }

    /// Whether its scene has the whole screen.
    pub fn full(&self) -> bool {
        self.0.as_ref().is_some_and(Drawing::is_full)
    }

    /// The scene to the whole screen, or back into its frame.
    pub fn toggle_full(&mut self) {
        if let Some(d) = &mut self.0 {
            d.set_full(!d.is_full());
        }
    }

    /// An event of its window.
    pub fn event(&mut self, ev: &WindowEvent) -> Took {
        self.0.as_mut().map_or(Took::Pass, |d| d.event(ev))
    }

    /// Hands window `k`'s frame to the drawing, if `k` is the visualizer's:
    /// `frame` as the player drew it, shown at `scale` on `screen` pixels,
    /// for a window `logical` skin pixels big with the scene at `content`.
    /// False for another window, which the player shows itself.
    pub fn present(
        &self,
        k: WinSlot,
        frame: &Bitmap,
        scale: Scale,
        screen: (u32, u32),
        logical: (i32, i32),
        content: Option<Rect>,
    ) -> bool {
        let Some(d) = self.0.as_ref().filter(|d| d.slot == k) else { return false };
        if d.is_full() {
            return true;
        }
        let (w, h) = (screen.0 as usize, screen.1 as usize);
        let mut px = vec![0; w * h];
        scale.present(frame, &mut px, w, h);
        match Framed::new(screen, px, content.and_then(|r| on_screen(r, logical, screen))) {
            Ok(f) => *d.control.frame.lock() = Some(Arc::new(f)),
            Err(e) => log::debug!("visualizer frame: {e}"),
        }
        true
    }

    /// Its drawing stopped: closes the window and says why.
    pub fn stopped(&mut self, ev: VisualEvent, model: &mut Model) {
        self.close();
        model.on_plugin_stopped(&ev.id, &ev.why);
        if let Some((n, _)) = model.scene_window().filter(|(_, id)| *id == ev.id) {
            model.close_plugin_window(n);
        }
    }
}

/// The scene's rectangle `r`, in skin pixels of a window `logical` big,
/// on its `screen` pixels; none when nothing of it is left.
fn on_screen(r: Rect, logical: (i32, i32), screen: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let along = |n: i32, of: i32, to: u32| (i64::from(n.clamp(0, of)) * i64::from(to) / i64::from(of.max(1))) as u32;
    let (x0, x1) = (along(r.x, logical.0, screen.0), along(r.x + r.w, logical.0, screen.0));
    let (y0, y1) = (along(r.y, logical.1, screen.1), along(r.y + r.h, logical.1, screen.1));
    (x1 > x0 && y1 > y0).then(|| (x0, y0, x1 - x0, y1 - y0))
}

/// A visualizer drawing on its window.
struct Drawing {
    slot: WinSlot,
    /// The visual plug-in's id.
    id: String,
    /// The plug-in as loaded when its scene was asked for.
    plugin: Arc<Plugin>,
    window: Arc<Window>,
    control: Arc<Control>,
    full: Arc<AtomicBool>,
    /// The last click in full screen, to tell a double click.
    clicked: Option<Instant>,
}

impl Drawing {
    fn start(slot: WinSlot, window: Arc<Window>, plugin: &Arc<Plugin>, shared: Arc<Shared>, events: Events) -> Result<Drawing, String> {
        let feed = Player::of(plugin, shared.clone())?;
        let control = Control::new(pixels(window.inner_size()));
        let id = plugin.manifest().id.clone();
        let full = Arc::new(AtomicBool::new(false));
        keep_screen_on_while_watched(&control, &full, shared);
        let (for_thread, control_there, id_there) = (Arc::new(Handles::of(&window)?), control.clone(), id.clone());
        std::thread::Builder::new()
            .name("popamp-visualizer".into())
            .spawn(move || {
                if let Err(why) = popamp_visual::run(for_thread, feed, control_there) {
                    events.send(AppEvent::Visual(VisualEvent { id: id_there, why }));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Drawing { slot, id, window, plugin: plugin.clone(), control, full, clicked: None })
    }

    /// The plug-in loaded again, as it is when its settings are saved:
    /// its scene is asked for anew and drawn in the same window.
    fn keep_up(&mut self, model: &Model) {
        let Some(plugin) = model.visual_plugin(&self.id).filter(|p| !Arc::ptr_eq(p, &self.plugin)) else { return };
        match Player::of(&plugin, model.engine.shared().clone()) {
            Ok(feed) => self.control.replace(feed),
            Err(why) => log::warn!("visualizer {}: {why}", self.id),
        }
        self.plugin = plugin;
    }

    /// The thread is told to stop and not waited for: a stuck GPU must not stop the player.
    fn stop(&self) {
        self.control.stop.store(true, Ordering::Relaxed);
    }

    fn is_full(&self) -> bool {
        self.full.load(Ordering::Relaxed)
    }

    /// F toggles full screen; Esc leaves it, or closes the window when not
    /// in it. In full screen the scene is the window's all: a double
    /// click leaves it, and the player's window code sees nothing.
    fn event(&mut self, ev: &WindowEvent) -> Took {
        let full = self.is_full();
        match ev {
            WindowEvent::CloseRequested => return Took::Close,
            WindowEvent::Resized(size) => *self.control.size.lock() = pixels(*size),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed && !event.repeat => {
                if let Some(took) = self.key(event.physical_key, full) {
                    return took;
                }
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } if full => self.click(),
            _ => {}
        }
        if full {
            Took::Used
        } else {
            Took::Pass
        }
    }

    /// F and Esc; none for the other keys.
    fn key(&mut self, key: PhysicalKey, full: bool) -> Option<Took> {
        match key {
            PhysicalKey::Code(KeyCode::KeyF) => self.set_full(!full),
            PhysicalKey::Code(KeyCode::Escape) if full => self.set_full(false),
            PhysicalKey::Code(KeyCode::Escape) => return Some(Took::Close),
            _ => return None,
        }
        Some(Took::Used)
    }

    /// A click in full screen: the second of a double click leaves it.
    fn click(&mut self) {
        match self.clicked.take().filter(|at| at.elapsed() < DOUBLE_CLICK) {
            Some(_) => self.set_full(false),
            None => self.clicked = Some(Instant::now()),
        }
    }

    /// In full screen the scene fills the window, without the frame; out
    /// of it the frame comes back with the player's next drawing.
    fn set_full(&mut self, on: bool) {
        // A skin's window is made of a fixed size, which a window manager
        // will not stretch to the screen. Under X11 winit keeps the first
        // size as the least and greatest one, even once it resizes.
        if on {
            self.window.set_min_inner_size(None::<PhysicalSize<u32>>);
            self.window.set_max_inner_size(None::<PhysicalSize<u32>>);
            self.window.set_resizable(true);
        }
        self.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
        if !on {
            self.window.set_resizable(false);
        }
        self.full.store(on, Ordering::Relaxed);
        self.clicked = None;
        if on {
            *self.control.frame.lock() = None;
        }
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
    heard: HeardClock,
}

impl Player {
    fn of(plugin: &Arc<Plugin>, shared: Arc<Shared>) -> Result<Box<Player>, String> {
        Ok(Box::new(Player { visual: plugin.visual()?, shared, sound: Sound::new(), heard: HeardClock::new() }))
    }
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
            let played = self.heard.at(self.shared.played_frames(), self.shared.sample_rate(), Instant::now());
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
    fn the_scene_s_rectangle_lands_on_the_screen_s_pixels() {
        let r = Rect { x: 10, y: 20, w: 100, h: 50 };
        assert_eq!(on_screen(r, (200, 100), (400, 200)), Some((20, 40, 200, 100)), "twice the skin's size");
        assert_eq!(on_screen(r, (200, 100), (200, 100)), Some((10, 20, 100, 50)), "pixel for pixel");
        assert_eq!(on_screen(Rect { x: 150, y: 0, w: 100, h: 50 }, (200, 100), (200, 100)), Some((150, 0, 50, 50)), "cut at the edge");
        assert_eq!(on_screen(Rect { x: 0, y: 0, w: 0, h: 50 }, (200, 100), (200, 100)), None, "nothing left");
    }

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
