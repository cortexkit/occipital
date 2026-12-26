//! How the follower's questions and Chat Views' answers look on the wire.
//!
//! The names of the operations and of their members stand here and nowhere
//! else.

use crate::follow::{Of, Target, What};
use crate::{Answer, View};
use serde_json::{Map, Value};

/// The most bytes `session.enqueue_user_message` takes: the whole request body
/// as JSON, `{method, params}` with its escapes. An older Chat Views takes 64
/// KiB; a refusal for size names its limit as `detail.maxBytes`.
pub const MAX_SEND_BYTES: usize = 1024 * 1024;

/// The operation to call and its members. The app adds `session` and
/// `harness`, the program the chat runs in.
pub fn request(what: &What) -> (&'static str, Map<String, Value>) {
    let mut members = Map::new();
    let mut set = |name: &str, value: Value| members.insert(name.to_owned(), value);
    let operation = match what {
        What::Watch {
            view,
            entries,
            after,
        } => {
            set("view", view_name(*view));
            set("count", (*entries).into());
            if let Some((log, after)) = after {
                set("log", log.as_str().into());
                set("after", (*after).into());
            }
            "session.chat_watch"
        }
        What::Read { view, entries, of } => {
            set("view", view_name(*view));
            match of {
                Of::Before(place) => {
                    set("before", place.as_str().into());
                    set("count", (*entries).into());
                }
                Of::From(place) => {
                    set("after", place.as_str().into());
                    set("count", (*entries).into());
                }
                Of::Around(Target::Entry(name) | Target::Message(name)) => {
                    set("around", name.as_str().into());
                    set("count", (*entries).into());
                }
                Of::Around(Target::Call(key)) => {
                    set("aroundCall", key.as_str().into());
                    set("count", (*entries).into());
                }
                Of::Entries(names) => {
                    set("ids", names.as_slice().into());
                }
            }
            "session.chat_read"
        }
    };
    (operation, members)
}

fn view_name(view: View) -> Value {
    match view {
        View::Full => "full".into(),
        View::Simple => "simple".into(),
    }
}

/// Reads what a watch or a read brought. The daemon may have put it into
/// `{"result": …}`. The error is for the log.
pub fn answer(bytes: &[u8]) -> Result<Answer, String> {
    serde_json::from_slice(bytes).or_else(|error| {
        let mut wrapped: Map<String, Value> =
            serde_json::from_slice(bytes).map_err(|_| error.to_string())?;
        match wrapped.remove("result") {
            Some(answer) => serde_json::from_value(answer).map_err(|error| error.to_string()),
            None => Err(error.to_string()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sent(what: What) -> (&'static str, Value) {
        let (name, members) = request(&what);
        (name, members.into())
    }

    #[test]
    fn a_watch_names_what_is_held_already() {
        let watch = |after| What::Watch {
            view: View::Simple,
            entries: 30,
            after,
        };
        assert_eq!(
            sent(watch(None)),
            ("session.chat_watch", json!({"view": "simple", "count": 30}))
        );
        assert_eq!(
            sent(watch(Some(("a".into(), 7)))),
            (
                "session.chat_watch",
                json!({"view": "simple", "count": 30, "log": "a", "after": 7})
            )
        );
    }

    #[test]
    fn a_read_names_one_part_of_the_chat() {
        let read = |of| {
            sent(What::Read {
                view: View::Full,
                entries: 30,
                of,
            })
        };
        let read_with = |member: &str, value: Value| {
            let mut members = json!({"view": "full", "count": 30});
            members[member] = value;
            ("session.chat_read", members)
        };
        assert_eq!(
            read(Of::Before("p".into())),
            read_with("before", "p".into())
        );
        assert_eq!(read(Of::From("p".into())), read_with("after", "p".into()));
        for target in [Target::Entry("e".into()), Target::Message("e".into())] {
            assert_eq!(read(Of::Around(target)), read_with("around", "e".into()));
        }
        let call = Of::Around(Target::Call("k".into()));
        assert_eq!(read(call), read_with("aroundCall", "k".into()));
        assert_eq!(
            read(Of::Entries(vec!["e".into(), "f".into()])),
            (
                "session.chat_read",
                json!({"view": "full", "ids": ["e", "f"]})
            )
        );
    }

    #[test]
    fn an_answer_is_read_bare_and_wrapped() {
        let bare = json!({"log": "a", "asOf": 3});
        let wrapped = json!({"result": bare});
        for body in [bare, wrapped] {
            let read = answer(body.to_string().as_bytes()).unwrap();
            assert_eq!((read.log.as_str(), read.as_of), ("a", 3));
        }
        for broken in ["", "[]", "{}", r#"{"result":{}}"#, r#"{"log":"a"}"#] {
            assert!(answer(broken.as_bytes()).is_err());
        }
    }
}
