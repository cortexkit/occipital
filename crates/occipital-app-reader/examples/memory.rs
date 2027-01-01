//! What a chat that is held in memory costs there, and how long its pages take.
//!
//! `cargo run --release -p occipital-app-reader --example memory`

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use occipital_app_reader::chat_list::{ChatList, Message};
use occipital_app_reader::source::Row;
use occipital_chat_list::View;
use serde_json::json;

struct Counting;
static HELD: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system's allocator as it came.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HELD.fetch_add(layout.size(), Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

const KEY: &str = "ses_00000000ffe6w3gKG1wPcHK6N";

/// Words that don't repeat from message to message.
fn words(seed: u64, count: u64) -> String {
    let word = |at: u64| {
        let mixed = (seed * 1_000 + at).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
        format!("{mixed:x}")
    };
    (0..count).map(word).collect::<Vec<_>>().join(" ")
}

fn row(at: u64) -> Row {
    let call = |slot: u64| {
        let id = format!("toolu_01{at:08}{slot}abcdefghij");
        json!({"type": "tool", "callId": id, "callKey": format!("{KEY}/msg_{at:08}/{id}"),
            "schemaPin": "tp2:bash:0123456789abcdef0123456789abcdef:2", "tool": "mcp_aft_bash",
            "input": {"command": format!("cargo test -p occipital-module -- {}", words(at + slot, 4)),
                "description": words(at * slot, 4), "workdir": "/home/mara/meadow"},
            "startedAtMs": 1_767_268_800_000_u64 + at, "finishedAtMs": 1_767_268_801_000_u64 + at,
            "isError": false, "outputBytes": 5_000 + at, "order": slot,
            "partKey": format!("prt_{at}_{slot}")})
    };
    let parts = json!([
        {"type": "reasoning", "text": words(at, 40), "order": 0, "partKey": format!("prt_{at}_0")},
        {"type": "text", "text": words(at + 7, 40), "order": 1, "partKey": format!("prt_{at}_1")},
        call(2),
        call(3),
    ]);
    Row {
        mid: format!("msg_{at:026}"),
        ordinal: Some(at),
        written_at: Some(1_767_268_800_000),
        display: json!({"role": "assistant", "parts": parts, "text": words(at + 7, 40),
            "replyMethod": "say", "replyModel": {"provider": "anthropic",
                "model": "claude-opus-5-6", "variant": "high"}}),
        results: vec![],
        run: Some(format!("run_{}", at / 40)),
    }
}

fn main() {
    let many: u64 = std::env::args()
        .nth(1)
        .map_or(1_000, |many| many.parse().unwrap());
    let before = HELD.load(Relaxed);
    let messages: Vec<Message> = (1..=many)
        .map(|at| Message {
            row: row(at),
            facts: Default::default(),
        })
        .collect();
    let text: usize = (messages.iter())
        .map(|message| message.row.display.to_string().len())
        .sum();
    let started = Instant::now();
    let mut list = ChatList::new("log".into(), 1);
    list.read(1, many, messages, true);
    for at in 1..=many {
        for slot in 2..4 {
            let record = json!({"record": {"exit_code": 0, "duration_ms": 1_000 + at, "lines": at,
                "command": words(at + slot, 4)}, "detail": true});
            let key = format!("{KEY}/msg_{at:08}/toolu_01{at:08}{slot}abcdefghij");
            list.call(key, record.as_object().unwrap().clone());
        }
    }
    list.change();
    let filled = started.elapsed();
    let held = HELD.load(Relaxed) - before;
    println!("{many} messages, {} bytes each as text", text as u64 / many);
    println!(
        "held: {} bytes each, {} MB in all",
        held as u64 / many,
        held / 1_000_000
    );
    println!("filled in {filled:?}");
    for count in [60, 200] {
        let started = Instant::now();
        let (answer, _) = list.page(View::Full, None, count);
        let made = started.elapsed();
        let bytes = serde_json::to_vec(&answer).unwrap().len();
        println!(
            "{count} entries: {made:?}, encoded after {:?}, {bytes} bytes",
            started.elapsed()
        );
    }
    let started = Instant::now();
    list.chat(json!({"a": 1}).as_object().unwrap().clone());
    list.arrived(&[]);
    list.change();
    println!("a change: {:?}", started.elapsed());
}
