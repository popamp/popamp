//! Plug-in passwords in the system's keyring (Keychain, Credential
//! Manager, Secret Service), never in a file. Which keyring that is, is
//! the app's choice: the core sees `keyring_core`'s common shape alone.
//! The keyring is opened on first use, so a player whose plug-ins keep no
//! password never asks it, nor makes it ask the user to unlock it; one
//! that could not be opened is tried again on the next use.

use keyring_core::{CredentialStore, Entry, Error};
use std::sync::{Arc, Mutex};

/// Opens the system's keyring.
pub type Open = fn() -> keyring_core::Result<Arc<CredentialStore>>;

/// The service the passwords are kept under; each is `<plug-in>/<key>`.
const SERVICE: &str = "Popamp";

/// The keyring, shared by every copy of the plug-in settings.
#[derive(Clone)]
pub struct Keyring(Arc<Lazy>);

struct Lazy {
    open: Open,
    store: Mutex<Option<Arc<CredentialStore>>>,
}

/// None: every password asked for is missing, and none can be kept.
impl Default for Keyring {
    fn default() -> Keyring {
        Keyring::new(|| Err(Error::NoDefaultStore))
    }
}

impl std::fmt::Debug for Keyring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keyring")
    }
}

impl Keyring {
    pub fn new(open: Open) -> Keyring {
        Keyring(Arc::new(Lazy { open, store: Mutex::new(None) }))
    }

    /// One that forgets all as the process ends: for tests.
    pub fn in_memory() -> Keyring {
        Keyring::new(|| keyring_core::mock::Store::new().map(|s| s as Arc<CredentialStore>))
    }

    fn entry(&self, id: &str, key: &str) -> Result<Entry, String> {
        let mut store = self.0.store.lock().unwrap_or_else(|e| e.into_inner());
        let store = match &*store {
            Some(s) => s.clone(),
            None => store.insert((self.0.open)().map_err(|e| e.to_string())?).clone(),
        };
        Entry::new_in_store(&store, SERVICE, &format!("{id}/{key}")).map_err(|e| e.to_string())
    }

    /// Password `key` of plug-in `id`; none when it is not kept.
    pub fn get(&self, id: &str, key: &str) -> Result<Option<String>, String> {
        match self.entry(id, key)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Keeps password `key` of plug-in `id`; an empty one removes it.
    pub fn set(&self, id: &str, key: &str, value: &str) -> Result<(), String> {
        let entry = self.entry(id, key)?;
        let done = match value {
            "" => entry.delete_credential(),
            _ => entry.set_password(value),
        };
        match done {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_is_kept_per_plugin_and_key_until_emptied() {
        let k = Keyring::in_memory();
        k.set("radio", "password", "hackme").unwrap();
        k.set("other", "password", "not this").unwrap();
        assert_eq!(k.clone().get("radio", "password"), Ok(Some("hackme".into())), "a copy shares the keyring");
        assert_eq!(k.get("radio", "token"), Ok(None));
        k.set("radio", "password", "").unwrap();
        k.set("radio", "password", "").unwrap();
        assert_eq!(k.get("radio", "password"), Ok(None));
        assert_eq!(k.get("other", "password"), Ok(Some("not this".into())));
    }

    #[test]
    fn without_a_keyring_none_is_kept_and_it_says_so() {
        let k = Keyring::default();
        assert!(k.set("radio", "password", "hackme").is_err());
        assert!(k.get("radio", "password").is_err());
    }
}
