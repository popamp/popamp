//! Skins before Popamp 1.4.0: the classic layout gives the windows a skin
//! leaves out, `[shapes]` shapes its windows and a window may be only a bar
//! view beside a classic window. A stopgap until the published skins are
//! redrawn in the new format; `load_onto` calls it in one line.

use super::*;

pub(super) fn build(mut b: Builder, file: &SkinFile) -> Result<Skin, String> {
    b.skin = std::mem::replace(&mut b.skin, Skin::bare()).with_layout(crate::Regions::default());
    b.shapes(&file.shapes)?;
    b.rest(file, window)
}

/// A window of the file in place of the classic one, or a bar view added
/// to the classic one.
fn window(b: &mut Builder, w: &WindowFile) -> Result<(), String> {
    if w.normal.is_some() {
        b.skin.layout.windows.retain(|old| old.key != w.key.0);
        return b.window(w);
    }
    let name = w.key.0.name();
    let bar = w.bar.as_ref().map(|bar| b.bar(w, bar)).transpose()?;
    let described = w.placement.is_some() || w.empty_press.is_some() || w.wheel_volume.is_some() || w.wheel_scrolls_list.is_some();
    if bar.is_none() || described || w.shade.is_some() {
        return Err(format!("{name}: a window needs `normal`; without it only `bar` can be given, beside the classic layout"));
    }
    let classic = b.skin.layout.windows.iter_mut().find(|old| old.key == w.key.0);
    classic.ok_or(format!("{name}: there is no classic window to add a bar to"))?.bar = bar;
    Ok(())
}

impl Builder<'_> {
    fn shapes(&mut self, shapes: &HashMap<String, Spanned<PaintFile>>) -> Result<(), String> {
        for (name, file) in shapes {
            let fail = |msg: &str| at(self.text, Some(file.span()), msg);
            let (key, shade) = match name.strip_suffix("_shade") {
                Some(k) => (k, true),
                None => (name.as_str(), false),
            };
            let key = WindowKey::all().into_iter().find(|w| w.name() == key);
            let window = key.and_then(|k| self.skin.layout.windows.iter().position(|w| w.key == k));
            let Some(window) = window else {
                return Err(fail(&format!(
                    "unknown window `{name}`; it can be main, eq, playlist, library, plugin, or one of the first three with _shade"
                )));
            };
            let paint = self.paint(Some(file)).map_err(|e| at(self.text, e.span, &e.msg))?.map(Shape::Picture);
            let w = &mut self.skin.layout.windows[window];
            match (shade, &mut w.shade) {
                (false, _) => w.normal.shape = paint,
                (true, Some(mode)) => mode.shape = paint,
                (true, None) => return Err(fail(&format!("window `{}` has no shade mode", key.map(Named::name).unwrap_or_default()))),
            }
        }
        Ok(())
    }
}
