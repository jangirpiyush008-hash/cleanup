// Phase 8a live probe: `cargo run --release --example probe_duplicates [min_MB]`
fn mb(b: u64) -> String {
    if b >= 1_000_000_000 { format!("{:.2} GB", b as f64 / 1e9) } else { format!("{:.1} MB", b as f64 / 1e6) }
}

fn main() {
    use maccleanup_lib::scanners::{duplicates, ScanContext};
    let min_mb: u64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(1);
    let ctx = ScanContext::for_tests();
    let t = std::time::Instant::now();
    let r = duplicates::build(&ctx, Some(min_mb * 1024 * 1024));
    let s = &r.stats;
    println!("Platform: {}   min size: {} MB   ({:.1} s)", r.platform, min_mb, t.elapsed().as_secs_f64());

    println!("\n── Roots ──");
    for x in &r.roots {
        println!("   {:<10} [{}]  {} files considered  (sub-dirs denied: {})", x.label, x.status, x.files_considered, x.subpaths_skipped_permission);
    }

    println!("\n── Funnel ──");
    println!("   considered {} → stage1 (size+type) {} → stage2 (head+tail) {} → stage3 (SHA-256) {}",
        s.files_considered, s.stage1_candidates, s.stage2_candidates, s.stage3_hashed);
    println!("   hashed {}   hard links collapsed {}   cloud placeholders skipped {}   unreadable {}",
        mb(s.bytes_hashed), s.hard_links_collapsed, s.skipped_cloud_placeholders, s.skipped_unreadable);

    println!("\n── Result ──");
    println!("   {} groups, {} copies, {} reclaimable (all Protected — review in Finder){}",
        s.groups, s.duplicate_files, mb(s.reclaimable_bytes), if r.groups_truncated { " [list truncated]" } else { "" });

    println!("\n── Top 15 groups by reclaimable ──");
    for g in r.groups.iter().take(15) {
        println!("   {:>10} reclaimable  ·  {} × {} .{}", mb(g.reclaimable_bytes), g.files.len(), mb(g.size_bytes), g.file_type);
        for (i, f) in g.files.iter().enumerate() {
            let keep = if Some(i) == g.suggested_keep { " ← suggested keep" } else { "" };
            let links = if f.hard_link_aliases.is_empty() { String::new() } else { format!("  (+{} hard links)", f.hard_link_aliases.len()) };
            println!("        [{}] {}{}{}", f.root_label, f.path, links, keep);
        }
    }
}
