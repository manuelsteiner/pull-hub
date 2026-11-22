//! The last `/hub/state` and the beans' bag images on LittleFS (`/q`, next to
//! the queue), so a wake from deep sleep shows the beans and their bags at
//! once instead of "No beans yet" until Wi-Fi is back.
//!
//! - `state.json`: the body of the last state that parsed, written only when
//!   its version changes (flash wear).
//! - `bags/<bean id>-<hash>.png`: one PNG per bean, named by
//!   [`bag::cache_name`]; the hash changes with every upload, so a new image
//!   is a new file and the old one is deleted.

use std::collections::BTreeMap;
use std::sync::Arc;

use log::{info, warn};
use pull_core::api::HubState;
use pull_core::bag::{self, BagImage};
use pull_core::hub::Input;

const STATE: &str = "/q/state.json";
const STATE_TMP: &str = "/q/state.tmp";
const DIR: &str = "/q/bags";

/// Keep a state body that parsed (atomic: temporary file, then rename).
pub fn save_state(body: &[u8]) {
    let r = std::fs::write(STATE_TMP, body).and_then(|()| std::fs::rename(STATE_TMP, STATE));
    if let Err(e) = r {
        warn!("state cache: {e}");
    }
}

/// The last saved state, if any (a broken file is ignored).
pub fn load_state() -> Option<HubState> {
    let body = std::fs::read(STATE).ok()?;
    HubState::parse(&body).map_err(|e| warn!("state cache unreadable: {e}")).ok()
}

/// Cached file names in the bag directory.
fn files() -> Vec<String> {
    std::fs::read_dir(DIR)
        .map(|d| d.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect())
        .unwrap_or_default()
}

/// Every cached bag image, decoded (broken files are deleted).
pub fn load() -> Vec<(String, Arc<BagImage>)> {
    let mut out = Vec::new();
    for name in files() {
        let Some(id) = bag::cache_bean(&name) else { continue };
        let path = format!("{DIR}/{name}");
        match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| bag::decode_png(&b).map_err(|e| e.to_string())) {
            Ok(img) => out.push((id.to_owned(), Arc::new(img))),
            Err(e) => {
                warn!("bag {name}: {e}; deleted");
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    out
}

/// Bring the cache in line with the state's images: delete what is gone,
/// download what is new. `fetch` GETs a server path; `send` passes hub inputs
/// (a new image, or `None` when a bean lost its image).
pub fn sync(wanted: &[(String, String)], mut fetch: impl FnMut(&str) -> Result<Vec<u8>, String>, mut send: impl FnMut(Input)) {
    let _ = std::fs::create_dir_all(DIR);
    let want: BTreeMap<String, (&str, &str)> =
        wanted.iter().filter_map(|(id, path)| Some((bag::cache_name(id, path)?, (id.as_str(), path.as_str())))).collect();
    let have = files();
    for name in &have {
        if want.contains_key(name) {
            continue;
        }
        let _ = std::fs::remove_file(format!("{DIR}/{name}"));
        if let Some(id) = bag::cache_bean(name) {
            // Replaced images arrive below; only beans without one go blank.
            if !want.values().any(|(i, _)| *i == id) {
                send(Input::BagImage { bean_id: id.to_owned(), image: None });
            }
        }
    }
    for (name, (id, path)) in want {
        if have.contains(&name) {
            continue;
        }
        let png = match fetch(path) {
            Ok(b) => b,
            Err(e) => {
                warn!("bag for {id}: {e}");
                continue; // tried again with the next state
            }
        };
        match bag::decode_png(&png) {
            Ok(img) => {
                if let Err(e) = std::fs::write(format!("{DIR}/{name}"), &png) {
                    warn!("bag for {id}: not cached ({e})");
                }
                info!("bag for {id}: {}x{}", img.w, img.h);
                send(Input::BagImage { bean_id: id.to_owned(), image: Some(Arc::new(img)) });
            }
            Err(e) => warn!("bag for {id}: {e}"),
        }
    }
}
