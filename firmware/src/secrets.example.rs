// Copy to src/secrets.rs (git-ignored) and fill in. Copied into NVS on the
// first boot only; afterwards the setup page (system center, Setup) changes them.
pub const WIFI_SSID: &str = "";
pub const WIFI_PASSWORD: &str = "";
/// pull-web base URL, e.g. "http://192.168.100.11:8091" (staging: 8092).
pub const SERVER_URL: &str = "";
/// From pull-web: Settings, Hubs, New token (shown once).
pub const HUB_TOKEN: &str = "";
/// Update host for firmware updates, e.g. "https://updates.example.com"
/// (the hub fetches `<host>/hub/manifest.json`). Empty: no update checks.
pub const UPDATES_URL: &str = "";
