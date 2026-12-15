// Phase 10 dry run: `cargo run --example probe_preflight [quick|deep]`
// Scans, fingerprints every item, then runs ONLY DeletionEngine::preflight
// on each — the exact gate cleanup uses — and prints the verdicts.
// NOTHING is moved to Trash: move_one() is never called.
fn main() {
    use maccleanup_lib::models::ScanMode;
    use maccleanup_lib::safety::deletion::{DeletionEngine, Options};
    use maccleanup_lib::safety::fingerprint;
    use maccleanup_lib::scanners::{scanners_for_mode, ScanContext};
    use std::collections::BTreeMap;

    let mode = match std::env::args().nth(1).as_deref() { Some("deep") => ScanMode::Deep, _ => ScanMode::Quick };
    let ctx = ScanContext::for_tests();
    let mut items = Vec::new();
    for s in scanners_for_mode(mode) { items.extend(s.scan(&ctx).items); }
    for i in &mut items { i.fingerprint = fingerprint::capture(std::path::Path::new(&i.path)); }

    let (mut pass, mut pass_bytes) = (0, 0u64);
    let mut refused: BTreeMap<String, (u32, String)> = BTreeMap::new();
    for i in &items {
        match DeletionEngine::preflight(i, &Options::default()) {
            Ok(_) => { pass += 1; pass_bytes += i.size; }
            Err(reason) => {
                let key: String = reason.chars().take(60).collect();
                let e = refused.entry(key).or_insert((0, i.path.clone()));
                e.0 += 1;
            }
        }
    }
    println!("{:?} scan: {} items, {} fingerprinted", mode, items.len(), items.iter().filter(|i| i.fingerprint.is_some()).count());
    println!("  would pass preflight: {} items, {:.1} MB", pass, pass_bytes as f64 / 1e6);
    println!("  refused:");
    for (reason, (n, example)) in &refused { println!("    {:>4} × {}…  e.g. {}", n, reason, example); }
    println!("\n(dry run — nothing was moved to Trash)");
}
