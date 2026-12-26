//! Transport-independent session reads for the phone and desktop apps: a session's stored messages
//! and live events as one list of entries, single messages in full, and what a send may hold.

pub mod broca_entries;
pub mod chat_list;
pub mod details;
pub mod page;
pub mod reply_method;
pub mod say;
pub mod say_text;
pub mod send;
pub mod simple;
pub mod source;
pub mod tool_input;
pub mod tool_times;
pub mod turn_end;
pub mod turns;
pub mod watches;
