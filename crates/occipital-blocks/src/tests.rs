use super::*;

/// The blocks as one string, for a test to read: marks of its own around each
/// kind and style, so a difference shows.
fn drawn(blocks: &[Block]) -> String {
    fn text(text: &Text) -> String {
        let mut out = String::new();
        let mut open: Vec<&Styled> = Vec::new();
        let mut styles = text.styles().iter().peekable();
        let name = |styled: &Styled| match &styled.style {
            Style::Strong => "b".to_owned(),
            Style::Emphasis => "i".to_owned(),
            Style::Strikethrough => "s".to_owned(),
            Style::Code => "c".to_owned(),
            Style::Link { to, bare } => format!(
                "a{}{}",
                if *bare { "!" } else { "" },
                to.as_deref().map(|to| format!("={to}")).unwrap_or_default()
            ),
            Style::Image { to } => format!("img={}", to.as_deref().unwrap_or("?")),
            Style::Component { name, .. } => name.clone(),
            Style::Reference { number } => format!("ref={}", number.as_deref().unwrap_or("?")),
        };
        for (at, c) in text
            .as_str()
            .char_indices()
            .chain([(text.as_str().len(), '\0')])
        {
            while open.last().is_some_and(|styled| styled.range.end <= at) {
                open.pop();
                out.push(']');
            }
            while let Some(styled) = styles.next_if(|styled| styled.range.start == at) {
                out.push_str(&format!("[{}:", name(styled)));
                open.push(styled);
            }
            if c != '\0' {
                out.push(if c == OBJECT { '#' } else { c });
            }
        }
        out.replace('\n', "↵")
    }
    let mut out = Vec::new();
    for block in blocks {
        out.push(match &block.kind {
            Kind::Paragraph(words) => format!("P {}", text(words)),
            Kind::Heading(level, words) => format!("H{level} {}", text(words)),
            Kind::Rule => "---".to_owned(),
            Kind::Code {
                language,
                text: words,
            } => format!("CODE({language}) {}", text(words)),
            Kind::Quote(blocks) => format!("QUOTE{{{}}}", drawn(blocks)),
            Kind::List { start, items } => {
                let items: Vec<String> = items
                    .iter()
                    .map(|item| {
                        let task = match item.task {
                            Some(true) => "x ",
                            Some(false) => "o ",
                            None => "",
                        };
                        format!("{task}{}", drawn(&item.blocks))
                    })
                    .collect();
                let start = start.map(|start| start.to_string()).unwrap_or_default();
                format!("LIST{start}{{{}}}", items.join(" ; "))
            }
            Kind::Table {
                columns,
                head,
                rows,
            } => {
                let row = |cells: &Vec<Text>| cells.iter().map(text).collect::<Vec<_>>().join("|");
                let rows: Vec<String> = rows.iter().map(row).collect();
                format!("TABLE{columns:?}{{{} // {}}}", row(head), rows.join(" / "))
            }
            Kind::Component { name, open, blocks } => format!(
                "<{name}{}>{{{}}}",
                if *open { " open" } else { "" },
                drawn(blocks)
            ),
        });
    }
    out.join(" · ")
}

/// Every text's every character comes from where it says, and back.
fn check_places(blocks: &[Block], source: &str) {
    check_places_as(blocks, source, true);
}

fn check_places_as(blocks: &[Block], source: &str, exact: bool) {
    for block in blocks {
        for text in block.texts() {
            let words = text.as_str();
            for (at, c) in words.char_indices() {
                let end = at + c.len_utf8();
                let own = text.source(at..end).unwrap();
                assert!(source.get(own.clone()).is_some());
                text.shown(own.start);
                if !exact {
                    continue;
                }
                assert!(
                    own.start >= block.source.start && own.end <= block.source.end,
                    "{own:?} outside {:?} in {source:?}",
                    block.source
                );
                // In `>\ttext`, the `>` takes one column of the tab, and the rest
                // of it comes as spaces that no byte of their own stands for.
                if own.is_empty() {
                    continue;
                }
                let piece = &source[own.clone()];
                if piece.chars().count() == 1 && !c.is_whitespace() && c != '\u{fffd}' {
                    assert_eq!(piece, c.to_string(), "{own:?} in {source:?}");
                }
                assert!(text.shown(own.start) <= at, "{source:?}");
                assert!(text.shown(own.end) >= end, "{source:?}");
            }
            for styled in text.styles() {
                assert!(words.get(styled.range.clone()).is_some());
                assert!(!styled.range.is_empty(), "{source:?}");
            }
            assert!(text.styles().is_sorted_by_key(|styled| styled.range.start));
        }
    }
}

const REPLIES: &[(&str, &str)] = &[
    (
        "Hello **bold *and* more** `co de` ~~gone~~ [a link](https://x.y/z) end.",
        "P Hello [b:bold [i:and] more] [c:co de] [s:gone] [a=https://x.y/z:a link] end.",
    ),
    (
        "# One\n\nTwo lines\nof text  \nand a break\n\n---\n\n## Three `x`",
        "H1 One · P Two lines↵of text↵and a break · --- · H2 Three [c:x]",
    ),
    (
        "- one\n- two **b**\n  - deep\n  - er\n\n3. three\n4. four",
        "LIST{P one ; P two [b:b] · LIST{P deep ; P er}} · LIST3{P three ; P four}",
    ),
    (
        "- [ ] open\n- [x] done\n- \\[ ] text",
        "LIST{o P open ; x P done ; P [ ] text}",
    ),
    (
        "> quoted\n> more\n>\n> - in\n\nafter",
        "QUOTE{P quoted↵more · LIST{P in}} · P after",
    ),
    (
        "```rust\nfn main() {\n    a();\n}\n```\n\nafter",
        "CODE(rust) fn main() {↵    a();↵}↵ · P after",
    ),
    (
        "- item\n\n  ```sh\n  ls\n    -la\n  ```\n",
        "LIST{P item · CODE(sh) ls↵  -la↵}",
    ),
    (
        "| a | b |\n|:--|:-:|\n| 1 | **2** |\n| 3 \\| x | |\n",
        "TABLE[Left, Center]{a|b // 1|[b:2] / 3 | x|}",
    ),
    (
        "A <Badge tone=\"success\">17 passed</Badge> and <Badge text=\"x\" /> here.",
        "P A [Badge:17 passed] and [Badge:#] here.",
    ),
    (
        "Before\n\n<Callout title=\"T\">\nBody **b**\n\n- one\n</Callout>\n\nAfter",
        "P Before · <Callout>{P Body [b:b] · LIST{P one}} · P After",
    ),
    (
        "See https://a.b/c_(d), http://e.f. And (https://g.h) `https://no` xhttps://no https://",
        "P See [a!=https://a.b/c_(d):https://a.b/c_(d)], [a!=http://e.f:http://e.f]. \
         And ([a!=https://g.h:https://g.h]) [c:https://no] xhttps://no https://",
    ),
    (
        "**https://a.b/x** [](https://no) <https://c.d>",
        "P [b:[a!=https://a.b/x:https://a.b/x]]  [a=https://c.d:https://c.d]",
    ),
    (
        "![a plan](plan.png), ![](no.png) and $$tc(7)",
        "P [img=plan.png:a plan], [img=no.png:#] and [ref=7:#]",
    ),
    (
        "a \\* b &amp; ç — 日本 `` a`b ``",
        "P a * b & ç — 日本 [c:a`b]",
    ),
];

#[test]
fn a_stored_reply_reads_as_blocks() {
    for (source, expected) in REPLIES {
        let blocks = reply(source);
        assert_eq!(&drawn(&blocks.blocks), expected, "{source:?}");
        assert_eq!(blocks.cut, None);
        check_places(&blocks.blocks, source);
    }
}

/// Applies `changes` to `shown` the way an app does, from the new blocks.
fn apply(shown: &mut Vec<Block>, changes: &[Change], new: &[Block], what: &str) {
    for change in changes {
        match *change {
            Change::Cut { blocks } => shown.truncate(blocks),
            Change::Put { block } => {
                assert_eq!(block, shown.len(), "{what}");
                shown.push(new[block].clone());
            }
            Change::Replace { block } => shown[block] = new[block].clone(),
            Change::Words { block, from } => {
                let (old, now) = (shown[block].texts()[0], new[block].texts()[0]);
                assert_eq!(old.as_str()[..from], now.as_str()[..from], "{what}");
                let before = |text: &Text| -> Vec<Styled> {
                    let mut styles: Vec<Styled> = text.styles().to_vec();
                    styles.retain(|styled| styled.range.start < from);
                    for styled in &mut styles {
                        styled.range.end = styled.range.end.min(from);
                    }
                    styles
                };
                assert_eq!(before(old), before(now), "{what}");
                shown[block] = new[block].clone();
            }
        }
    }
    assert_eq!(drawn(shown), drawn(new), "{what}");
}

/// The words of blocks, without spaces and without marks a later letter can
/// still take away.
fn letters(blocks: &[Block]) -> String {
    let all: String = blocks
        .iter()
        .flat_map(|block| block.texts())
        .map(|text| text.as_str().to_owned())
        .collect();
    all.chars().filter(|c| c.is_alphanumeric()).collect()
}

#[test]
fn written_lines_survive_in_reply_blocks() {
    for (source, expected) in [
        ("1\n2\n3", "1\n2\n3"),
        ("- one\n  two", "one\ntwo"),
        ("> one\n> two", "one\ntwo"),
        ("**one**\r\ntwo", "one\ntwo"),
    ] {
        let mut growing = Growing::new();
        for c in source.chars() {
            growing.push(&c.to_string());
        }
        growing.push("\n\n");
        let stored = reply(source);
        for blocks in [growing.blocks(), &stored.blocks] {
            assert_eq!(blocks[0].texts()[0].as_str(), expected, "{source}");
            check_places(blocks, growing.source());
        }
        assert_eq!(
            document(source).blocks[0].texts()[0].as_str(),
            expected.replace('\n', " ")
        );
    }
}

/// Letter by letter and in larger pieces: the changes lead from each picture to
/// the next, a step gives what a fresh start gives, and no letter that was shown
/// disappears.
#[test]
fn a_growing_reply_changes_in_steps() {
    for (source, _) in REPLIES {
        for size in [1, 3, 7] {
            let mut growing = Growing::new();
            let mut shown = Vec::new();
            let mut seen = String::new();
            let pieces: Vec<char> = source.chars().collect();
            for piece in pieces.chunks(size) {
                let piece: String = piece.iter().collect();
                let changes = growing.push(&piece);
                let what = format!("{:?} in steps of {size}", growing.source());
                apply(&mut shown, &changes, growing.blocks(), &what);
                check_places(growing.blocks(), growing.source());
                let mut fresh = Growing::new();
                fresh.push(growing.source());
                assert_eq!(growing.blocks(), fresh.blocks(), "{what}");
                let now = letters(growing.blocks());
                assert!(now.starts_with(&seen), "{seen:?} then {now:?}: {what}");
                seen = now;
            }
            let (stored, changes) = growing.store(source);
            assert_eq!(stored, reply(source));
            apply(&mut shown, &changes, &stored.blocks, source);
        }
    }
}

const DOCUMENTS: &[(&str, &str)] = &[
    (
        "---\nname: a skill\n---\n\n# Title\n\nA <b>tag</b> and <Badge /> stay.\n",
        "CODE(yaml) name: a skill↵ · H1 Title · P A <b>tag</b> and <Badge /> stay.",
    ),
    (
        "Title\n=====\n\n    indented\n      code\n\n[ref] and <https://a.b>\n\n[ref]: https://c.d\n",
        "H1 Title · CODE() indented↵  code↵ · P [a=https://c.d:ref] and [a=https://a.b:https://a.b]",
    ),
    (
        "<div>\n<p>raw</p>\n</div>\n\n- [x] done\n  > q\n",
        "P <div>↵<p>raw</p>↵</div>↵ · LIST{x P done · QUOTE{P q}}",
    ),
    ("\u{feff}# Title\n\nText", "H1 Title · P Text"),
    ("one\r\ntwo\r\n\r\n```\r\na\r\nb\r\n```\r\n", "P one two · CODE() a↵b↵"),
];

#[test]
fn a_document_reads_as_blocks() {
    for (source, expected) in DOCUMENTS {
        let blocks = document(source);
        assert_eq!(&drawn(&blocks.blocks), expected, "{source:?}");
        assert_eq!(blocks.cut, None);
        check_places(&blocks.blocks, source);
    }
}

/// What the apps' two readers share reads the same in both.
#[test]
fn a_document_joins_wrapped_lines_but_otherwise_matches_untagged_replies() {
    for (source, _) in REPLIES {
        if !source.contains(['<', '$']) {
            let (a, b) = (reply(source), document(source));
            let expected = match *source {
                "# One\n\nTwo lines\nof text  \nand a break\n\n---\n\n## Three `x`" => {
                    "H1 One · P Two lines of text↵and a break · --- · H2 Three [c:x]".to_owned()
                }
                "> quoted\n> more\n>\n> - in\n\nafter" => {
                    "QUOTE{P quoted more · LIST{P in}} · P after".to_owned()
                }
                _ => drawn(&a.blocks),
            };
            assert_eq!(expected, drawn(&b.blocks), "{source:?}");
        }
    }
}

/// A small generator, so a failure repeats.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
}

const PIECES: &[&str] = &[
    "word",
    " ",
    " ",
    "\n",
    "\n\n",
    "\r\n",
    "**",
    "*",
    "_",
    "~~",
    "`",
    "``",
    "```\n",
    "```rust\n",
    "- ",
    "  ",
    "1. ",
    "> ",
    "# ",
    "### ",
    "---\n",
    "| a | b |\n|--|:-:|\n",
    "| 1 | 2 |\n",
    "|",
    "[",
    "](https://x.y)",
    "![",
    "https://a.b/",
    "http",
    "://",
    "(",
    ")",
    ".",
    ",",
    "&amp;",
    "&",
    "\\",
    "<Badge text=\"x\" />",
    "<Callout>\n",
    "</Callout>\n",
    "<Callout title=\"t\">",
    "</Callout>",
    "<b>",
    "$$tc(3)",
    "[ ] ",
    "[x] ",
    "ü",
    "日本",
    "🙂",
    "\u{7}",
    "\t",
    "{",
    "}",
    "export let a = 1\n",
];

/// Whatever stands in a text, reading it holds to the rules, whole and in steps.
#[test]
fn any_text_keeps_the_rules() {
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let rounds = std::env::var("ROUNDS").map_or(3_000, |rounds| rounds.parse().unwrap());
    for _ in 0..rounds {
        let source: String = (0..dice.roll(40))
            .map(|_| PIECES[dice.roll(PIECES.len())])
            .collect();
        check_places(&document(&source).blocks, &source);
        // Unclosed tags, braces and code spans across each other can give a
        // reply's nodes places that lie over one another; no real reply looks
        // like that, and the places must still be safe to use.
        let ordinary =
            |source: &str| !source.contains(['<', '{', '`', '$']) && !source.contains("export");
        let stored = reply(&source);
        check_places_as(&stored.blocks, &source, ordinary(&source));

        let mut growing = Growing::new();
        let mut shown = Vec::new();
        let mut rest = source.as_str();
        while !rest.is_empty() {
            let mut len = (1 + dice.roll(9)).min(rest.len());
            while !rest.is_char_boundary(len) {
                len += 1;
            }
            let changes = growing.push(&rest[..len]);
            rest = &rest[len..];
            let what = format!("{:?}", growing.source());
            apply(&mut shown, &changes, growing.blocks(), &what);
            let exact = ordinary(growing.source());
            check_places_as(growing.blocks(), growing.source(), exact);
        }
        let mut fresh = Growing::new();
        fresh.push(&source);
        assert_eq!(growing.blocks(), fresh.blocks(), "{source:?}");
        let (stored, changes) = growing.store(&source);
        apply(&mut shown, &changes, &stored.blocks, &source);
    }
}

/// One more word costs the same in a short reply and in a long one, whichever
/// block it stands in.
#[test]
fn a_word_costs_the_same_in_a_long_reply() {
    let endings = [
        ("a paragraph", "More words and"),
        ("a list", "- one\n- two **bold**\n- three"),
        ("an item's own list", "- one\n  - deep\n  - deep"),
        ("a quote", "> one\n>\n> two"),
        ("code", "```\nline\nline"),
        ("a table", "| a | b |\n|---|---|\n| 1 | 2 |\n| 3 "),
        ("an open tag", "<Callout>\none\n\ntwo"),
    ];
    for (name, ending) in endings {
        let counts = [10, 500].map(|paragraphs| {
            let mut growing = Growing::new();
            for number in 0..paragraphs {
                growing.push(&format!("Paragraph **{number}** with `code` in it.\n\n"));
            }
            growing.push(ending);
            let changes = growing.push(" again");
            assert!(changes.len() <= 2, "{name}: {changes:?}");
            growing.touched()
        });
        assert_eq!(counts[0], counts[1], "{name}");
        assert!(counts[0] <= 8, "{name}: {counts:?}");
    }
    // The same inside one block: a long list, a long quote, long code.
    for (name, start, line) in [
        ("list", "- first\n", "- one **b** more\n"),
        ("deep list", "- first\n", "  - one **b** more\n"),
        ("quote", "> first\n>\n", "> one **b** more\n>\n"),
        ("code", "```\n", "let a = 1;\n"),
        ("table", "| a | b |\n|---|---|\n", "| 1 | **2** |\n"),
        ("tag", "<Callout>\n", "one **b** more\n\n"),
    ] {
        let counts = [10, 1_000].map(|lines| {
            let mut growing = Growing::new();
            growing.push(start);
            growing.push(&line.repeat(lines));
            growing.push(&line[..line.len() - 3]);
            growing.push("x");
            growing.touched()
        });
        assert_eq!(counts[0], counts[1], "{name}");
        assert!(counts[0] <= 8, "{name}: {counts:?}");
    }
}

/// A place in the source finds its words again, over several texts, and the
/// words find their place.
#[test]
fn a_range_of_the_source_marks_its_words() {
    let source = "One **bold** word.\n\n- first\n- second [link](https://a.b)\n\n| a | b |\n|---|---|\n| c | d |\n";
    let blocks = document(source).blocks;
    let from = source.find("old").unwrap();
    let to = source.find("b |\n|-").unwrap() + 1;
    let found: Vec<(usize, usize, &str)> = marks(&blocks, from..to)
        .into_iter()
        .map(|mark| {
            let text = blocks[mark.block].texts()[mark.text];
            assert!(text.source(mark.shown.clone()).is_some());
            (mark.block, mark.text, &text.as_str()[mark.shown])
        })
        .collect();
    assert_eq!(
        found,
        [
            (0, 0, "old word."),
            (1, 0, "first"),
            (1, 1, "second link"),
            (2, 0, "a"),
            (2, 1, "b"),
        ]
    );
    let text = blocks[0].texts()[0];
    let picked = text.as_str().find("e bold wo").unwrap();
    let own = text.source(picked..picked + 9).unwrap();
    assert_eq!(&source[own], "e **bold** wo");
    assert_eq!(text.source(0..0), None);
    assert_eq!(text.source(0..900), None);
}

/// An app that draws a long list item by item knows where each one stands.
#[test]
fn an_item_knows_its_place() {
    let source = "- one\n-\n- three\n  - deep\n";
    let mut growing = Growing::new();
    for piece in source.split_inclusive(' ') {
        growing.push(piece);
    }
    let (whole, stored) = (document(source).blocks, reply(source).blocks);
    // While a reply is written, an item with nothing in it stands nowhere yet.
    let written = growing.blocks().to_vec();
    for (blocks, empty) in [(whole, "-"), (stored, "-"), (written, "")] {
        let block = &blocks[0];
        let Kind::List { items, .. } = &block.kind else {
            panic!("{block:?}");
        };
        let places: Vec<&str> = items
            .iter()
            .map(|item| source[item.source.clone()].trim_end())
            .collect();
        assert_eq!(places, ["- one", empty, "- three\n  - deep"]);
    }
}

/// A timeline over the source becomes one over what is drawn.
#[test]
fn a_place_in_the_source_is_a_place_on_the_screen() {
    let source = "One **bold** word.\n\n- first\n- second";
    let blocks = reply(source).blocks;
    let at = |words: &str| place(&blocks, source.find(words).unwrap());
    assert_eq!(place(&blocks, 0), None);
    assert_eq!(at("bold"), Some((0, 4)));
    assert_eq!(at("word"), Some((0, 9)));
    assert_eq!(at("first"), Some((1, 0)));
    assert_eq!(at("second"), Some((1, 5)));
    assert_eq!(place(&blocks, source.len()), Some((1, 11)));
}

#[test]
fn a_document_over_a_limit_ends_in_plain_text() {
    let long = "# Title\n\nSome *text*.\n\n".repeat(DOCUMENT_BYTES / 24 + 100);
    let blocks = document(&long);
    let cut = blocks.cut.expect("over the limit");
    assert!(cut <= DOCUMENT_BYTES && long.is_char_boundary(cut));
    let last = blocks.blocks.last().unwrap();
    assert_eq!(last.texts()[0].as_str(), &long[cut..]);

    let many = "- a\n".repeat(DOCUMENT_BLOCKS);
    let blocks = document(&many);
    assert_eq!(blocks.cut, Some(0));
    assert_eq!(blocks.blocks.len(), 1);

    let rules = "***\n".repeat(DOCUMENT_BLOCKS + 2);
    let blocks = document(&rules);
    assert_eq!(blocks.cut, Some(4 * DOCUMENT_BLOCKS));
    assert_eq!(blocks.blocks.len(), DOCUMENT_BLOCKS + 1);

    // A reply this long is more than its own reader takes.
    let long = "# Title\n\nSome *text*, <Badge /> too.\n\n".repeat(3_000);
    let blocks = reply(&long).blocks;
    assert_eq!(blocks.len(), 6_000);
    assert_eq!(
        drawn(&blocks[..2]),
        "H1 Title · P Some [i:text], <Badge /> too."
    );

    let deep = document(&format!("{}word", "> ".repeat(100_000)));
    assert_eq!(letters(&deep.blocks), "word");
}
