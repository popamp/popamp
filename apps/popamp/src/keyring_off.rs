//! Without plug-ins no password is kept: no keyring.

use popamp_core::keyring::Keyring;

pub fn system() -> Keyring {
    Keyring::default()
}
