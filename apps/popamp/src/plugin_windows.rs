//! Plug-in windows, in a build with plug-ins: a panel plug-in's panel,
//! or a visualizer's scene, in the skin's frame for plug-in windows. The player's windows ask this
//! module about them; a build without plug-ins has `plugin_windows_off.rs`
//! in its place, which has none.

mod panel;

use crate::bind;
use crate::canvas::Canvas;
use crate::font::Fonts;
use crate::model::Model;
use crate::skinwin::{run, SkinWin};
use crate::ui::{Input, Out};
use popamp_skin::layout::{Kind, View, WindowDef};
use popamp_skin::sprites::Rect;
use std::cell::RefCell;
use std::sync::Arc;

/// How many plug-in windows can be open at once.
pub const WINDOWS: usize = 8;

/// The main menu's item for the window of the panel plug-in with this id:
/// it opens the window or closes it.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginMenu(String);

/// A plug-in's window: what it shows in the skin's frame for plug-in windows.
pub struct PluginWindow {
    pub id: String,
    /// Its name, in the frame's `window-title`.
    pub title: String,
    pub shows: Shows,
    pub pos: (i32, i32),
    /// The frame's size, in skin pixels.
    pub size: (i32, i32),
}

/// What a plug-in window shows in the frame's content.
pub enum Shows {
    /// A panel plug-in's panel.
    Panel {
        panel: Arc<popamp_skin::panel::Panel>,
        /// How far its lines are scrolled; drawing follows the lit line.
        view: RefCell<panel::View>,
        /// The window of a panel without the skin's frame: the panel whole.
        bare: Option<Box<WindowDef>>,
    },
    /// A visual plug-in's scene, which the GPU draws in the content.
    /// Only a build with visualizers opens one.
    #[cfg_attr(not(feature = "visualizers"), allow(dead_code))]
    Scene,
}

impl PluginWindow {
    /// Its panel and how far its lines are scrolled, if it shows a panel.
    pub fn panel(&self) -> Option<(&Arc<popamp_skin::panel::Panel>, &RefCell<panel::View>)> {
        match &self.shows {
            Shows::Panel { panel, view, .. } => Some((panel, view)),
            Shows::Scene => None,
        }
    }
}

/// A visualizer's content when its window first opens, in skin pixels.
#[cfg_attr(not(feature = "visualizers"), allow(dead_code))]
const SCENE: (i32, i32) = (400, 225);

/// A panel plug-in that is on, with its panel.
struct PanelOf {
    id: String,
    title: String,
    panel: Arc<popamp_skin::panel::Panel>,
    /// Whether the skin frames its window.
    frame: bool,
}

impl PanelOf {
    /// Its window when the skin does not frame it.
    fn bare(&self) -> Option<WindowDef> {
        (!self.frame).then(|| WindowDef::bare(self.panel.size, self.panel.resize_step))
    }
}

/// The key under which the player keeps a plug-in window's place and
/// size, `x,y,width,height`, and whether it is open.
const WINDOW: &str = "window";
const WINDOW_OPEN: &str = "window-open";

/// The frame's size around a panel of `size`: the frame at its smallest,
/// less its content, plus the panel, in the frame's steps.
pub fn frame_size(def: &popamp_skin::layout::WindowDef, size: (i32, i32)) -> (i32, i32) {
    use popamp_skin::layout::{Dim, Kind};
    let least = |d: Dim| match d {
        Dim::Fixed(n) | Dim::Free { min: n, .. } => n,
    };
    let (w0, h0) = (least(def.normal.width), least(def.normal.height));
    let content = def.normal.elements.iter().find(|e| matches!(e.kind, Kind::Content)).map(|e| e.at.resolve(w0, h0));
    let (cw, ch) = content.map_or((w0, h0), |r| (r.w, r.h));
    let fit = |d: Dim, want: i32| match d {
        Dim::Fixed(n) => n,
        // The step up that holds the panel whole.
        Dim::Free { min, step } => min + ((want - min).max(0) + step.max(1) - 1) / step.max(1) * step.max(1),
    };
    (fit(def.normal.width, size.0 + w0 - cw), fit(def.normal.height, size.1 + h0 - ch))
}

impl Model {
    /// The panel plug-ins that are on and have a panel.
    fn panels(&self) -> Vec<PanelOf> {
        popamp_plugins::installed::panels(&self.plugins.list)
            .iter()
            .filter_map(|p| {
                let (m, panel) = (p.manifest(), p.panel()?.clone());
                let spec = m.panel.as_ref()?;
                Some(PanelOf { id: m.id.clone(), title: spec.title.clone(), panel, frame: spec.frame })
            })
            .collect()
    }

    /// An item for each panel, ticked while its window is open.
    pub fn plugin_window_items(&self) -> Vec<crate::menu::MenuItem> {
        use crate::menu::{MenuAction, MenuItem};
        let panels = self.panels();
        let open = |id: &str| self.plugin_window_of(id).is_some();
        let items =
            panels.iter().map(|p| MenuItem::action(&p.title, "", MenuAction::Plugin(PluginMenu(p.id.clone()))).checked(open(&p.id)));
        panels.first().map(|_| MenuItem::sep()).into_iter().chain(items).collect()
    }

    /// The number of the window of plug-in `id`, if it is open.
    pub fn plugin_window_of(&self, id: &str) -> Option<usize> {
        self.plugins.windows.iter().position(|w| w.as_ref().is_some_and(|w| w.id == id))
    }

    /// Opens the window of panel plug-in `id`, or closes it.
    pub fn toggle_plugin_window(&mut self, id: &str) {
        match self.plugin_window_of(id) {
            Some(n) => self.close_plugin_window(n),
            None => {
                self.open_plugin_window(id);
                self.ui.push(crate::model::UiReq::Layout);
            }
        }
    }

    /// Opens the window of panel plug-in `id` where it was last, or beside
    /// the main window at the size of its panel.
    fn open_plugin_window(&mut self, id: &str) {
        let Some(p) = self.panels().into_iter().find(|p| p.id == id) else { return };
        let (content, resizes, bare) = (p.panel.size, p.panel.resize_step.is_some(), p.bare());
        let shows = Shows::Panel { panel: p.panel, view: RefCell::default(), bare: bare.map(Box::new) };
        if self.put_window(id, p.title, shows, content, resizes) {
            self.config.set_plugin_player_value(id, WINDOW_OPEN, "1");
        }
    }

    /// Opens the window of visual plug-in `id`, named `title`, in place of
    /// the visualizer open: one at a time.
    #[cfg_attr(not(feature = "visualizers"), allow(dead_code))]
    pub(crate) fn open_scene_window(&mut self, id: &str, title: &str) {
        match self.scene_window() {
            Some((_, open)) if open == id => return,
            Some((n, _)) => self.close_plugin_window(n),
            None => {}
        }
        self.put_window(id, title.to_string(), Shows::Scene, SCENE, true);
        self.ui.push(crate::model::UiReq::Layout);
    }

    /// The number of the visualizer's window and its plug-in, while it is open.
    pub fn scene_window(&self) -> Option<(usize, &str)> {
        let scene = |w: &PluginWindow| matches!(w.shows, Shows::Scene);
        self.plugins.windows.iter().enumerate().find_map(|(n, w)| w.as_ref().filter(|w| scene(w)).map(|w| (n, w.id.as_str())))
    }

    /// Puts a plug-in window in a free place where it was last, or beside
    /// the main window with `content` in its frame; false when all are taken.
    fn put_window(&mut self, id: &str, title: String, shows: Shows, content: (i32, i32), resizes: bool) -> bool {
        let bare = match &shows {
            Shows::Panel { bare, .. } => bare.as_deref(),
            Shows::Scene => None,
        };
        let Some(def) = bare.or_else(|| self.window_def(popamp_skin::layout::WindowKey::Plugin)) else { return false };
        let fitted = frame_size(def, content);
        let Some(n) = (0..WINDOWS).find(|&n| self.plugins.windows.get(n).is_none_or(Option::is_none)) else {
            log::warn!("no room for the window of plug-in {id}: {} are open", WINDOWS);
            return false;
        };
        // A new one opens against the main window's right edge, in screen pixels.
        let (wx, wy) = (self.settings().wx, self.settings().wy);
        let main_slot = crate::win_slot::WinSlot::Main;
        let main = bind::scale(self, main_slot).px(bind::window_size(self, main_slot).0);
        let stored = self.config.plugins().player_value(id, WINDOW).and_then(parse_window);
        let (pos, size) = stored.unwrap_or(((wx + main, wy), fitted));
        // A panel that does not resize keeps its own size.
        let size = if resizes { size } else { fitted };
        if self.plugins.windows.len() <= n {
            self.plugins.windows.resize_with(n + 1, || None);
        }
        self.plugins.windows[n] = Some(PluginWindow { id: id.to_string(), title, shows, pos, size });
        true
    }

    /// Closes plug-in window `n`, keeping where it was.
    pub fn close_plugin_window(&mut self, n: usize) {
        if let Some(w) = self.plugins.windows.get_mut(n).and_then(Option::take) {
            self.keep_plugin_window(&w);
            self.config.set_plugin_player_value(&w.id, WINDOW_OPEN, "0");
            self.ui.push(crate::model::UiReq::Layout);
        }
    }

    /// Stores where window `w` is and its size.
    fn keep_plugin_window(&mut self, w: &PluginWindow) {
        let (x, y, cx, cy) = (w.pos.0, w.pos.1, w.size.0, w.size.1);
        self.config.set_plugin_player_value(&w.id, WINDOW, &format!("{x},{y},{cx},{cy}"));
    }

    /// After the plug-ins loaded: the windows of panels and visualizers
    /// gone close, the others take their new panel, and those open when
    /// the player last ran open again.
    pub(crate) fn reopen_plugin_windows(&mut self) {
        let panels = self.panels();
        let visuals = popamp_plugins::installed::visuals(&self.plugins.list);
        for n in 0..self.plugins.windows.len() {
            let Some(w) = self.plugins.windows[n].as_mut() else { continue };
            let kept = match (&mut w.shows, panels.iter().find(|p| p.id == w.id)) {
                (Shows::Panel { panel, bare, .. }, Some(p)) => {
                    (w.title, *panel, *bare) = (p.title.clone(), p.panel.clone(), p.bare().map(Box::new));
                    true
                }
                (Shows::Scene, _) => visuals.iter().any(|v| v.manifest().id == w.id),
                (Shows::Panel { .. }, None) => false,
            };
            if !kept {
                self.plugins.windows[n] = None;
            }
        }
        let config = self.config.plugins();
        for PanelOf { id, .. } in panels {
            if config.player_value(&id, WINDOW_OPEN) == Some("1") && self.plugin_window_of(&id).is_none() {
                self.open_plugin_window(&id);
            }
        }
        self.ui.push(crate::model::UiReq::Layout);
    }

    /// How plug-in window `n` is drawn when the skin does not frame it.
    pub fn plugin_window_def(&self, n: usize) -> Option<&WindowDef> {
        match &self.plugin_window(n)?.shows {
            Shows::Panel { bare, .. } => bare.as_deref(),
            Shows::Scene => None,
        }
    }

    /// Plug-in window `n`, if it is open.
    pub fn plugin_window(&self, n: usize) -> Option<&PluginWindow> {
        self.plugins.windows.get(n)?.as_ref()
    }

    /// Moves plug-in window `n` to `pos`.
    pub fn set_plugin_window_pos(&mut self, n: usize, pos: (i32, i32)) {
        let Some(w) = self.plugins.windows.get_mut(n).and_then(Option::as_mut) else { return };
        w.pos = pos;
        let (x, y, cx, cy) = (w.pos.0, w.pos.1, w.size.0, w.size.1);
        let id = w.id.clone();
        self.config.set_plugin_player_value(&id, WINDOW, &format!("{x},{y},{cx},{cy}"));
    }

    /// Resizes plug-in window `n` to `size`, if its panel resizes (a
    /// scene always does); true when it changed.
    pub fn set_plugin_window_size(&mut self, n: usize, size: (i32, i32)) -> bool {
        let Some(w) = self.plugins.windows.get_mut(n).and_then(Option::as_mut) else { return false };
        let resizes = w.panel().is_none_or(|(panel, _)| panel.resize_step.is_some());
        if !resizes || w.size == size {
            return false;
        }
        w.size = size;
        let pos = w.pos;
        self.set_plugin_window_pos(n, pos);
        true
    }

    /// Holds plug-in window `n` to the size and place the screen allows,
    /// whether its panel resizes or not: a panel larger than that scrolls.
    pub fn hold_plugin_window(&mut self, n: usize, to: crate::screen_fit::Placed) {
        let Some(w) = self.plugins.windows.get_mut(n).and_then(Option::as_mut) else { return };
        w.size = to.size;
        self.set_plugin_window_pos(n, to.pos);
    }

    /// Runs a plug-in window's menu item.
    pub fn plugin_menu(&mut self, item: PluginMenu) {
        self.toggle_plugin_window(&item.0);
    }

    /// The name of plug-in window `n`, while it is open.
    pub fn plugin_window_title(&self, n: usize) -> Option<String> {
        self.plugin_window(n).map(|w| w.title.clone())
    }

    /// Where plug-in window `n` is, while it is open.
    pub fn plugin_window_pos(&self, n: usize) -> Option<(i32, i32)> {
        self.plugin_window(n).map(|w| w.pos)
    }

    /// The frame's size of plug-in window `n`, while it is open.
    pub fn plugin_window_size(&self, n: usize) -> Option<(i32, i32)> {
        self.plugin_window(n).map(|w| w.size)
    }
}

/// `x,y,width,height` as the player keeps it.
fn parse_window(text: &str) -> Option<((i32, i32), (i32, i32))> {
    let n: Vec<i32> = text.split(',').map(|v| v.trim().parse().ok()).collect::<Option<_>>()?;
    match n[..] {
        [x, y, w, h] if w > 0 && h > 0 => Some(((x, y), (w, h))),
        _ => None,
    }
}

/// A plug-in window's content: its panel.
impl SkinWin {
    fn plugin_window<'a>(&self, model: &'a Model) -> Option<&'a PluginWindow> {
        model.plugin_window(self.key.plugin_index()?)
    }

    /// The window's plug-in, its panel and how far its lines are scrolled,
    /// when it shows a panel.
    #[allow(clippy::type_complexity)]
    fn panel_window<'a>(&self, model: &'a Model) -> Option<(&'a str, &'a Arc<popamp_skin::panel::Panel>, &'a RefCell<panel::View>)> {
        let w = self.plugin_window(model)?;
        w.panel().map(|(panel, view)| (w.id.as_str(), panel, view))
    }

    /// Where the panel or the scene is: the window's `content`, in skin
    /// pixels; none in a view without it (shaded).
    pub(crate) fn content_rect(&self, model: &Model) -> Option<Rect> {
        let c = self.current(model)?;
        c.mode.elements.iter().find(|e| matches!(e.kind, Kind::Content)).map(|e| e.at.resolve(c.w, c.h))
    }

    pub(crate) fn draw_content(&self, model: &Model, fonts: &mut Fonts, b: &mut Canvas, r: Rect) {
        use panel::{show, Look, Shown};
        let Some((id, panel, view)) = self.panel_window(model) else { return };
        let player_text = |t| bind::text(model, t);
        let shown = Shown {
            panel,
            words: model.plugins.words.get(id),
            player_text: &player_text,
            position_ms: model.engine.position_ms(),
            playing: model.playing_entry().map(|e| e.location.as_str()),
            cover: &model.now_cover,
            busy: model.plugins.busy_for(id),
        };
        let look =
            Look { colors: &model.skin_of(popamp_skin::layout::WindowKey::Plugin).pl, px: model.settings().pe_fontsize.max(1) as u32 };
        show(b, &mut fonts.list, r, &shown, &mut view.borrow_mut(), look);
    }

    pub(crate) fn content_down(&mut self, model: &mut Model, r: Rect, ev: &Input, pressed: (View, usize)) -> Out {
        use panel::{press, Press};
        // A double click on a scene shows it on the whole screen.
        if self.plugin_window(model).is_some_and(|w| matches!(w.shows, Shows::Scene)) {
            if ev.double {
                model.ui.push(crate::model::UiReq::SceneFullScreen);
            }
            return Out::None;
        }
        let Some((_, panel, view)) = self.panel_window(model) else { return Out::None };
        let mut view = view.borrow_mut();
        let at = panel::laid(panel, &view, r);
        match press(panel, &mut view, at, ev.x, ev.y) {
            Press::Nothing => Out::None,
            Press::Move => Out::BeginMove,
            Press::Resize => Out::BeginResize,
            Press::Held => {
                self.pressed = Some(pressed);
                Out::Capture
            }
        }
    }

    /// The button let go runs its command: the player's, or the plug-in's.
    pub(crate) fn content_up(&mut self, model: &mut Model, r: Rect, ev: &Input) {
        use popamp_skin::panel::Bound;
        let Some((id, shown, view)) = self.panel_window(model) else { return };
        let mut view = view.borrow_mut();
        let at = panel::laid(shown, &view, r);
        let click = panel::release(shown, &mut view, at, ev.x, ev.y);
        drop(view);
        let id = id.to_string();
        match click {
            Some(Bound::Player(c)) => run(self.key, model, c),
            Some(Bound::Plugin(command)) => model.plugin_command(&id, &command),
            None => {}
        }
    }

    /// Lines under the wheel scroll, else a panel larger than the window;
    /// false when nothing there scrolls.
    pub(crate) fn content_wheel(&mut self, model: &Model, at: (i32, i32), steps: i32, across: bool) -> bool {
        let (Some((_, shown, view)), Some(r)) = (self.panel_window(model), self.content_rect(model)) else { return false };
        let mut view = view.borrow_mut();
        let all = panel::laid(shown, &view, r);
        panel::wheel(shown, &mut view, all, at, steps, across) || panel::scroll(shown, &mut view, r, steps)
    }

    /// The mouse moved to `x` holding a lines element's bar across.
    pub(crate) fn content_move(&mut self, model: &Model, x: i32) -> bool {
        let Some((_, shown, view)) = self.panel_window(model) else { return false };
        panel::slide(shown, &mut view.borrow_mut(), x)
    }
}

#[cfg(test)]
mod tests {
    use crate::win_slot::WinSlot;
    use popamp_skin::layout::WindowKey;

    #[test]
    fn a_classic_skin_s_plugin_window_is_drawn_in_the_built_in_skin() {
        let mut m = crate::model::Model::for_tests();
        m.skin = popamp_skin::Skin::from_files("classic".into(), &Default::default());
        let frame = m.skin_of(WindowKey::Plugin);
        let (w, h) = crate::bind::window_size(&m, WinSlot::plugin(0));
        let mut b = popamp_skin::Bitmap::new(w, h, 0);
        let mut win = crate::skinwin::SkinWin::new(WinSlot::plugin(0));
        win.title = Some("Lyrics".into());
        let mut fonts = crate::font::Fonts::for_skin(frame);
        win.draw(&m, &mut fonts, &mut crate::canvas::Canvas::new(&mut b, crate::scale::Scale::ONE), true);
        if let Ok(path) = std::env::var("POPAMP_DUMP") {
            b.save_png(std::path::Path::new(&path)).unwrap();
        }
        let ink = |y: i32| (0..w).filter(|&x| b.px[(y * w + x) as usize] & 0xffffff == 0xe6eaf2).count();
        assert!((4..10).map(ink).sum::<usize>() > 10, "the name in the built-in skin's letters");
    }

    #[test]
    fn a_plugin_window_comes_up_with_the_others() {
        let panel = WinSlot::plugin(0);
        let with_a_panel = |k: WinSlot| !k.comes_and_goes() || k == panel;
        let order = [WinSlot::Main, WinSlot::Eq, WinSlot::Library, panel, WinSlot::Playlist];
        assert_eq!(crate::app::raise_order(WinSlot::Playlist, with_a_panel), order);
    }
}
