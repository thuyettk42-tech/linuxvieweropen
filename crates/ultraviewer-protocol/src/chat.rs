//! Chat application messages for an authenticated peer route.

use crate::commands::CommandMessage;
use crate::multipart::{self, Limits};
use crate::util::utf16le;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatEvent {
    Message(String),
    Typing(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ChatError {
    #[error("chat text too large")]
    TextTooLarge,
    #[error("invalid chat encoding")]
    InvalidEncoding,
    #[error("invalid chat text")]
    InvalidText,
    #[error("chat text contains an unsupported delimiter")]
    UnsupportedDelimiter,
    #[error("malformed chat message")]
    MalformedMessage,
    #[error("chat payload could not be encoded")]
    Encoding,
}

/// Local resource budget in bytes, checked for both UTF-8 and UTF-16LE.
pub const MAXIMUM_TEXT_BYTES: usize = 32 * 1024;

fn chat_limits() -> Limits {
    Limits::new(MAXIMUM_TEXT_BYTES + 9, MAXIMUM_TEXT_BYTES, 2)
}

/// Form1.SendString: UTF-16LE "12|||<text>", relay format flag true.
pub fn viewer_to_host(text: &str) -> Result<CommandMessage, ChatError> {
    validate(text)?;
    // The Windows host uses an unlimited delimiter split and reads index1.
    if text.contains("|||") {
        return Err(ChatError::UnsupportedDelimiter);
    }
    Ok(CommandMessage { payload: utf16le(&format!("12|||{text}")), format_flag: true })
}

/// The Windows viewer sends these through the same Unicode SendString path.
pub fn viewer_to_host_typing(is_typing: bool) -> CommandMessage {
    CommandMessage { payload: utf16le(if is_typing { "29" } else { "30" }), format_flag: true }
}

/// clsRemoteClient.SendData: multipart [[12], UTF-16LE text].
pub fn host_to_viewer(text: &str) -> Result<Vec<u8>, ChatError> {
    validate(text)?;
    multipart::encode_with(&[vec![12u8], utf16le(text)], chat_limits()).map_err(|_| ChatError::Encoding)
}

pub fn host_to_viewer_typing(is_typing: bool) -> Vec<u8> {
    multipart::encode_with(&[vec![if is_typing { 29u8 } else { 30 }]], chat_limits()).expect("static payload")
}

/// Decode text already normalized from the relay's ANSI/Unicode flag into
/// UTF-8 by the host. Unrelated commands return None; malformed chat errors.
pub fn decode_host_payload(payload: &[u8]) -> Result<Option<ChatEvent>, ChatError> {
    if payload == b"29" {
        return Ok(Some(ChatEvent::Typing(true)));
    }
    if payload == b"30" {
        return Ok(Some(ChatEvent::Typing(false)));
    }
    let Some(body) = payload.strip_prefix(b"12|||") else { return Ok(None) };
    if body.len() > MAXIMUM_TEXT_BYTES {
        return Err(ChatError::TextTooLarge);
    }
    let text = std::str::from_utf8(body).map_err(|_| ChatError::InvalidEncoding)?;
    validate(text)?;
    if text.contains("|||") {
        return Err(ChatError::UnsupportedDelimiter);
    }
    Ok(Some(ChatEvent::Message(text.to_string())))
}

/// Decode the host-to-viewer multipart form after bounded multipart parsing.
pub fn decode_viewer_parts(parts: &[Vec<u8>]) -> Result<Option<ChatEvent>, ChatError> {
    let Some(&command) = parts.first().and_then(|p| p.first()) else { return Ok(None) };
    if ![12, 29, 30].contains(&command) {
        return Ok(None);
    }
    if !is_command_header(&parts[0]) {
        return Err(ChatError::MalformedMessage);
    }
    if command != 12 {
        // Extra parts after a typing flag carry nothing we use.
        return Ok(Some(ChatEvent::Typing(command == 29)));
    }
    // The text is the second part; later parts, if any, are not used.
    if parts.len() < 2 {
        return Err(ChatError::MalformedMessage);
    }
    let bytes = &parts[1];
    if bytes.len() > MAXIMUM_TEXT_BYTES {
        return Err(ChatError::TextTooLarge);
    }
    let text = strict_utf16le(bytes)?;
    // Some senders end the BSTR with a terminating NUL.
    let text = text.trim_end_matches('\0').to_string();
    validate(&text)?;
    Ok(Some(ChatEvent::Message(text)))
}

/// Accept the command part as one byte or as the same number widened to a
/// little-endian Int16 or Int32 (upper bytes zero). Clipboard and cursor
/// decoding already read only the first byte; requiring exactly one byte here
/// is the suspected reason replies from the Windows host never showed up.
fn is_command_header(part: &[u8]) -> bool {
    matches!(part.len(), 1 | 2 | 4) && part[1..].iter().all(|&b| b == 0)
}

/// Sizes and the first bytes of each part, for diagnosing messages that could
/// not be read. Shown only in logs on the person's own computer.
pub fn describe_parts(parts: &[Vec<u8>]) -> String {
    let items: Vec<String> = parts.iter().take(8).map(|part| format!("{}B[{}]", part.len(), hex_prefix(part))).collect();
    format!("{} parts: {}", parts.len(), items.join(" "))
}

pub fn describe_payload(payload: &[u8]) -> String {
    format!("{}B[{}]", payload.len(), hex_prefix(payload))
}

fn hex_prefix(bytes: &[u8]) -> String {
    bytes.iter().take(24).map(|b| format!("{b:02x}")).collect::<Vec<_>>().join("")
}

fn validate(text: &str) -> Result<(), ChatError> {
    if text.len() > MAXIMUM_TEXT_BYTES || text.encode_utf16().count() > MAXIMUM_TEXT_BYTES / 2 {
        return Err(ChatError::TextTooLarge);
    }
    // Preserve line breaks and tabs; reject BSTR terminators and other controls.
    if !text.chars().all(|c| c as u32 >= 32 || matches!(c as u32, 9 | 10 | 13)) {
        return Err(ChatError::InvalidText);
    }
    Ok(())
}

pub(crate) fn strict_utf16le(bytes: &[u8]) -> Result<String, ChatError> {
    if bytes.len() % 2 != 0 {
        return Err(ChatError::InvalidEncoding);
    }
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    // Unpaired surrogates are invalid; from_utf16 rejects them.
    String::from_utf16(&units).map_err(|_| ChatError::InvalidEncoding)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_nul_from_the_sender_is_ignored() {
        let parts = [vec![12u8], utf16le("hi\0")];
        assert_eq!(decode_viewer_parts(&parts).unwrap(), Some(ChatEvent::Message("hi".into())));
    }

    #[test]
    fn interior_nul_is_still_rejected() {
        let parts = [vec![12u8], utf16le("h\0i")];
        assert!(decode_viewer_parts(&parts).is_err());
    }

    #[test]
    fn widened_command_header_is_accepted() {
        let message = Some(ChatEvent::Message("xin chào".into()));
        assert_eq!(decode_viewer_parts(&[vec![12, 0], utf16le("xin chào")]).unwrap(), message);
        assert_eq!(decode_viewer_parts(&[vec![12, 0, 0, 0], utf16le("xin chào")]).unwrap(), message);
        assert_eq!(decode_viewer_parts(&[vec![29, 0]]).unwrap(), Some(ChatEvent::Typing(true)));
        assert_eq!(decode_viewer_parts(&[vec![30, 0, 0, 0]]).unwrap(), Some(ChatEvent::Typing(false)));
    }

    #[test]
    fn extra_trailing_parts_are_ignored() {
        let parts = [vec![12u8], utf16le("hi"), vec![]];
        assert_eq!(decode_viewer_parts(&parts).unwrap(), Some(ChatEvent::Message("hi".into())));
        assert_eq!(decode_viewer_parts(&[vec![29u8], vec![1]]).unwrap(), Some(ChatEvent::Typing(true)));
    }

    #[test]
    fn header_with_nonzero_upper_bytes_or_odd_width_is_rejected() {
        assert!(decode_viewer_parts(&[vec![12, 1], utf16le("hi")]).is_err());
        assert!(decode_viewer_parts(&[vec![12, 0, 0], utf16le("hi")]).is_err());
        assert!(decode_viewer_parts(&[vec![12, 0, 0, 0, 0, 0, 0, 0], utf16le("hi")]).is_err());
        assert!(decode_viewer_parts(&[vec![12u8]]).is_err());
    }

    #[test]
    fn single_byte_header_still_works() {
        let parts = [vec![12u8], utf16le("hello")];
        assert_eq!(decode_viewer_parts(&parts).unwrap(), Some(ChatEvent::Message("hello".into())));
        assert_eq!(decode_viewer_parts(&[vec![30u8]]).unwrap(), Some(ChatEvent::Typing(false)));
        assert_eq!(decode_viewer_parts(&[vec![7u8], vec![1]]).unwrap(), None);
    }

    #[test]
    fn describe_parts_lists_sizes_and_leading_bytes() {
        let text = describe_parts(&[vec![12], vec![0x41, 0x00]]);
        assert_eq!(text, "2 parts: 1B[0c] 2B[4100]");
        assert_eq!(describe_payload(b"12|||x"), "6B[31327c7c7c78]");
    }
}
