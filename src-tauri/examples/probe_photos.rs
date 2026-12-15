// Phase 7 live probe: `cargo run --example probe_photos`
fn mb(b: u64) -> String {
    if b >= 1_000_000_000 { format!("{:.2} GB", b as f64 / 1e9) } else { format!("{} MB", b / 1_000_000) }
}

fn main() {
    use maccleanup_lib::scanners::{photo_library, ScanContext};
    let ctx = ScanContext::for_tests();
    let t = std::time::Instant::now();
    let r = photo_library::build(&ctx);
    println!("Platform: {}   ({} ms)", r.platform, t.elapsed().as_millis());
    println!();

    println!("── Roots ──");
    for x in &r.roots {
        println!("   {:<10} [{}]  {} files, {}  (sub-dirs denied: {})  {}",
            x.label, x.status, x.media_files, mb(x.media_bytes), x.subpaths_skipped_permission, x.path);
    }

    println!("\n── Libraries (measured, never traversed) ──");
    if r.libraries.is_empty() { println!("   (none found)"); }
    for l in &r.libraries {
        let note = if l.permission_denied { "  ✗ permission denied — size unknown (grant Photos/FDA)" }
                   else if l.size_incomplete { "  ⚠ partial — size is a lower bound" } else { "" };
        println!("   {:<22} {:>10}  {} files  {}{}", l.label, mb(l.size_bytes), l.file_count, l.path, note);
    }

    println!("\n── By kind ──");
    for k in &r.by_kind {
        println!("   {:<9} {:>7} files  {:>10}  (on disk {})",
            format!("{:?}", k.kind), k.file_count, mb(k.size_bytes), mb(k.allocated_bytes));
    }

    println!("\n── By format (top 12) ──");
    for f in r.by_format.iter().take(12) {
        println!("   {:<9} {:>7} files  {:>10}", f.format, f.file_count, mb(f.size_bytes));
    }

    println!("\n── Largest videos (top 10 of {}) ──", r.largest_videos.len());
    for v in r.largest_videos.iter().take(10) {
        println!("   {:>10}  [{}] {}{}", mb(v.size_bytes), v.root_label, v.file_name,
            if v.cloud_placeholder { "  ☁ cloud-only" } else { "" });
    }

    println!("\n── Largest photos (top 10 of {}) ──", r.largest_photos.len());
    for p in r.largest_photos.iter().take(10) {
        println!("   {:>10}  [{}] {} ({}){}", mb(p.size_bytes), p.root_label, p.file_name, p.format,
            if p.cloud_placeholder { "  ☁ cloud-only" } else { "" });
    }

    println!("\n── Cloud-only placeholders ──");
    println!("   {} files, {} not on this disk", r.totals.cloud_placeholder_count, mb(r.totals.cloud_placeholder_bytes));
    for p in r.cloud_placeholders.iter().take(5) {
        println!("   {:>10}  {}", mb(p.size_bytes), p.path);
    }

    let t = &r.totals;
    println!("\n── Totals ──");
    println!("   {} loose media files, {} apparent / {} on disk, all Protected",
        t.file_count, mb(t.size_bytes), mb(t.allocated_bytes));
    println!("   + {} in media libraries", mb(t.library_bytes));
    println!("   coverage: inspected={} skipped_perm={} skipped_other={}",
        r.coverage.paths_inspected, r.coverage.paths_skipped_permission, r.coverage.paths_skipped_other);
}
