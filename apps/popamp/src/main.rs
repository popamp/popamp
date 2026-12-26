//! Popamp: a Winamp-style skinnable audio player for macOS, Linux and Windows.

// A window program on Windows, so none opens a console of its own; output
// for the command line goes to the console it was started from.
#![cfg_attr(windows, windows_subsystem = "windows")]

// First: its `tr!` macros are for the modules after it.
#[macro_use]
mod i18n;
mod albums;
mod app;
mod arrange;
mod background;
mod bar;
mod bind;
mod canvas;
mod classic;
mod cli;
mod dialogs;
mod edition;
mod fileinfo;
mod filetypes;
#[cfg(target_os = "macos")]
mod finder;
mod flatpak;
mod font;
mod gallery;
mod headless;
mod history;
mod hold;
mod hotkeys;
mod ipc;
#[cfg_attr(not(feature = "plugins"), path = "keyring_off.rs")]
mod keyring;
mod keys;
mod library;
#[cfg(any(target_os = "macos", test))]
mod mac_keys;
mod media;
mod menu;
mod model;
mod museum;
mod notches;
mod organize;
mod own_windows;
mod panels;
mod pen;
mod platform;
#[cfg_attr(not(feature = "plugins"), path = "plugin_windows_off.rs")]
mod plugin_windows;
#[cfg_attr(not(feature = "plugins"), path = "plugins_off.rs")]
mod plugins;
mod recording;
mod render;
mod scale;
mod scan;
mod screen_fit;
mod shortcuts;
mod skinwin;
mod smart_edit;
mod ui;
mod update;
mod vis;
#[cfg_attr(not(feature = "visualizers"), path = "visualizer_off.rs")]
mod visualizer;
mod widgets;
mod win_slot;

use cli::Remote;
use model::{AppEvent, Model};
use popamp_core::config::{Config, Paths};
use winit::event_loop::EventLoop;

fn main() {
    #[cfg(windows)]
    platform::use_parent_console();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let opts = match cli::parse(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("popamp: {e}");
            std::process::exit(2);
        }
    };
    if opts.help {
        print!("{}", cli::HELP);
        return;
    }
    if opts.version {
        println!("{}", edition::version_line());
        return;
    }
    if let Some(dir) = &opts.render {
        let files = opts.remotes.iter().flat_map(|r| match r {
            Remote::Open(f) | Remote::Add(f) => f.clone(),
            _ => Vec::new(),
        });
        match headless::render_all(dir, opts.skin.clone(), files.collect()) {
            Ok(()) => println!("rendered to {}", dir.display()),
            Err(e) => {
                eprintln!("popamp: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    let class = opts.instance_class.clone().unwrap_or_else(|| "default".into());
    let socket = ipc::socket_path(&class);

    // Forward to the instance unless /NEW; else become it.
    let own_socket = if opts.new_instance && opts.instance_class.is_none() {
        ipc::socket_path(&format!("new-{}", std::process::id()))
    } else {
        socket.clone()
    };
    let place = if opts.new_instance {
        claim_or_warn(&own_socket)
    } else {
        let mut remotes = opts.remotes.clone();
        if opts.kill {
            remotes = vec![Remote::Quit];
        }
        let forwarded = if remotes.is_empty() { vec![Remote::Show] } else { remotes };
        let only_asks = opts.kill || forwarded.iter().all(|r| matches!(r, Remote::Quit | Remote::Status));
        match forward_or_claim(&socket, &forwarded) {
            Forwarded::Done(reply) => {
                if forwarded.contains(&Remote::Status) {
                    println!("{reply}");
                }
                return;
            }
            Forwarded::NoInstance(_) if only_asks => {
                eprintln!("popamp: no running instance");
                std::process::exit(1);
            }
            Forwarded::NoInstance(place) => place,
        }
    };

    if let Err(e) = popamp_audio::output::available() {
        log::error!("{e} — audio output will not work");
    }
    let paths = Paths::resolve(opts.ini_dir.clone());
    let ini = opts.config_file.clone().unwrap_or_else(|| paths.ini_file());
    let mut config = Config::load(ini);
    config.use_keyring(keyring::system());
    if opts.del_m3u {
        let _ = std::fs::remove_file(paths.playlist_file());
    }

    let mut event_loop = EventLoop::<AppEvent>::with_user_event();
    #[cfg(linux_like)]
    platform::choose_window_system(&mut event_loop, config.settings.wayland);
    let event_loop = match event_loop.build() {
        Ok(el) => el,
        Err(e) => {
            eprintln!("popamp: cannot open a display: {e}");
            std::process::exit(1);
        }
    };
    let proxy = event_loop.create_proxy();
    #[cfg(target_os = "macos")]
    finder::listen(proxy.clone());
    let mut model = Model::new(paths, config, proxy.clone());
    model.load_session();

    let server_proxy = proxy.clone();
    let serving = place.is_some();
    if let Some(place) = place {
        if let Err(e) = ipc::serve(place, move |req| {
            let _ = server_proxy.send_event(AppEvent::Remote(req));
        }) {
            log::warn!("cannot serve the control socket: {e}");
        }
    }

    let reply = model.on_remote(opts.remotes.clone());
    if opts.remotes.contains(&Remote::Status) {
        println!("{reply}");
    }

    let media = media::spawn(proxy.clone(), model.engine.shared().clone(), &class);
    let hotkeys_proxy = proxy.clone();
    let hotkeys = hotkeys::Hotkeys::new(std::sync::Arc::new(move |c| media::send(&hotkeys_proxy, vec![cli::Remote::Cmd(c)])));
    let mut app = app::App::new(model, opts.start_minimized, media, hotkeys);
    if let Err(e) = event_loop.run_app(&mut app) {
        log::error!("event loop: {e}");
    }
    if serving {
        let _ = std::fs::remove_file(&own_socket);
    }
}

/// What became of commands for the instance.
enum Forwarded {
    /// It took them; its reply.
    Done(String),
    /// There is none: this process is to be it, at the place given (or
    /// none, when it could not be taken).
    NoInstance(Option<ipc::Claim>),
}

/// Sends `remotes` to the instance at `socket`. While another process
/// holds the place but does not answer yet, it is starting: many
/// processes started together (a file manager opens one per file) wait
/// for it rather than each becoming an instance (#101, #104).
fn forward_or_claim(socket: &std::path::Path, remotes: &[Remote]) -> Forwarded {
    let give_up = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        match ipc::send(socket, remotes) {
            Ok(reply) => return Forwarded::Done(reply),
            Err(e) => log::debug!("no instance at {}: {e}", socket.display()),
        }
        match ipc::claim(socket) {
            Ok(Some(place)) => return Forwarded::NoInstance(Some(place)),
            Ok(None) if std::time::Instant::now() < give_up => std::thread::sleep(std::time::Duration::from_millis(100)),
            Ok(None) => {
                log::warn!("the instance at {} does not answer; starting another", socket.display());
                return Forwarded::NoInstance(None);
            }
            Err(e) => {
                log::warn!("cannot take {}: {e}", socket.display());
                return Forwarded::NoInstance(None);
            }
        }
    }
}

/// The place at `path` for an instance of its own (/NEW).
fn claim_or_warn(path: &std::path::Path) -> Option<ipc::Claim> {
    match ipc::claim(path) {
        Ok(Some(place)) => Some(place),
        Ok(None) => {
            log::warn!("another instance has {}", path.display());
            None
        }
        Err(e) => {
            log::warn!("cannot take {}: {e}", path.display());
            None
        }
    }
}
