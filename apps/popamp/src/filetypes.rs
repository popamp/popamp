//! The files Popamp opens, and making it their default player.
//!
//! On Linux the choice is the user's `mimeapps.list`, as `xdg-mime
//! default` writes it. Windows lets only the user pick a default, in its
//! Settings, so there Popamp opens that page. On macOS the user picks one
//! in Finder, for now.

/// A kind of file, as Preferences offers them (on Windows, only the
/// tests of the installer use them).
#[cfg(any(linux_like, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Audio,
    Playlists,
    Skins,
}

#[cfg(test)]
impl Group {
    pub const ALL: [Group; 3] = [Group::Audio, Group::Playlists, Group::Skins];

    /// Its MIME types, as `popamp.desktop` lists them.
    #[cfg(all(linux_like, test))]
    pub fn mimes(self) -> Vec<&'static str> {
        FORMATS.iter().filter(|f| f.group == self).flat_map(|f| f.mimes.iter().copied()).collect()
    }

    /// Its file name extensions, as the Windows installer registers them:
    /// every audio type but the video containers.
    #[cfg(test)]
    pub fn extensions(self) -> Vec<&'static str> {
        match self {
            Group::Audio => popamp_core::audio_extensions().filter(|e| !["mp4", "mkv", "webm"].contains(e)).collect(),
            Group::Playlists => vec!["m3u", "m3u8", "pls", "xspf", "cue"],
            Group::Skins => vec!["wsz", "psz"],
        }
    }
}

/// A format the user may have Popamp open, as Preferences lists them:
/// its file name extensions, its name and the MIME types the desktop
/// knows it by.
#[cfg(linux_like)]
#[derive(Debug)]
pub struct Format {
    pub ext: &'static str,
    pub about: &'static str,
    pub group: Group,
    pub mimes: &'static [&'static str],
}

/// Every format, in the order `popamp.desktop` lists their types.
#[cfg(linux_like)]
pub const FORMATS: &[Format] = &[
    Format { ext: "MP3", about: "MPEG-1 Audio Layer III", group: Group::Audio, mimes: &["audio/mpeg", "audio/mp3"] },
    Format { ext: "FLAC", about: "Free Lossless Audio Codec", group: Group::Audio, mimes: &["audio/flac", "audio/x-flac"] },
    Format { ext: "OGG", about: "Ogg Vorbis", group: Group::Audio, mimes: &["audio/ogg", "audio/x-vorbis+ogg", "audio/vorbis"] },
    Format { ext: "OPUS", about: "Opus", group: Group::Audio, mimes: &["audio/x-opus+ogg", "audio/opus"] },
    Format {
        ext: "M4A, AAC",
        about: "Advanced Audio Coding (MPEG-4)",
        group: Group::Audio,
        mimes: &["audio/mp4", "audio/x-m4a", "audio/aac"],
    },
    Format { ext: "WAV", about: "Waveform Audio", group: Group::Audio, mimes: &["audio/wav", "audio/x-wav"] },
    Format { ext: "AIFF, AIF", about: "Audio Interchange File Format", group: Group::Audio, mimes: &["audio/x-aiff"] },
    Format { ext: "MKA", about: "Matroska Audio", group: Group::Audio, mimes: &["audio/x-matroska"] },
    Format { ext: "MID, MIDI", about: "Musical Instrument Digital Interface", group: Group::Audio, mimes: &["audio/midi", "audio/x-midi"] },
    Format { ext: "MOD", about: "ProTracker module", group: Group::Audio, mimes: &["audio/x-mod"] },
    Format { ext: "XM", about: "FastTracker 2 module", group: Group::Audio, mimes: &["audio/x-xm"] },
    Format { ext: "S3M", about: "Scream Tracker 3 module", group: Group::Audio, mimes: &["audio/x-s3m"] },
    Format { ext: "IT", about: "Impulse Tracker module", group: Group::Audio, mimes: &["audio/x-it"] },
    Format { ext: "STM", about: "Scream Tracker 2 module", group: Group::Audio, mimes: &["audio/x-stm"] },
    Format {
        ext: "M3U, M3U8",
        about: "M3U playlist",
        group: Group::Playlists,
        mimes: &["audio/x-mpegurl", "audio/mpegurl", "application/vnd.apple.mpegurl"],
    },
    Format { ext: "PLS", about: "PLS playlist", group: Group::Playlists, mimes: &["audio/x-scpls"] },
    Format { ext: "XSPF", about: "XML Shareable Playlist Format", group: Group::Playlists, mimes: &["application/xspf+xml"] },
    Format { ext: "CUE", about: "Cue sheet", group: Group::Playlists, mimes: &["application/x-cue"] },
    Format { ext: "WSZ", about: "Winamp skin", group: Group::Skins, mimes: &["application/x-popamp-skin"] },
    Format { ext: "PSZ", about: "Popamp skin", group: Group::Skins, mimes: &["application/x-popamp-vector-skin"] },
];

#[cfg(linux_like)]
pub use linux::Desktop;

#[cfg(linux_like)]
mod linux {
    #[cfg(test)]
    use super::Group;
    use super::FORMATS;
    use std::path::PathBuf;

    /// The desktop entry packages install, and the one written when none is.
    const ID: &str = "popamp.desktop";
    const ENTRY: &str = include_str!("../../../packaging/popamp.desktop");
    const SKIN_TYPES: &str = include_str!("../../../packaging/popamp-skin.xml");
    const SECTION: &str = "[Default Applications]";

    /// The XDG folders that say which program opens a file.
    pub struct Desktop {
        /// `XDG_CONFIG_HOME`, which holds `mimeapps.list`.
        pub config: PathBuf,
        /// `XDG_DATA_HOME`, where a desktop entry of our own goes.
        pub data: PathBuf,
        /// `XDG_DATA_DIRS`, where packages put theirs.
        pub dirs: Vec<PathBuf>,
        /// The program a desktop entry of our own starts.
        pub exe: Option<PathBuf>,
    }

    impl Desktop {
        pub fn from_env() -> Desktop {
            let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
            let xdg = |var: &str, fallback: &str| {
                std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(fallback))
            };
            let dirs = std::env::var_os("XDG_DATA_DIRS").filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
            // An AppImage runs from a folder that is gone once it quits.
            let exe = std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok());
            Desktop {
                config: xdg("XDG_CONFIG_HOME", ".config"),
                data: xdg("XDG_DATA_HOME", ".local/share"),
                dirs: std::env::split_paths(&dirs).filter(|p| p.is_absolute()).collect(),
                exe,
            }
        }

        fn list_file(&self) -> PathBuf {
            self.config.join("mimeapps.list")
        }

        fn list(&self) -> String {
            std::fs::read_to_string(self.list_file()).unwrap_or_default()
        }

        /// Whether Popamp opens each format, in [`FORMATS`] order.
        pub fn defaults(&self) -> Vec<bool> {
            let list = self.list();
            FORMATS.iter().map(|f| f.mimes.iter().all(|m| apps(&list, m).first() == Some(&ID))).collect()
        }

        /// Makes Popamp the default for the formats chosen, in [`FORMATS`]
        /// order, and no longer for the others it was. Formats already as
        /// chosen are left alone.
        pub fn set(&self, chosen: &[bool]) -> Result<(), String> {
            let now = self.defaults();
            if chosen == now {
                return Ok(());
            }
            if chosen.iter().any(|&on| on) {
                self.ensure_entry().map_err(|e| tr!("fileTypes.cannotAddToMenu", e))?;
            }
            let mut list = self.list();
            for (n, f) in FORMATS.iter().enumerate().filter(|&(n, _)| chosen.get(n).is_some_and(|&c| c != now[n])) {
                list = with_default(&list, f.mimes, chosen[n]);
            }
            let file = self.list_file();
            let tmp = file.with_extension("list.popamp-new");
            std::fs::create_dir_all(&self.config)
                .and_then(|()| std::fs::write(&tmp, list))
                .and_then(|()| std::fs::rename(&tmp, &file))
                .map_err(|e| tr!("fileTypes.cannotWrite", file = file.display(), e))
        }

        /// Writes a desktop entry for this program when no package did, so
        /// the list can name it.
        fn ensure_entry(&self) -> std::io::Result<()> {
            let installed = std::iter::once(&self.data).chain(&self.dirs).any(|d| d.join("applications").join(ID).is_file());
            let Some(exe) = self.exe.as_ref().filter(|_| !installed) else { return Ok(()) };
            let apps = self.data.join("applications");
            std::fs::create_dir_all(&apps)?;
            std::fs::write(apps.join(ID), entry_for(&exe.to_string_lossy()))?;
            let mime = self.data.join("mime");
            std::fs::create_dir_all(mime.join("packages"))?;
            std::fs::write(mime.join("packages").join("popamp-skin.xml"), SKIN_TYPES)?;
            // Skins are types of our own; without the tool they open as zips.
            let _ = std::process::Command::new("update-mime-database").arg(&mime).status();
            Ok(())
        }
    }

    /// The lines of the Default Applications section.
    fn section(list: &str) -> impl Iterator<Item = &str> {
        list.lines().map(str::trim).skip_while(|l| *l != SECTION).skip(1).take_while(|l| !l.starts_with('['))
    }

    /// The programs a list names for `mime`, the default first.
    fn apps<'a>(list: &'a str, mime: &str) -> Vec<&'a str> {
        section(list)
            .find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == mime))
            .map(|(_, v)| v.split(';').map(str::trim).filter(|a| !a.is_empty()).collect())
            .unwrap_or_default()
    }

    /// `list` with Popamp put first for `mimes`, or taken off them.
    fn with_default(list: &str, mimes: &[&str], on: bool) -> String {
        let line = |mime: &str| {
            let rest = apps(list, mime).into_iter().filter(|a| *a != ID);
            let apps: Vec<&str> = on.then_some(ID).into_iter().chain(rest).collect();
            (!apps.is_empty()).then(|| format!("{mime}={};", apps.join(";")))
        };
        let mut out: Vec<String> = Vec::new();
        let mut inside = false;
        let mut done = false;
        let add_rest = |out: &mut Vec<String>| {
            let at = out.iter().rposition(|l| !l.trim().is_empty()).map_or(0, |i| i + 1);
            let missing = mimes.iter().filter(|m| apps(list, m).is_empty()).filter_map(|m| line(m));
            out.splice(at..at, missing.collect::<Vec<_>>());
        };
        for raw in list.lines() {
            let t = raw.trim();
            if t.starts_with('[') {
                if inside {
                    add_rest(&mut out);
                    done = true;
                }
                inside = t == SECTION;
            } else if let Some(mime) = t.split_once('=').map(|(k, _)| k.trim()).filter(|k| inside && mimes.contains(k)) {
                out.extend(line(mime));
                continue;
            }
            out.push(raw.to_string());
        }
        if inside {
            add_rest(&mut out);
        } else if !done && on {
            if out.last().is_some_and(|l| !l.trim().is_empty()) {
                out.push(String::new());
            }
            out.push(SECTION.into());
            add_rest(&mut out);
        }
        let mut text = out.join("\n");
        text.push('\n');
        text
    }

    /// The packaged desktop entry, starting `exe` instead of `popamp`.
    fn entry_for(exe: &str) -> String {
        let quoted: String = exe.chars().flat_map(|c| ['"', '`', '$', '\\'].contains(&c).then_some('\\').into_iter().chain([c])).collect();
        ENTRY
            .lines()
            .map(|l| l.strip_prefix("Exec=popamp").map_or(l.to_string(), |rest| format!("Exec=\"{quoted}\"{rest}")))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const AUDIO: &[&str] = &["audio/mpeg", "audio/flac"];

        #[test]
        fn popamp_goes_first_and_others_stay_after_it() {
            let list = "[Added Associations]\naudio/mpeg=vlc.desktop;\n\n[Default Applications]\naudio/mpeg=vlc.desktop;rhythmbox.desktop;\ntext/plain=gedit.desktop;\n";
            let on = with_default(list, AUDIO, true);
            assert_eq!(
                on,
                "[Added Associations]\naudio/mpeg=vlc.desktop;\n\n[Default Applications]\naudio/mpeg=popamp.desktop;vlc.desktop;rhythmbox.desktop;\ntext/plain=gedit.desktop;\naudio/flac=popamp.desktop;\n"
            );
            let off = with_default(&on, AUDIO, false);
            assert_eq!(off, "[Added Associations]\naudio/mpeg=vlc.desktop;\n\n[Default Applications]\naudio/mpeg=vlc.desktop;rhythmbox.desktop;\ntext/plain=gedit.desktop;\n");
        }

        #[test]
        fn a_missing_section_is_added_and_a_later_one_kept() {
            assert_eq!(with_default("", AUDIO, true), "[Default Applications]\naudio/mpeg=popamp.desktop;\naudio/flac=popamp.desktop;\n");
            let list = "[Default Applications]\ntext/plain=gedit.desktop;\n\n[Removed Associations]\naudio/flac=popamp.desktop;\n";
            assert_eq!(
                with_default(list, AUDIO, true),
                "[Default Applications]\ntext/plain=gedit.desktop;\naudio/mpeg=popamp.desktop;\naudio/flac=popamp.desktop;\n\n[Removed Associations]\naudio/flac=popamp.desktop;\n"
            );
            assert_eq!(with_default("[Added Associations]\n", AUDIO, false), "[Added Associations]\n");
        }

        fn temp(name: &str) -> PathBuf {
            let dir = std::env::temp_dir().join(format!("popamp-filetypes-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            dir
        }

        fn desktop(root: &std::path::Path) -> Desktop {
            Desktop {
                config: root.join("config"),
                data: root.join("data"),
                dirs: vec![root.join("usr")],
                exe: Some(PathBuf::from("/opt/My Apps/popamp")),
            }
        }

        fn only(names: &[&str]) -> Vec<bool> {
            FORMATS.iter().map(|f| names.contains(&f.ext)).collect()
        }

        #[test]
        fn chosen_formats_become_defaults_and_an_entry_is_written_when_none_is_installed() {
            let root = temp("entry");
            let d = desktop(&root);
            assert_eq!(d.defaults(), only(&[]));
            d.set(&only(&["MP3", "WSZ"])).unwrap();
            assert_eq!(d.defaults(), only(&["MP3", "WSZ"]));
            let entry = std::fs::read_to_string(root.join("data/applications/popamp.desktop")).unwrap();
            assert!(
                entry.contains("\nExec=\"/opt/My Apps/popamp\" %U\n") && entry.contains("Exec=\"/opt/My Apps/popamp\" /NEXT"),
                "{entry}"
            );
            assert!(root.join("data/mime/packages/popamp-skin.xml").is_file());
            d.set(&only(&["WSZ"])).unwrap();
            assert_eq!(d.defaults(), only(&["WSZ"]));
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn a_format_is_popamps_only_when_all_its_types_are() {
            let root = temp("partly");
            std::fs::create_dir_all(root.join("config")).unwrap();
            let list =
                "[Default Applications]\naudio/mpeg=popamp.desktop;\naudio/mp3=vlc.desktop;popamp.desktop;\naudio/x-mod=popamp.desktop;\n";
            std::fs::write(root.join("config/mimeapps.list"), list).unwrap();
            assert_eq!(desktop(&root).defaults(), only(&["MOD"]), "MP3 is VLC's for audio/mp3");
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn a_packaged_entry_is_used_as_it_is() {
            let root = temp("packaged");
            std::fs::create_dir_all(root.join("usr/applications")).unwrap();
            std::fs::write(root.join("usr/applications/popamp.desktop"), ENTRY).unwrap();
            let d = desktop(&root);
            d.set(&vec![true; FORMATS.len()]).unwrap();
            assert_eq!(d.defaults(), vec![true; FORMATS.len()]);
            assert!(!root.join("data/applications").exists());
            let _ = std::fs::remove_dir_all(root);
        }

        #[test]
        fn the_desktop_entry_lists_every_type() {
            let line = ENTRY.lines().find_map(|l| l.strip_prefix("MimeType=")).unwrap();
            let listed: Vec<&str> = line.split(';').filter(|m| !m.is_empty()).collect();
            let ours: Vec<&str> = Group::ALL.iter().flat_map(|g| g.mimes()).collect();
            assert_eq!(listed, ours);
        }
    }
}

/// Opens the Settings page where the user picks the default apps, on
/// Popamp's own entry when Windows knows it.
#[cfg(windows)]
pub fn open_default_apps() {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, value) = (wide(r"Software\RegisteredApplications"), wide("Popamp"));
    // A per-user install registers Popamp for the user, one for all
    // users for the machine.
    // SAFETY: NUL-terminated names; no data is read back.
    let user = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0;
    let page =
        if user { "ms-settings:defaultapps?registeredAppUser=Popamp" } else { "ms-settings:defaultapps?registeredAppMachine=Popamp" };
    if let Err(e) = std::process::Command::new("explorer").arg(page).spawn() {
        log::warn!("cannot open the default apps: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::Group;

    #[test]
    fn the_installer_registers_every_extension() {
        let iss = include_str!("../../../packaging/windows/popamp.iss");
        for g in Group::ALL {
            for ext in g.extensions() {
                let supported = format!(r#"SupportedTypes"; ValueType: string; ValueName: ".{ext}""#);
                let progid = if g == Group::Skins { "Popamp.Skin" } else { "Popamp.Audio" };
                let capability =
                    format!(r#"Capabilities\FileAssociations"; ValueType: string; ValueName: ".{ext}"; ValueData: "{progid}""#);
                assert!(iss.contains(&supported), "no SupportedTypes for .{ext}");
                assert!(iss.contains(&capability), "no capability for .{ext}");
            }
        }
    }
}
