# Plug-in events and panels

*A proposal, not built yet (2026-11-29). It extends [plugins.md](plugins.md)
and takes the panel file from the broadcast plan (`docs/broadcast.md` on
branch `broadcast-kind`, "Panels come with skins 2.0"). It comes as
plug-in API 1.3, in the next player release. The decisions taken are at
the end.*

A plug-in today is called only when the player needs it: a source when a
link is opened, a decoder for each block. It hears nothing else and draws
nothing; the core draws its settings form. Two things are missing for a
whole class of plug-ins, lyrics being the first:

- **Events.** A lyrics plug-in must learn that a new track started. A
  broadcast panel must learn that a button was pressed.
- **A window of its own.** A plug-in should be able to say "a box of
  text lines with a scroll bar", fill it, and say which line is lit,
  without drawing anything itself.

## The rule: one call per event, no shuttling

The easy way to add both makes the player and the plug-in pass a task
back and forth: the plug-in asks the player to fetch a text, the player
fetches it and hands it back, the plug-in says what to show, the player
asks what to light... Every feature adds more such calls, and a rich
panel would need dozens. This design has none:

1. **A plug-in lives as long as it is on.** It keeps its state in its
   own memory between calls (Extism keeps an instance's memory), so the
   player never holds the plug-in's data for it or hands it back.
2. **The player calls in once per event.** During that call the plug-in
   uses host functions, which answer at once from the plug-in's point
   of view: `popamp_http` already works this way. The waiting is done
   by the plug-in's own thread, never by the player's.
3. **What the plug-in shows goes out with `popamp_publish`**, during
   the call. The player collects all of it and applies it when the call
   returns, with one redraw. Nothing is polled. (This replaces the
   broadcast plan's `panel_state`, which the core called 30 times a
   second.)
4. **The look is data, written once.** The panel is a file in the skin
   format. The plug-in never touches an element: it publishes values,
   flags, texts and lines under its own words, and elements bind to
   those words, as skin elements bind to `volume` or `title`.
5. **Whatever changes every frame is the player's job.** The plug-in
   says *when* each line is sung. The player knows the position and
   lights the line and scrolls to it. The plug-in is not called 60
   times a second.

So the lyrics plug-in works like this:

```
the player                          the plug-in (its own thread)
──────────                          ────────────────────────────
track starts ──── on_track(t) ────▶ popamp_http("lrclib.net/api/get?…")
                                    parse the LRC
                                    popamp_publish(lines with times)
             ◀─── returns ─────────
applies it, redraws once
every frame: lights the line at the position (no call)
```

A complicated panel gets more events (a press, a slider moved), but
each one is still one call in and one batch out.

## Events

A plug-in names the events it wants in its manifest. The player calls
only those, and a plug-in that names none costs nothing.

```toml
[events]
listen = ["track", "state"]
```

| Event | Export | Input | When |
|---|---|---|---|
| — | `on_load` | `{}` | once, after the plug-in is turned on; also after its settings change |
| `track` | `on_track` | the track, below | a new track becomes audible, and once on load if one plays |
| `state` | `on_state` | `{"state": "playing"}` (`paused`, `stopped`) | play, pause, stop |
| `seek` | `on_seek` | `{"ms": 61000}` | the user moved the position |
| — | `on_command` | `{"command": "reload"}` | an element ran `plugin:reload` |
| — | `on_value` | `{"value": "font-size", "to": 0.4}` | a slider or knob bound to `plugin:font-size` moved, at most once per frame |
| — | `on_timer` | `{"id": "fade"}` | a timer the plug-in set ran out |
| — | `on_panel` | `{"open": true}` | its panel was opened or closed |

A handler is an export with a fixed name, not a callback the plug-in
registers (`player.on("track", f)`):

- wasm has no closures to hand to the host. A callback would be an index
  into the plug-in's function table plus data each language keeps its
  own way, and Extism calls exports by name.
- The player reads the manifest without running the plug-in, so it
  knows beforehand whether a plug-in needs a thread and which events to
  send.
- A plug-in that listens to `track` and has no `on_track` export is
  refused when installed, saying so. A callback nobody registered would
  just be silent.
- A skin script uses the same names: `fn on_track(t)` in Rhai.

Listening cannot be turned on and off at run time. If a plug-in ever
needs that, a `popamp_listen` can be added.

The track a plug-in gets:

```json
{ "id": 42, "title": "Song", "artist": "Band", "album": "Album",
  "length_ms": 215000, "stream": false, "stream_title": null }
```

It gets the tags and not the file's path or name: a path says a lot
about the user (their name, their folders), and a plug-in with `net`
could send it away. A plug-in that may not read files has no use for
their names. Only a plug-in with `files = "read"` also gets
`"location"`. For a
stream, `stream_title` follows the station's ICY title, and an
`on_track` comes again each time that title changes.

## Threads and time limits

- **Each plug-in with events has a thread of its own.** Its events wait
  in a queue and run one at a time, so a plug-in needs no locks. No
  event runs on the audio, engine or UI thread.
- **Only the newest of a kind waits.** A queued `on_track` is replaced
  by a newer one, and so are `on_value` and `on_seek`. Three skips in a
  second mean one call, for the last track.
- **What comes too late is dropped.** If the track has changed by the
  time an `on_track` call returns, the player throws away what that call
  published. A slow lyrics site can never put the old song's words over
  the new one, and the plug-in does not have to check.
- **Limits** are those of a source call: 60 s per call, 64 MiB of
  memory. A call that traps or runs out of time fails, and three
  failures in a row switch the plug-in off until the user presses OK in
  Preferences. After a failure the plug-in starts afresh, since its
  memory may be broken: its timers are gone and `on_load` comes again.
  An error the plug-in returns itself ("no lyrics found") is not a
  failure, and what it published before it is shown.

## Host functions

The ones a plug-in has today stay (`popamp_http`, `popamp_now`, and
`popamp_list` and `popamp_read` with `files`). New:

| Function | Input | Does |
|---|---|---|
| `popamp_publish` | `{"texts": {…}, "flags": {…}, "values": {…}, "lines": {…}}` | sets the plug-in's words; applied when the call returns |
| `popamp_timer` | `{"id": "fade", "after_ms": 500}` or `"every_ms"` | sets a timer, at least 100 ms; the same `id` replaces it; only with an `on_timer` export |
| `popamp_cancel_timer` | `{"id": "fade"}` | |
| `popamp_open_panel` | `{}` | opens its panel; only during `on_command`, so a plug-in cannot pop windows up by itself |
| `popamp_beside_read` | `{"track": 42, "ext": "lrc"}` | `{"text": "…"}`, no `text` when there is no such file; only with `beside` in the manifest |
| `popamp_beside_write` | `{"track": 42, "ext": "lrc", "text": "…"}` | writes `Song.lrc` beside `Song.flac`, in place of what it held; at most 1 MiB |

The three first answer `{}`, or `{"error": "…"}` when they refuse: an
error of a host function would trap the plug-in and end its handler.

A cache, of lyrics say, goes in `popamp_state_get` and
`popamp_state_set` (API 1.2, at most 256 KiB of JSON), not in a store of
its own.

`popamp_publish` checks each word against those the panel declared
(`[words]` in `panel.toml`) and each value against its type: a value is
0.0 to 1.0, a text is one line of at most 1000 characters, lines are at
most 5000. A wrong word or value fails the publish with a message saying
which, and the plug-in may go on.

## The panel

A plug-in may have one panel. The manifest says so:

```toml
[panel]
file = "panel/panel.toml"
title = "Lyrics"                 # its menu item and window name
frame = false                    # optional: no skin frame around it
```

**A panel docks** to the main window, the playlist and the library, and
moves with them, as they do with each other (under Wayland, an
`xdg_popup` of the main window, as the skins 2.0 `docked` windows).
Arrange windows leaves panels where they are: with five or six plug-in
panels open there is no good place to decide for each, so the user
places them.

**Every plug-in window has the skin's frame**, a panel's and a
visualizer's alike, never the desktop's title bar, unless the panel's
manifest says `frame = false` (see below). The frame is the
skin's own window for plug-ins, described below; the panel is drawn in
its `content` element, and the frame's title shows the panel's `title`
or the visualizer's name.

### The frame for plug-in windows (a change to the skin format)

A skin describes it as one more `[[window]]`:

```toml
[[window]]
key = "plugin"               # the frame of every plug-in window
placement = "docked"

[window.normal]
size = [125, 58]             # the smallest frame
resize_step = [25, 29]

[[window.normal.element]]
type = "content"             # where the panel or the visualizer goes
edges = [12, 20, "end-20", "end-38"]

[[window.normal.element]]
type = "text"
rect = ...
text = "window-title"        # the panel's title or the visualizer's name

[[window.normal.element]]
type = "button"
click = "close-window"       # closes this window
...
```

- New for skins: the window key `plugin`, the element type `content`
  (once, in the normal view), the text `window-title` and the command
  `close-window`, which closes the window the element is in. A skin
  with them sets `min_popamp` to the release that brings them.
- **A skin without it**, classic skins included, has its plug-in
  windows drawn by the player's built-in skin (its `plugin` window, its
  pictures and its `[title]` letters), whatever skin the player wears.
  No frame is made of a skin's other pieces.
- **A panel's `size`** is the size of its content. The frame grows
  around it; a resizable frame resizes the panel in the panel's
  `resize_step` (the frame's own step when the panel has none). A
  `drag` in a panel is no longer needed, since the frame's title moves
  it, but it is still allowed.
- **`frame = false`** in `[panel]` is the plug-in's to say, not the
  user's: the player then draws no frame, and the panel is the whole
  window, of the panel's `size` (and `resize_step`). It still docks.
  It has no title bar, so the panel does what the frame would with
  its own elements: a `drag` moves the window, a `resize` resizes it
  and a button with `click = "close-window"` closes it. Without them it
  is closed from the main menu. The default is `true`, a frame.
- **A visualizer** draws in the `content` rectangle and the player
  draws the frame around it: the visualizer's GPU thread gets the frame
  as a picture with a hole where the content is, and draws it over its
  scene (in `popamp-visual`). Full screen (F, a double click) shows the
  scene without the frame. A visualizer window docks like a panel.
- Under Wayland a framed plug-in window is a part of the main window,
  as the equalizer and the playlist are; a visualizer's GPU surface is
  then a subsurface. This is to be tried before it is built, on KDE,
  GNOME and COSMIC.

**Text size.** The player has a text size of its own, in Preferences,
for the playlist and the library (users have asked for it; it may come
before panels do). Each plug-in whose panel has text (a `text` or
`lines` element) gets its own text size too, since lyrics want large
letters and most panels do not:

- The player adds two items to that plug-in's settings form by itself;
  the plug-in declares nothing. They are shown apart from the
  plug-in's own settings:
  - **Follow the player's text size**, a checkbox, on by default;
  - **Text size**, which can be changed once the checkbox is off.
- While the box is checked, the panel takes the player's size, and a
  change there reaches every such panel at once, so ten panels with
  text need no ten changes.
- The size is kept by the player with the plug-in's other settings. A
  plug-in does not get it and is not called when it changes: the player
  lays the text out again by itself.

`panel.toml` is the broadcast plan's panel file: the language of a
skin's own windows ([skin-format.md](skin-format.md)), one window, its
`[words]` at the top, and words of its own plug-in written
`plugin:<word>`. Two things are new.

**A panel may come without pictures.** Then the player draws its frame
and its elements in the current skin's playlist font and colours, as it
draws the library for a skin that has none. A lyrics panel then looks
like part of every skin, and its author draws nothing. A panel with its
own SVGs keeps its own look, as the broadcast plan says.

**The `lines` element:** a box of text lines with a scroll bar.

| `type` | What it is | Its keys |
|---|---|---|
| `lines` | Text lines with a scroll bar; the line at the play position is lit | `lines` (the word it shows), `align` (`left`, `center`), `follow` (scroll to the lit line; on by default), `thumb` |

The plug-in publishes lines as a list:

```json
{ "lines": { "lyrics": [
    { "text": "First line", "at_ms": 12000 },
    { "text": "Second line", "at_ms": 15500,
      "words": [ { "at_ms": 15500, "len": 7 }, { "at_ms": 16200, "len": 4 } ] },
    { "text": "" }
] } }
```

- A line with `at_ms` is lit from that time until the next line's. With
  `words`, the lit part grows word by word (`len` in characters), for
  karaoke.
- Lines without times are plain text: nothing is lit and the box
  scrolls only by hand.
- The player lights from its own position every frame, and after a
  seek too. The plug-in is not called for any of it.
- Turning the mouse wheel over the box stops following until the lit
  line is in sight again or the track changes.

What is lit is decided by the times the plug-in gave. A plug-in that
wants other rules (a line lit early for a fast reader, say) gives other
times. It does not light lines by itself.

**What a panel file has for now.** The player reads these keys and
refuses any other, saying which file and line:

- `size = [w, h]`, from 1 to 4000, and `resize_step = [w, h]` for a
  panel that can be resized (its smallest size is then `size`);
- `[words]` with `texts`, `flags`, `values`, `lines` and `commands`:
  names of lower-case letters, digits and dashes, each declared once;
- elements of type `drag`, `text` (`text`, `align`), `button` (`label`,
  `click`), `lines` (`lines`, `align`, `follow`), `cover` and `busy`
  (no keys of their own) and `resize` (only in a resizable panel), each
  with `rect` or `edges` and a `tip`.

**The `cover` element** shows the cover of the track that plays, as
the player finds it (in the file's tags, else a picture in its folder),
as large as fits in the element and in its middle. The player draws it
and reads it once a track; the plug-in sends nothing for it and needs
no permission to read files. A track without a cover shows the
player's logo in grey with "No cover" under it; with nothing playing the
element is left empty.

**The `busy` element** is a spinner the player turns while the plug-in
works on an event, such as a search on a slow connection: its handler
runs, and what it publishes is shown only when it returns. It shows once
the handler has run for 0.3 s, so a quick answer does not make it
flicker, and is empty the rest of the time.

`text` and `click` take a word of the player's (`title`, `play`) or a
declared one of the plug-in's. `popamp_publish` refuses a word not in
`[words]`, or one under another kind, and a plug-in without a panel
publishes nothing. Pictures, sliders and toggles come with the broadcast
desk (step 4).

## Kinds

A plug-in whose only job is a panel with events has the new kind
`panel`. It may reach the network and read files, not run programs or
stream. For now only it has `[events]`; the other kinds get `[events]`
and `[panel]` when the broadcast desk needs them (a `dsp` plug-in its
knobs, too).

## Example: lyrics from LRCLIB

[LRCLIB](https://lrclib.net) is a free lyrics database with timed (LRC)
lyrics and an open API with no key. (Its API is to be checked before the
plug-in is built.)

`plugin.toml`:

```toml
id = "lyrics"
name = "Lyrics"
version = "1.0.0"
api = "1.3"
kind = "panel"
description = "Shows the lyrics of the playing track, line by line, from LRCLIB."

[events]
listen = ["track"]

[panel]
file = "panel/panel.toml"
title = "Lyrics"

[permissions]
net = ["lrclib.net"]
```

`panel/panel.toml`, without pictures:

```toml
size = [275, 232]

[words]
lines = ["lyrics"]
texts = ["status"]               # "Searching…", "No lyrics found"
commands = ["reload"]

[[element]]
type = "drag"
rect = [0, 0, 275, 14]

[[element]]
type = "text"
rect = [6, 2, 200, 10]
text = "plugin:status"

[[element]]
type = "button"
rect = [250, 2, 20, 10]
label = "↻"
click = "plugin:reload"
tip = "Search again"

[[element]]
type = "lines"
edges = [4, 16, "end-4", "end-4"]
lines = "plugin:lyrics"
align = "center"
```

The plug-in, in Rust with `extism-pdk` and `popamp-plugin-api`:

```rust
#[plugin_fn]
pub fn on_track(Json(t): Json<Track>) -> FnResult<()> {
    publish(Words::text("status", "Searching…").lines("lyrics", vec![]))?;
    let found = cached(&t).or_else(|| lrclib_get(&t))?; // popamp_http inside
    match found {
        Some(lrc) => publish(Words::text("status", "").lines("lyrics", parse_lrc(&lrc)))?,
        None => publish(Words::text("status", "No lyrics found"))?,
    }
    Ok(())
}
```

One call per track, and the player does the rest.

## What it shares with skins 2.0

The scripted skins planned for 2.x (agreed 2026-11-12, not yet written
into the repository: Rhai, `el.set`, `on_track`, `on_state`, timers, a
check on every change) and plug-in panels are one layer with two
drivers:

- the same element types, `lines` included, and the same words;
- the same event names (`on_track`, `on_state`), so a skin script and a
  plug-in hear the same things;
- the same rule: changes are queued and applied after the handler
  returns, with one redraw, and the player checks every one;
- a skin may restyle a plug-in's panel by element `id`, as the
  broadcast plan asks.

The difference is where the logic runs. A skin's script is Rhai, with no
network and no files. A plug-in is wasm, with the permissions the user
gave it. Panels can come before skins 2.0, since they need neither Rhai
nor the skins' extra windows.

## Order of work

1. **Events**, without any window: the plug-in thread, its queue,
   dropping late results, `on_load`, `on_track`, `on_state`, `on_seek`,
   timers and `popamp_publish`, checked by its limits (the words of a
   panel come with step 2). Tested in `popamp-plugins` with a test
   plug-in, as the other kinds are. API 1.3 in `popamp-plugin-api`, on
   its `events` branch until released. Built on `broadcast-kind`, which
   has the plug-in folders and the state.
2. **The panel window**: `panel.toml` checked as strictly as a skin,
   a panel without pictures drawn in the skin's colours, the `lines`,
   `text` and `button` elements, `popamp_publish`, `on_command`, the
   skin's frame for plug-in windows (the `plugin` window, and the
   built-in skin's for skins without it), opening from the main
   menu, and up to 8 plug-in windows moving and docking with the
   player's (all done; the windows are yet to be tried on real
   desktops, Wayland's above all). Left: the text size (the playlist's
   and the library's with it).
3. **The visualizer in the frame**: `popamp-visual` draws the frame over
   its scene and the scene in the `content` rectangle; the visualizer
   window docks; full screen without the frame. The default skin and
   the other skins of ours get a drawn `plugin` window (skins 2.2.0).
   Done (2026-11-30) but for the skins: the visualizer is a plug-in
   window like a panel's (moved, resized, closed and placed by the
   frame, one at a time), the player hands `popamp-visual` the frame as
   a picture with the content's rectangle (`Control::frame`), and F, a
   double click on the scene or Esc go to and from full screen. Unlike
   the plan above, its window is an ordinary one, not a tool window
   (window managers give only those the whole screen), and under
   Wayland a window of its own, not a subsurface: there it does not
   dock. Tried under X11 (openbox) with software Vulkan; Windows and
   macOS built, not yet run.
4. **The lyrics plug-in**, `plugin-lyrics`, as its own repository like
   `plugin-spectrum`.
5. The broadcast desk on the same panels (`knob`, `meter`, `label` from
   the broadcast plan), and restyling by `id` with skins 2.0.

## Decided (2026-11-29)

- **Handlers are named exports** (`on_track`), listed in `[events]`,
  not callbacks registered at run time.
- **Panels dock** with the player's windows, and Arrange windows leaves
  them alone. (The broadcast plan's panel did not dock; this replaces
  that.)
- **No path or file name** for a plug-in without `files`.
- **Text size**: one for the player (the playlist and the library),
  and one for each plug-in whose panel has text, in that plug-in's
  settings, with "Follow the player's text size" on by default.
- **Every plug-in window has the skin's frame** (added 2026-11-29), a
  visualizer's too: the skin format gets a `plugin` window, and a skin
  without one has the built-in skin's.
- **API 1.3**, keeping every 1.x plug-in working. It comes with the next
  player release, so that the new parts are tested in a release before
  skins 2.0.
