//! A call's input, with its members in the order the model wrote them.
//!
//! A page lists fields in that order. serde_json can keep it for every map
//! (`preserve_order`), but a Cargo feature holds for a whole build: it would
//! change the JSON that every other crate in an app writes.

use std::{
    collections::{HashMap, hash_map::Entry},
    fmt,
};

use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::{Map, Value, value::RawValue};

/// The members of a JSON object and the text it was read from.
#[derive(Default)]
pub(crate) struct Object<'a> {
    values: Map<String, Value>,
    /// Each name and its value exactly as written.
    written: Vec<(String, &'a str)>,
}

impl<'a> Object<'a> {
    /// None for a `text` that is not an object, or that no reader takes whole.
    pub(crate) fn read(text: &'a str) -> Option<Self> {
        let Written(written) = serde_json::from_str(text).ok()?;
        let values = written
            .iter()
            .map(|(name, text)| Some((name.clone(), serde_json::from_str(text).ok()?)))
            .collect::<Option<_>>()?;
        Some(Self { values, written })
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(name)
    }

    pub(crate) fn contains_key(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    /// The value's own text, for one that is shown as it was written.
    pub(crate) fn text(&self, name: &str) -> Option<&'a str> {
        let (_, text) = self.written.iter().find(|(known, _)| known == name)?;
        Some(text)
    }

    /// Take a member out, so that what is left is what nobody has read.
    pub(crate) fn remove(&mut self, name: &str) -> Option<Value> {
        self.written.retain(|(known, _)| known != name);
        self.values.remove(name)
    }

    /// Each name with its value, in the order written.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.written
            .iter()
            .filter_map(|(name, _)| Some((name.as_str(), self.values.get(name)?)))
    }

    /// Each name with its value and the value's own text, in the order written.
    pub(crate) fn into_members(mut self) -> impl Iterator<Item = (String, Value, &'a str)> {
        self.written.into_iter().filter_map(move |(name, text)| {
            let value = self.values.remove(&name)?;
            Some((name, value, text))
        })
    }
}

/// The texts of the items of a JSON array, each to be read on its own.
pub(crate) fn items(text: &str) -> Option<Vec<&str>> {
    let items: Vec<&RawValue> = serde_json::from_str(text).ok()?;
    Some(items.into_iter().map(RawValue::get).collect())
}

struct Written<'a>(Vec<(String, &'a str)>);

impl<'de: 'a, 'a> Deserialize<'de> for Written<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct InOrder;

        impl<'de> Visitor<'de> for InOrder {
            type Value = Vec<(String, &'de str)>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut members: Vec<(String, &'de str)> = Vec::new();
                let mut places: HashMap<String, usize> = HashMap::new();
                while let Some((name, value)) = map.next_entry::<String, &'de RawValue>()? {
                    // A name written twice keeps its first place and its last
                    // value.
                    match places.entry(name.clone()) {
                        Entry::Occupied(place) => {
                            if let Some(member) = members.get_mut(*place.get()) {
                                member.1 = value.get();
                            }
                        }
                        Entry::Vacant(place) => {
                            place.insert(members.len());
                            members.push((name, value.get()));
                        }
                    }
                }
                Ok(members)
            }
        }

        deserializer.deserialize_map(InOrder).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn members_keep_the_order_and_the_text_they_were_written_with() {
        let text = r#"{"zeta": 1.50, "alpha": { "b" : [1, 2], "a":null }, "zeta": 2, "é": "x"}"#;
        let mut object = Object::read(text).unwrap();
        let names: Vec<_> = object.iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["zeta", "alpha", "é"]);
        assert_eq!(object.get("zeta"), Some(&json!(2)));
        assert_eq!(object.text("alpha"), Some(r#"{ "b" : [1, 2], "a":null }"#));
        let inner = Object::read(object.text("alpha").unwrap()).unwrap();
        let names: Vec<_> = inner.iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["b", "a"]);

        assert_eq!(
            object.remove("alpha"),
            Some(json!({"a": null, "b": [1, 2]}))
        );
        assert!(!object.contains_key("alpha"));
        let left: Vec<_> = object.into_members().collect();
        assert_eq!(
            left,
            [
                ("zeta".into(), json!(2), "2"),
                ("é".into(), json!("x"), r#""x""#)
            ]
        );
    }

    #[test]
    fn only_a_whole_object_is_one() {
        for text in [
            "",
            "[1]",
            "7",
            "null",
            r#"{"a":1"#,
            r#"{"a":1} b"#,
            r#"{"a":}"#,
        ] {
            assert!(Object::read(text).is_none(), "{text}");
        }
        assert!(Object::read("{}").unwrap().iter().next().is_none());
        // One nested deeper than any reader goes is no object to show.
        let deep = format!(r#"{{"a":{}{}}}"#, "[".repeat(100_000), "]".repeat(100_000));
        assert!(Object::read(&deep).is_none());
        assert_eq!(
            items(r#"[ {"a": 1}, "b"]"#).unwrap(),
            [r#"{"a": 1}"#, r#""b""#]
        );
        assert!(items(r#"{"a":1}"#).is_none());
    }
}
