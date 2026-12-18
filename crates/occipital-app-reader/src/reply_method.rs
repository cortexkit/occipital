//! How a reply was meant to reach the person (llm-runner §9.28).
//!
//! A runner records, with each assistant message, the reply method of the
//! plan in force for the step that wrote it: `say`, when the agent answers
//! through prefrontal's `say` and its plain text is work notes, or `text`,
//! when its plain text is the agent's words to the person. The apps read each row by
//! the method recorded for it, never by today's plan, so a turn keeps its
//! meaning after the agent's persona changes. A message stored before the
//! runner recorded methods has none, and its method is unknown.

use serde_json::Value;

/// The member a row, a live frame and a baseline carry the method in.
/// Absent means unknown.
pub const REPLY_METHOD: &str = "replyMethod";

/// The method the agent answers through prefrontal's `say`.
pub const SAY: &str = "say";
/// The method whose plain text is the agent's words to the person.
pub const TEXT: &str = "text";

/// The method `value` names, when it is one this build knows. A method a
/// later contract adds reads as unknown, as the contract asks of readers.
pub fn method(value: &Value) -> Option<&'static str> {
    match value.as_str()? {
        SAY => Some(SAY),
        TEXT => Some(TEXT),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_the_two_known_methods_are_read() {
        assert_eq!(method(&json!("say")), Some(SAY));
        assert_eq!(method(&json!("text")), Some(TEXT));
        assert_eq!(method(&json!("voice")), None);
        assert_eq!(method(&json!(null)), None);
        assert_eq!(method(&json!({"say": null})), None);
    }
}
