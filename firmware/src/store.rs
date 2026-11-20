//! The offline queue's file on LittleFS (partition "queue", mounted at /q).

use std::io::Write;
use std::sync::{Arc, Mutex};

use esp_idf_svc::sys;
use log::{info, warn};
use pull_core::queue::{Queue, QueueStore};

const BASE: &str = "/q";
const FILE: &str = "/q/queue.bin";
const TMP: &str = "/q/queue.tmp";

pub struct FileStore;

impl QueueStore for FileStore {
    type Error = std::io::Error;

    fn load(&mut self) -> Result<Option<Vec<u8>>, Self::Error> {
        match std::fs::read(FILE) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Write a temporary file and rename it over the old one (atomic on LittleFS).
    fn save(&mut self, data: &[u8]) -> Result<(), Self::Error> {
        let mut f = std::fs::File::create(TMP)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(TMP, FILE)
    }
}

/// The queue shared by the main loop (adds shots) and the network thread (uploads).
pub type SharedQueue = Arc<Mutex<Queue>>;

pub fn open() -> SharedQueue {
    let base = std::ffi::CString::new(BASE).unwrap();
    let label = std::ffi::CString::new("queue").unwrap();
    // SAFETY: plain C call with two NUL-terminated strings that outlive it.
    let rc = unsafe { sys::board::pull_fs_mount(base.as_ptr(), label.as_ptr()) };
    if rc != sys::ESP_OK {
        warn!("LittleFS mount failed ({rc}); the queue lives in RAM only");
        return Arc::new(Mutex::new(Queue::new()));
    }
    let q = match Queue::load(&mut FileStore) {
        Ok(q) => q,
        Err(e) => {
            // Keep the unreadable file aside instead of overwriting shots.
            warn!("queue file unreadable ({e:?}); moved to /q/queue.bad");
            let _ = std::fs::rename(FILE, "/q/queue.bad");
            Queue::new()
        }
    };
    info!("queue: {} operation(s), {} shot(s) waiting", q.len(), q.queued_shots());
    Arc::new(Mutex::new(q))
}

/// Change the queue and persist it.
pub fn with<R>(q: &SharedQueue, f: impl FnOnce(&mut Queue) -> R) -> R {
    let mut g = q.lock().unwrap_or_else(|e| e.into_inner());
    let r = f(&mut g);
    if let Err(e) = g.save(&mut FileStore) {
        warn!("queue save failed: {e}");
    }
    r
}
