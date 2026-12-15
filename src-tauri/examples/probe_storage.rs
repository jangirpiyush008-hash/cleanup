// Phase 9 live probe:
//   cargo run --release --example probe_storage [root] [threshold_MB]
// Prints the storage tree (depth 2) and large files ≥ threshold under root.
fn h(b: u64) -> String {
    if b >= 1_000_000_000 { format!("{:.2} GB", b as f64 / 1e9) } else { format!("{:.1} MB", b as f64 / 1e6) }
}

fn print(n: &maccleanup_lib::models::StorageNode, depth: usize, max: usize) {
    let flag = if n.permission_denied { "  ✗ denied" } else if n.incomplete { "  ⚠ partial" } else { "" };
    println!("{}{:>10} alloc  {:>10} apparent  {:?}  {}{}", "   ".repeat(depth + 1),
        h(n.allocated_bytes), h(n.apparent_bytes), n.kind, n.name, flag);
    if depth < max { for c in &n.children { print(c, depth + 1, max); } }
}

fn main() {
    use maccleanup_lib::models::ScanMode;
    use maccleanup_lib::scanners::{large_files::LargeFilesScanner, storage_explorer as se, ScanContext, Scanner};
    use std::sync::{atomic::AtomicBool, Arc};
    let args: Vec<String> = std::env::args().collect();
    let root = match args.get(1) {
        Some(p) => se::validate_scan_root(ScanMode::CustomFolder, p).expect("invalid root"),
        None => maccleanup_lib::platform::home(),
    };
    let mb: u64 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(500);

    let ctx = ScanContext::for_tests();
    let t = std::time::Instant::now();
    let r = se::explore(&ctx, &root, se::ExploreOptions { max_depth: 2, top_children: 10 });
    let t_ = &r.totals;
    println!("Root: {}   ({:.1} s)", r.root, t.elapsed().as_secs_f64());
    println!("Volume: {} used of {} ({} free)", h(r.volume.used), h(r.volume.total), h(r.volume.free));
    println!("Tree: {} allocated / {} apparent, {} files, {} dirs", h(t_.allocated_bytes), h(t_.apparent_bytes), t_.file_count, t_.dir_count);
    println!("      hard links collapsed {}, mount points skipped {}, dirs denied {}{}",
        t_.hard_links_collapsed, t_.mount_points_skipped, t_.dirs_skipped_permission,
        if r.tree.incomplete { "  — sizes are a LOWER BOUND" } else { "" });
    println!();
    print(&r.tree, 0, 2);

    let lctx = ScanContext::new("probe".into(), ScanMode::CustomFolder, Some(root.clone()), Arc::new(AtomicBool::new(false)), None)
        .with_large_file_threshold(mb * 1024 * 1024);
    let t = std::time::Instant::now();
    let out = LargeFilesScanner.scan(&lctx);
    println!("\n── Large files ≥ {} MB under {} ({:.1} s) — all Protected ──", mb, root.display(), t.elapsed().as_secs_f64());
    for i in out.items.iter().take(25) { println!("   {:>10}  {}", h(i.size), i.path); }
    for e in &out.errors { println!("   ✗ {}: {}", e.path, e.reason); }
}
