//! Makes blocks from a syntax tree: the one of a stored reply, the provisional
//! one of a reply still being written, or a document's.

use std::ops::Range;
use std::sync::Arc;

use cortexkit_rich_ui_syntax::{Display, DisplayNode, Kind as Syntax, Markdown, Node, Span};

use crate::text::{Style, Text, OBJECT};
use crate::{Align, Block, Item, Kind};

/// A node of either tree, as this crate reads it.
pub(crate) enum Shape<'a> {
    Paragraph,
    Heading(u8),
    /// Code whose text stands here, unless it stands in children.
    Code {
        language: &'a str,
        text: &'a str,
    },
    Rule,
    Quote,
    List(Option<u64>),
    Item,
    Task(bool),
    Table,
    Row,
    Cell,
    /// A style over the node's children.
    Styled(Style),
    CodeSpan(&'a str),
    /// An address without words of its own, so it is its own words.
    Address(&'a str),
    Text(&'a str),
    SoftBreak,
    HardBreak,
    Component {
        name: &'a str,
        block: bool,
        open: bool,
    },
    Reference(Option<&'a str>),
    /// A kind this version doesn't know: its children are drawn in its place.
    Unknown,
}

pub(crate) trait Tree: Sized {
    fn shape(&self) -> Shape<'_>;
    fn span(&self) -> Span;
    fn children(&self) -> &[Self];
}

impl Tree for Node {
    fn shape(&self) -> Shape<'_> {
        match &self.kind {
            Syntax::Markdown(markdown) => match markdown {
                Markdown::Paragraph => Shape::Paragraph,
                Markdown::Heading(level) => Shape::Heading(*level),
                Markdown::ThematicBreak => Shape::Rule,
                Markdown::CodeBlock { language, text } => Shape::Code { language, text },
                Markdown::Code(text) => Shape::CodeSpan(text),
                Markdown::Quote => Shape::Quote,
                Markdown::List { start } => Shape::List(*start),
                Markdown::Item => Shape::Item,
                Markdown::Task(checked) => Shape::Task(*checked),
                Markdown::Table => Shape::Table,
                Markdown::TableHead | Markdown::TableRow => Shape::Row,
                Markdown::TableCell => Shape::Cell,
                Markdown::Emphasis => Shape::Styled(Style::Emphasis),
                Markdown::Strong => Shape::Styled(Style::Strong),
                Markdown::Strikethrough => Shape::Styled(Style::Strikethrough),
                Markdown::Link {
                    destination,
                    image: false,
                    ..
                } if self.children.is_empty() => Shape::Address(destination),
                Markdown::Link {
                    destination, image, ..
                } => Shape::Styled(link(Some(destination), *image)),
                Markdown::SoftBreak => Shape::SoftBreak,
                Markdown::HardBreak => Shape::HardBreak,
                _ => Shape::Unknown,
            },
            Syntax::Text(text) | Syntax::Literal(text) => Shape::Text(text),
            Syntax::Reference { n } => Shape::Reference(Some(n)),
            Syntax::Tag { name, block, .. } => Shape::Component {
                name,
                block: *block,
                open: false,
            },
            _ => Shape::Unknown,
        }
    }
    fn span(&self) -> Span {
        self.span
    }
    fn children(&self) -> &[Self] {
        &self.children
    }
}

impl Tree for Arc<DisplayNode> {
    fn shape(&self) -> Shape<'_> {
        match &self.kind {
            Display::Paragraph => Shape::Paragraph,
            Display::Heading(level) => Shape::Heading(*level),
            Display::ThematicBreak => Shape::Rule,
            Display::CodeBlock { language } => Shape::Code { language, text: "" },
            Display::Quote => Shape::Quote,
            Display::List { start } => Shape::List(*start),
            Display::Item => Shape::Item,
            Display::Task(checked) => Shape::Task(*checked),
            Display::Table => Shape::Table,
            Display::TableHead | Display::TableRow => Shape::Row,
            Display::TableCell => Shape::Cell,
            Display::Emphasis => Shape::Styled(Style::Emphasis),
            Display::Strong => Shape::Styled(Style::Strong),
            Display::Strikethrough => Shape::Styled(Style::Strikethrough),
            Display::Code(text) => Shape::CodeSpan(text),
            Display::Link { image } => Shape::Styled(link(None, *image)),
            Display::Text(text) | Display::Literal(text) => Shape::Text(text),
            Display::SoftBreak => Shape::SoftBreak,
            Display::HardBreak => Shape::HardBreak,
            Display::Tag { name, block, .. } => Shape::Component {
                name,
                block: *block,
                open: false,
            },
            Display::OpenTag { name, .. } => Shape::Component {
                name,
                block: true,
                open: true,
            },
            Display::PendingReference => Shape::Reference(None),
            _ => Shape::Unknown,
        }
    }
    fn span(&self) -> Span {
        self.span
    }
    fn children(&self) -> &[Self] {
        &self.children
    }
}

fn link(to: Option<&str>, image: bool) -> Style {
    let to = to.map(str::to_owned);
    match image {
        true => Style::Image { to },
        false => Style::Link { to, bare: false },
    }
}

/// Whether the node stands for a block of its own. The others are words, and
/// neighbours of them make a paragraph together.
pub(crate) fn is_block<T: Tree>(node: &T) -> bool {
    matches!(
        node.shape(),
        Shape::Paragraph
            | Shape::Heading(_)
            | Shape::Code { .. }
            | Shape::Rule
            | Shape::Quote
            | Shape::List(_)
            | Shape::Table
            | Shape::Component { block: true, .. }
    )
}

pub(crate) fn is_break<T: Tree>(node: &T) -> bool {
    matches!(node.shape(), Shape::SoftBreak)
}

/// The nodes without the line breaks after them: nothing stands there yet, or
/// it became a block of its own.
pub(crate) fn before_breaks<T: Tree>(nodes: &[T]) -> &[T] {
    let ends = nodes
        .iter()
        .rev()
        .take_while(|node| is_break(*node))
        .count();
    &nodes[..nodes.len() - ends]
}

pub(crate) struct Convert<'s> {
    pub(crate) source: &'s str,
    /// The reply is still being written: addresses aren't settled, and a list
    /// item's box comes as text.
    live: bool,
    /// File authors often wrap prose at a fixed width. In chat the line
    /// ending belongs to the reply, even when it uses the fallback parser.
    pub(crate) soft_break: &'static str,
    /// Pieces of words written so far.
    pub(crate) written: usize,
}

impl<'s> Convert<'s> {
    pub(crate) fn stored(source: &'s str) -> Self {
        Self {
            source,
            live: false,
            soft_break: "\n",
            written: 0,
        }
    }

    pub(crate) fn live(source: &'s str) -> Self {
        Self {
            live: true,
            ..Self::stored(source)
        }
    }

    /// Where a node stands, in whole characters. While a reply is being written,
    /// the parser can place the text of an unfinished tag that runs over several
    /// indented lines a few bytes too early, even inside a character.
    pub(crate) fn range<T: Tree>(&self, node: &T) -> Range<usize> {
        let border = |mut at: usize| {
            at = at.min(self.source.len());
            while !self.source.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        let start = border(node.span().start);
        start..border(node.span().end).max(start)
    }

    pub(crate) fn blocks<T: Tree>(&mut self, nodes: &[T]) -> Vec<Block> {
        let mut out = Vec::new();
        for group in groups(nodes) {
            out.push(self.block(group));
        }
        out
    }

    /// The block of one group [`groups`] made.
    pub(crate) fn block<T: Tree>(&mut self, group: &[T]) -> Block {
        let first = &group[0];
        let start = self.range(first).start;
        let source = start..self.range(&group[group.len() - 1]).end.max(start);
        let kind = match first.shape() {
            Shape::Paragraph => Kind::Paragraph(self.text(first.children())),
            Shape::Heading(level) => Kind::Heading(level, self.text(first.children())),
            Shape::Rule => Kind::Rule,
            Shape::Code { language, text } => {
                let mut code = Text::default();
                let children = first.children();
                if children.is_empty() {
                    self.code(text, self.range(first), &mut code);
                }
                self.words(children, &mut code);
                Kind::Code {
                    language: language.to_owned(),
                    text: code,
                }
            }
            Shape::Quote => Kind::Quote(self.blocks(first.children())),
            Shape::List(start) => Kind::List {
                start,
                items: self.items(first.children()),
            },
            Shape::Table => {
                let mut rows = first
                    .children()
                    .iter()
                    .map(|row| self.row(row))
                    .collect::<Vec<_>>();
                Kind::Table {
                    columns: columns(&self.source[source.start..]),
                    head: match rows.is_empty() {
                        true => Vec::new(),
                        false => rows.remove(0),
                    },
                    rows,
                }
            }
            Shape::Component {
                name,
                block: true,
                open,
            } => Kind::Component {
                name: name.to_owned(),
                open,
                blocks: self.blocks(first.children()),
            },
            _ => Kind::Paragraph(self.text(group)),
        };
        Block { kind, source }
    }

    pub(crate) fn items<T: Tree>(&mut self, nodes: &[T]) -> Vec<Item> {
        nodes.iter().map(|node| self.item(node)).collect()
    }

    fn item<T: Tree>(&mut self, node: &T) -> Item {
        let children = node.children();
        let mut item = Item {
            task: task(children),
            source: self.range(node),
            blocks: self.blocks(children),
        };
        if let (
            true,
            Some(Block {
                kind: Kind::Paragraph(text),
                ..
            }),
        ) = (self.live, item.blocks.first_mut())
        {
            item.task = item.task.or_else(|| self.written_box(text));
        }
        item
    }

    /// Takes the box off the front of a live item's words, where a stored reply
    /// has none.
    fn written_box(&self, text: &mut Text) -> Option<bool> {
        let checked = match text.as_str().get(..4)? {
            "[ ] " => false,
            "[x] " | "[X] " => true,
            _ => return None,
        };
        let own = text.source(0..4)?;
        if self.source.get(own.clone()) != text.as_str().get(..4)
            || self.source[..own.start].ends_with('\\')
        {
            return None;
        }
        text.drop_first(4);
        Some(checked)
    }

    pub(crate) fn row<T: Tree>(&mut self, node: &T) -> Vec<Text> {
        node.children()
            .iter()
            .map(|cell| self.text(cell.children()))
            .collect()
    }

    pub(crate) fn text<T: Tree>(&mut self, nodes: &[T]) -> Text {
        let mut out = Text::default();
        self.words(before_breaks(nodes), &mut out);
        out.link_addresses(0, !self.live);
        out
    }

    /// Code that stands in a node of its own, with its fences and what stands
    /// before its lines still in the span.
    fn code(&mut self, text: &str, span: Range<usize>, out: &mut Text) {
        let first_line = self.source[span.clone()]
            .find('\n')
            .map_or(span.end, |at| span.start + at + 1);
        out.push(text, first_line..span.end, self.source);
        self.written += 1;
    }

    pub(crate) fn words<T: Tree>(&mut self, nodes: &[T], out: &mut Text) {
        for node in nodes {
            self.written += 1;
            let span = self.range(node);
            match node.shape() {
                Shape::Text(text) => out.push(text, span, self.source),
                Shape::CodeSpan(text) => {
                    let style = out.open(Style::Code);
                    let ticks = self.source[span.clone()]
                        .bytes()
                        .take_while(|b| *b == b'`')
                        .count();
                    let mut inner = span.start + ticks..span.end - ticks.min(span.len());
                    // Code that starts and ends with a space loses both.
                    if self.source.get(inner.clone()).map(str::len) == Some(text.len() + 2) {
                        inner = inner.start + 1..inner.end - 1;
                    }
                    match self.source.get(inner.clone()) == Some(text) {
                        true => out.push(text, inner, self.source),
                        false => out.push_other(text, span),
                    }
                    out.close(style);
                }
                Shape::Address(to) => {
                    // Bare, in angle brackets, or a link with nothing to press on.
                    let own = &self.source[span.clone()];
                    if own.starts_with('<') {
                        let style = out.open(link(Some(to), false));
                        out.push(to, span.start + 1..span.end - 1, self.source);
                        out.close(style);
                    } else if own == to {
                        out.push(to, span, self.source);
                    }
                }
                // Where a block was taken out of a paragraph, the line break
                // before the rest stays behind.
                Shape::SoftBreak if out.is_empty() => {}
                Shape::SoftBreak => out.push_other(self.soft_break, span),
                Shape::HardBreak => out.push_other("\n", span),
                Shape::Styled(style) => {
                    let image = matches!(style, Style::Image { .. });
                    let style = out.open(style);
                    let before = out.as_str().len();
                    self.words(node.children(), out);
                    if image && out.as_str().len() == before {
                        self.object(span, out);
                    }
                    out.close(style);
                }
                Shape::Component { name, .. } => {
                    let style = out.open(Style::Component {
                        name: name.to_owned(),
                        source: span.clone(),
                    });
                    let before = out.as_str().len();
                    self.words(node.children(), out);
                    if out.as_str().len() == before {
                        self.object(span, out);
                    }
                    out.close(style);
                }
                Shape::Reference(number) => {
                    let style = out.open(Style::Reference {
                        number: number.map(str::to_owned),
                    });
                    self.object(span, out);
                    out.close(style);
                }
                Shape::Task(_) => {}
                _ => self.words(node.children(), out),
            }
        }
    }

    fn object(&self, span: Range<usize>, out: &mut Text) {
        out.push_other(OBJECT.encode_utf8(&mut [0; 4]), span);
    }
}

/// The nodes of each block: one node, or neighbouring words that make a
/// paragraph together.
pub(crate) fn groups<T: Tree>(nodes: &[T]) -> impl Iterator<Item = &[T]> {
    let mut rest = nodes;
    std::iter::from_fn(move || {
        let first = rest.first()?;
        let len = match is_block(first) {
            true => 1,
            false => rest
                .iter()
                .position(|node| is_block(node))
                .unwrap_or(rest.len()),
        };
        let (group, after) = rest.split_at(len);
        rest = after;
        Some(group)
    })
}

/// Whether an item starts with a box, and whether that is checked.
fn task<T: Tree>(children: &[T]) -> Option<bool> {
    let first = children.first()?;
    match first.shape() {
        Shape::Task(checked) => Some(checked),
        Shape::Paragraph => match first.children().first()?.shape() {
            Shape::Task(checked) => Some(checked),
            _ => None,
        },
        _ => None,
    }
}

/// How a table's columns are set, from its second line. `table` starts with the
/// table and may go on behind it.
pub(crate) fn columns(table: &str) -> Vec<Align> {
    let Some(line) = table.lines().nth(1) else {
        return Vec::new();
    };
    let line = line.trim_start_matches([' ', '\t', '>']).trim_end();
    let line = line.strip_prefix('|').unwrap_or(line);
    line.strip_suffix('|')
        .unwrap_or(line)
        .split('|')
        .map(|cell| {
            let cell = cell.trim();
            match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => Align::Center,
                (true, false) => Align::Left,
                (false, true) => Align::Right,
                (false, false) => Align::None,
            }
        })
        .collect()
}
