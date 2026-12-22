//! The passwords Popamp 1.4 and 1.5 kept in each plug-in's `secrets.ini`,
//! moved into the keyring once. Until the keyring takes one, it is read
//! from there; nothing is ever added to the file, which goes once empty.
//! Delete this module five or six releases after 1.6.0.

use crate::ini::Ini;
use std::io;
use std::path::Path;

const FILE: &str = "secrets.ini";
const SECTION: &str = "secrets";

/// What is left in `folder`'s file.
pub(crate) fn read(folder: &Path) -> Ini {
    std::fs::read(folder.join(FILE)).map(|b| Ini::parse_bytes(&b)).unwrap_or_default()
}

/// Writes what is left, or deletes the file when none is.
pub(crate) fn write(folder: &Path, left: &Ini) -> io::Result<()> {
    let file = folder.join(FILE);
    match left.entries(SECTION).next() {
        Some(_) => write_private(&file, left.to_string_pretty().as_bytes()),
        None => match std::fs::remove_file(&file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

/// Like `write_atomic`, readable and writable by the user alone from
/// the start: the temp file is made so, and the rename keeps it.
fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp~");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    io::Write::write_all(&mut options.open(&tmp)?, data)?;
    std::fs::rename(&tmp, path)
}

pub(crate) fn get<'a>(left: &'a Ini, key: &str) -> Option<&'a str> {
    left.get(SECTION, key)
}

pub(crate) fn remove(left: &mut Ini, key: &str) {
    left.remove(SECTION, key);
}

/// The passwords left, to move.
pub(crate) fn entries(left: &Ini) -> Vec<(String, String)> {
    left.entries(SECTION).map(|(k, v)| (k.to_string(), v.to_string())).collect()
}
