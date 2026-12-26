//! Text that parts share instead of each holding a copy.

use std::{fmt, hash::Hash, hash::Hasher, ops::Deref, sync::Arc};

use serde::{Serialize, Serializer};

/// A range of a shared text, read as a `&str`.
///
/// A command's output can be a few megabytes, and one page shows it in several
/// places: as a card, as what its Copy button takes, as the lines with
/// matches. Each of them is a range of the one text, so cloning a `Text` or
/// taking a part of it copies nothing. The whole text stays in memory as long
/// as any part of it does.
#[derive(Clone)]
pub struct Text {
    whole: Arc<str>,
    start: usize,
    end: usize,
}

impl Text {
    pub fn as_str(&self) -> &str {
        // Every constructor keeps the range inside the text, at characters.
        self.whole.get(self.start..self.end).unwrap_or_default()
    }

    /// `part` as a `Text`: a range of the text this one belongs to when `part`
    /// was cut from it, and a copy when it is from anywhere else.
    pub fn share(&self, part: &str) -> Self {
        let start = (part.as_ptr() as usize).checked_sub(self.whole.as_ptr() as usize);
        if let Some(start) = start
            && let Some(end) = start.checked_add(part.len())
            && self.whole.get(start..end).is_some()
        {
            return Self {
                whole: self.whole.clone(),
                start,
                end,
            };
        }
        part.into()
    }

    /// Whether both are ranges of one text in memory.
    pub fn shares_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.whole, &other.whole)
    }
}

impl From<Arc<str>> for Text {
    fn from(whole: Arc<str>) -> Self {
        let end = whole.len();
        Self {
            whole,
            start: 0,
            end,
        }
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Arc::<str>::from(text).into()
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Arc::<str>::from(text).into()
    }
}

impl From<&String> for Text {
    fn from(text: &String) -> Self {
        text.as_str().into()
    }
}

impl From<&Text> for Text {
    fn from(text: &Text) -> Self {
        text.clone()
    }
}

impl Default for Text {
    fn default() -> Self {
        "".into()
    }
}

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        self
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self)
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Text {}

impl Hash for Text {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for Text {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<Text> for str {
    fn eq(&self, other: &Text) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<Text> for &str {
    fn eq(&self, other: &Text) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<Text> for String {
    fn eq(&self, other: &Text) -> bool {
        self == other.as_str()
    }
}

impl Serialize for Text {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::Text;

    #[test]
    fn a_part_of_a_text_is_shared_and_anything_else_is_copied() {
        let whole = Text::from("north\nséjour\nsouth");
        let line = whole.lines().nth(1).unwrap();
        let shared = whole.share(line);
        assert_eq!(shared, "séjour");
        assert!(shared.shares_with(&whole));
        // A part of a part is still a range of the whole.
        let inner = shared.share(&shared[1..]);
        assert_eq!(inner, "éjour");
        assert!(inner.shares_with(&whole));

        let elsewhere = String::from("séjour");
        let copied = whole.share(&elsewhere);
        assert_eq!(copied, "séjour");
        assert!(!copied.shares_with(&whole));
        assert_eq!(whole.share(""), "");
        let end = whole.share(&whole[whole.len()..]);
        assert_eq!(end, "");
    }
}
