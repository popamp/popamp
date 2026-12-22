# Broadcasting and plug-in panels: design

Status: **draft, 2026-11-15.** Step 1 built on branch `plugin-folders` (2026-11-27). Step 2's core is built on `broadcast-kind` (popamp) and `broadcast` (popamp-plugin-api), 2026-11-27: API 1.2, manifest, passwords, typed settings on tabs, the tap, the station thread with its button, `stream` connections (TCP, TLS, proxy) with the servers on Access, state, and `popamp_off_air`. The plug-in, [`plugin-onair`](https://github.com/popamp/plugin-onair) 0.1.0, is built too (local, 2026-11-27): Ogg Opus to Icecast 2.4+, tested live against Icecast 2.4.4 in a container. **Steps 3–5 are shelved** (2026-11-27); panels are to come with skins 2.0: see [Decision: stop after step 2](#decision-stop-after-step-2).

Popamp should be able to run an internet radio station: send what it
plays to an Icecast or SHOUTcast server, with a presenter speaking over
the music and short jingles on buttons. This is a plug-in,
[`plugin-onair`](https://github.com/popamp/plugin-onair), with a window
of its own in its own style. The core gains a few general facilities that
other plug-ins can use as well; it learns nothing about radio.

The plug-in design in [plugins.md](plugins.md) holds throughout: wasm
under Extism, a manifest, permissions the user confirms, and the player
going on whatever the plug-in does.

## What goes where

| The plug-in | The core |
|---|---|
| The mix: music, microphone, jingles, their faders | A copy of the sound it plays (the tap) |
| Ducking: music lowered while the presenter speaks | The microphone, when the user allows it |
| Resampling to the station's rate | Decoding the jingle files the user picks |
| The encoder (MP3, Ogg Opus or Vorbis) | A connection to the server, to an allowed address |
| The source protocol (Icecast PUT, SHOUTcast v1/v2) and title updates | Drawing the plug-in's panel and passing its clicks |
| What the panel shows: ON AIR, levels, time on air, listeners | A second output for the presenter's headphones |
| | Each plug-in's own settings folder |

Five things are new in the core: a folder per plug-in, the `broadcast`
kind with the tap and the connection, panels, the microphone, and
jingles with the monitor output. They are built in that order, and each
is useful without the next. Only the first two are built; the rest are
shelved, as the next section explains.

## Decision: stop after step 2

Decided 2026-11-27. Steps 1 and 2 stay: On Air sends the playlist to a
server with nobody at the microphone, and that is a finished, useful
thing. Steps 3–5 (panels, the microphone, jingles and the monitor
output) are not built.

**Why.** What steps 1 and 2 added to the core is general: the tap and
the track call are what any broadcaster needs, inside the player or
outside it; `stream` with its allowed servers and the settings on tabs
serve every later plug-in. Steps 3–5 are not: a language for panel
windows, new elements, a microphone with clock correction, a decoder
for jingles and a second output. That grows a UI toolkit and a mixer in
the core for one plug-in.

A live show with a presenter is better done by a program of its own
beside Popamp, a *companion*, as
[popamp-albumlist](https://github.com/roberto1511/popamp-albumlist)
already does for browsing albums. Programs for this exist (butt mixes a
microphone and sends to Icecast or SHOUTcast). A companion gets from
Popamp:

- **Commands**: the command line (`popamp FILE…`, `popamp /ADD FILE…`).
- **What plays and when it changes**: MPRIS on Linux
  (`apps/popamp/src/media/mpris.rs`); the system media controls on
  Windows (`smtc.rs`), which other programs can read; Now Playing on
  macOS (`nowplaying.rs`), which other programs read only through a
  private framework, so a Mac companion needs something else.
- **The sound**: from the system, per program: PipeWire on Linux, WASAPI
  process loopback on Windows 10 2004 and newer, Core Audio process taps
  on macOS 14.2 and newer. This is the sound after Popamp's volume
  control, unlike the tap.

What wasm plug-ins remain for: what must live inside the player, such as
decoders, visualizers that draw with each frame, sound processing, and
the simple station of step 2, which runs the same on every system, as
one file, and may connect only to the servers the user names.

**What may come instead.** If companions need the sound before the
volume control, the core can give it once, for all of them: a local
output (a Unix socket, a named pipe on Windows) carrying the tap's
blocks and the track changes. That is one small general facility, not
panels; it waits until a companion asks for it. The command line and
MPRIS should be described as a stable interface, with a page listing
companions.

**Panels come with skins 2.0.** The panel half of step 3 need not be a
toolkit of its own. Scripted skins (2.x) already plan what a panel needs:
windows of kind `docked` with named states, elements in TOML, handlers in
Rhai, `player.value` / `player.text` / `player.run`, timers, and every
`set` checked by the player. A plug-in's panel becomes a file in the skin
format: its look in TOML and Rhai, sandboxed with no network or files;
its behaviour stays in the wasm; the two meet only through names of
values, texts and commands. For this, skins 2.0 must allow from the start:

1. A plug-in ships its panel in the skin format. It shows in any skin;
   a skin may restyle it by element id. (This replaces the rule below
   that a panel's look is the plug-in's alone.)
2. A plug-in publishes its values, texts and commands into the player's
   names (`onair.status`, `onair.listeners`, `onair:start`), and skin
   elements bind to them as they bind to the volume or the title.
3. Among the window kinds, one for a plug-in's panel, counted in the
   player's limit of extra windows.

The scripted-skin design leaves out elements made by script and access
to rows. A fixed grid of pads fits; a scrolling list (an on-air queue, a
history) needs a list element that the player fills.

Steps 4 and 5 stay shelved either way: the microphone, mixing jingles
over the music, ducking and a second output are sound work in the core,
which no panel provides.

The sections for steps 3–5 below are kept as written, in case a panel or
the microphone is wanted later.

## 1. A settings folder per plug-in

Today a plug-in's settings are `[plugin.<id>]` in `popamp.ini`, its grant
a line under `[plugins]`, and what the user narrowed `[limits.<id>]`. With
dozens of plug-ins `popamp.ini` fills with sections of programs the user
may have long removed. Each plug-in gets a folder instead:

```
~/.config/popamp/plugin-settings/<id>/   Windows: %APPDATA%\popamp\plugin-settings\<id>\
    settings.ini     the settings form's values
    access.ini       the grant and the limits; only the core reads it
    secrets.ini      settings of type "password"; 0600 on Linux (step 2);
                     since 1.6 in the system's keyring instead
    state.json       what the plug-in saves itself (step 2)
    panel.ini        the panel window's place and kept control values (step 3)
```

Not `plugins/`: on Windows, macOS and in portable mode settings and data
share one folder, and `plugins/<id>/` there is the installed plug-in
itself.

Not in the plug-in's own folder (`~/.local/share/popamp/plugins/<id>/`) either:
the Gallery replaces that folder on every update, a packaged plug-in's
folder under `/usr/share` cannot be written, and code and data are
kept apart, so reinstalling a plug-in keeps its settings.

- **Only the core writes these files.** A plug-in has no file access; its
  `files` permission never opens the player's own folders.
- **Settings reach the plug-in as today**: as its Extism configuration,
  by key, with `popamp.proxy`. Where the core read them from does not
  matter to the plug-in, so existing plug-ins need no change. A setting
  of type `password` (new) is shown as dots and stored in `secrets.ini`.
  Since 1.6 the system's keyring replaces that file (see
  [plugins.md](plugins.md)).
- **`access.ini` is the core's.** It holds what `[plugins]` and
  `[limits.<id>]` hold today. No manifest or setting can name or read it.
- **State** (step 2, being new host functions). Two let a plug-in keep data between runs:
  `popamp_state_get` (none in, the saved JSON out, `{}` when there is
  none) and `popamp_state_set` (JSON in). At most 256 KiB; a larger value
  fails the call and the file stays as it was. Written atomically
  (temp file and rename), like `popamp.ini`.
- **Removing a plug-in** in the Gallery or the Plug-ins window asks a
  second question: "Also delete its settings?" No by default. A plug-in removed by other
  means leaves its folder; it is used again if the plug-in comes back.
- **Moving.** On the first start of the version that brings this, the
  core moves each `[plugin.<id>]`, `[limits.<id>]` and `[plugins] <id>`
  into that plug-in's folder, writes the folder, and only then drops the
  sections from `popamp.ini`. A section whose folder exists already is
  dropped without moving. `popamp.ini` keeps no plug-in data afterwards.
- The journal stays in `.journal/<id>.log` in the plug-ins folder.

In code: `Config::plugins`, `set_plugin_value`, `set_plugin_limit` and
`set_plugin_grant` keep their names and are backed by a `PluginStore`
(`crates/popamp-core/src/plugin_store.rs`) that reads and writes these
folders; `Config::save` writes the folders that changed.
`move_youtube_settings` stays as it is, run before the move. Built on
branch `plugin-folders`.

This step changes no API and can be built and released alone, before any
of the rest.

## 2. The `broadcast` kind

`kind = "broadcast"`, API 1.2. One may be on at a time.

```toml
id = "radio"
name = "Radio"
version = "0.1.0"
api = "1.2"
kind = "broadcast"

[broadcast]
microphone = true              # asks for the microphone (step 4)
jingles = 16                   # number of jingle slots (step 5)

[permissions]
stream = ["*"]                 # servers it may send to; see below

[[setting]]
key = "server"
label = "Server"
type = "text"                  # host:port
tab = "Server"

[[setting]]
key = "password"
label = "Source password"
type = "password"
tab = "Server"
```

### Settings on tabs

A station has many settings, so the plug-in may put them on tabs on its
page in Preferences. A setting's `tab` names its tab, and tabs come in
the order in which they first appear in the manifest. The core draws them
and does not know what is on them. Tabs only lay out the form: the
values stay in the plug-in's own folder (step 1), in `settings.ini` and
`secrets.ini`, never in `popamp.ini`. Either every setting has a `tab` or
none does. Without tabs the page is one form, as today, so plug-ins for
API 1.0 and 1.1 do not change. The key is new in API 1.2: older cores
refuse unknown keys.

The permissions, the journal button and the microphone the user picks
are on a tab of the core's own, **Access**, after the plug-in's tabs. A
plug-in cannot name it or put a setting there, so what the user allowed
is always in the same place and never mixed with what the plug-in asks.
The panel's `plugin-settings` opens the page at the first tab. A
plug-in can open it at another tab only in its answer to a
`panel_event`, `{"open_settings": "<tab>"}`, so only after the user's
click and never on its own. A tab it does not have, or Access, opens the
first tab.

The plan for `plugin-onair` had three tabs. Version 0.1.0 has Server
(server, TLS, mount point, user, password), Station (name, genre,
description, website, public) and Sound (bitrate, stereo or mono,
reconnect); Jingles comes with step 5. The plan in full:

| Tab | Settings |
|---|---|
| Server | protocol (Icecast, SHOUTcast v1, v2), host and port, mount point, user, password; station name, genre, description, website; listed in the public directory or not |
| Sound | format (MP3, Opus), bitrate, sample rate, stereo or mono; how deep the music ducks under the voice and how fast; reconnect after a drop; the headphones output (step 5) |
| Jingles | one file per slot and, per slot, whether the music ducks under it (step 5) |

Besides `text`, `path` and `password`, this needs new setting types:
`bool` (a checkbox), `choice` (a list of `options`), `number` (with `min`
and `max`), and in step 5 `audio-files` and `output-device`. Each comes
with the step that first uses it.

### The tap

The engine hands the plug-in a copy of what it plays, after the
equalizer and the `dsp` plug-ins, before volume and balance: the
station does not get quieter when the user turns the volume down. Blocks
are interleaved stereo `f32` at the rate of the track, which changes
from track to track (the engine has no resampler and reopens the output
at each track's rate); the plug-in resamples to its station's fixed rate.

The tap is taken where blocks go into the output buffer, so the stream
runs `buffer_ms` ahead of the speakers; for a stream that is delayed by
seconds anyway this does not matter. While the player is stopped or
paused, the core feeds silence at the real-time rate, so the server and
the listeners are not left without data and do not drop.

### Calls

| Call | Input | Output |
|---|---|---|
| `api_version` | none | `"1.2"` |
| `start` | none | none, or an error to show |
| `feed` | header and blocks, raw bytes | the monitor block, raw bytes (step 5); none before that |
| `track` | the new track's tags, JSON | none |
| `stop` | none | none |

`feed` input: a header of 32-bit little-endian numbers (rate, frames,
which blocks follow), then the blocks of equal length: music, the
microphone (step 4) when it is open. `start` is called when the user
turns the station on (from the panel, or from the Plug-ins window
before panels exist), `stop` when it is turned off. `track` comes on
every new track, so the plug-in can send the title to the server.

### The connection

`popamp_http` answers one request with one reply and cannot carry a
stream. A new permission, **`stream`**, lists the servers the plug-in
may send to, written like `net` (`host`, `*.host`, `:port`). A station
is any address, so a radio plug-in asks for `"*"`, which `net` does not
allow; for `stream` the user then enters or ticks the server in the
Plug-ins window, and only that one is allowed. Local and private
addresses follow the `net` rules: written out by name and off until
ticked.

Host functions:

| Function | Input | Output |
|---|---|---|
| `popamp_stream_open` | `{"address": "host:port", "tls": false}` | a handle, or an error |
| `popamp_stream_write` | the handle, then raw bytes | how many were taken |
| `popamp_stream_read` | the handle | what the server sent, at most 64 KiB, possibly none |
| `popamp_stream_close` | the handle | none |
| `popamp_off_air` | why, a text | none |

The core makes the TCP or TLS connection through the user's proxy (a
proxy that supports CONNECT); the plug-in speaks the protocol over it.
A write never blocks: the core keeps up to 2 s of data and takes fewer
bytes when that is full. The plug-in skips data it cannot send, so a
slow network costs gaps on air, not memory. Opening and closing are
written to the journal; the data is not.

A server answers after `start` has returned, and a connection can drop
at any time; the plug-in then ends the broadcast itself with
`popamp_off_air`, and the core stops the station and shows why. That is
not a failure: the plug-in stays on.

Title updates to Icecast (`/admin/metadata`) and SHOUTcast go through
`popamp_http` as usual, to the same server under `net`.

### Threads and time limits

The broadcast plug-in has an instance on a thread of its own, the
broadcast thread; the engine never waits for it. The engine puts copies
of blocks in a queue of up to 2 s, and the broadcast thread calls
`feed` with them. A full queue drops the oldest blocks and the panel
says so. A call that hangs is stopped after 1 s; three failures in a
row stop the station and switch the plug-in off, as for other kinds.
The player plays on.

The encoder runs inside `feed`. Whether an MP3 encoder compiled to wasm
keeps up on slow machines (a Raspberry Pi) must be measured; see Open
questions.

## 3. Plug-in panels (shelved)

*To come with skins 2.0 instead: see [Panels come with skins 2.0](#decision-stop-after-step-2).*

A plug-in may have a window of its own, its panel, drawn by the core
from a description and pictures the plug-in ships. **The panel's look
is the plug-in's alone**: its SVGs, fonts and colours. It does not follow
the player's skin, and it does not change when the user changes skins.
The plug-in never draws and never touches the window: it says what the
panel shows (flags, values, texts) and hears what the user did. Every
draw call is the core's, as with skins and visualizers.

```
plugins/radio/
    plugin.toml
    plugin.wasm
    panel/
        panel.toml
        background.svg  on-air.svg  on-air-lit.svg
        fader-track.svg  fader-thumb.svg  knob.svg
        meter-empty.svg  meter-full.svg  pad.svg  pad-down.svg
        fonts/display.ttf
```

In the manifest:

```toml
[panel]
file = "panel/panel.toml"
title = "Radio"                 # the menu item and the window's name
```

Panels are a separate step and API 1.2 too, so any kind can have one; a
`dsp` plug-in with knobs is the next obvious user.

### `panel.toml`

The same language as a skin's own windows ([skin-format.md](skin-format.md),
`[[window]]`): `size`, `shape`, `see_through`, elements with `rect` or
`edges`, pictures as SVG files or areas, `[text]` fonts. One window, no
shade mode, no bar view. Two things differ from a skin:

- **Nothing falls back.** A skin borrows what it lacks from the default
  skin; a panel has only its own files. A missing file or unknown word
  keeps the panel from opening, with the message a skin would give, and
  the plug-in works without it.
- **The plug-in's words.** Besides the player's own commands, states,
  values and texts (a radio panel may have Play and Next), a panel uses
  words of its plug-in, declared at the top so they are checked as
  strictly as the player's:

```toml
size = [420, 180]
background = "#101418"           # under see-through areas while loading

[words]
commands = ["on-air", "mic", "jingle-1", "jingle-2"]
flags = ["on-air", "mic-open", "jingle-1", "jingle-2", "dropping"]
values = ["music", "voice", "jingles", "duck"]    # each 0.0 to 1.0
texts = ["time-on-air", "listeners", "status"]
keep = ["music", "voice", "jingles", "duck"]      # values the core remembers

[[element]]
type = "toggle"
rect = [16, 16, 120, 36]
normal = "on-air.svg"
on = "on-air-lit.svg"
flag = "plugin:on-air"
click = "plugin:on-air"
tip = "Start or stop the broadcast"

[[element]]
type = "slider"
rect = [160, 20, 24, 140]
vertical = true
value = "plugin:music"
track = "fader-track.svg"
thumb = { normal = "fader-thumb.svg" }

[[element]]
type = "knob"
rect = [300, 20, 48, 48]
value = "plugin:duck"
picture = "knob.svg"

[[element]]
type = "meter"
rect = [200, 20, 8, 140]
vertical = true
value = "plugin:level-voice"     # a value the plug-in sets; not in keep
empty = "meter-empty.svg"
full = "meter-full.svg"
```

A plug-in word is written `plugin:<word>` and belongs to the panel's
own plug-in only.

**Words drawn in pictures are not translated.** The player's interface
is in many languages, but a label drawn into `background.svg` or a
button's SVG stays as drawn. A panel keeps such labels short and
language-neutral, like those on a hardware mixing desk: `MUSIC`,
`VOICE`, `ON AIR`, `MIC`. Anything longer, or anything that changes, is a
plug-in text (`texts`), which the plug-in can word as it likes. Tips
(`tip`) are written in the panel file and are not translated either.

### New elements

Two element types are added to the format. Skins may use them too, for
the player's own values:

| `type` | What it is | Its keys |
|---|---|---|
| `knob` | A round control: its picture turns about its centre | `value`, `picture`, `pressed`, `angles` (from and to, degrees; `[-135, 135]` when left out), `reset`, `wheel_step`, `detent`; dragged up and down |
| `meter` | A level bar: `full` shown over `empty` up to the value | `value`, `vertical`, `empty`, `full`, `peak` (a picture drawn at the highest value of the last 1.5 s) |

One key is added to `button` and `toggle`: **`label`**, a text word
drawn over the button's picture, in the panel's font (`[text]`), centred
and cut to the button's width. It lets one picture serve many buttons
whose names the plug-in knows and the panel's author does not. A jingle
pad is a `toggle` lit while its jingle plays, with the name of the
jingle's file as its label:

```toml
[[element]]
type = "toggle"
rect = [282, 62, 54, 62]
normal = "pad.svg"
on = "pad-lit.svg"
flag = "plugin:jingle-1"
click = "plugin:jingle-1"
label = "plugin:jingle-1-name"   # a text the plug-in sets; "" for an empty slot
```

A skin may use `label` too, with the player's texts.

A `canvas` element, a pixel buffer the plug-in fills like a visualizer
(a jingle's wave, a spectrum in the plug-in's style), can come later. A
panel needs none to start.

### The window

- Opened from the main menu's Plug-ins submenu (its `title`), from the
  Plug-ins window, or by the plug-in's `open-panel` request. It stands
  apart from the player's docked windows, does not dock, and moves by
  `drag` elements and by empty places, as a skin's window can.
- Its size: the screen's scale times its own zoom (×1, ×1.5, ×2, in its
  right-click menu), not the player's double size.
- A panel may use one more command of the core's, **`plugin-settings`**:
  it opens Preferences at its own plug-in's page, with the settings form
  and permissions, so the station's server and password are one click
  away from the panel. Only a panel can use this command; it always means
  its own plug-in, and the plug-in itself is not called.
- Its place, zoom and open state are kept in `panel.ini`, as are the
  values listed in `keep`, which are sent to the plug-in before `start`.

### Calls

| Call | Input | Output |
|---|---|---|
| `panel_event` | `{"command": "jingle-1"}` or `{"value": "music", "to": 0.7}` | none, or `{"open_settings": "Jingles"}` |
| `panel_state` | none | the words that changed: `{"flags": {...}, "values": {...}, "texts": {...}}` |

While the panel is open, the core calls `panel_state` up to 30 times a
second and redraws what changed; a closed panel costs nothing. For a
`broadcast` plug-in both calls run on the broadcast thread between
`feed`s, so the plug-in's state needs no locks. A slider being dragged
sends at most one `panel_event` per frame.

## 4. The microphone (shelved)

`microphone = true` in `[broadcast]` asks for the permission
**`audio_input`**: the plug-in hears the input device the user chooses
in the Plug-ins window, and no other. The core opens it (cpal) on
`start` and closes it on `stop`; opening it is written to the journal,
and while it is open the main window's title display can show it.

The microphone and the output run on different clocks, which drift
apart by a few samples a minute. The core resamples the microphone to
the music's rate, adjusting the ratio slowly to keep its queue near
40 ms, and passes it with the music in `feed`: equal-length blocks, so
the plug-in mixes without timing of its own. Latency from voice to air
stays under 100 ms. The plug-in only mixes, ducks and meters.

## 5. Jingles and the presenter's headphones (shelved)

**Jingles.** A setting of type `audio-files` (new) lists files the user
picks in the core's open dialog, one per slot, up to `jingles`. The core
decodes each with its own decoders, at most 60 s, to the station's
rate, and keeps them; the plug-in reads them with `popamp_sample`
(`{"slot", "offset", "length"}` in, raw `f32` out), like a decoder reads
its file. The audio stays in the host, so 16 jingles do not take the
plug-in's 64 MiB. Pressing a pad is a `panel_event`; the plug-in mixes
the sound in from the next `feed`.

Jingles need no thread or clock of their own. Their audio is already in
memory, so each `feed` takes the next stretch of every jingle that is
playing, the length of the music's block, and mixes it in at the jingle
fader's level. They keep time with the music to the sample, with none of
the microphone's clock correction. While the player is stopped or
paused, `feed` brings silence (step 2), so jingles play over it.

- **Several at once.** Different pads play over each other. Pressing a
  pad that is playing stops it. Its flag is lit while it plays and goes
  out at its end.
- **An empty pad** (no file in its slot) opens the Jingles tab: the
  plug-in answers its `panel_event` with `{"open_settings": "Jingles"}`.
- **Ducking.** Each slot has a checkbox, off by default: the music ducks
  under that jingle as under the voice.
- **Longer than 60 s** (music beds, advert blocks): not kept whole.
  Reading them from a buffer the core decodes ahead is a later addition,
  not part of step 5.

**Monitor.** What goes on air, jingles included, is not what the
speakers play. A setting of type `output-device` (new) picks a second
output; `feed` then returns a block for it (the on-air mix, with or
without the voice, as the plug-in decides) and the core plays it there
through the same clock correction as the microphone. With no device
chosen, `feed` returns nothing.

## Order of work

1. Settings folders and the move out of `popamp.ini`. Alone, no API
   change; next to release.
2. `broadcast` kind, API 1.2: the tap, `stream`, `password` settings,
   silence while stopped, settings on tabs with the Access tab, the
   types `bool`, `choice` and `number`. `plugin-onair` first version: music only,
   Ogg Opus, Icecast, started from the Plug-ins window. SHOUTcast takes
   MP3 or AAC, so it comes with the MP3 encoder.
Steps 3–5 are shelved (see [Decision: stop after step 2](#decision-stop-after-step-2)):

3. Panels with `knob` and `meter`, also in skins (to come with skins
   2.0 instead). The radio plug-in's
   panel: ON AIR, music fader, levels, time on air, listeners, status,
   the "dropping" light, the button to its settings (`plugin-settings`).
4. Microphone: `audio_input`, the clock correction, voice fader and
   ducking in the panel.
5. Jingles and the monitor output: jingle fader, pads with `label`,
   headphones knob.

Only `popamp-plus` (`--features plugins`) gets any of this; the plain
build is unchanged.

## Open questions

- **The MP3 encoder's licence.** LAME is LGPL; linked into a wasm
  module, the plug-in's repository must make relinking possible or
  choose another encoder. Decided 2026-11-27: the first `plugin-onair`
  sends Ogg Opus only (BSD); MP3 comes later, its encoder still open.
- **Encoder speed in wasm**, MP3 and Opus at 128 kbps stereo, on a
  Raspberry Pi: under 25% of one core is the target. Measured
  2026-11-27 on the desktop: Opus, resampling and Ogg take 1.4 ms per
  50 ms fed (about 3%), so the Pi is likely fine; not measured there.
- **Titles of Ogg streams in Icecast.** Each track starts a chained
  stream with its comments, which players show. Icecast 2.4.4 does not
  read titles from Opus comments for its status page, and
  `/admin/metadata` does not take Ogg. Fine for listeners; the
  directory shows no title.
- **SHOUTcast DNAS 2** with v1 sources (one password, port + 1), or v2
  only.
- **Ogg Opus in the core**: can Popamp play an Opus stream itself, for
  checking the station?
- **The ARM build on 64-bit Raspberry Pi OS.**
- **A local output for companions** (the tap and track changes on a
  socket or named pipe): only if a companion needs the sound before the
  volume control.
- **Panels in skins 2.0**: a plug-in's panel in the skin format, the
  plug-in's values, texts and commands in the player's names, a window
  kind for panels, and a list element the player fills. To settle when
  the scripted-skin design is fixed.
- Whether more than one `broadcast` plug-in may run at a time (two
  servers at once). This draft says no; one plug-in can send to two
  servers instead.
