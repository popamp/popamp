//! Cutting the whole-disc image of a library track into a FLAC file a
//! track. Asked for by the user, it makes new files beside the image and,
//! once each is read back whole, puts the image and its sheet in the trash.

use crate::dialogs::DialogKind;
use crate::model::{AppEvent, Model};
use popamp_audio::split::{self, Plan};
use popamp_core::cue;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How a cut running on its own thread reports.
#[derive(Debug)]
pub enum CutEvent {
    /// The number of tracks made.
    Progress(usize),
    Done(Result<(), String>),
}

/// The cut under way.
#[derive(Debug)]
pub struct Cutting {
    plan: Plan,
    done: usize,
}

/// What the dialog and the marquee call the image.
fn image_name(plan: &Plan) -> String {
    plan.image.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// What the dialog asks before a cut.
pub fn question(plan: &Plan) -> String {
    let dir = plan.image.parent().unwrap_or(Path::new("")).display();
    let gone = if plan.sheet.is_some() { "The image and its CUE sheet then go" } else { "The image then goes" };
    format!(
        "Cut “{}” into {} FLAC files, one a track?\n\nThey go beside it, in {dir}. The sound stays the same to the bit.\n\n{gone} to the trash.",
        image_name(plan),
        plan.pieces.len()
    )
}

impl Model {
    /// Asks before cutting the image of the first selected track, when that
    /// is a track of a CUE sheet.
    pub fn library_cut_image(&mut self) {
        if self.cutting.is_some() {
            return self.flash("A disc image is being cut already");
        }
        let Some(location) = self.library.selected_paths().into_iter().next() else { return };
        let Some((sheet, _)) = cue::split_location(&location) else { return };
        match split::plan(Path::new(sheet)) {
            Ok(plan) => self.request_dialog(DialogKind::CutImage { plan: Box::new(plan) }),
            Err(e) => self.flash(format!("Cannot cut the image: {e}")),
        }
    }

    /// Starts cutting on a thread of its own.
    pub fn cut_image(&mut self, plan: Plan) {
        let (events, image, pieces) = (self.events.clone(), plan.image.clone(), plan.pieces.clone());
        let spawned = std::thread::Builder::new().name("popamp-cut".into()).spawn(move || {
            let result = split::cut(&image, &pieces, &|n| {
                events.send(AppEvent::Cut(CutEvent::Progress(n)));
            });
            events.send(AppEvent::Cut(CutEvent::Done(result)));
        });
        match spawned {
            Ok(_) => {
                self.cutting = Some(Cutting { plan, done: 0 });
                self.show_cut();
            }
            Err(e) => self.flash(format!("Cannot cut the image: {e}")),
        }
    }

    pub fn on_cut(&mut self, ev: CutEvent) {
        match ev {
            CutEvent::Progress(n) => {
                if let Some(c) = &mut self.cutting {
                    c.done = n;
                }
                self.show_cut();
            }
            CutEvent::Done(result) => self.cut_done(result, &|paths| trash::delete_all(paths).map_err(|e| e.to_string())),
        }
    }

    /// Ends the cut: on success the image and sheet go by `discard`, and the
    /// library looks at its folders again to find the new tracks.
    pub(crate) fn cut_done(&mut self, result: Result<(), String>, discard: &dyn Fn(&[PathBuf]) -> Result<(), String>) {
        let Some(Cutting { plan, .. }) = self.cutting.take() else { return };
        let name = image_name(&plan);
        if let Err(e) = result {
            return self.flash(format!("Cannot cut “{name}”: {e}"));
        }
        self.moved_to_pieces(&plan);
        let old: Vec<PathBuf> = std::iter::once(plan.image.clone()).chain(plan.sheet.clone()).collect();
        match discard(&old) {
            Ok(()) => self.flash(format!("“{name}” cut into {} tracks", plan.pieces.len())),
            Err(e) => {
                log::warn!("cannot put {name} in the trash: {e}");
                self.flash(format!("“{name}” cut, but it could not go to the trash: {e}"));
            }
        }
        self.library_rescan();
    }

    /// Gives each new track the plays, rating and playlist places it had
    /// as a track of the sheet.
    fn moved_to_pieces(&mut self, plan: &Plan) {
        let moves: Vec<(String, String)> = plan.pieces.iter().map(|p| (p.was.clone(), p.path.to_string_lossy().into_owned())).collect();
        self.tidy_stats(&moves, popamp_core::stats::KEEP_MISSING);
        for n in 0..self.library.plain.len() {
            let list = &mut self.library.plain[n];
            let mut changed = false;
            for track in &mut list.tracks {
                if let Some((_, now)) = moves.iter().find(|(was, _)| was == track) {
                    *track = now.clone();
                    changed = true;
                }
            }
            if changed {
                self.write_plain(&self.library.plain[n]);
            }
        }
    }

    fn show_cut(&mut self) {
        let Some(c) = &self.cutting else { return };
        let text = format!("Cutting “{}”: {} of {} tracks", image_name(&c.plan), c.done, c.plan.pieces.len());
        // Long enough to last until the next track is made.
        self.transient = Some((text, Instant::now() + Duration::from_secs(60)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::DialogResult;
    use crate::menu::MenuAction;
    use crate::model::UiReq;
    use popamp_core::command::Command;
    use popamp_core::library::Track;
    use popamp_core::plain::{self, PlainList};
    use popamp_core::stats::{Rating, Stats};

    /// A library with one track of a sheet in `dir` and one plain file.
    fn model(dir: &Path) -> (Model, String) {
        let sheet = dir.join("disc.cue");
        std::fs::write(&sheet, "TITLE \"Disc\"\nFILE \"disc.flac\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"One\"\n    INDEX 01 00:00:00\n")
            .unwrap();
        std::fs::write(dir.join("disc.flac"), b"").unwrap();
        let mut m = Model::for_tests();
        let cue_track = cue::track_location(&sheet.to_string_lossy(), 1);
        m.library.lib.tracks = vec![
            Track { path: cue_track.clone(), title: "One".into(), ..Track::default() },
            Track { path: "/music/2.mp3".into(), title: "Two".into(), ..Track::default() },
        ];
        m.library.changed();
        (m, cue_track)
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("popamp-cutting-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn menu_has_cut(m: &Model) -> bool {
        m.library_menu().iter().any(|i| matches!(i.action, Some(MenuAction::Cmd(Command::LibraryCutImage))))
    }

    #[test]
    fn a_track_of_a_disc_image_can_be_cut_out_of_it() {
        let d = dir("ask");
        let (mut m, cue_track) = model(&d);
        m.library.select_path("/music/2.mp3");
        assert!(!menu_has_cut(&m), "a file of its own is not cut");
        m.library.select_path(&cue_track);
        assert!(menu_has_cut(&m));
        m.exec(Command::LibraryCutImage);
        let Some(UiReq::Dialog(DialogKind::CutImage { plan }, _)) = m.ui.last() else { panic!("asks first: {:?}", m.ui.last()) };
        assert_eq!(plan.pieces[0].path, d.join("01 - One.flac"));
        let asked = question(plan);
        assert!(asked.contains("into 1 FLAC files") && asked.contains("CUE sheet then go to the trash"), "{asked}");
        // No answer, no cut.
        let plan = plan.clone();
        m.on_dialog(DialogResult { kind: DialogKind::CutImage { plan }, values: vec![] });
        assert!(m.cutting.is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn once_cut_the_image_and_sheet_go_and_a_failed_cut_leaves_them() {
        let d = dir("done");
        let (mut m, cue_track) = model(&d);
        let plan = split::plan(&d.join("disc.cue")).unwrap();
        let gone = std::cell::RefCell::new(Vec::new());
        let discard = |paths: &[PathBuf]| {
            gone.borrow_mut().extend_from_slice(paths);
            Ok(())
        };
        m.cutting = Some(Cutting { plan: plan.clone(), done: 0 });
        m.cut_done(Err("disk full".into()), &discard);
        assert!(gone.borrow().is_empty(), "nothing goes when the cut failed");
        assert!(m.transient.as_ref().is_some_and(|(t, _)| t.contains("disk full")));
        // Its plays, rating and place in a playlist go to the new file.
        let (was, now) = (cue_track, d.join("01 - One.flac").to_string_lossy().into_owned());
        m.library.lib.stats.rate(&m.paths.stats_file(), &was, Rating::new(4).unwrap());
        m.library.plain = vec![PlainList { name: "Mine".into(), tracks: vec!["/music/2.mp3".into(), was.clone()] }];
        m.cutting = Some(Cutting { plan, done: 1 });
        m.cut_done(Ok(()), &discard);
        assert_eq!(*gone.borrow(), [d.join("disc.flac"), d.join("disc.cue")]);
        assert!(m.cutting.is_none());
        assert!(m.transient.as_ref().is_some_and(|(t, _)| t.contains("cut into 1 tracks")));
        assert_eq!(Stats::load(&m.paths.stats_file()).get(&now).rating.stars(), 4);
        assert_eq!(m.library.plain[0].tracks, ["/music/2.mp3".to_string(), now.clone()]);
        assert_eq!(plain::load(&m.paths.playlists_dir())[0].tracks, ["/music/2.mp3".to_string(), now], "kept so");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
