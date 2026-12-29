//! Turns Markdown into blocks of styled text: paragraphs, headings, lists,
//! code, tables and quotes, each with the words as a person reads them.
//!
//! An app that draws text natively needs three things a syntax tree doesn't
//! give it: plain words with styles over them, a way from a place in those
//! words back to the place in the source, and small steps while a reply is
//! still being written. This crate gives all three and draws nothing.
//!
//! - [`reply`] reads a stored reply, with its rich-reply tags.
//! - [`Growing`] reads a reply while it arrives, and says after each piece which
//!   blocks changed.
//! - [`document`] reads a whole Markdown file, where a tag is only text.
//!
//! Every offset is a count of UTF-8 bytes, always on a character's border.
#![forbid(unsafe_code)]
// The library runs inside apps, where a panic ends the app.
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod convert;
mod document;
mod growing;
mod text;

use std::ops::Range;

pub use document::{document, DOCUMENT_BLOCKS, DOCUMENT_BYTES, DOCUMENT_DEPTH};
pub use growing::{Change, Growing};
pub use text::{Style, Styled, Text, OBJECT};

/// A text as blocks, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Blocks {
    pub blocks: Vec<Block>,
    /// Where reading stopped, when the source is over a limit. For a document
    /// the last block holds the rest as plain text; for a reply the rest is
    /// left out, as the rich-reply library leaves it out.
    pub cut: Option<usize>,
}

/// One block of a text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Block {
    pub kind: Kind,
    /// Where the block stands in the source, marks included.
    pub source: Range<usize>,
}

/// What a block is. Later versions may add kinds.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    Paragraph(Text),
    /// A heading of level 1 to 6.
    Heading(u8, Text),
    Code {
        /// The first word after the opening fence, or empty.
        language: String,
        text: Text,
    },
    List {
        /// The first item's number, or `None` for a bullet list.
        start: Option<u64>,
        items: Vec<Item>,
    },
    Quote(Vec<Block>),
    Table {
        /// How each column is set. A row may have fewer cells.
        columns: Vec<Align>,
        head: Vec<Text>,
        rows: Vec<Vec<Text>>,
    },
    /// A line across the text.
    Rule,
    /// A rich-reply tag that stands on lines of its own. The rich-reply library
    /// checks and draws it from its `source`; this crate doesn't know which
    /// tags exist.
    Component {
        name: String,
        /// The closing tag hasn't arrived yet.
        open: bool,
        blocks: Vec<Block>,
    },
}

/// One item of a list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Item {
    /// Whether its box is checked, for an item that has one.
    pub task: Option<bool>,
    /// Where the item stands in the source, its bullet or number included.
    /// Empty for an item of a growing reply that has nothing in it yet.
    pub source: Range<usize>,
    pub blocks: Vec<Block>,
}

/// How a table's column is set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    None,
    Left,
    Center,
    Right,
}

/// Reads a stored reply by the rich-reply rules: a tag is a component, and the
/// source is read up to 256 KiB. A reply over the rich-reply library's other
/// limits, such as 65,536 characters of text, is read as a [`document`], since
/// that library gives up on it as a whole.
pub fn reply(source: &str) -> Blocks {
    let read = cortexkit_rich_ui_syntax::parse(source, cortexkit_rich_ui_syntax::Mode::Reply);
    if read.fallback {
        return document::markdown(convert::Convert::stored(source));
    }
    Blocks {
        blocks: convert::Convert::stored(source).blocks(&read.nodes),
        cut: read.shortened.then_some(read.parsed_bytes),
    }
}

impl Block {
    /// The block's texts in reading order, those of nested blocks included.
    pub fn texts(&self) -> Vec<&Text> {
        fn collect<'a>(block: &'a Block, out: &mut Vec<&'a Text>) {
            match &block.kind {
                Kind::Paragraph(text) | Kind::Heading(_, text) | Kind::Code { text, .. } => {
                    out.push(text)
                }
                Kind::List { items, .. } => {
                    for block in items.iter().flat_map(|item| &item.blocks) {
                        collect(block, out);
                    }
                }
                Kind::Quote(blocks) | Kind::Component { blocks, .. } => {
                    for block in blocks {
                        collect(block, out);
                    }
                }
                Kind::Table { head, rows, .. } => {
                    out.extend(head);
                    out.extend(rows.iter().flatten());
                }
                Kind::Rule => {}
            }
        }
        let mut out = Vec::new();
        collect(self, &mut out);
        out
    }

    /// How much of the block's words stands before `source`, counted over
    /// [`Block::texts`]. A block with no words of its own, such as a rule,
    /// counts none.
    pub fn shown(&self, source: usize) -> usize {
        self.texts().iter().map(|text| text.shown(source)).sum()
    }
}

/// The words that came from a range of the source, in one text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mark {
    /// The block's number.
    pub block: usize,
    /// The text's number in [`Block::texts`].
    pub text: usize,
    /// The words, in [`Text::as_str`].
    pub shown: Range<usize>,
}

/// The words that came from `source`, text by text in reading order: the way
/// back from a stored place, such as a note's, to what is drawn.
pub fn marks(blocks: &[Block], source: Range<usize>) -> Vec<Mark> {
    let first = blocks.partition_point(|block| block.source.end <= source.start);
    let mut out = Vec::new();
    for (number, block) in blocks.iter().enumerate().skip(first) {
        if block.source.start >= source.end {
            break;
        }
        for (index, text) in block.texts().into_iter().enumerate() {
            let shown = text.shown(source.start)..text.shown(source.end);
            if !shown.is_empty() {
                out.push(Mark {
                    block: number,
                    text: index,
                    shown,
                });
            }
        }
    }
    out
}

/// Where the words up to `source` end: the block, by its number, and how much
/// of its words is shown. With it an app maps a timeline over the source to
/// what it draws. `None` before the first block.
pub fn place(blocks: &[Block], source: usize) -> Option<(usize, usize)> {
    let after = blocks.partition_point(|block| block.source.start < source);
    let block = after.checked_sub(1)?;
    Some((block, blocks[block].shown(source)))
}

#[cfg(test)]
mod tests;

/// The README's example, run as a test.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
