//! The media library for skins that do not describe one: the playlist
//! editor's frame, which every classic skin has. A stopgap until skins
//! describe their own library window; the classic layout adds it with one
//! line in [`super::layout`].

use super::*;

/// The media library in the playlist editor's frame, which every classic
/// skin has: its top without the title picture, its sides, and its bottom
/// without the ADD, REM, SEL and MISC buttons. The small display shows
/// the library's state, the transport buttons work as in the playlist,
/// and the LIST button opens the library's menu.
pub(super) fn window() -> WindowDef {
    let bottom_left = Rect { w: 12, ..p::BOTTOM_LEFT };
    let mut v = vec![
        piece(Pos::start(0), Pos::start(0), pair_look(p::TOP_LEFT), 25, 20),
        Element::new(
            span(Pos::start(25), Pos::start(0), Pos::end(-25), Pos::start(20)),
            Kind::Image { look: pair_look(p::TOP_TILE), fill: Fill::Tile, lit: None },
        ),
        piece(Pos::end(-25), Pos::start(0), pair_look(p::TOP_RIGHT), 25, 20),
        Element::new(span(Pos::center(-33), Pos::start(7), Pos::center(32), Pos::start(13)), Kind::Text(Text::LibraryTitle)),
        tiles(span(Pos::start(0), Pos::start(20), Pos::start(12), Pos::end(-38)), p::LEFT_TILE),
        tiles(span(Pos::end(-20), Pos::start(20), Pos::end(0), Pos::end(-38)), p::RIGHT_TILE),
        tiles(span(Pos::start(12), Pos::end(-38), Pos::end(-150), Pos::end(0)), p::BOTTOM_TILE),
        piece(Pos::start(0), Pos::end(-38), Look::plain(paint(Sheet::PlEdit, bottom_left)), 12, 38),
        piece(Pos::end(-150), Pos::end(-38), Look::plain(paint(Sheet::PlEdit, p::BOTTOM_RIGHT)), 150, 38),
        Element::new(
            span(Pos::start(0), Pos::start(0), Pos::end(0), Pos::start(20)),
            Kind::Drag { double: Some(Command::ToggleLibraryMaximize) },
        )
        .cursor(C::PTBar),
        button(
            span(Pos::end(-11), Pos::start(3), Pos::end(-2), Pos::start(12)),
            pl_overlay(p::CLOSE_PRESSED),
            Action::click(Command::ToggleLibraryWindow),
        )
        .cursor(C::PClose),
        button(
            span(Pos::end(-20), Pos::start(3), Pos::end(-11), Pos::start(12)),
            pl_overlay(p::SHADE_PRESSED),
            Action::click(Command::ToggleLibraryMaximize),
        )
        .cursor(C::PWinBut)
        .tip("Maximize"),
        // Over the right side's groove: each list has a bar of its own.
        Element::new(
            span(Pos::start(12), Pos::start(20), Pos::end(-7), Pos::end(-38)),
            Kind::Library {
                thumb: Look::button(paint(Sheet::PlEdit, p::SCROLL_THUMB.normal), paint(Sheet::PlEdit, p::SCROLL_THUMB.pressed)),
            },
        )
        .menu(MenuRef::Library),
        Element::new(span(Pos::end(-143), Pos::end(-28), Pos::end(-58), Pos::end(-22)), Kind::Text(Text::LibraryStatus)),
        Element::new(span(Pos::end(-82), Pos::end(-14), Pos::end(-52), Pos::end(-8)), Kind::Text(Text::PlaylistClock))
            .show(Cond::Unless(Flag::Stopped)),
        hot_spot(span(Pos::end(-44), Pos::end(-30), Pos::end(-22), Pos::end(-12)), Action::MenuOnRelease(MenuRef::Library)),
        Element::new(span(Pos::end(-20), Pos::end(-20), Pos::end(0), Pos::end(0)), Kind::Resize).cursor(C::PSize),
    ];
    v.extend(mini_transport(Command::LibraryPlay));
    WindowDef {
        key: WindowKey::Library,
        placement: Placement::Docked,
        normal: Mode {
            width: Dim::Free { min: p::MIN_SIZE.0, step: p::STEP.0 },
            height: Dim::Free { min: p::MIN_SIZE.1, step: p::STEP.1 },
            cursor: C::PNormal,
            elements: v,
            shape: None,
        },
        shade: None,
        bar: None,
        empty_press: EmptyPress::Nothing,
        wheel: Wheel::ScrollList,
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::hit;
    use super::super::*;

    #[test]
    fn the_library_maximizes_where_the_playlist_shades() {
        let l = layout(433, 433);
        let def = l.window(WindowKey::Library).unwrap();
        assert!(def.shade.is_none(), "no strip");
        let (w, h) = (450, 348);
        assert!(matches!(hit(&def.normal, w, h, 100, 5).unwrap().kind, Kind::Drag { double: Some(Command::ToggleLibraryMaximize) }));
        let button = hit(&def.normal, w, h, w - 16, 7).unwrap();
        assert!(matches!(button.kind, Kind::Button { action: Action::Click { plain: Command::ToggleLibraryMaximize, .. }, .. }));
    }

    #[test]
    fn the_library_has_the_playlist_frame_without_its_buttons() {
        let l = layout(433, 433);
        let lib = &l.window(WindowKey::Library).unwrap().normal;
        assert!(lib.elements.iter().any(|e| matches!(e.kind, Kind::Library { .. })), "the player's part");
        assert!(!lib.elements.iter().any(|e| matches!(e.kind, Kind::Popup { .. } | Kind::List)), "no playlist buttons");
        assert!(!lib.elements.iter().any(|e| matches!(e.kind, Kind::ListScroll { .. })), "no bar for the whole window");
        let (w, h) = (450, 348);
        let close = hit(lib, w, h, w - 6, 7).unwrap();
        assert!(matches!(close.kind, Kind::Button { action: Action::Click { plain: Command::ToggleLibraryWindow, .. }, .. }));
        let list = hit(lib, w, h, w - 30, h - 20).unwrap();
        assert!(matches!(list.kind, Kind::Button { action: Action::MenuOnRelease(MenuRef::Library), .. }), "LIST opens its menu");
        assert!(matches!(hit(lib, w, h, 100, 100).unwrap().kind, Kind::Library { .. }));
        let play = hit(lib, w, h, w - 150 + 17, h - 12).unwrap();
        assert!(
            matches!(play.kind, Kind::Button { action: Action::Click { plain: Command::LibraryPlay, .. }, .. }),
            "Play plays the library's pick"
        );
    }
}
