// Phase 8b live probe: `cargo run --release --example probe_near_duplicates [threshold]`
fn mb(b: u64) -> String {
    if b >= 1_000_000_000 { format!("{:.2} GB", b as f64 / 1e9) } else { format!("{:.1} MB", b as f64 / 1e6) }
}

fn main() {
    use maccleanup_lib::scanners::{near_duplicates, ScanContext};
    let th: Option<u32> = std::env::args().nth(1).and_then(|a| a.parse().ok());
    let ctx = ScanContext::for_tests();
    let t = std::time::Instant::now();
    let r = near_duplicates::build(&ctx, th);
    let s = &r.stats;
    println!("Platform: {}   threshold: {}/64   ({:.1} s)", r.platform, r.threshold, t.elapsed().as_secs_f64());

    println!("\n── Roots ──");
    for x in &r.roots {
        println!("   {:<10} [{}]  {} images  (sub-dirs denied: {})", x.label, x.status, x.files_considered, x.subpaths_skipped_permission);
    }
    println!("\n── Coverage ──");
    println!("   found {}  decoded {}  unsupported (HEIC/WebP/RAW…) {}  failed {}  too large {}  cloud {}  low-detail {}  hard links {}",
        s.images_found, s.decoded, s.unsupported_format, s.decode_failed, s.skipped_too_large,
        s.skipped_cloud_placeholders, s.skipped_low_detail, s.hard_links_collapsed);
    println!("\n── Result (recommendation only — all Protected) ──");
    println!("   {} groups, {} images, up to {} reviewable{}", s.groups, s.images_in_groups, mb(s.potential_bytes),
        if r.groups_truncated { " [list truncated]" } else { "" });
    for g in r.groups.iter().take(12) {
        println!("\n   {} similar images · max distance {} · up to {}", g.files.len(), g.max_distance, mb(g.potential_bytes));
        for (i, f) in g.files.iter().enumerate() {
            let keep = if i == g.suggested_keep { "  ← suggested keep" } else { "" };
            println!("      d={:<2} {:>5}×{:<5} {:>9}  [{}] {}{}", f.distance_to_keep, f.width, f.height, mb(f.size_bytes), f.root_label, f.path, keep);
        }
    }
}
