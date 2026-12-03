//! UltraViewer-compatible protocol engine for LinuxViewer.
//!
//! This is a Rust port of the `UltraViewerProtocol` Swift module from
//! MacViewer. Wire formats, limits and session state machines follow the
//! original implementation; byte-level fixtures from its test suite are
//! reproduced under `tests/`.

pub mod audio;
pub mod chat;
pub mod clipboard;
pub mod commands;
pub mod crypto;
pub mod cursor;
pub mod dictionary;
pub mod direct;
pub mod file_transfer;
pub mod frame;
pub mod host;
pub mod input;
pub mod login;
pub mod lookup;
pub mod multipart;
pub mod registration;
pub mod relay;
pub mod screen;
pub mod session;
pub mod transport;
pub mod zstd;

mod jpeg;
mod tls;
pub use tls::trust_system_roots;
mod util;

pub use audio::{ComputerAudioMessage, G722Decoder};
pub use commands::{RemoteControlCommands, RemoteMonitor, SideSwitchRequest};
pub use cursor::{CursorFile, CursorMessage};
pub use input::{KeyboardKind, KeyboardMessage, MouseButton, MouseMessage};
pub use registration::{CaptchaChallenge, ClientRegistrationReply, ClientRegistrationRequest};
pub use relay::RelayIPv4Address;
pub use screen::{ModernScreenBitmap, ModernScreenRenderer, ScreenRegion};

/// Version advertised by this client, matching the reference implementation.
pub const CLIENT_VERSION: &str = "6.6.133";

static SERVER_SAYS_OUTDATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether UltraViewer's server, in any registration since start-up, flagged
/// [`CLIENT_VERSION`] as an old version: the early sign that the server may
/// soon refuse it and this client needs a newer advertised version.
pub fn server_reports_outdated_client() -> bool {
    SERVER_SAYS_OUTDATED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Records the registration reply's old-version flag (viewer and host).
pub(crate) fn note_registration(reply: &ClientRegistrationReply) {
    if reply.requests_old_version_warning() {
        if !SERVER_SAYS_OUTDATED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            log::warn!("UltraViewer's server reports that version {CLIENT_VERSION} is out of date");
        }
    } else {
        log::debug!("UltraViewer's server accepts version {CLIENT_VERSION} as current");
    }
}
/// Default UltraViewer command service.
pub const COMMAND_HOST: &str = "functions3.ultraviewer.net";

#[cfg(test)]
mod outdated_tests {
    use super::*;

    #[test]
    fn server_old_version_flag_is_remembered() {
        let current = ClientRegistrationReply::parse(b"3:2112:42:192.0.2.2::0::-1:ignored::").unwrap();
        note_registration(&current);
        assert!(!server_reports_outdated_client());
        let old = ClientRegistrationReply::parse(b"3:2112:42:192.0.2.2::1::-1:ignored::").unwrap();
        note_registration(&old);
        assert!(server_reports_outdated_client());
        note_registration(&current);
        assert!(server_reports_outdated_client(), "stays set for the rest of the run");
    }
}
