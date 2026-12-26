//! Byte strings in JSON envelopes are standard base64 (RFC 4648 §4) with
//! padding. Decoding accepts only the canonical form, so every byte string has
//! exactly one accepted text.

use base64::{engine::general_purpose::STANDARD, Engine as _};

/// The bytes `text` encodes, or `None` when it is not canonical base64.
pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    STANDARD.decode(text).ok()
}

/// The canonical text of `bytes`. Only tests encode: they write the base64
/// members of the requests recorded in the FFI vectors.
#[cfg(test)]
pub(crate) fn encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_text_that_is_not_canonical() {
        for text in [
            "Zg", "Zg=", "Zg===", "Z===", "====", "Zh==", "Zm9=", "Zg==Zg==", "Zm9v\n", "Zm-v",
            "Zm_v", " Zm9v", "=Zm9",
        ] {
            assert_eq!(decode(text), None, "{text:?}");
        }
    }
}
