use super::support::*;
use super::*;
use crate::geometry::{Height, RenderState};
use crate::{Decimal, DiagnosticCode as Code};

const EXAMPLES: [&str; 4] = [
    "The test run finished with one failure. <Badge tone=\"danger\">1 failed</Badge> <Badge tone=\"success\">17 passed</Badge>\n\n<Callout tone=\"warning\" title=\"testPaging failed\">\nThe second page came back empty after its cursor expired. The fix is in `PageLoader.swift`: the cursor is now refreshed before the request.\n</Callout>\n\nHow long each suite took:\n\n<Chart kind=\"bar\" data={Parse($$tc(7), \"csv\", {columns: {seconds: \"number\"}})} x=\"suite\" y=\"seconds\" aspect=\"16:9\" />",
    "## Two cafés near the station\n\n**Kahve Durağı** is the closest, two minutes on foot.<Citation source={$$tc(12)} /> It opens at 7 and has seats outside.\n\n<ImageGroup images={[Artifact(\"art_k1\"), Artifact(\"art_k2\")]} aspect=\"4:3\" caption=\"Kahve Durağı, inside and out\" />\n\n**Liman Kahvesi** is quieter, with a view of the ferry pier.<Citation source={$$tc(12)} />\n\n<Map places={Parse($$tc(14), \"json\")} aspect=\"16:9\" />\n\n<LinkCard href=\"https://limankahvesi.example/menu\" title=\"Liman Kahvesi menu\" />",
    "Your three largest folders are below. <Styled tone=\"muted\">Sizes come from a scan two minutes ago.</Styled>\n\n<Chart kind=\"bar\" data={Parse($$tc(22), \"json\", {columns: {path: \"text\", bytes: \"number\"}})} x=\"path\" y=\"bytes\" yLabel=\"Bytes\" />\n\n| Folder | Safe to clear? |\n|---|---|\n| `~/Library/Caches` | <Badge tone=\"success\">Yes</Badge> |\n| `~/Work` | <Badge tone=\"danger\">No</Badge> |",
    "Here is the summary. <Badge tone=\"info\">Draft</Badge>\n\nexport const total = Sum(data.rows.sales)\n\nThe total is {total}. <Gauge value={0.4} /> <Badge tone=\"info\" text={total} />",
];

#[test]
fn callout_exports_its_description_or_nested_badge_label() {
    for (source, expected) in [
        (
            r#"<Callout title="Time" description="Monday morning" />"#,
            "Time: Monday morning",
        ),
        (
            "<Callout title=\"Status\">\nWork: <Badge text=\"Pending\" />\n</Callout>",
            "Status: Work: Pending",
        ),
    ] {
        let result = finish(source.as_bytes());
        assert!(result.diagnostics.is_empty());
        assert_eq!(result.plain_text.as_str(), expected);
        assert_eq!(result.readable_text.as_str(), expected);
    }
}

#[test]
fn unsupported_dialect_publishes_only_readable_text() {
    let mut s = Session::new(
        Profile::Reply,
        "2.0".into(),
        Catalog::v1(),
        layout(),
        crate::SharedAccount::chat(),
        crate::SharedAccount::app(),
    )
    .unwrap();
    let check = |revision: &Revision| {
        assert_eq!(
            revision.tree.blocks,
            vec![crate::TreeNode::Text(revision.readable_text.clone())]
        );
    };
    let chunk = s
        .chunk(b"Waiting <Badge text=\"Pending\" />\n\n")
        .unwrap()
        .unwrap();
    check(&chunk);
    let done = s.finish(b"", Default::default(), vec![]).unwrap();
    assert!(done
        .diagnostics
        .iter()
        .any(|d| d.code() == Code::UnsupportedVersion));
    assert!(done.readable_text.as_str().contains("Pending"));
    check(&done);
    check(&s.event(Event::AccountRelease).unwrap().unwrap());
}

#[test]
fn worked_replies_every_split_and_single_bytes_equal_one_shot_and_replay() {
    let records = || [7, 12, 14, 22].into_iter().map(|n| (n, record())).collect();
    for (example, source) in EXAMPLES.into_iter().enumerate() {
        let expected = session()
            .finish(source.as_bytes(), records(), vec![])
            .unwrap();
        if example < 3 {
            assert!(
                expected.diagnostics.is_empty(),
                "{:?}",
                expected.diagnostics
            );
        }
        let replay = session()
            .finish(source.as_bytes(), records(), vec![])
            .unwrap();
        same(&expected, &replay);
        for split in 0..=source.len() {
            let mut s = session();
            s.chunk(&source.as_bytes()[..split]).unwrap();
            same(
                &expected,
                &s.finish(&source.as_bytes()[split..], records(), vec![])
                    .unwrap(),
            );
        }
        let mut s = session();
        for byte in source.as_bytes() {
            s.chunk(std::slice::from_ref(byte)).unwrap();
        }
        same(&expected, &s.finish(&[], records(), vec![]).unwrap());
    }
}

/// Every component block a streamed reply publishes can be measured, as an
/// app measures each block of a revision on its own: a component streamed
/// without a prop only the stored reply holds (an `ImageGroup`'s pictures)
/// still has a height, so an app never has to drop the frame.
#[test]
fn every_streamed_component_of_the_worked_replies_measures() {
    let mut measured = 0;
    for source in EXAMPLES {
        let mut s = session();
        for (at, byte) in source.as_bytes().iter().enumerate() {
            let Some(revision) = s.chunk(std::slice::from_ref(byte)).unwrap() else {
                continue;
            };
            for block in &revision.tree.blocks {
                if !matches!(block, crate::TreeNode::Component { .. }) {
                    continue;
                }
                let tree = crate::Tree {
                    blocks: vec![block.clone()],
                };
                let input = crate::MeasureRevision {
                    tree: &tree,
                    ..revision.measure_revision()
                };
                geometry::measure(&input, &layout(), &Fixed)
                    .unwrap_or_else(|error| panic!("byte {at}: {block:?}: {error:?}"));
                measured += 1;
            }
        }
    }
    assert!(measured > 0);
}

/// A map or chart whose data hasn't loaded has no count, so its text form
/// says the data isn't loaded rather than writing 0.
#[test]
fn a_count_whose_data_has_not_loaded_is_not_written_as_zero() {
    let chart = finish(EXAMPLES[0].as_bytes());
    assert!(
        chart
            .plain_text
            .as_str()
            .contains("[chart: bar, points not loaded]"),
        "{}",
        chart.plain_text.as_str()
    );
    let map = finish(EXAMPLES[1].as_bytes());
    for text in [&map.plain_text, &map.readable_text] {
        assert!(
            text.as_str().contains("[map: places not loaded]"),
            "{}",
            text.as_str()
        );
        assert!(!text.as_str().contains("0 places"), "{}", text.as_str());
    }
    // A count the reply holds is still written.
    assert!(
        map.plain_text
            .as_str()
            .contains("[2 images: Kahve Durağı, inside and out]"),
        "{}",
        map.plain_text.as_str()
    );
}

#[test]
fn degradation_is_literal_and_has_exactly_the_two_specified_diagnostics() {
    let result = finish(EXAMPLES[3].as_bytes());
    assert_eq!(
        result
            .diagnostics
            .iter()
            .map(|d| d.code())
            .collect::<Vec<_>>(),
        [Code::ReplyForbidden, Code::UnknownComponent]
    );
    assert!(result
        .diagnostics
        .iter()
        .any(|d| d.code() == Code::UnknownComponent
            && serde_json::to_value(d).unwrap()["subject"] == "Gauge"));
    assert_eq!(result.plain_text.as_str(), "Here is the summary. [Draft]\n\nexport const total = Sum(data.rows.sales)\n\nThe total is {total}. <Gauge value={0.4} /> <Badge tone=\"info\" text={total} />");
    // The declaration and interpolation, as well as both failed tags, are opaque.
    assert_eq!(result.literals.len(), 4);
}

#[test]
fn adversarial_contexts_combined_chunkings_and_provisional_views_are_split_invariant() {
    let cases = [
        "`unmatched <Badge>hidden</Badge>",
        "[label <Badge>hidden</Badge>](https://example.test)",
        "| a | b |\n|---|---|\n| <Badge>yes</Badge> | no |\n",
        "text\n<Badge>block or inline</Badge> suffix\n\nnext",
        "\\$$tc(1) \\<Badge>escaped</Badge> `$$tc(2)`",
        "<Badge tone=\"info\" broken > malformed $$tc(4)",
    ];
    for source in cases {
        let expected = finish(source.as_bytes());
        for split in 0..=source.len() {
            let mut a = session();
            a.chunk(&source.as_bytes()[..split]).unwrap();
            let mut b = session();
            for byte in &source.as_bytes()[..split] {
                b.chunk(std::slice::from_ref(byte)).unwrap();
            }
            assert_eq!(
                a.candidate.as_ref().map(|r| &r.tree),
                b.candidate.as_ref().map(|r| &r.tree)
            );
            for chunk in source.as_bytes()[split..].chunks(3) {
                a.chunk(chunk).unwrap();
            }
            same(&expected, &a.finish(&[], BTreeMap::new(), vec![]).unwrap());
        }
    }
}

#[test]
fn delivered_snapshot_moves_loading_to_ready_at_the_final_height() {
    let mut s = session();
    let r = s
        .finish(
            b"<Chart kind=\"bar\" data={Parse($$tc(7), \"json\")} x=\"label\" y=\"seconds\" />",
            [(7, record())].into(),
            vec![],
        )
        .unwrap();
    let first = measure(&r);
    assert_eq!(first.boxes[0].state, RenderState::Loading);
    // No caption or axis labels: the fixed 16:9 viewport is 320 × 9 / 16.
    assert_eq!(
        first.height,
        Height::Known(Decimal::from_integer(180).unwrap())
    );
    let ready = s
        .event(Event::Snapshot {
            reference: 7,
            result: Ok(br#"[{"label":"a","seconds":2}]"#.to_vec()),
        })
        .unwrap()
        .unwrap();
    let measured = measure(&ready);
    assert_eq!(measured.boxes[0].state, RenderState::Ready);
    assert_eq!(first.height, measured.height);
    assert_eq!(ready.plain_text.as_str(), "[chart: bar, 1 points]");
    s.event(Event::MeasureComplete(Box::new(first))).unwrap();
    assert!(s.committed.is_none());
    s.event(Event::MeasureComplete(Box::new(measured))).unwrap();
    assert_eq!(s.committed.as_ref().unwrap().0.id, ready.id);
}

#[test]
fn fetch_failure_is_unavailable_but_malformed_fetched_data_is_an_error() {
    for (format, bad, code) in [
        ("json", "{", Code::JsonSyntax),
        ("csv", "a\n\"unterminated", Code::CsvSyntax),
    ] {
        let source =
            format!("<Chart kind=\"bar\" data={{Parse($$tc(1), \"{format}\")}} x=\"a\" y=\"b\" />");
        let mut s = session();
        let initial = s
            .finish(source.as_bytes(), [(1, record())].into(), vec![])
            .unwrap();
        let unavailable = s
            .event(Event::Snapshot {
                reference: 1,
                result: Err(()),
            })
            .unwrap()
            .unwrap();
        assert!(unavailable.diagnostics.is_empty());
        assert_eq!(
            measure(&unavailable).boxes[0].state,
            RenderState::Unavailable
        );
        let error = s
            .event(Event::Snapshot {
                reference: 1,
                result: Ok(bad.as_bytes().to_vec()),
            })
            .unwrap()
            .unwrap();
        assert!(
            error.diagnostics.iter().any(|d| d.code() == code),
            "{:?}",
            error.diagnostics
        );
        assert_eq!(measure(&error).boxes[0].state, RenderState::Error(code));
        assert_eq!(measure(&initial).height, measure(&error).height);
    }
}

#[test]
fn buffer_thresholds_emit_sanitized_provisional_literals_without_changing_final_limits() {
    for source in [
        format!("`\u{1}{}", "a".repeat(32 * 1024)),
        format!("<Badge text=\"\u{1}{}", "a".repeat(4 * 1024)),
        format!("$$tc({}\u{1}", "0".repeat(24)),
    ] {
        let mut s = session();
        let r = s
            .chunk(source.as_bytes())
            .unwrap()
            .expect("crossing a buffering threshold emits a frame");
        assert!(r.provisional);
        let display = format!("{:?}", r.tree);
        assert!(!display.contains("\\u{1}"));
        assert!(display.contains('�'), "{display}");
        same(
            &finish(source.as_bytes()),
            &s.finish(&[], BTreeMap::new(), vec![]).unwrap(),
        );
    }
}

#[test]
fn provisional_exhaustion_freezes_the_frame_and_protects_final_reply_and_chat_charges() {
    let mut s = session();
    let chat = s.accounts.chat_handle();
    assert_eq!(chat.usage().reserved_fuel, 600_000);
    let first = s.chunk(b"visible\n\n").unwrap().unwrap();
    let spent = chat.usage().spent_fuel;
    s.work
        .as_mut()
        .unwrap()
        .provisional(crate::accounts::PROVISIONAL_FUEL - spent)
        .unwrap();
    assert!(s.chunk(b"<Badge>late</Badge>").unwrap().is_none());
    assert!(s.frozen);
    assert_eq!(s.candidate.as_ref().unwrap().tree, first.tree);
    assert_eq!(chat.usage().reserved_fuel, 600_000);
    let final_result = s.finish(&[], BTreeMap::new(), vec![]).unwrap();
    same(&finish(b"visible\n\n<Badge>late</Badge>"), &final_result);
    assert_eq!(chat.usage().reserved_fuel, 0);
    assert_eq!(
        chat.usage().spent_fuel,
        crate::accounts::PROVISIONAL_FUEL + 2 * b"visible\n\n<Badge>late</Badge>".len() as u64
    );
}

#[test]
fn handle_changes_layout_keys_account_release_and_stale_completions() {
    let source = b"<Image image={Artifact(\"photo\")} alt=\"scene\" />";
    let handle = crate::HandleRecord {
        record_id: "stored-photo".into(),
        computer: "computer".into(),
        session: "session".into(),
        scope: "scope".into(),
        kind: crate::HandleKind::Artifact,
        span: SourceSpan {
            line: 1,
            column: 15,
            end_line: 1,
            end_column: 32,
        },
        resource_id: Some("photo".into()),
        version: Some("1".into()),
        content_hash: None,
        mime: Some("image/png".into()),
        bytes: Some(10),
        available: false,
    };
    let mut s = session();
    let first = s.finish(source, BTreeMap::new(), vec![handle]).unwrap();
    assert!(first.diagnostics.is_empty(), "{:?}", first.diagnostics);
    assert_eq!(measure(&first).boxes[0].state, RenderState::Unavailable);
    let ready = s
        .event(Event::HandleAvailability {
            record_id: "stored-photo".into(),
            available: true,
        })
        .unwrap()
        .unwrap();
    assert_eq!(measure(&ready).boxes[0].state, RenderState::Ready);
    assert_eq!(measure(&first).height, measure(&ready).height);
    let old = measure(&ready);
    let mut narrow = layout();
    narrow.width = Decimal::from_integer(200).unwrap();
    s.event(Event::Layout(narrow.clone())).unwrap();
    s.event(Event::MeasureComplete(Box::new(old))).unwrap();
    assert!(s.committed.is_none());
    let current = geometry::measure(&ready.measure_revision(), &narrow, &Fixed).unwrap();
    s.event(Event::MeasureComplete(Box::new(current))).unwrap();
    assert_eq!(s.committed.as_ref().unwrap().0.id, ready.id);
    let retry = s.event(Event::AccountRelease).unwrap().unwrap();
    assert_eq!(retry.tree, ready.tree);
}

#[test]
fn provisional_pictures_at_every_prefix_do_not_depend_on_transport_chunking() {
    for source in [EXAMPLES[0], EXAMPLES[2], "é <Badge>ok</Badge> `later`\n\n"] {
        let mut single = session();
        for (end, byte) in source.as_bytes().iter().enumerate() {
            single.chunk(std::slice::from_ref(byte)).unwrap();
            let mut combined = session();
            combined.chunk(&source.as_bytes()[..=end]).unwrap();
            assert_eq!(
                single.candidate.as_ref().map(|r| &r.tree),
                combined.candidate.as_ref().map(|r| &r.tree)
            );
        }
    }
}

#[test]
fn written_lines_survive_in_reply_trees() {
    use crate::eval::tree::{MarkdownKind, TreeNode};
    fn breaks(nodes: &[TreeNode]) -> usize {
        nodes
            .iter()
            .map(|n| match n {
                TreeNode::Markdown { kind, children } => {
                    usize::from(matches!(kind, MarkdownKind::HardBreak)) + breaks(children)
                }
                TreeNode::Component { children, .. } => breaks(children),
                _ => 0,
            })
            .sum()
    }
    for (source, count) in [
        ("1\n2\n3", 2),
        ("**Heading**\nwords", 1),
        ("- first\n  continuation", 1),
        ("> first\n> continuation", 1),
        ("First\n<Badge>ok</Badge> after", 1),
        ("<Callout>\nFirst\nSecond\n</Callout>", 1),
        ("one  \ntwo", 1),
        ("one\n\ntwo", 0),
    ] {
        let mut s = session();
        let live = s
            .chunk(format!("{source}\n\n").as_bytes())
            .unwrap()
            .unwrap();
        let stored = s.finish(&[], BTreeMap::new(), vec![]).unwrap();
        for r in [live, stored] {
            assert_eq!(
                breaks(&r.tree.blocks),
                count,
                "{source}: {:?}",
                r.tree.blocks
            );
            if source == "1\n2\n3" {
                assert_eq!(r.readable_text.as_str().trim_end(), source);
                if r.provisional {
                    assert!(r.plain_text.as_str().is_empty());
                } else {
                    assert_eq!(r.plain_text.as_str().trim_end(), source);
                }
            }
        }
    }
}

/// The words a streaming reply reads as are those of the stored one, so an app
/// that draws them sees no title or empty line appear when the reply ends.
#[test]
fn a_streaming_reply_reads_as_the_stored_one() {
    let source = "Status: <Badge tone=\"success\">ready</Badge> <Badge text=\"3 left\" />\n\n\
        <Callout tone=\"info\" title=\"Next\">\nKeep it as code.\n</Callout>\n\n\
        <Callout description=\"Nothing else.\" />\n\nDone.";
    let mut s = session();
    let live = s.chunk(source.as_bytes()).unwrap().unwrap().readable_text;
    assert_eq!(
        live.as_str(),
        "Status: ready 3 left\n\nNext: Keep it as code.\n\nNothing else.\n\nDone."
    );
    let stored = s.finish(&[], BTreeMap::new(), vec![]).unwrap();
    let blocks = |text: &str| {
        let blocks = text.split("\n\n").map(str::trim);
        blocks
            .filter(|block| !block.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(blocks(live.as_str()), blocks(stored.readable_text.as_str()));
    // A box without a title begins with its words, not with a colon.
    assert!(stored.plain_text.as_str().contains("\n\nNothing else.\n\n"));
    // The box's title is there as soon as its opening line is.
    let mut open = session();
    let open = open
        .chunk(b"<Callout title=\"Next\">\nKeep")
        .unwrap()
        .unwrap();
    assert_eq!(open.readable_text.as_str(), "Next: Keep");
}

/// A code block carries its code in the same member while the reply streams and
/// once it is stored, in the reply itself, in a list and in a box.
#[test]
fn a_streaming_code_block_carries_its_code_as_the_stored_one() {
    use crate::eval::tree::{MarkdownKind, TreeNode};
    fn codes(nodes: &[TreeNode], out: &mut Vec<(String, String)>) {
        for node in nodes {
            match node {
                TreeNode::Markdown {
                    kind: MarkdownKind::CodeBlock { language, text },
                    children,
                } => {
                    assert!(children.is_empty(), "{children:?}");
                    out.push((language.as_str().into(), text.as_str().into()));
                }
                TreeNode::Markdown { children, .. } | TreeNode::Component { children, .. } => {
                    codes(children, out)
                }
                _ => {}
            }
        }
    }
    let codes_of = |tree: &Tree| {
        let mut out = Vec::new();
        codes(&tree.blocks, &mut out);
        out
    };
    let source = "If `x < 3`:\n\n```rust\nlet x: Option<u32> = None;\n\nlet y = 1;\n```\n\n\
        1. one\n\n   ```sh\n   ls\n   ```\n\n\
        <Callout title=\"Next\">\n```\nplain\n```\n</Callout>\n\nDone.";
    let mut s = session();
    let live = s.chunk(source.as_bytes()).unwrap().unwrap();
    let stored = s.finish(&[], BTreeMap::new(), vec![]).unwrap();
    let written = codes_of(&stored.tree);
    assert_eq!(written.len(), 3, "{written:?}");
    let trimmed = |codes: Vec<(String, String)>| {
        let line = |(language, code): (String, String)| (language, code.trim_end().to_owned());
        codes.into_iter().map(line).collect::<Vec<_>>()
    };
    assert_eq!(trimmed(codes_of(&live.tree)), trimmed(written));
    assert!(live.readable_text.as_str().contains("let y = 1;\n\n"));
    // A block that isn't closed yet has the code so far.
    let mut open = session();
    let open = open.chunk(b"a < b\n\n```rust\nlet x = 1;\nlet").unwrap();
    assert_eq!(
        codes_of(&open.unwrap().tree),
        [("rust".to_owned(), "let x = 1;\nlet".to_owned())]
    );
}

/// A long reply keeps growing on screen until its end, in whatever pieces it
/// arrives, and most of its budget is left when it does in pieces of a few
/// words, as an app feeds it.
#[test]
fn a_long_reply_is_drawn_to_its_end_while_it_streams() {
    let step = "## Step\n\nThe parser **reads** `src/reader.rs` and passes [it](https://a.example) on.\n\n- one\n- two\n\n";
    let mut source = step.repeat(32 * 1024 / step.len());
    source.push_str("<Badge>done</Badge> the end");
    for piece in [1, 60, 4_096] {
        let mut s = session();
        for chunk in source.as_bytes().chunks(piece) {
            s.chunk(chunk).unwrap();
        }
        assert!(!s.frozen, "{piece}");
        let words = &s.candidate.as_ref().unwrap().readable_text;
        // A piece smaller than the growth a new picture needs can leave the
        // last few bytes undrawn, which finishing the reply brings.
        let missing = if piece == 1 {
            source.len() / 128
        } else {
            source.len() / 128 + 60
        };
        let drawn = source.len() - missing;
        let mut prefix = session();
        let prefix = prefix.chunk(&source.as_bytes()[..drawn]).unwrap().unwrap();
        assert!(
            words.as_str().len() >= prefix.readable_text.as_str().len(),
            "{piece}: {}",
            words.as_str().len()
        );
        let spent = s.accounts.chat_handle().usage().spent_fuel;
        assert!(piece == 1 || spent < 1_200_000, "{piece}: {spent}");
        same(
            &finish(source.as_bytes()),
            &s.finish(&[], BTreeMap::new(), vec![]).unwrap(),
        );
    }
}

#[test]
fn records_survive_replay_and_parse_preparation_is_cached_and_charged() {
    let source = b"<Chart kind=\"bar\" data={Parse($$tc(1), \"json\")} x=\"a\" y=\"b\" />";
    let mut s = session();
    let chat = s.accounts.chat_handle();
    let initial = s.finish(source, [(1, record())].into(), vec![]).unwrap();
    let mut replay = session();
    same(
        &initial,
        &replay
            .finish(source, [(1, record())].into(), vec![])
            .unwrap(),
    );
    let spent = chat.usage().spent_fuel;
    let ready = s
        .event(Event::Snapshot {
            reference: 1,
            result: Ok(b"[]".to_vec()),
        })
        .unwrap()
        .unwrap();
    assert_eq!(chat.usage().spent_fuel - spent, 4); // two bytes and one JSON value at two fuel.
    let spent = chat.usage().spent_fuel;
    s.event(Event::AccountRelease).unwrap();
    assert_eq!(chat.usage().spent_fuel, spent);
    assert_eq!(ready.plain_text.as_str(), "[chart: bar, 0 points]");
}

#[test]
fn repaired_byte_offsets_and_failed_reference_chips_remain_in_their_fixed_boxes() {
    fn chip(revision: &Revision) -> Measurement {
        // Prose sizing is deferred; measure the fixed-size child independently.
        let crate::eval::tree::TreeNode::Markdown { children, .. } = &revision.tree.blocks[0]
        else {
            panic!("reference paragraph")
        };
        let tree = Tree {
            blocks: children.clone(),
        };
        let input = revision.measure_revision();
        geometry::measure(
            &MeasureRevision {
                tree: &tree,
                ..input
            },
            &layout(),
            &Fixed,
        )
        .unwrap()
    }
    let result = finish(b"\xff <Badge>ok</Badge> <Gauge />");
    assert_eq!(result.plain_text.as_str(), "� [ok] <Gauge />");
    assert_eq!(
        result
            .diagnostics
            .iter()
            .map(|d| d.code())
            .collect::<Vec<_>>(),
        [Code::Encoding, Code::UnknownComponent]
    );
    let mut s = session();
    let initial = s
        .finish(b"$$tc(1)", [(1, record())].into(), vec![])
        .unwrap();
    let first = chip(&initial);
    assert_eq!(first.boxes[0].state, RenderState::Loading);
    let failed = s
        .event(Event::Snapshot {
            reference: 1,
            result: Err(()),
        })
        .unwrap()
        .unwrap();
    assert!(failed.diagnostics.is_empty());
    let measured = chip(&failed);
    assert_eq!(measured.boxes[0].state, RenderState::Unavailable);
    assert_eq!(measured.height, first.height);
    assert_eq!(failed.plain_text.as_str(), "[output of bash]");
}

#[test]
fn provisional_frames_commit_only_after_current_measurement() {
    let mut s = session();
    let r = s.chunk(b"<Badge>ok</Badge>\n\n").unwrap().unwrap();
    assert!(s.committed.is_none());
    let measured = measure(&r);
    s.event(Event::MeasureComplete(Box::new(measured))).unwrap();
    assert_eq!(s.committed.as_ref().unwrap().0.id, r.id);
    assert!(s.committed.as_ref().unwrap().0.provisional);
    let final_revision = s.finish(&[], BTreeMap::new(), vec![]).unwrap();
    assert!(!final_revision.provisional);
    assert!(matches!(s.chunk(b"no"), Err(Error::Finished)));
}

#[test]
fn late_render_limit_is_local_to_its_tag_and_keeps_its_final_height() {
    let mut s = session();
    let source = b"<Chart kind=\"bar\" data={Parse($$tc(1), \"json\")} x=\"x\" y=\"y\" />\n\n<Badge>keep</Badge>";
    let initial = s.finish(source, [(1, record())].into(), vec![]).unwrap();
    let before = measure(&initial).boxes[0].height;
    let bytes = format!("[{}]", vec![r#"{"x":"a","y":1}"#; 2049].join(",")).into_bytes();
    let limited = s
        .event(Event::Snapshot {
            reference: 1,
            result: Ok(bytes),
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        limited
            .diagnostics
            .iter()
            .map(|d| d.code())
            .collect::<Vec<_>>(),
        [Code::RenderLimit]
    );
    let measured = measure(&limited);
    assert_eq!(
        measured.boxes[0].state,
        RenderState::Error(Code::RenderLimit)
    );
    assert_eq!(measured.boxes[0].height, before);
    assert!(limited.plain_text.as_str().ends_with("\n\n[keep]"));
}

#[test]
fn independently_created_replies_do_not_accept_each_others_measurements() {
    let mut a = session();
    let mut b = session();
    let ar = a
        .finish(
            b"<Chart kind=\"line\" data={$$tc(1)} />",
            BTreeMap::new(),
            vec![],
        )
        .unwrap();
    let br = b
        .finish(
            b"<Image image={Artifact(\"photo\")} />",
            BTreeMap::new(),
            vec![],
        )
        .unwrap();
    assert_eq!(ar.id, br.id);
    a.event(Event::MeasureComplete(Box::new(measure(&br))))
        .unwrap();
    assert!(a.committed.is_none());
    a.event(Event::MeasureComplete(Box::new(measure(&ar))))
        .unwrap();
    assert!(a.committed.is_some());
}

#[test]
fn an_evaluated_prop_failure_is_literal_without_consuming_the_next_tags_text_form() {
    let source = b"<LinkCard href=\"javascript:alert(1)\" title=\"bad\" />\n\n<Badge>keep</Badge>";
    let mut s = session();
    let result = s.finish(source, BTreeMap::new(), vec![]).unwrap();
    assert_eq!(
        result
            .diagnostics
            .iter()
            .map(|d| d.code())
            .collect::<Vec<_>>(),
        [Code::Scheme]
    );
    assert_eq!(result.literals.len(), 1);
    assert_eq!(
        result.plain_text.as_str(),
        "<LinkCard href=\"javascript:alert(1)\" title=\"bad\" />\n\n[keep]"
    );
    let repeated = s.event(Event::AccountRelease).unwrap().unwrap();
    same(&result, &repeated);
}

#[test]
fn missing_parse_key_has_no_source_span() {
    let program = crate::prepare::prepare(
        b"<Badge>ok</Badge>",
        Mode::Program,
        &crate::prepare::types::TypeContext::default(),
    )
    .unwrap();
    let key = snapshot::ParseKey {
        source: snapshot::SnapshotSource::Reference("404".into()),
        format: crate::data::Format::Json,
        options: crate::data::Options::default(),
    };
    assert_eq!(render::parse_span(&program, &key), None);
}

#[test]
fn reply_declarations_are_inert_text_not_inferred_types() {
    let source = "export const row = {a: 1}\nexport const pair = {left: row, right: row}";
    let reply = finish(source.as_bytes());
    assert!(reply.readable_text.as_str().contains("export const pair"));
    assert!(!reply
        .diagnostics
        .iter()
        .any(|d| d.code() == Code::LimitAlloc));
}

#[test]
fn chart_with_too_large_source_measures_as_unavailable() {
    let rec = ReferenceRecord {
        state: ReferenceState::TooLarge,
        ..record()
    };
    let r = session()
        .finish(
            b"<Chart kind=\"bar\" data={$$tc(1)} x=\"a\" y=\"b\" />",
            [(1, rec)].into(),
            vec![],
        )
        .unwrap();
    assert_eq!(measure(&r).boxes[0].state, RenderState::Unavailable);
}

#[test]
fn parse_span_skips_malformed_calls_before_a_valid_key() {
    let program = crate::prepare::prepare(
        b"{Parse()}\n\n<Table data={Parse($$tc(1), \"json\")} />",
        Mode::Program,
        &crate::prepare::types::TypeContext::default(),
    )
    .unwrap();
    let keys = snapshot::parse_keys(&program);
    assert_eq!(keys.len(), 1);
    let span = render::parse_span(&program, &keys[0]).unwrap();
    assert_eq!((span.line, span.column), (3, 14));
}

#[test]
fn nested_parse_call_argument_reaches_reply_refresh_with_its_source_span() {
    let source = b"<Badge text={FormatNumber(Count(Parse($$tc(1), \"json\").rows), 0)} />";
    let mut s = session();
    let ordinary = s.finish(source, [(1, record())].into(), vec![]).unwrap();
    assert_eq!(
        ordinary
            .diagnostics
            .iter()
            .map(|d| d.code())
            .collect::<Vec<_>>(),
        [Code::ReplyForbidden]
    );
    assert!(snapshot::parse_keys(s.program.as_ref().unwrap()).is_empty());

    // Computed reply values are forbidden today. Exercise refresh with a resolved
    // expression tree so traversal remains safe independently of that policy.
    let program = crate::prepare::prepare(
        source,
        Mode::Program,
        &crate::prepare::types::TypeContext::default(),
    )
    .unwrap();
    let keys = snapshot::parse_keys(&program);
    assert_eq!(keys.len(), 1);
    let span = render::parse_span(&program, &keys[0]).unwrap();
    assert_eq!((span.line, span.column), (1, 33));
    s.program = Some(program);
    let ready = s
        .event(Event::Snapshot {
            reference: 1,
            result: Ok(b"[]".to_vec()),
        })
        .unwrap()
        .unwrap();
    assert!(ready.diagnostics.is_empty(), "{:?}", ready.diagnostics);
    assert_eq!(s.prepared.len(), 1);
    assert_eq!(ready.plain_text.as_str(), "[0]");
}

#[test]
fn unknown_snapshot_does_not_retain_or_revise_and_real_snapshot_still_applies() {
    let mut s = session();
    let chat = s.accounts.chat_handle();
    let initial = s
        .finish(
            b"<Chart kind=\"bar\" data={Parse($$tc(1), \"json\")} x=\"label\" y=\"value\" />",
            [(1, record())].into(),
            vec![],
        )
        .unwrap();
    let reply_retained = s.accounts.local_usage_for_tests().retained;
    let chat_retained = chat.usage().retained;
    assert!(reply_retained > 0);
    let ignored = s
        .event(Event::Snapshot {
            reference: 404,
            result: Ok(br#"[{"unexpected":"ignored"}]"#.to_vec()),
        })
        .unwrap();
    assert_eq!(
        (
            ignored.is_none(),
            s.accounts.local_usage_for_tests().retained,
            chat.usage().retained
        ),
        (true, reply_retained, chat_retained),
    );
    let ready = s
        .event(Event::Snapshot {
            reference: 1,
            result: Ok(br#"[{"label":"a","value":7}]"#.to_vec()),
        })
        .unwrap()
        .unwrap();
    assert_eq!(ready.id, initial.id + 1);
    assert!(ready.diagnostics.is_empty());
    assert_eq!(ready.plain_text.as_str(), "[chart: bar, 1 points]");
    assert_eq!(measure(&ready).boxes[0].state, RenderState::Ready);
    assert!(s.accounts.local_usage_for_tests().retained > reply_retained);
}

#[test]
fn a_reply_session_accepts_an_equal_catalog_copy_and_refuses_a_modified_one() {
    let open = |catalog: &Catalog| {
        Session::new(
            Profile::Reply,
            "1.0".into(),
            catalog,
            layout(),
            crate::SharedAccount::chat(),
            crate::SharedAccount::app(),
        )
    };
    // A separately loaded copy is not the shared instance, but its digest is
    // the embedded catalog's, so it is the same catalog v1.
    let copy = Catalog::load().unwrap();
    assert!(!std::ptr::eq(&copy, Catalog::shared()));
    assert!(open(&copy).is_ok());
    // Any change to the catalog changes its digest, and a session must not
    // claim to run under a catalog it does not evaluate with.
    let mut modified = Catalog::load().unwrap();
    modified.vocabulary.tone.push("loud".into());
    assert!(matches!(open(&modified), Err(Error::Catalog)));
}

/// A reply drawn without its catalog reads as its readable text: a badge as
/// its bare label, where the plain text keeps the catalog's `[label]`. A
/// table, which replies held until the catalog took it out of them, keeps
/// its source in the plain text and reads as its rows (header first, cells
/// tab-separated, in the named column order), so a reply stamped with an
/// older catalog still shows its table as lines.
#[test]
fn readable_text_gives_a_retired_table_its_rows_and_a_badge_its_label() {
    let table = "<Table data={[{state: \"up\", service: \"api\"}, {state: \"down\", service: \"db\"}]} columns={[\"service\", {key: \"state\", label: \"State\"}]} />";
    let source = format!("Tests finished. <Badge tone=\"success\">17 passed</Badge>\n\n{table}\n");
    let done = finish(source.as_bytes());
    assert_eq!(
        done.diagnostics
            .iter()
            .map(|d| d.code())
            .collect::<Vec<_>>(),
        [Code::ReplyForbidden]
    );
    assert_eq!(
        done.plain_text.as_str(),
        format!("Tests finished. [17 passed]\n\n{table}\n")
    );
    assert_eq!(
        done.readable_text.as_str(),
        "Tests finished. 17 passed\n\nservice\tState\napi\tup\ndb\tdown\n"
    );
}

/// Only written rows read as rows: a retired table whose rows came from a
/// tool reads as one plain line instead, and never as its tag source.
#[test]
fn a_retired_table_without_written_rows_reads_as_one_line() {
    for table in [
        "<Table data={Parse($$tc(1), \"json\")} />",
        "<Table data={Parse($$tc(22), \"json\", {columns: {path: \"text\"}})} columns={[\"path\"]} displayRows={6} />",
        "<Table data={$$tc(3)} />",
    ] {
        let source = format!("Sizes:\n\n{table}\n");
        let done = finish(source.as_bytes());
        assert_eq!(
            done.readable_text.as_str(),
            format!("Sizes:\n\n{}\n", super::render::UNSHOWN_TABLE),
            "{table}"
        );
        assert!(!done.readable_text.as_str().contains('<'), "{table}");
    }
}

/// With no columns named, the first row's keys are the columns; a cell's
/// tabs and line breaks become spaces; a long table stops at 200 rows.
#[test]
fn readable_text_bounds_a_long_table() {
    let rows: Vec<String> = (0..203)
        .map(|n| format!("{{n: {n}, note: \"a\\tb\\nc\"}}"))
        .collect();
    let source = format!("<Table data={{[{}]}} />", rows.join(", "));
    let done = finish(source.as_bytes());
    let lines: Vec<&str> = done.readable_text.as_str().lines().collect();
    assert_eq!(lines[0], "n\tnote");
    assert_eq!(lines[1], "0\ta b c");
    assert_eq!(lines.len(), 1 + 200 + 1);
    assert_eq!(lines[201], "…and 3 more rows");
}

/// While streaming, the readable text is the words so far, so an app that
/// doesn't hold the catalog has something to draw before the reply finishes.
#[test]
fn a_provisional_revision_carries_the_words_so_far() {
    let mut s = session();
    let source = b"First paragraph.\n\nSecond one, still ";
    let latest = source
        .iter()
        .filter_map(|byte| s.chunk(std::slice::from_ref(byte)).unwrap())
        .last()
        .unwrap();
    assert!(latest.provisional);
    assert_eq!(latest.plain_text.as_str(), "");
    assert!(latest
        .readable_text
        .as_str()
        .starts_with("First paragraph.\n\nSecond one"));
}

use crate::eval::tree::TreeValue;

/// The streamed props of each closed component in a candidate tree, by name.
fn streamed_props(tree: &Tree) -> Vec<(String, Vec<(String, TreeValue)>)> {
    fn walk(
        nodes: &[crate::eval::tree::TreeNode],
        out: &mut Vec<(String, Vec<(String, TreeValue)>)>,
    ) {
        for node in nodes {
            match node {
                crate::eval::tree::TreeNode::Component {
                    name,
                    props,
                    children,
                    ..
                } => {
                    out.push((
                        name.as_str().to_owned(),
                        props
                            .iter()
                            .map(|(key, value)| (key.as_str().to_owned(), value.clone()))
                            .collect(),
                    ));
                    walk(children, out);
                }
                crate::eval::tree::TreeNode::Markdown { children, .. } => walk(children, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&tree.blocks, &mut out);
    out
}

/// A closed component in a streaming reply shows the props the stored reply
/// keeps, in source order: plain data that fits its catalog entry. An address,
/// a prop the catalog doesn't declare, and a value the catalog refuses are
/// left out until the reply is stored.
#[test]
fn streamed_components_carry_their_checked_literal_props() {
    let source = "<Callout tone=\"warning\" title=\"Before you merge\">\nCheck CI.\n</Callout>\n\n\
        <LinkCard href=\"https://example.com/notes\" title=\"Notes\" />\n\n\
        <Badge tone=\"purple\" text=\"odd\" />\n\n\
        <Badge text=\"kept\" size=\"large\" />\n\nmore";
    let mut s = session();
    s.chunk(source.as_bytes()).unwrap();
    let streamed = streamed_props(&s.candidate.as_ref().unwrap().tree);
    let text = |value: &str| TreeValue::String(DisplayText::new(value));
    assert_eq!(
        streamed,
        [
            (
                "Callout".to_owned(),
                vec![
                    ("tone".to_owned(), text("warning")),
                    ("title".to_owned(), text("Before you merge")),
                ]
            ),
            (
                "LinkCard".to_owned(),
                vec![("title".to_owned(), text("Notes"))]
            ),
            ("Badge".to_owned(), vec![("text".to_owned(), text("odd"))]),
            ("Badge".to_owned(), vec![("text".to_owned(), text("kept"))]),
        ]
    );
    // The stored reply keeps the same props of the Callout, in the same
    // order, and the LinkCard's address once stored. A prop the catalog
    // refuses makes the stored reply draw its tag as text: the stored reply
    // decides, and the streamed one only shows what can't be wrong.
    let stored = s.finish(b"", Default::default(), vec![]).unwrap();
    let stored = streamed_props(&stored.tree);
    assert_eq!(stored[0], streamed[0]);
    assert_eq!(stored[1].1[0].0, "href");
    assert_eq!(stored.len(), 2);
}

/// Each component in a candidate tree, depth first: its name, its streaming
/// mark, and the words of its children.
fn streamed_marks(tree: &Tree) -> Vec<(String, Option<crate::Streaming>, String)> {
    fn words(nodes: &[crate::eval::tree::TreeNode], out: &mut String) {
        for node in nodes {
            match node {
                crate::eval::tree::TreeNode::Text(text) => out.push_str(text.as_str()),
                crate::eval::tree::TreeNode::Component { children, .. }
                | crate::eval::tree::TreeNode::Markdown { children, .. } => words(children, out),
                _ => {}
            }
        }
    }
    fn walk(
        nodes: &[crate::eval::tree::TreeNode],
        out: &mut Vec<(String, Option<crate::Streaming>, String)>,
    ) {
        for node in nodes {
            match node {
                crate::eval::tree::TreeNode::Component {
                    name,
                    children,
                    streaming,
                    ..
                } => {
                    let mut said = String::new();
                    words(children, &mut said);
                    out.push((name.as_str().to_owned(), *streaming, said));
                    walk(children, out);
                }
                crate::eval::tree::TreeNode::Markdown { children, .. } => walk(children, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&tree.blocks, &mut out);
    out
}

/// A callout draws open once its opening tag's line ends, its body streams
/// inside it, and the same key marks it from the first picture to the
/// stored one's predecessor. Its closing tag never shows as body text. The
/// stored reply carries no streaming marks.
#[test]
fn a_callout_draws_open_while_its_body_streams() {
    let lead = "Status:\n\n";
    let source = format!(
        "{lead}<Callout tone=\"warning\" title=\"Before you merge\">\nCheck CI first.\nThen tag it.\n</Callout>\n\nDone."
    );
    let key = lead.len() as u64;
    let mut s = session();
    let mut pictures = Vec::new();
    for byte in source.as_bytes() {
        if s.chunk(std::slice::from_ref(byte)).unwrap().is_some() {
            pictures.push(streamed_marks(&s.candidate.as_ref().unwrap().tree));
        }
    }
    let open = |said: &str| {
        vec![(
            "Callout".to_owned(),
            Some(crate::Streaming { key, open: true }),
            said.to_owned(),
        )]
    };
    // Nothing draws before the opening tag's line ends.
    let first = pictures.iter().position(|marks| !marks.is_empty()).unwrap();
    assert_eq!(pictures[first], open(""), "{pictures:?}");
    assert!(pictures.contains(&open("Check CI first.")), "{pictures:?}");
    assert!(
        pictures.iter().all(|marks| marks
            .iter()
            .all(|(_, _, said)| !said.contains("</") && !said.contains("Callout"))),
        "{pictures:?}"
    );
    let closed = pictures.last().unwrap();
    assert_eq!(
        closed[0].1,
        Some(crate::Streaming { key, open: false }),
        "{closed:?}"
    );
    let stored = s.finish(b"", Default::default(), vec![]).unwrap();
    assert!(streamed_marks(&stored.tree)
        .iter()
        .all(|(_, streaming, _)| streaming.is_none()));
}

/// An open tag the reply catalog doesn't let replies hold as a block of
/// blocks draws its body as ordinary text, with no component: the stored
/// reply may refuse it. A closed inline component still carries its key.
#[test]
fn an_open_tag_replies_cant_hold_as_a_block_draws_only_its_body() {
    let source = "<Table>\nRows so far.\nmore";
    let mut s = session();
    s.chunk(source.as_bytes()).unwrap();
    let tree = &s.candidate.as_ref().unwrap().tree;
    assert!(streamed_marks(tree).is_empty(), "{tree:?}");
    let mut text = String::new();
    for block in &tree.blocks {
        if let crate::eval::tree::TreeNode::Markdown { children, .. } = block {
            for child in children {
                if let crate::eval::tree::TreeNode::Text(words) = child {
                    text.push_str(words.as_str());
                }
            }
        }
    }
    assert!(text.starts_with("Rows so far."), "{tree:?}");

    let mut s = session();
    s.chunk(b"Tests: <Badge tone=\"success\">17 passed</Badge> and more")
        .unwrap();
    let marks = streamed_marks(&s.candidate.as_ref().unwrap().tree);
    assert_eq!(
        marks,
        [(
            "Badge".to_owned(),
            Some(crate::Streaming {
                key: 7,
                open: false
            }),
            "17 passed".to_owned()
        )]
    );
}

/// A long stored reply of many short lists keeps its components. Its tree has
/// more nodes than a program's may have.
#[test]
fn a_long_stored_reply_of_many_lists_keeps_its_components() {
    let mut source = String::from("<Badge text=\"first\" />\n\n");
    for section in 0..200 {
        source.push_str(&format!(
            "## Part {section}\n\n- one **bold**\n- two `code`\n- three\n\n"
        ));
    }
    source.push_str("<Badge text=\"last\" />\n");
    let stored = finish(source.as_bytes());
    assert_eq!(streamed_props(&stored.tree).len(), 2);
    assert!(!stored.tree.blocks.is_empty());
}

/// Code indented into a list item stays there when the reply is stored, as it
/// did while the reply was written.
#[test]
fn code_in_a_list_item_stays_in_its_list() {
    let source = "1. one\n\n   ```sh\n   ls\n   ```\n\n2. two\n";
    let stored = finish(source.as_bytes());
    assert_eq!(stored.tree.blocks.len(), 1, "{:?}", stored.tree.blocks);
}
