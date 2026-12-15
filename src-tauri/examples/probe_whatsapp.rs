fn main() {
    use maccleanup_lib::scanners::{whatsapp_analyzer, ScanContext};
    let ctx = ScanContext::for_tests();
    let r = whatsapp_analyzer::build(&ctx);
    println!("WhatsApp running: {}", r.is_running);
    println!("Roots found:        {}", r.roots_found.len());
    for p in &r.roots_found { println!("  ✓ {}", p); }
    println!("Roots skipped (perm): {}", r.roots_skipped_permission.len());
    for p in &r.roots_skipped_permission { println!("  ✗ {}", p); }
    println!();
    println!("Totals:  protected={} MB  review={} MB  safe={} MB  total={} MB",
        r.totals_by_class.protected_bytes / 1_000_000,
        r.totals_by_class.review_bytes / 1_000_000,
        r.totals_by_class.safe_bytes / 1_000_000,
        r.totals_by_class.total_bytes / 1_000_000);
    println!();
    println!("Items:");
    let mut items = r.items.clone();
    items.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    for i in &items {
        println!("  {:<10} {:>8} MB  [{:?}]  {}",
            i.category, i.size_bytes / 1_000_000, i.class, i.label);
    }
}
