//! What the engine needs from the app around it: shared state, events, paths,
//! the settings store, the clipboard and the main thread. It mirrors the few
//! Tauri calls the engine was written against, so engine code stays close to
//! upstream while the screens are drawn by Rune.

use serde::Serialize;
use serde_json::Value;
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

pub const APP_NAME: &str = "Multitoad";
pub const APP_ID: &str = "app.multitoad.desktop";

#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl Error {
    pub fn new(message: impl fmt::Display) -> Self {
        Self(message.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

type Listener = Arc<dyn Fn(&str, &Value) + Send + Sync>;

#[derive(Default)]
struct Inner {
    state: RwLock<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>,
    listeners: RwLock<Vec<Listener>>,
}

/// Cheap to clone; every clone is the same app.
#[derive(Clone, Default)]
pub struct AppHandle(Arc<Inner>);

/// A value stored with [`AppHandle::manage`].
pub struct State<'a, T>(Arc<T>, PhantomData<&'a ()>);

impl<T> State<'_, T> {
    pub fn inner(&self) -> &T {
        &self.0
    }
}

impl<T> Deref for State<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> Clone for State<'_, T> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), PhantomData)
    }
}

impl AppHandle {
    /// Stores `value` for [`state`](Self::state). The first value of a type wins.
    pub fn manage<T: Send + Sync + 'static>(&self, value: T) -> bool {
        let mut state = self.0.state.write().unwrap_or_else(|e| e.into_inner());
        if state.contains_key(&TypeId::of::<T>()) {
            return false;
        }
        state.insert(TypeId::of::<T>(), Arc::new(value));
        true
    }

    pub fn try_state<T: Send + Sync + 'static>(&self) -> Option<State<'_, T>> {
        let state = self.0.state.read().unwrap_or_else(|e| e.into_inner());
        let value = state.get(&TypeId::of::<T>())?.clone();
        drop(state);
        Some(State(value.downcast().ok()?, PhantomData))
    }

    pub fn state<T: Send + Sync + 'static>(&self) -> State<'_, T> {
        self.try_state()
            .unwrap_or_else(|| panic!("{} is not set up yet", std::any::type_name::<T>()))
    }

    /// Calls `listener` for every event, on the thread that emitted it.
    pub fn listen(&self, listener: impl Fn(&str, &Value) + Send + Sync + 'static) {
        let mut listeners = self.0.listeners.write().unwrap_or_else(|e| e.into_inner());
        listeners.push(Arc::new(listener));
    }

    pub fn emit(&self, event: &str, payload: impl Serialize) -> Result<()> {
        let payload = serde_json::to_value(payload).map_err(Error::new)?;
        // Cloned so a listener may emit or listen without deadlocking.
        let listeners = self
            .0
            .listeners
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        for listener in listeners {
            listener(event, &payload);
        }
        Ok(())
    }

    /// Runs `f` on the main thread: at once when already there, else queued.
    pub fn run_on_main_thread(&self, f: impl FnOnce() + Send + 'static) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            if objc2::MainThreadMarker::new().is_some() {
                f();
            } else {
                dispatch2::DispatchQueue::main().exec_async(f);
            }
        }
        // shortcut: runs in place off macOS, give it a real queue when Windows is built.
        #[cfg(not(target_os = "macos"))]
        f();
        Ok(())
    }

    pub fn path(&self) -> Paths {
        Paths
    }

    pub fn clipboard(&self) -> Clipboard {
        Clipboard
    }

    /// The JSON store at `path`, relative to the app data folder.
    pub fn store(&self, path: impl AsRef<Path>) -> Result<Arc<Store>> {
        static STORES: Mutex<Option<HashMap<PathBuf, Arc<Store>>>> = Mutex::new(None);
        let path = self.path().app_data_dir()?.join(path);
        let mut stores = STORES.lock().unwrap_or_else(|e| e.into_inner());
        let stores = stores.get_or_insert_default();
        if let Some(store) = stores.get(&path) {
            return Ok(store.clone());
        }
        let store = Arc::new(Store::open(path.clone())?);
        stores.insert(path, store.clone());
        Ok(store)
    }
}

/// An event with a fixed name.
pub trait Event: Serialize + Sized {
    const NAME: &'static str;
    fn emit(self, app: &AppHandle) -> Result<()> {
        app.emit(Self::NAME, self)
    }
}

macro_rules! event {
    ($type:ty, $name:literal) => {
        impl $crate::host::Event for $type {
            const NAME: &'static str = $name;
        }
    };
}
pub(crate) use event;

pub enum BaseDirectory {
    Resource,
    AppData,
}

pub struct Paths;

impl Paths {
    pub fn home_dir(&self) -> Result<PathBuf> {
        dirs::home_dir().ok_or_else(|| Error::new("no home folder"))
    }

    pub fn app_data_dir(&self) -> Result<PathBuf> {
        // Lets checks run against a throwaway folder instead of real data.
        if let Some(dir) = std::env::var_os("MULTITOAD_DATA_DIR").filter(|dir| !dir.is_empty()) {
            return Ok(PathBuf::from(dir));
        }
        dirs::data_dir()
            .map(|dir| dir.join(APP_ID))
            .ok_or_else(|| Error::new("no app data folder"))
    }

    pub fn app_log_dir(&self) -> Result<PathBuf> {
        if std::env::var_os("MULTITOAD_DATA_DIR").is_some_and(|dir| !dir.is_empty()) {
            return Ok(self.app_data_dir()?.join("logs"));
        }
        if cfg!(target_os = "macos") {
            return Ok(self.home_dir()?.join("Library/Logs").join(APP_ID));
        }
        Ok(self.app_data_dir()?.join("logs"))
    }

    /// The bundle's Resources folder, or the source tree in a development build.
    fn resource_dir(&self) -> Result<PathBuf> {
        let exe = std::env::current_exe().map_err(Error::new)?;
        let dir = exe.parent().ok_or_else(|| Error::new("no app folder"))?;
        if let Some(contents) = dir.parent().filter(|_| dir.ends_with("Contents/MacOS")) {
            return Ok(contents.join("Resources"));
        }
        if cfg!(debug_assertions) {
            return Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        }
        Ok(dir.to_path_buf())
    }

    pub fn resolve(&self, path: impl AsRef<Path>, base: BaseDirectory) -> Result<PathBuf> {
        Ok(match base {
            BaseDirectory::Resource => self.resource_dir()?,
            BaseDirectory::AppData => self.app_data_dir()?,
        }
        .join(path))
    }
}

/// A JSON object kept in memory and written to disk on every change.
pub struct Store {
    path: PathBuf,
    values: Mutex<serde_json::Map<String, Value>>,
}

impl Store {
    fn open(path: PathBuf) -> Result<Self> {
        let values = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(values) => values,
                Err(e) => {
                    // Keep the unreadable file: the next write replaces it.
                    let kept = path.with_extension("unreadable.json");
                    log::error!("Couldn't read the settings ({e}); keeping a copy of the file");
                    std::fs::copy(&path, &kept).map_err(Error::new)?;
                    Default::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
            Err(e) => return Err(Error::new(e)),
        };
        Ok(Self {
            path,
            values: Mutex::new(values),
        })
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        let values = self.values.lock().unwrap_or_else(|e| e.into_inner());
        values.get(key).cloned()
    }

    /// Keeps the old value when the new one can't be written.
    pub fn set(&self, key: &str, value: Value) -> std::io::Result<()> {
        let mut values = self.values.lock().unwrap_or_else(|e| e.into_inner());
        if values.get(key) == Some(&value) {
            return Ok(());
        }
        let mut changed = values.clone();
        changed.insert(key.to_string(), value);
        self.save(&changed)
            .inspect_err(|e| log::error!("Couldn't save the settings: {e}"))?;
        *values = changed;
        Ok(())
    }

    /// Writes a sibling file first, so a crash can't leave half a file.
    fn save(&self, values: &serde_json::Map<String, Value>) -> std::io::Result<()> {
        use std::io::Write;
        let dir = self.path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)?;
        let partial = self.path.with_extension("partial");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&partial)?;
        file.write_all(&serde_json::to_vec_pretty(values)?)?;
        file.sync_all()?;
        std::fs::rename(partial, &self.path)
    }
}

/// A picture copied from the clipboard.
#[derive(Clone)]
pub struct Image(arboard::ImageData<'static>);

pub struct Clipboard;

impl Clipboard {
    fn open(&self) -> Result<arboard::Clipboard> {
        arboard::Clipboard::new().map_err(Error::new)
    }

    pub fn read_text(&self) -> Result<String> {
        self.open()?.get_text().map_err(Error::new)
    }

    pub fn write_text(&self, text: impl Into<String>) -> Result<()> {
        self.open()?.set_text(text.into()).map_err(Error::new)
    }

    pub fn read_image(&self) -> Result<Image> {
        self.open()?.get_image().map(Image).map_err(Error::new)
    }

    pub fn write_image(&self, image: &Image) -> Result<()> {
        self.open()?
            .set_image(image.0.clone())
            .map_err(Error::new)
    }

    pub fn clear(&self) -> Result<()> {
        self.open()?.clear().map_err(Error::new)
    }
}

/// Opens a file, folder or web address in its usual app.
pub fn open(target: impl AsRef<std::ffi::OsStr>) -> Result<()> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(opener)
        .arg(target)
        .spawn()
        .map_err(Error::new)?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// The shared Tokio runtime for engine work.
pub mod async_runtime {
    use super::OnceLock;
    use std::future::Future;
    use tokio::runtime::Runtime;
    use tokio::task::JoinHandle;

    fn runtime() -> &'static Runtime {
        static RUNTIME: OnceLock<Runtime> = OnceLock::new();
        RUNTIME.get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("start the async runtime")
        })
    }

    pub fn spawn<F>(future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        runtime().spawn(future)
    }

    pub fn spawn_blocking<T: Send + 'static>(
        f: impl FnOnce() -> T + Send + 'static,
    ) -> JoinHandle<T> {
        runtime().spawn_blocking(f)
    }

    pub fn block_on<F: Future>(future: F) -> F::Output {
        runtime().block_on(future)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_survives_reopening_and_keeps_an_unreadable_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/settings.json");
        let store = Store::open(path.clone()).unwrap();
        store.set("settings", serde_json::json!({"a": 1})).unwrap();
        // A folder in the way makes the next save fail; the old value stays.
        std::fs::create_dir(path.with_extension("partial")).unwrap();
        assert!(store.set("settings", serde_json::json!({"a": 2})).is_err());
        assert_eq!(store.get("settings"), Some(serde_json::json!({"a": 1})));
        std::fs::remove_dir(path.with_extension("partial")).unwrap();
        let reopened = Store::open(path.clone()).unwrap();
        assert_eq!(
            reopened.get("settings"),
            Some(serde_json::json!({"a": 1}))
        );

        std::fs::write(&path, "{broken").unwrap();
        assert_eq!(Store::open(path.clone()).unwrap().get("settings"), None);
        assert_eq!(
            std::fs::read_to_string(path.with_extension("unreadable.json")).unwrap(),
            "{broken"
        );
    }

    #[test]
    fn listeners_can_use_the_app_while_handling_an_event() {
        let app = AppHandle::default();
        app.manage(Mutex::new(Vec::<String>::new()));
        let handle = app.clone();
        app.listen(move |event, payload| {
            let seen = handle.state::<Mutex<Vec<String>>>();
            seen.lock().unwrap().push(format!("{event} {payload}"));
            if event == "first" {
                handle.emit("second", 2).unwrap();
            }
        });
        app.emit("first", 1).unwrap();
        let seen = app.state::<Mutex<Vec<String>>>();
        assert_eq!(*seen.lock().unwrap(), ["first 1", "second 2"]);
    }
}
