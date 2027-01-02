//! What is held of each stored message, and of each entry that was told.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use occipital_chat_list::{Entry, Kind, State};
use serde_json::{Map, Value};

use super::pack::{print, Packed, Packer, Reader, Writer};
use super::stored::{self, app_names, Facts};
use super::Message;
use crate::broca_entries::{JOINED, LIVE_ID};
use crate::source::Row;

/// A stored message. What is asked about it often stands beside its bytes.
#[derive(Debug)]
pub(super) struct Held {
    pub mid: Arc<str>,
    /// What it was called while it was written, if its row says so.
    pub live_id: Option<Box<str>>,
    packed: Packed,
    /// Of its display form, to tell whether the runner changed it.
    pub print: u64,
    /// The app's names for the person's messages in it.
    pub apps: Box<[Box<str>]>,
    /// The prints of its calls' keys.
    pub keys: Box<[u64]>,
    /// It is a module's message, or holds one.
    pub is_modules: bool,
    /// A record can still come for it.
    pub awaits: bool,
    /// How it was drawn last, if it stands in the list as drawing it anew
    /// would give it.
    pub settled: Option<Settled>,
}

#[derive(Debug)]
pub(super) struct Settled {
    /// The print of what the message was called while it was written.
    pub name: u64,
    /// The prints of its entries' names.
    pub ids: Box<[u64]>,
}

pub(super) fn display_print(display: &Value) -> u64 {
    let mut writer = Writer::default();
    writer.value(display);
    print(&writer.0)
}

/// Whether `display`, or a message in it, is a module's, which can have a record.
fn is_modules(display: &Value) -> bool {
    let is = |own: &Value| own["role"] == "user" && !own["clientMessageId"].is_string();
    match display[JOINED].as_array() {
        Some(joined) => joined.iter().any(is),
        None => is(display),
    }
}

impl Held {
    pub fn new(message: &Message, packer: &mut Packer) -> Self {
        let display = &message.row.display;
        let mut writer = Writer::default();
        write(&mut writer, message);
        let parts = display["parts"].as_array().into_iter().flatten();
        let keys = parts.filter_map(|part| part["callKey"].as_str());
        let waits =
            |facts: &Facts| facts.record.get(stored::AWAITS_RECORD) == Some(&Value::Bool(true));
        Self {
            mid: message.row.mid.as_str().into(),
            live_id: display[LIVE_ID].as_str().map(Into::into),
            packed: packer.pack(&writer.0),
            print: display_print(display),
            apps: app_names(display).map(Into::into).collect(),
            keys: keys.map(print).collect(),
            is_modules: is_modules(display),
            awaits: waits(&message.facts) || message.facts.joined.iter().any(waits),
            settled: None,
        }
    }

    /// About how many bytes it takes here, with its entries.
    pub fn size(&self) -> usize {
        size_of::<Self>() + self.packed.size() + 3 * size_of::<Drawn>()
    }

    pub fn message(&self, packer: &Packer) -> Option<Message> {
        read(&mut Reader(&packer.unpack(&self.packed)?))
    }
}

/// A row alone, without what is kept beside it.
pub(super) fn pack_row(row: &Row, packer: &mut Packer) -> Packed {
    let mut writer = Writer::default();
    write_row(&mut writer, row);
    packer.pack(&writer.0)
}

pub(super) fn unpack_row(packed: &Packed, packer: &Packer) -> Option<Row> {
    read_row(&mut Reader(&packer.unpack(packed)?))
}

fn write(to: &mut Writer, Message { row, facts }: &Message) {
    write_row(to, row);
    write_facts(to, facts);
}

fn write_row(to: &mut Writer, row: &Row) {
    to.text(&row.mid);
    to.maybe(row.ordinal, Writer::number);
    to.maybe(row.written_at, |to, at| to.number(at.cast_unsigned()));
    to.value(&row.display);
    to.number(row.results.len() as u64);
    for (call, mid) in &row.results {
        to.text(call);
        to.text(mid);
    }
    to.maybe(row.run.as_deref(), Writer::text);
}

fn read(from: &mut Reader) -> Option<Message> {
    let row = read_row(from)?;
    let facts = read_facts(from)?;
    Some(Message { row, facts })
}

fn read_row(from: &mut Reader) -> Option<Row> {
    Some(Row {
        mid: from.text()?,
        ordinal: from.maybe(Reader::number)?,
        written_at: from.maybe(|from| Some(from.number()?.cast_signed()))?,
        display: from.value()?,
        results: from.many(|from| Some((from.text()?, from.text()?)))?,
        run: from.maybe(Reader::text)?,
    })
}

fn write_facts(to: &mut Writer, facts: &Facts) {
    to.maybe(facts.turn.as_deref(), Writer::text);
    to.flag(facts.answers_ask);
    to.map(&facts.record);
    to.flag(facts.speaks_in_text);
    to.number(facts.joined.len() as u64);
    facts.joined.iter().for_each(|own| write_facts(to, own));
}

fn read_facts(from: &mut Reader) -> Option<Facts> {
    Some(Facts {
        turn: from.maybe(Reader::text)?,
        answers_ask: from.flag()?,
        record: from.map()?,
        speaks_in_text: from.flag()?,
        joined: from.many(read_facts)?,
    })
}

/// What is kept beside the chat for a call, such as its record.
#[derive(Debug)]
pub(super) struct Beside {
    packed: Packed,
    pub print: u64,
    /// The call's key, where notices rode its result.
    pub ridden: Option<Box<str>>,
}

impl Beside {
    pub fn new(key: &str, facts: &Map<String, Value>, packer: &mut Packer) -> Self {
        let mut writer = Writer::default();
        writer.map(facts);
        Self {
            packed: packer.pack(&writer.0),
            print: print(&writer.0),
            ridden: facts.contains_key("notices").then(|| key.into()),
        }
    }

    pub fn facts(&self, packer: &Packer) -> Option<Map<String, Value>> {
        Reader(&packer.unpack(&self.packed)?).map()
    }
}

/// Where an entry stands. Nearly all places are a message's number and a slot
/// ([`stored::place`]), which sort as their text does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Slot(u32, u32),
    Text(Box<str>),
}

impl From<&str> for Place {
    fn from(text: &str) -> Self {
        let slot = || {
            let (message, slot) = text.split_once('.')?;
            let place = Self::Slot(message.parse().ok()?, slot.parse().ok()?);
            (place.to_string() == text).then_some(place)
        };
        slot().unwrap_or_else(|| Self::Text(text.into()))
    }
}

impl fmt::Display for Place {
    fn fmt(&self, to: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Slot(message, slot) => write!(to, "{message:010}.{slot:05}"),
            Self::Text(text) => to.write_str(text),
        }
    }
}

impl Place {
    /// The number of the message that stands there.
    pub fn message(&self) -> Option<u64> {
        match self {
            Self::Slot(message, _) => Some((*message).into()),
            Self::Text(text) => stored::ordinal(text),
        }
    }

    /// Below everything that is stored.
    pub fn is_below(&self) -> bool {
        matches!(self, Self::Text(text) if text.starts_with('~'))
    }
}

impl Ord for Place {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Slot(a, b), Self::Slot(c, d)) if (*b).max(*d) < 100_000 => (a, b).cmp(&(c, d)),
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            _ => self.to_string().cmp(&other.to_string()),
        }
    }
}

impl PartialOrd for Place {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// An entry's name: its message's and the number of its block, or what stands
/// there instead.
#[derive(Clone, Debug)]
struct Id {
    message: Arc<str>,
    block: Block,
}

#[derive(Clone, Debug)]
enum Block {
    Number(u32),
    Rest(Box<str>),
}

impl fmt::Display for Id {
    fn fmt(&self, to: &mut fmt::Formatter) -> fmt::Result {
        to.write_str(&self.message)?;
        match &self.block {
            Block::Number(number) => write!(to, "#{number}"),
            Block::Rest(rest) => to.write_str(rest),
        }
    }
}

/// An entry of a stored message as it was told. What it says is made from its
/// message again when somebody asks.
#[derive(Debug)]
pub(super) struct Drawn {
    id: Id,
    pub place: Place,
    pub rev: u64,
    /// Of everything else an app gets of it.
    pub print: u64,
    /// The print of its call's key, or 0.
    pub call: u64,
    /// The print of its turn.
    pub turn: u64,
    pub ordinal: u64,
    pub kind: Kind,
    pub state: State,
    pub simple: bool,
    /// Thinking without a word, which no app draws.
    pub is_empty: bool,
}

/// The print of a call's key, or 0 without one.
pub(super) fn key_print(entry: &Entry) -> u64 {
    let key = entry.content.get("callKey").and_then(Value::as_str);
    key.filter(|key| !key.is_empty()).map_or(0, print)
}

/// Of what an app gets of an entry, but for its version.
pub(super) fn entry_print(entry: &Entry) -> u64 {
    let mut writer = Writer::default();
    writer.map(&entry.content);
    let Entry {
        id, kind, place, ..
    } = entry;
    let (state, simple) = (entry.state, entry.simple);
    let of = (&entry.turn, &entry.message, entry.ordinal, &entry.part);
    print((id, kind, place, state, simple, of, entry.at_ms, writer.0))
}

impl Drawn {
    /// `mid` is the name of its message, which most names begin with.
    pub fn new(entry: &Entry, print_of: u64, mid: Option<&Arc<str>>) -> Self {
        let id = match mid.and_then(|mid| Some((mid, entry.id.strip_prefix(&**mid)?))) {
            Some((mid, rest)) => {
                let number = rest.strip_prefix('#').and_then(|rest| rest.parse().ok());
                let number = number.filter(|number| format!("#{number}") == rest);
                Id {
                    message: mid.clone(),
                    block: number.map_or_else(|| Block::Rest(rest.into()), Block::Number),
                }
            }
            None => Id {
                message: entry.id.as_str().into(),
                block: Block::Rest("".into()),
            },
        };
        Self {
            id,
            place: entry.place.as_str().into(),
            rev: entry.rev,
            print: print_of,
            call: key_print(entry),
            turn: turn_print(entry.turn.as_deref()),
            ordinal: entry.ordinal.unwrap_or(0),
            kind: entry.kind,
            state: entry.state,
            simple: entry.simple,
            is_empty: super::empty_thinking(entry),
        }
    }

    pub fn id(&self) -> String {
        self.id.to_string()
    }

    /// Whether `id` is the print of its name.
    pub fn is_named(&self, id: u64) -> bool {
        print(self.id()) == id
    }
}

pub(super) fn turn_print(turn: Option<&str>) -> u64 {
    turn.map_or(0, print)
}

/// The prints of these entries' names.
pub(super) fn prints(entries: &[Entry]) -> HashSet<u64> {
    entries.iter().map(|entry| print(&entry.id)).collect()
}
