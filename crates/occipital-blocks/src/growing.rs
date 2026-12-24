//! A reply that is still being written.

use std::sync::Arc;

use cortexkit_rich_ui_syntax::{DisplayNode, Mode, StreamParser};

use crate::convert::{before_breaks, columns, groups, is_block, is_break, Convert, Shape, Tree};
use crate::text::Text;
use crate::{Block, Blocks, Kind};

/// What one step changed, by the block's number. Apply them in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Change {
    /// Only the first `blocks` blocks are left.
    #[non_exhaustive]
    Cut { blocks: usize },
    /// A block that is new, always after all others.
    #[non_exhaustive]
    Put { block: usize },
    /// A block that is another one now, or changed anywhere inside.
    #[non_exhaustive]
    Replace { block: usize },
    /// A paragraph, heading or piece of code whose words and styles before `from`
    /// are the ones it had. From there on they are new.
    #[non_exhaustive]
    Words { block: usize, from: usize },
}

/// Reads a reply while it arrives, by the same rules as [`reply`](crate::reply).
///
/// Most pieces only touch the last block. A mark still open, such as `**` or the
/// first line of a possible table, is drawn as far as it is known; a code span,
/// a link or an inline tag shows up once it is complete. So words that stood
/// there once stay, though a block can become another kind: a line of dashes
/// makes a table of the line above it.
pub struct Growing {
    parser: StreamParser,
    source: String,
    nodes: Vec<Arc<DisplayNode>>,
    blocks: Vec<Block>,
    touched: usize,
}

impl Default for Growing {
    fn default() -> Self {
        Self::new()
    }
}

impl Growing {
    pub fn new() -> Self {
        Self {
            parser: StreamParser::new(Mode::Reply),
            source: String::new(),
            nodes: Vec::new(),
            blocks: Vec::new(),
            touched: 0,
        }
    }

    /// Everything received so far.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The blocks so far.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// How many pieces of words the last [`Growing::push`] wrote. An app's tests
    /// can hold it to a number that doesn't grow with the reply.
    pub fn touched(&self) -> usize {
        self.touched
    }

    /// Adds the next piece of the source.
    pub fn push(&mut self, more: &str) -> Vec<Change> {
        self.source.push_str(more);
        self.touched = 0;
        let Some(picture) = self.parser.feed(more.as_bytes()) else {
            return Vec::new();
        };
        let mut step = Step {
            convert: Convert::live(&self.source),
        };
        let changes = step.blocks(&self.nodes, &picture.nodes, &mut self.blocks);
        self.touched = step.convert.written;
        self.nodes = picture.nodes;
        changes
    }

    /// The reply is stored, and `whole` is its text, which can differ from what
    /// arrived. Gives its blocks, and what changed against those drawn so far.
    pub fn store(self, whole: &str) -> (Blocks, Vec<Change>) {
        let stored = crate::reply(whole);
        let mut changes = Vec::new();
        if stored.blocks.len() < self.blocks.len() {
            changes.push(Change::Cut {
                blocks: stored.blocks.len(),
            });
        }
        for (block, new) in stored.blocks.iter().enumerate() {
            changes.extend(change(block, self.blocks.get(block), new));
        }
        (stored, changes)
    }
}

/// What makes `new` of the block that stood at this number.
fn change(block: usize, old: Option<&Block>, new: &Block) -> Option<Change> {
    let Some(old) = old else {
        return Some(Change::Put { block });
    };
    match (&old.kind, &new.kind) {
        (Kind::Paragraph(old), Kind::Paragraph(new)) => words(block, new.changed_from(old)),
        (Kind::Heading(a, old), Kind::Heading(b, new)) if a == b => {
            words(block, new.changed_from(old))
        }
        (
            Kind::Code {
                language: a,
                text: old,
            },
            Kind::Code {
                language: b,
                text: new,
            },
        ) if a == b => words(block, new.changed_from(old)),
        (old, new) => (old != new).then_some(Change::Replace { block }),
    }
}

fn words(block: usize, from: Option<usize>) -> Option<Change> {
    from.map(|from| Change::Words { block, from })
}

/// What became of one block.
enum Became {
    /// It is as it was.
    Same,
    /// Its words changed from here on.
    Words(usize),
    /// Something inside it changed.
    Changed,
    /// It is another block, which has to be made anew.
    Other,
}

/// One step from an older picture to a newer one. The parser shares every
/// finished node between the two, so what is the same is never looked into.
struct Step<'s> {
    convert: Convert<'s>,
}

impl Step<'_> {
    fn blocks(
        &mut self,
        old: &[Arc<DisplayNode>],
        new: &[Arc<DisplayNode>],
        blocks: &mut Vec<Block>,
    ) -> Vec<Change> {
        let mut same = shared(old, new);
        if same == old.len() && same == new.len() {
            return Vec::new();
        }
        // Words beside each other are one paragraph, so it starts with the first.
        while same > 0 && !is_block(&new[same - 1]) {
            same -= 1;
        }
        let first = groups(&new[..same]).count();
        let mut rest = groups(&new[same..]);
        let mut changes = Vec::new();
        let mut done = first;
        if let (Some(a), Some(b)) = (old.get(same), new.get(same)) {
            let became = match is_block(a) && is_block(b) {
                true => self.block(a, b, &mut blocks[first]),
                false => Became::Other,
            };
            match became {
                Became::Other => {}
                became => {
                    changes.extend(match became {
                        Became::Words(from) => Some(Change::Words { block: first, from }),
                        Became::Changed => Some(Change::Replace { block: first }),
                        _ => None,
                    });
                    rest.next();
                    done += 1;
                }
            }
        }
        let before = blocks.split_off(done);
        for (index, group) in rest.enumerate() {
            let block = self.convert.block(group);
            changes.extend(change(done + index, before.get(index), &block));
            blocks.push(block);
        }
        if blocks.len() < done + before.len() {
            let blocks = blocks.len();
            changes.insert(0, Change::Cut { blocks });
        }
        changes
    }

    /// Takes one block a step further, if it is still the same one.
    fn block(
        &mut self,
        old: &Arc<DisplayNode>,
        new: &Arc<DisplayNode>,
        block: &mut Block,
    ) -> Became {
        let (a, b) = (old.children(), new.children());
        let became = match (old.shape(), new.shape(), &mut block.kind) {
            (Shape::Paragraph, Shape::Paragraph, Kind::Paragraph(text)) => {
                self.words(a, b, text, true)
            }
            (Shape::Heading(x), Shape::Heading(y), Kind::Heading(_, text)) if x == y => {
                self.words(a, b, text, true)
            }
            (
                Shape::Code { language: x, .. },
                Shape::Code { language: y, .. },
                Kind::Code { text, .. },
            ) if x == y => self.words(a, b, text, false),
            (Shape::List(x), Shape::List(y), Kind::List { items, .. }) if x == y => {
                let mut same = shared(a, b);
                if let (Some(old), Some(new)) = (a.get(same), b.get(same)) {
                    // The item goes on, behind its first block.
                    if shared(old.children(), new.children()) > 0 {
                        self.blocks(old.children(), new.children(), &mut items[same].blocks);
                        items[same].source = self.convert.range(new);
                        same += 1;
                    }
                }
                items.truncate(same);
                items.extend(self.convert.items(&b[same..]));
                Became::Changed
            }
            (Shape::Quote, Shape::Quote, Kind::Quote(blocks)) => self.inside(a, b, blocks),
            (
                Shape::Component {
                    name: x,
                    open: true,
                    ..
                },
                Shape::Component {
                    name: y,
                    open: true,
                    ..
                },
                Kind::Component { blocks, .. },
            ) if x == y => self.inside(a, b, blocks),
            (
                Shape::Table,
                Shape::Table,
                Kind::Table {
                    rows, columns: set, ..
                },
            ) if shared(a, b) > 0 => {
                let same = shared(a, b);
                rows.truncate(same - 1);
                rows.extend(b[same..].iter().map(|row| self.convert.row(row)));
                *set = columns(&self.convert.source[self.convert.range(new).start..]);
                Became::Changed
            }
            _ => Became::Other,
        };
        if !matches!(became, Became::Other) {
            block.source = self.convert.range(new);
        }
        became
    }

    fn inside(
        &mut self,
        old: &[Arc<DisplayNode>],
        new: &[Arc<DisplayNode>],
        blocks: &mut Vec<Block>,
    ) -> Became {
        match self.blocks(old, new, blocks).is_empty() {
            true => Became::Same,
            false => Became::Changed,
        }
    }

    fn words(
        &mut self,
        old: &[Arc<DisplayNode>],
        new: &[Arc<DisplayNode>],
        text: &mut Text,
        addresses: bool,
    ) -> Became {
        // A line break is drawn once something follows it.
        let (old, new) = (before_breaks(old), before_breaks(new));
        let mut same = shared(old, new);
        while same > 0 && is_break(&new[same - 1]) {
            same -= 1;
        }
        let starts = [old.get(same), new.get(same)];
        let Some(from) = starts
            .iter()
            .flatten()
            .map(|node| self.convert.range(*node).start)
            .min()
        else {
            return Became::Same;
        };
        let tail = text.cut(from);
        self.convert.words(&new[same..], text);
        if addresses {
            text.link_addresses(tail.at(), false);
        }
        match text.changed_since(&tail) {
            Some(from) => Became::Words(from),
            None => Became::Same,
        }
    }
}

/// How many nodes at the start the two pictures share.
fn shared(old: &[Arc<DisplayNode>], new: &[Arc<DisplayNode>]) -> usize {
    old.iter()
        .zip(new)
        .take_while(|(a, b)| Arc::ptr_eq(a, b))
        .count()
}
