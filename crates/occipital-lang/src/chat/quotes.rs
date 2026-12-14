//! When a `say` message shows the message it answers.
//!
//! A message that answers the person's latest message needs no quote: the
//! person just wrote it, right above. So a `say` message that quotes the
//! person's latest message before it shows no quote, unless several messages
//! quote that same message, when each shows which one it answers.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// One message, as the quote rule reads it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Quoting {
    /// The item's id.
    pub id: String,
    /// The person's own message, which a later message may quote.
    #[serde(default)]
    pub person: bool,
    /// The row's message id, which a quote names.
    #[serde(default)]
    pub message_id: String,
    /// The message id this message quotes, from its verified quote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quotes: Option<String>,
}

/// The ids of the messages whose quote isn't shown, in chat order.
pub fn hidden_quotes(messages: &[Quoting]) -> Vec<String> {
    let mut quoted: HashMap<&str, usize> = HashMap::new();
    for message in messages {
        if let Some(quotes) = &message.quotes {
            *quoted.entry(quotes.as_str()).or_default() += 1;
        }
    }
    let mut latest_person: Option<&str> = None;
    let mut hidden = Vec::new();
    for message in messages {
        if message.person {
            latest_person = Some(&message.message_id);
            continue;
        }
        let Some(quotes) = message.quotes.as_deref() else {
            continue;
        };
        if Some(quotes) == latest_person && quoted.get(quotes) == Some(&1) {
            hidden.push(message.id.clone());
        }
    }
    hidden
}
