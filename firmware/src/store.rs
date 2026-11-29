//! The offline queues' files on LittleFS (partition "queue", mounted at /q):
//! shots in `queue.bin`, completed cleaning runs in `care.bin`. Two files, so
//! firmware from before the care log (0.1.48 and older) never reads a record
//! it does not know: after a rollback its shots still go out.

use std::io::Write;
use std::sync::{Arc, Mutex};

use esp_idf_svc::sys;
use log::{info, warn};
use pull_core::queue::{Queue, QueueStore};

const BASE: &str = "/q";

pub struct FileStore {
    file: &'static str,
    tmp: &'static str,
    bad: &'static str,
}

const SHOTS: FileStore = FileStore { file: "/q/queue.bin", tmp: "/q/queue.tmp", bad: "/q/queue.bad" };
const CARE: FileStore = FileStore { file: "/q/care.bin", tmp: "/q/care.tmp", bad: "/q/care.bad" };

impl QueueStore for FileStore {
    type Error = std::io::Error;

    fn load(&mut self) -> Result<Option<Vec<u8>>, Self::Error> {
        match std::fs::read(self.file) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Write a temporary file and rename it over the old one (atomic on LittleFS).
    fn save(&mut self, data: &[u8]) -> Result<(), Self::Error> {
        let mut f = std::fs::File::create(self.tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(self.tmp, self.file)
    }
}

/// The queue shared by the main loop (adds shots) and the network thread (uploads).
pub type SharedQueue = Arc<Mutex<Queue>>;

/// Mount the partition and load both queues: (shots, cleaning runs).
pub fn open() -> (SharedQueue, SharedQueue) {
    let base = std::ffi::CString::new(BASE).unwrap();
    let label = std::ffi::CString::new("queue").unwrap();
    // SAFETY: plain C call with two NUL-terminated strings that outlive it.
    let rc = unsafe { sys::board::pull_fs_mount(base.as_ptr(), label.as_ptr()) };
    if rc != sys::ESP_OK {
        warn!("LittleFS mount failed ({rc}); the queues live in RAM only");
        return (Arc::new(Mutex::new(Queue::new())), Arc::new(Mutex::new(Queue::new())));
    }
    let (shots, care) = (load(SHOTS), load(CARE));
    info!("queue: {} operation(s), {} shot(s) waiting; {} cleaning run(s)", shots.len(), shots.queued_shots(), care.len());
    (Arc::new(Mutex::new(shots)), Arc::new(Mutex::new(care)))
}

fn load(mut store: FileStore) -> Queue {
    match Queue::load(&mut store) {
        Ok(q) => q,
        Err(e) => {
            // Keep the unreadable file aside instead of overwriting what it holds.
            warn!("{} unreadable ({e:?}); moved to {}", store.file, store.bad);
            let _ = std::fs::rename(store.file, store.bad);
            Queue::new()
        }
    }
}

/// Change the shot queue and persist it.
pub fn with<R>(q: &SharedQueue, f: impl FnOnce(&mut Queue) -> R) -> R {
    with_file(q, SHOTS, f)
}

/// Change the cleaning-run queue and persist it.
pub fn with_care<R>(q: &SharedQueue, f: impl FnOnce(&mut Queue) -> R) -> R {
    with_file(q, CARE, f)
}

fn with_file<R>(q: &SharedQueue, mut store: FileStore, f: impl FnOnce(&mut Queue) -> R) -> R {
    let mut g = q.lock().unwrap_or_else(|e| e.into_inner());
    let r = f(&mut g);
    if let Err(e) = g.save(&mut store) {
        warn!("{} save failed: {e}", store.file);
    }
    r
}
