//! Prints quality and balance metrics for `memory/verified_dataset.jsonl`.
//! Usage: `cargo run --manifest-path core/Cargo.toml --example dataset_stats`

use std::path::Path;
use winengine_core::verified_log::dataset_stats;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let stats = dataset_stats(&root);
    println!("Verified samples : {}", stats.verified_total);
    println!("Rejected samples : {}", stats.rejected_total);
    println!("Train / Val      : {} / {}", stats.train_count, stats.val_count);
    println!("Malformed lines  : {}", stats.malformed_lines);
    println!("By language      : {:?}", stats.by_language);
    println!("By human lang    : {:?}", stats.by_human_lang);
}
