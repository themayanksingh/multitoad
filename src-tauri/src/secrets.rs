//! API keys, kept in the macOS Keychain instead of the settings file.
//!
//! All keys share one Keychain item, so macOS asks at most once per app build.
//! The settings file holds [`SAVED`] for each stored key, which lets the app
//! show that a key exists without reading it. Elsewhere keys stay in settings.

use crate::settings::AppSettings;
use std::collections::HashMap;

/// Stands in for a key that is in the Keychain.
pub const SAVED: &str = "saved-in-keychain";

type Keys = HashMap<String, String>;

/// Where a provider's key is, as far as the settings know.
#[derive(Debug, PartialEq)]
pub enum KeyPlace {
    Missing,
    Saved,
    /// An older version left it in the settings file. It isn't used from there.
    Settings,
    /// It was saved for this other server, and isn't sent to the current one.
    OtherServer(String),
}

pub fn place(settings: &AppSettings, provider_id: &str) -> KeyPlace {
    let key = settings.post_process_api_keys.get(provider_id).map_or("", |key| key.trim());
    if key.is_empty() {
        return KeyPlace::Missing;
    }
    if let Some(saved_for) = settings.post_process_key_servers.get(provider_id) {
        if server(settings, provider_id).as_ref() != Some(saved_for) {
            return KeyPlace::OtherServer(saved_for.clone());
        }
    }
    if key == SAVED || cfg!(not(target_os = "macos")) {
        KeyPlace::Saved
    } else {
        KeyPlace::Settings
    }
}

/// Where the key of a provider with an editable address would be sent.
fn server(settings: &AppSettings, provider_id: &str) -> Option<String> {
    let provider = settings.post_process_provider(provider_id).filter(|found| found.allow_base_url_edit)?;
    let url = reqwest::Url::parse(&provider.base_url).ok()?;
    Some(url.origin().ascii_serialization())
}

/// Ties the saved key to the server it is for. Call before the address changes.
pub fn remember_server(settings: &mut AppSettings, provider_id: &str) {
    let has_key = settings.post_process_api_keys.get(provider_id).is_some_and(|key| !key.trim().is_empty());
    if !has_key {
        settings.post_process_key_servers.remove(provider_id);
    } else if !settings.post_process_key_servers.contains_key(provider_id) {
        if let Some(server) = server(settings, provider_id) {
            settings.post_process_key_servers.insert(provider_id.to_string(), server);
        }
    }
}

/// The key for `provider_id`; empty when none is set for its server.
pub fn api_key(settings: &AppSettings, provider_id: &str) -> Result<String, String> {
    match place(settings, provider_id) {
        KeyPlace::Missing | KeyPlace::OtherServer(_) => Ok(String::new()),
        #[cfg(target_os = "macos")]
        KeyPlace::Saved => read_saved(&keychain::Keychain, provider_id),
        #[cfg(not(target_os = "macos"))]
        KeyPlace::Saved => Ok(settings.post_process_api_keys[provider_id].clone()),
        KeyPlace::Settings => {
            Err("Your API key isn't in the Keychain yet. Move it in Settings > Fix Text.".to_string())
        }
    }
}

/// Saves `key` (empty removes it), or changes nothing and says why.
pub fn save_key(app: &crate::host::AppHandle, provider_id: &str, key: &str) -> Result<(), String> {
    // One change at a time: each one rewrites every key.
    static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = CHANGING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = key.trim();
    let record = |value: &str| {
        // Read again: the Keychain may have waited for the person, who can change other settings.
        let mut settings = crate::settings::get_settings(app);
        settings.post_process_api_keys.insert(provider_id.to_string(), value.to_string());
        settings.post_process_key_servers.remove(provider_id);
        remember_server(&mut settings, provider_id);
        crate::settings::try_write_settings(app, settings)
    };
    #[cfg(target_os = "macos")]
    {
        let settings = crate::settings::get_settings(app);
        let stored = settings.post_process_api_keys.get(provider_id).is_some_and(|value| value == SAVED);
        if key.is_empty() && !stored {
            return record("");
        }
        change(&keychain::Keychain, provider_id, key, record)
    }
    #[cfg(not(target_os = "macos"))]
    record(key)
}

/// Moves keys an older version left in the settings file into the Keychain. A
/// key that can't be moved stays in the file, and the settings offer to try again.
#[cfg(target_os = "macos")]
pub fn move_plain_keys(app: &crate::host::AppHandle) {
    let settings = crate::settings::get_settings(app);
    for (id, key) in settings.post_process_api_keys.iter() {
        if !key.trim().is_empty() && key != SAVED {
            if let Err(e) = save_key(app, id, key) {
                log::warn!("Could not move an API key to the Keychain: {e}");
            }
        }
    }
}

trait KeyStore {
    fn load(&self) -> Result<Keys, String>;
    fn save(&self, keys: Keys) -> Result<(), String>;
}

fn read_saved(store: &impl KeyStore, provider_id: &str) -> Result<String, String> {
    let missing = "Your saved API key is no longer in the Keychain. Add it again in Settings > Fix Text.";
    store.load()?.remove(provider_id).ok_or_else(|| missing.to_string())
}

/// Changes the stored key and what the settings `record` about it, so that they agree even when
/// one of the two fails.
fn change(
    store: &impl KeyStore,
    provider_id: &str,
    key: &str,
    record: impl Fn(&str) -> Result<(), String>,
) -> Result<(), String> {
    // Fails before writing when the keys can't be read, so a refused prompt never loses the others.
    let before = store.load()?;
    let mut after = before.clone();
    if key.is_empty() {
        after.remove(provider_id);
        record("")?;
        return store.save(after).inspect_err(|_| {
            if let Err(e) = record(SAVED) {
                log::error!("A key that could not be removed is no longer listed: {e}");
            }
        });
    }
    after.insert(provider_id.to_string(), key.to_string());
    store.save(after)?;
    record(SAVED).inspect_err(|_| {
        if let Err(e) = store.save(before) {
            log::error!("The previous API key could not be put back: {e}");
        }
    })
}

#[cfg(target_os = "macos")]
mod keychain {
    use super::{KeyStore, Keys};
    use security_framework::passwords::{get_generic_password, set_generic_password};
    use std::sync::{Mutex, PoisonError};

    const SERVICE: &str = "app.multitoad.desktop";
    const ACCOUNT: &str = "api-keys";
    const NOT_FOUND: i32 = -25300; // errSecItemNotFound

    /// Read once per launch: every read of the item may show a macOS prompt.
    static CACHE: Mutex<Option<Keys>> = Mutex::new(None);

    pub struct Keychain;

    impl KeyStore for Keychain {
        fn load(&self) -> Result<Keys, String> {
            let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(keys) = &*cache {
                return Ok(keys.clone());
            }
            let keys: Keys = match get_generic_password(SERVICE, ACCOUNT) {
                Ok(json) => serde_json::from_slice(&json)
                    .map_err(|_| "The saved API keys in the Keychain could not be read.".to_string())?,
                Err(e) if e.code() == NOT_FOUND => Keys::new(),
                Err(e) => return Err(format!("macOS did not allow access to the Keychain ({}).", e.code())),
            };
            *cache = Some(keys.clone());
            Ok(keys)
        }

        fn save(&self, keys: Keys) -> Result<(), String> {
            let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            let json = serde_json::to_vec(&keys).map_err(|e| e.to_string())?;
            set_generic_password(SERVICE, ACCOUNT, &json)
                .map_err(|e| format!("macOS could not save to the Keychain ({}).", e.code()))?;
            *cache = Some(keys);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Fake {
        keys: RefCell<Keys>,
        locked: bool,
        read_only: bool,
    }

    impl KeyStore for Fake {
        fn load(&self) -> Result<Keys, String> {
            if self.locked { Err("Keychain locked".into()) } else { Ok(self.keys.borrow().clone()) }
        }
        fn save(&self, keys: Keys) -> Result<(), String> {
            if self.read_only {
                return Err("Keychain refused".into());
            }
            *self.keys.borrow_mut() = keys;
            Ok(())
        }
    }

    fn holding(key: &str) -> Fake {
        Fake { keys: RefCell::new(Keys::from([("groq".into(), key.into()), ("other".into(), "kept".into())])), ..Fake::default() }
    }

    fn settings(url: &str, key: &str) -> AppSettings {
        let mut settings = crate::settings::get_default_settings();
        settings.post_process_provider_mut("custom").unwrap().base_url = url.into();
        settings.post_process_api_keys.insert("custom".into(), key.into());
        settings
    }

    #[test]
    fn a_failed_settings_write_puts_the_old_key_back() {
        let store = holding("old");
        assert!(change(&store, "groq", "new", |_| Err("disk full".into())).is_err());
        assert_eq!(read_saved(&store, "groq").unwrap(), "old");
        assert_eq!(read_saved(&store, "other").unwrap(), "kept");
    }

    #[test]
    fn a_refused_keychain_changes_nothing() {
        let marked = Cell::new(false);
        let record = |_: &str| {
            marked.set(true);
            Ok(())
        };
        let locked = Fake { locked: true, ..holding("old") };
        assert!(change(&locked, "groq", "new", record).is_err());
        let read_only = Fake { read_only: true, ..holding("old") };
        assert!(change(&read_only, "groq", "new", record).is_err());
        assert!(!marked.get(), "settings must not say a key was saved");
    }

    #[test]
    fn removal_keeps_the_marker_when_the_keychain_refuses() {
        let marker = RefCell::new(SAVED.to_string());
        let record = |value: &str| {
            *marker.borrow_mut() = value.to_string();
            Ok(())
        };
        let read_only = Fake { read_only: true, ..holding("old") };
        assert!(change(&read_only, "groq", "", record).is_err());
        assert_eq!(*marker.borrow(), SAVED);
        let store = holding("old");
        change(&store, "groq", "", record).unwrap();
        assert_eq!(*marker.borrow(), "");
        assert!(read_saved(&store, "groq").unwrap_err().contains("no longer in the Keychain"));
        assert_eq!(read_saved(&store, "other").unwrap(), "kept");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_key_in_the_settings_file_is_not_used() {
        let settings = settings("https://one.example/v1", "plain-key");
        assert_eq!(place(&settings, "custom"), KeyPlace::Settings);
        let error = api_key(&settings, "custom").unwrap_err();
        assert!(!error.contains("plain-key"));
    }

    #[test]
    fn a_saved_key_stays_with_its_server() {
        let mut settings = settings("https://one.example/v1", SAVED);
        remember_server(&mut settings, "custom");
        let address = |settings: &mut AppSettings, url: &str| {
            settings.post_process_provider_mut("custom").unwrap().base_url = url.into();
        };
        address(&mut settings, "https://one.example/v2");
        assert_eq!(place(&settings, "custom"), KeyPlace::Saved);
        address(&mut settings, "https://two.example/v1");
        remember_server(&mut settings, "custom");
        assert_eq!(place(&settings, "custom"), KeyPlace::OtherServer("https://one.example".into()));
        assert_eq!(api_key(&settings, "custom").unwrap(), "");
        address(&mut settings, "https://one.example:8443/v1");
        assert!(matches!(place(&settings, "custom"), KeyPlace::OtherServer(_)));
    }
}
