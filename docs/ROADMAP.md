# Roadmap

What is left before 1.0, split into versions of about the same size.
Contributions are welcome. Please open an issue first for larger items.

## 0.9: Sound and desktop

- **More formats:** Opus (libopus), MIDI (SoundFont synth), tracker modules
  (libopenmpt), CUE sheets.
- **Decoder plug-ins.**
- **Playback extras:** crossfade, a ReplayGain scanner, history (Ctrl+H).
- **Desktop integration:** tray icon (StatusNotifierItem), track-change
  notifications, global hotkeys through the XDG portal.

## 1.0: The whole player

- **Native Wayland mode:** draw all windows into one surface, since Wayland
  does not let apps position their own windows.
- **Local media library:** folder scanning, search, library playlists, in
  a window of its own that docks like the others. Skins may describe it
  (`key = "library"`); one that does not gets the default skin's.
- **Update check:** at start, Popamp asks popamp.app for the latest
  version and, when a newer one is out, says so with a link to the
  download. It can be turned off in Preferences.
- **Hands-on testing before the release:** mouse interaction, docking,
  menus, dialogs, drag & drop and double size across desktops (GNOME,
  KDE, Xfce, i3), distributions, and Windows 10 and 11.

## 2.x and later

- **Sound-reactive skin elements** in Popamp's own skin format: VU needles,
  speakers that move with the music, spectrum bars, described in
  `skin.toml` without scripts.
- **Winamp modern skins (.wal):** Wasabi XML layout and the MAKI script
  VM, if the own format is not enough.

- **MilkDrop-style visualizers** of our own, as visual plug-ins.
- **MilkDrop presets:** a separate small program that plays the `.milk`
  presets the user downloads, starting with MilkDrop 1 presets, so the
  player's own code stays free of MilkDrop.
