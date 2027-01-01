//! Values in few bytes.
//!
//! A chat that is ready in memory is thousands of messages long, and a tree of
//! JSON values takes more than ten times the room of its words. So a message is
//! held as bytes and made into values again for the moment it is needed: its
//! values one after the other, each text with its length before it, compressed
//! against the chat's first messages. Member names, ids and tool names are much
//! the same in all of them, so they hardly take any room.

use std::hash::{DefaultHasher, Hash, Hasher};

use lz4_flex::block;
use serde_json::{Map, Number, Value};

/// How much of the chat's first messages the others are compressed against.
const SAMPLE: usize = 16 * 1024;

/// A short stand-in for some bytes or a name, to tell whether two are the same.
pub(super) fn print(of: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    hasher.finish()
}

#[derive(Debug)]
pub(super) struct Packed {
    bytes: Box<[u8]>,
    length: u32,
    /// It was compressed against the sample.
    by_sample: bool,
}

impl Packed {
    pub fn size(&self) -> usize {
        self.bytes.len()
    }
}

#[derive(Debug, Default)]
pub(super) struct Packer {
    sample: Vec<u8>,
}

impl Packer {
    fn is_learned(&self) -> bool {
        self.sample.len() >= SAMPLE
    }

    pub fn pack(&mut self, plain: &[u8]) -> Packed {
        let by_sample = self.is_learned();
        let bytes = match by_sample {
            true => block::compress_with_dict(plain, &self.sample),
            false => {
                self.sample.extend_from_slice(plain);
                if self.is_learned() {
                    self.sample.truncate(SAMPLE);
                    self.sample.shrink_to_fit();
                }
                block::compress(plain)
            }
        };
        Packed {
            bytes: bytes.into(),
            length: plain.len() as u32,
            by_sample,
        }
    }

    pub fn unpack(&self, packed: &Packed) -> Option<Vec<u8>> {
        let length = packed.length as usize;
        let plain = match packed.by_sample {
            true => block::decompress_with_dict(&packed.bytes, length, &self.sample),
            false => block::decompress(&packed.bytes, length),
        };
        plain.ok()
    }
}

#[derive(Default)]
pub(super) struct Writer(pub Vec<u8>);

impl Writer {
    pub fn number(&mut self, mut number: u64) {
        while number >= 0x80 {
            self.0.push(number as u8 | 0x80);
            number >>= 7;
        }
        self.0.push(number as u8);
    }

    pub fn flag(&mut self, flag: bool) {
        self.0.push(flag.into());
    }

    pub fn text(&mut self, text: &str) {
        self.number(text.len() as u64);
        self.0.extend_from_slice(text.as_bytes());
    }

    pub fn maybe<T>(&mut self, value: Option<T>, write: impl FnOnce(&mut Self, T)) {
        self.flag(value.is_some());
        if let Some(value) = value {
            write(self, value);
        }
    }

    pub fn map(&mut self, map: &Map<String, Value>) {
        self.number(map.len() as u64);
        for (name, value) in map {
            self.text(name);
            self.value(value);
        }
    }

    pub fn value(&mut self, value: &Value) {
        match value {
            Value::Null => self.0.push(0),
            Value::Bool(false) => self.0.push(1),
            Value::Bool(true) => self.0.push(2),
            Value::Number(number) => match (number.as_u64(), number.as_i64()) {
                (Some(number), _) => {
                    self.0.push(3);
                    self.number(number);
                }
                (None, Some(number)) => {
                    self.0.push(4);
                    self.number(number.unsigned_abs());
                }
                (None, None) => {
                    self.0.push(5);
                    let number = number.as_f64().unwrap_or_default();
                    self.0.extend_from_slice(&number.to_be_bytes());
                }
            },
            Value::String(text) => {
                self.0.push(6);
                self.text(text);
            }
            Value::Array(values) => {
                self.0.push(7);
                self.number(values.len() as u64);
                values.iter().for_each(|value| self.value(value));
            }
            Value::Object(map) => {
                self.0.push(8);
                self.map(map);
            }
        }
    }
}

/// Reads what a [`Writer`] wrote. `None` means that the bytes aren't that, which
/// can't happen to bytes that never left this process.
pub(super) struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    pub fn number(&mut self) -> Option<u64> {
        let mut number = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            number |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(number);
            }
        }
        None
    }

    pub fn flag(&mut self) -> Option<bool> {
        Some(self.byte()? != 0)
    }

    pub fn text(&mut self) -> Option<String> {
        let length = self.number()? as usize;
        let text = std::str::from_utf8(self.take(length)?).ok()?;
        Some(text.to_owned())
    }

    pub fn maybe<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<Option<T>> {
        match self.flag()? {
            true => read(self).map(Some),
            false => Some(None),
        }
    }

    pub fn many<T>(&mut self, mut read: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let count = self.number()?;
        (0..count).map(|_| read(self)).collect()
    }

    pub fn map(&mut self) -> Option<Map<String, Value>> {
        let members = self.many(|from| Some((from.text()?, from.value()?)))?;
        Some(members.into_iter().collect())
    }

    pub fn value(&mut self) -> Option<Value> {
        Some(match self.byte()? {
            0 => Value::Null,
            1 => Value::Bool(false),
            2 => Value::Bool(true),
            3 => self.number()?.into(),
            4 => 0i64.checked_sub_unsigned(self.number()?)?.into(),
            5 => {
                let bytes = self.take(8)?.try_into().ok()?;
                Number::from_f64(f64::from_be_bytes(bytes))?.into()
            }
            6 => self.text()?.into(),
            7 => self.many(Self::value)?.into(),
            8 => self.map()?.into(),
            _ => return None,
        })
    }
}
