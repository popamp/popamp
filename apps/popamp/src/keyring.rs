//! The system's keyring the plug-ins' passwords are kept in: the Keychain
//! on macOS, the Credential Manager on Windows, the Secret Service
//! elsewhere (GNOME Keyring, KWallet, KeePassXC).

use popamp_core::keyring::{Keyring, Open};

pub fn system() -> Keyring {
    #[cfg(target_os = "macos")]
    let open: Open = || apple_native_keyring_store::keychain::Store::new().map(|s| s as _);
    #[cfg(windows)]
    let open: Open = || windows_native_keyring_store::Store::new().map(|s| s as _);
    #[cfg(linux_like)]
    let open: Open = || zbus_secret_service_keyring_store::Store::new().map(|s| s as _);
    Keyring::new(open)
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "touches the real keyring: run by hand on each system"]
    fn a_password_goes_through_the_systems_keyring_and_leaves_it() {
        let k = super::system();
        k.set("popamp-keyring-test", "password", "hackme").unwrap();
        assert_eq!(k.get("popamp-keyring-test", "password"), Ok(Some("hackme".into())));
        k.set("popamp-keyring-test", "password", "").unwrap();
        assert_eq!(k.get("popamp-keyring-test", "password"), Ok(None));
    }
}
