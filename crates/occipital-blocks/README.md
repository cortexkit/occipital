# cortexkit-occipital-blocks

Turns Markdown into blocks of styled text, for apps that draw text natively:
paragraphs, headings, lists, code, tables and quotes, each with the words as a
person reads them. It draws nothing and knows no colors, fonts or sizes.

```rust
use occipital_blocks::{document, Kind, Style};

let source = "Some **bold** words\n\n- one\n- two\n";
let blocks = document(source).blocks;

let Kind::Paragraph(text) = &blocks[0].kind else { unreachable!() };
assert_eq!(text.as_str(), "Some bold words");
assert_eq!(text.styles()[0].style, Style::Strong);
assert_eq!(text.styles()[0].range, 5..9);

// From a place in the words back to the source, and the other way.
assert_eq!(text.source(5..15), Some(7..19));
assert_eq!(&source[7..19], "bold** words");
let marks = occipital_blocks::marks(&blocks, 7..30);
assert_eq!(marks.len(), 3); // the paragraph and two items
```

## Three ways in

In both live and saved replies, a single line ending inside a paragraph starts
a new line. In a Markdown file it becomes a space, so wrapped prose flows to
the available width. Code blocks keep their lines in either case.

- **`document`** reads a whole Markdown file: CommonMark with tables,
  strikethrough and task lists, up to 8 MB and 200,000 blocks. HTML and
  `<Tags>` stay text. Settings between two `---` lines at the top are code in
  `yaml`. Over a limit, the rest is one paragraph of plain text, never an error.
- **`reply`** reads a stored reply. Its rich-reply tags become components, which
  [`cortexkit-occipital-lang`](https://crates.io/crates/cortexkit-occipital-lang)
  checks and draws from their `source`.
- **`Growing`** reads a reply while it is being written. Each piece gives the
  changes to the blocks: `Words { block, from }` when only the end of a text is
  new, `Put` for a new block, `Replace` for one that is another now, `Cut` when
  blocks are gone. One more word costs the same in a short and in a long reply.
  When the reply is stored, `store` gives what is still different.

## Text

- All offsets are UTF-8 bytes, on a character's border.
- A line break in a paragraph's source is a space; a hard one is `\n`.
- A web address that stands by itself is a link, with `bare` set, and ends as
  GitHub's Markdown ends it. Addresses are given as written: check one before
  opening it.
- While a reply is being written, links have no address yet.
- Something without words of its own, such as an inline `<Badge text="…" />`, is
  one `OBJECT` character under its style.
- An image is a style over its description, or over one `OBJECT` character if it
  has none. Whether anything is loaded is the
  app's decision.
- Control characters are replaced, so no text can steer what draws it.

## How long it takes

`cargo run --release -p cortexkit-occipital-blocks --example measure -- FILE…`
prints the times for your files on your device.
