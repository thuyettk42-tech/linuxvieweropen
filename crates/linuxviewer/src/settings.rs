//! Small JSON preferences file in the XDG config directory. Passwords are
//! never stored here.

use std::cell::RefCell;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// "system", "en" or "vi".
    pub language: String,
    pub remember_partners: bool,
    pub remember_password: bool,
    pub recent_partners: Vec<String>,
    pub share_clipboard: bool,
    pub smooth_scaling: bool,
    pub scroll_sensitivity: f64,
    /// Send Super/Alt+Tab style shortcuts to the remote computer while
    /// controlling it (uses the compositor's shortcut-inhibit protocol).
    pub forward_system_shortcuts: bool,
    pub show_remote_cursor: bool,
    pub enable_lan_direct: bool,
    pub chat_sidebar: bool,
    pub capture_folder: Option<String>,
    /// Lets the screen-cast portal reuse the last approved screen.
    pub portal_restore_token: Option<String>,
    /// Ask GitHub whether a newer LinuxViewer release exists.
    pub check_for_updates: bool,
    /// Newest release already announced by a desktop notification.
    pub notified_update: Option<String>,
    /// Frames per second of screen recordings: 10, 15 or 30.
    pub record_fps: u32,
    /// Recording quality: "small", "balanced" or "high".
    pub record_quality: String,
    /// Play the other computer's sound as soon as a session connects. Off by
    /// default so a support agent can focus on the screen.
    pub computer_audio_on_connect: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "system".into(),
            remember_partners: true,
            remember_password: true,
            recent_partners: Vec::new(),
            share_clipboard: true,
            smooth_scaling: true,
            scroll_sensitivity: 1.0,
            forward_system_shortcuts: true,
            show_remote_cursor: true,
            enable_lan_direct: true,
            chat_sidebar: false,
            capture_folder: None,
            portal_restore_token: None,
            check_for_updates: true,
            notified_update: None,
            record_fps: 15,
            record_quality: "balanced".into(),
            computer_audio_on_connect: false,
        }
    }
}

pub fn config_directory() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("linuxviewer")
}

pub fn data_directory() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("linuxviewer")
}

/// Logs live here (`$XDG_STATE_HOME/linuxviewer`).
pub fn state_directory() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("linuxviewer")
}

fn settings_path() -> PathBuf {
    config_directory().join("settings.json")
}

thread_local! {
    static SETTINGS: RefCell<Settings> = RefCell::new(load());
}

fn load() -> Settings {
    std::fs::read(settings_path()).map(|bytes| parse(&bytes)).unwrap_or_default()
}

/// Parses a settings file, falling back to defaults and clamping values.
fn parse(bytes: &[u8]) -> Settings {
    serde_json::from_slice::<Settings>(bytes)
        .ok()
        .map(|mut settings| {
            settings.recent_partners.truncate(10);
            settings.scroll_sensitivity = settings.scroll_sensitivity.clamp(0.25, 2.0);
            if ![10, 15, 30].contains(&settings.record_fps) {
                settings.record_fps = 15;
            }
            if !["small", "balanced", "high"].contains(&settings.record_quality.as_str()) {
                settings.record_quality = "balanced".into();
            }
            settings
        })
        .unwrap_or_default()
}

/// Reads the current settings (main thread).
pub fn get() -> Settings {
    SETTINGS.with(|s| s.borrow().clone())
}

/// Updates and persists the settings (main thread).
pub fn update(change: impl FnOnce(&mut Settings)) {
    SETTINGS.with(|s| {
        let mut settings = s.borrow_mut();
        change(&mut settings);
        if let Err(error) = save(&settings) {
            log::warn!("settings could not be saved: {error}");
        }
    });
}

/// Writes owner-only (0600 in a 0700 directory): the file holds customer IDs
/// and the screen-sharing restore token. Replaced atomically by rename.
fn save(settings: &Settings) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    let directory = config_directory();
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&directory)?;
    let bytes = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
    let temporary = directory.join("settings.json.tmp");
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temporary)?;
    // An existing temporary file keeps its old mode; tighten it explicitly.
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(&bytes)?;
    drop(file);
    std::fs::rename(&temporary, settings_path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_json_falls_back_to_defaults() {
        let settings = parse(b"not json");
        assert_eq!(settings.language, "system");
        assert!(settings.remember_partners);
    }

    #[test]
    fn missing_fields_use_defaults() {
        let settings = parse(br#"{"language":"vi"}"#);
        assert_eq!(settings.language, "vi");
        assert!(settings.share_clipboard);
        assert_eq!(settings.scroll_sensitivity, 1.0);
    }

    #[test]
    fn scroll_sensitivity_is_clamped() {
        assert_eq!(parse(br#"{"scrollSensitivity":99}"#).scroll_sensitivity, 2.0);
        assert_eq!(parse(br#"{"scrollSensitivity":0}"#).scroll_sensitivity, 0.25);
    }

    #[test]
    fn recording_options_fall_back_to_valid_values() {
        let settings = parse(br#"{"recordFps":24,"recordQuality":"ultra"}"#);
        assert_eq!(settings.record_fps, 15);
        assert_eq!(settings.record_quality, "balanced");
        let settings = parse(br#"{"recordFps":30,"recordQuality":"high"}"#);
        assert_eq!(settings.record_fps, 30);
        assert_eq!(settings.record_quality, "high");
    }

    #[test]
    fn recent_partners_are_truncated_to_ten() {
        let partners: Vec<String> = (0..25).map(|i| format!("\"{i}\"")).collect();
        let json = format!(r#"{{"recentPartners":[{}]}}"#, partners.join(","));
        assert_eq!(parse(json.as_bytes()).recent_partners.len(), 10);
    }

    #[test]
    fn serialization_round_trips() {
        let mut settings = Settings::default();
        settings.language = "en".into();
        settings.recent_partners = vec!["123 456 789".into()];
        let bytes = serde_json::to_vec(&settings).unwrap();
        let back = parse(&bytes);
        assert_eq!(back.language, "en");
        assert_eq!(back.recent_partners, settings.recent_partners);
    }
}
