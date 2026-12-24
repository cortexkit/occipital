//! How long a file takes, as a document and as a reply that grows word by word:
//! `cargo run --release -p cortexkit-occipital-blocks --example measure -- FILE…`
use std::time::Instant;

use occipital_blocks::{document, reply, Growing};

fn main() {
    println!("       bytes  blocks  document ms  reply ms  growing: whole ms, slowest word ms, most touched");
    for path in std::env::args().skip(1) {
        let Ok(source) = std::fs::read_to_string(&path) else {
            continue;
        };
        let start = Instant::now();
        let blocks = document(&source);
        let document_ms = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        let stored = reply(&source);
        let reply_ms = start.elapsed().as_secs_f64() * 1e3;

        let mut growing = Growing::new();
        let (mut slowest, mut touched) = (0f64, 0);
        let start = Instant::now();
        for word in source.split_inclusive(' ') {
            let start = Instant::now();
            growing.push(word);
            slowest = slowest.max(start.elapsed().as_secs_f64() * 1e3);
            touched = touched.max(growing.touched());
        }
        let whole = start.elapsed().as_secs_f64() * 1e3;
        let shown = growing.blocks().len();
        let (_, changes) = growing.store(&source);
        println!(
            "{:>12} {:>7} {document_ms:>12.2} {reply_ms:>9.2}  {whole:>10.2} {slowest:>8.3} {touched:>6}   {shown} blocks, {} of {} changed when stored  {path}",
            source.len(),
            blocks.blocks.len(),
            changes.len(),
            stored.blocks.len(),
        );
    }
}
