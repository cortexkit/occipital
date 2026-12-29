//! Reads a Markdown file. A reply's own reader stops at 256 KiB and takes tags
//! for components, and a file must do neither.

use cortexkit_rich_ui_syntax::{Kind as Syntax, Markdown, Node, Span};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};

use crate::convert::Convert;
use crate::text::Text;
use crate::{Block, Blocks, Kind};

/// The most bytes [`document`] reads as Markdown.
pub const DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
/// The most blocks it makes, nested ones and list items included.
pub const DOCUMENT_BLOCKS: usize = 200_000;
/// How deep quotes, lists and styles may stand in each other. Deeper ones lose
/// their marks and keep their words.
pub const DOCUMENT_DEPTH: usize = 32;

/// Reads a Markdown file: CommonMark with tables, strikethrough and task lists.
/// HTML and tags stay text. Settings between two `---` lines at the top are
/// code in `yaml`. Over a limit, the rest is one paragraph of plain text.
pub fn document(source: &str) -> Blocks {
    let mut convert = Convert::stored(source);
    convert.soft_break = " ";
    markdown(convert)
}

pub(crate) fn markdown(mut convert: Convert<'_>) -> Blocks {
    let source = convert.source;
    let mut end = source.len().min(DOCUMENT_BYTES);
    while !source.is_char_boundary(end) {
        end -= 1;
    }
    if end < source.len() {
        end = source[..end].rfind('\n').map_or(end, |line| line + 1);
    }
    let (nodes, read) = parse(&source[..end], DOCUMENT_BLOCKS);
    let mut blocks = convert.blocks(&nodes);
    let cut = (read < source.len()).then_some(read);
    if let Some(cut) = cut {
        let mut rest = Text::default();
        rest.push(&source[cut..], cut..source.len(), source);
        blocks.push(Block {
            kind: Kind::Paragraph(rest),
            source: cut..source.len(),
        });
    }
    Blocks { blocks, cut }
}

/// The file's syntax tree, and how far it was read: up to the block that holds
/// more than `limit` blocks, or all of it.
fn parse(source: &str, limit: usize) -> (Vec<Node>, usize) {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut roots: Vec<Node> = Vec::new();
    // The open nodes, the first `depth` of them kept; the marks of the others,
    // `None`, are dropped.
    let mut open: Vec<Option<Node>> = Vec::new();
    let mut depth = 0;
    let mut count = 0;
    let too_many = |open: &[Option<Node>], span: Span| {
        // The first of the open nodes is the block at the top.
        let top = open.iter().flatten().next();
        top.map_or(span.start, |node| node.span.start)
    };
    // A byte order mark isn't part of the text.
    let base = source.len() - source.trim_start_matches('\u{feff}').len();
    for (event, range) in Parser::new_ext(&source[base..], options).into_offset_iter() {
        let span = Span::new(base + range.start, base + range.end);
        let kind = match event {
            Event::Start(tag) => {
                let kind = start(&tag);
                count += usize::from(is_counted(&kind));
                if count > limit {
                    return (roots, too_many(&open, span));
                }
                let keep = depth < DOCUMENT_DEPTH;
                depth += usize::from(keep);
                open.push(keep.then_some(Node {
                    span,
                    kind,
                    children: Vec::new(),
                }));
                continue;
            }
            Event::End(_) => {
                if let Some(Some(node)) = open.pop() {
                    depth -= 1;
                    add(node, &mut open[..depth], &mut roots);
                }
                continue;
            }
            Event::Text(text) => Syntax::Text(text.into_string()),
            Event::Code(text) => Syntax::Markdown(Markdown::Code(text.into_string())),
            Event::Html(text) | Event::InlineHtml(text) => Syntax::Literal(text.into_string()),
            Event::SoftBreak => Syntax::Markdown(Markdown::SoftBreak),
            Event::HardBreak => Syntax::Markdown(Markdown::HardBreak),
            Event::Rule => {
                count += 1;
                if count > limit {
                    return (roots, too_many(&open, span));
                }
                Syntax::Markdown(Markdown::ThematicBreak)
            }
            Event::TaskListMarker(checked) => Syntax::Markdown(Markdown::Task(checked)),
            // Only with options that aren't set here.
            Event::FootnoteReference(_) | Event::InlineMath(_) | Event::DisplayMath(_) => continue,
        };
        let node = Node {
            span,
            kind,
            children: Vec::new(),
        };
        add(node, &mut open[..depth], &mut roots);
    }
    (roots, source.len())
}

fn add(node: Node, open: &mut [Option<Node>], roots: &mut Vec<Node>) {
    match open.last_mut() {
        Some(Some(parent)) => parent.children.push(node),
        _ => roots.push(node),
    }
}

fn is_counted(kind: &Syntax) -> bool {
    !matches!(
        kind,
        Syntax::Markdown(
            Markdown::Emphasis | Markdown::Strong | Markdown::Strikethrough | Markdown::Link { .. }
        )
    )
}

fn start(tag: &Tag<'_>) -> Syntax {
    let link = |to: &str, title: &str, image| Markdown::Link {
        destination: to.to_owned(),
        title: title.to_owned(),
        image,
    };
    let code = |language: &str| Markdown::CodeBlock {
        language: language.to_owned(),
        text: String::new(),
    };
    Syntax::Markdown(match tag {
        Tag::Heading { level, .. } => Markdown::Heading(*level as u8),
        Tag::BlockQuote(_) => Markdown::Quote,
        Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
            code(info.split_whitespace().next().unwrap_or_default())
        }
        Tag::CodeBlock(CodeBlockKind::Indented) => code(""),
        Tag::MetadataBlock(_) => code("yaml"),
        Tag::List(start) => Markdown::List { start: *start },
        Tag::Item => Markdown::Item,
        Tag::Table(_) => Markdown::Table,
        Tag::TableHead => Markdown::TableHead,
        Tag::TableRow => Markdown::TableRow,
        Tag::TableCell => Markdown::TableCell,
        Tag::Emphasis => Markdown::Emphasis,
        Tag::Strong => Markdown::Strong,
        Tag::Strikethrough => Markdown::Strikethrough,
        Tag::Link {
            dest_url, title, ..
        } => link(dest_url, title, false),
        Tag::Image {
            dest_url, title, ..
        } => link(dest_url, title, true),
        // A paragraph, a run of HTML, or a kind this file never holds with the
        // options above.
        _ => Markdown::Paragraph,
    })
}
