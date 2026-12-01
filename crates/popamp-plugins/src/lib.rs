//! The plug-in host: finds plug-ins, checks their manifests and runs them
//! as Extism WebAssembly modules. See `docs/plugins.md`.

/// The plug-in API's types, for the player.
pub use popamp_plugin_api as api;

pub mod beside;
pub mod broadcast;
pub mod command;
pub mod events;
pub mod files;
pub mod host;
pub mod installed;
pub mod journal;
pub mod manifest;
pub mod net;
pub mod stream;
