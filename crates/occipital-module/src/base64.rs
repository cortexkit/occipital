//! Standard base64 with padding (RFC 4648 §4), the encoding the runner contract
//! uses for file bytes: in `session.upload_append`, which this module sends, and
//! in `session.media_read` replies, which it reads.

use base64::{engine::general_purpose::STANDARD, Engine as _};

pub fn encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

/// The bytes `text` encodes, or `None` unless it is canonical padded base64. A
/// runner sends exactly that, so anything else is a malformed reply.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    STANDARD.decode(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anything_but_canonical_padded_base64_is_refused() {
        for text in [
            "Zg", "Zg=", "Zm9v=", "Z===", "Zg==Zm8=", "Zh==", "Zm9=", "Zm-v", "Zm9v\n",
        ] {
            assert_eq!(decode(text), None, "{text:?}");
        }
    }
}
