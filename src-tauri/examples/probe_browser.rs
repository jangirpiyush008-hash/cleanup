fn main() {
    use maccleanup_lib::scanners::{browser_data, ScanContext};
    let ctx = ScanContext::for_tests();
    let r = browser_data::build(&ctx);
    println!("Platform: {}", r.platform);
    println!();
    for b in &r.browsers {
        let state = match (b.installed, b.is_running, b.roots_skipped_permission.is_empty()) {
            (false, _, false) => "unverified (permission denied — grant FDA)",
            (false, _, true)  => "not installed",
            (true, true, _)   => "installed, RUNNING (cleanup refused)",
            (true, false, _)  => "installed",
        };
        println!("── {} [{}] ──", b.browser_name, state);
        for p in &b.roots_skipped_permission { println!("   ✗ (perm) {}", p); }
        if b.installed {
            println!("   total: protected={} MB  review={} MB  safe={} MB",
                b.totals.protected_bytes / 1_000_000,
                b.totals.review_bytes / 1_000_000,
                b.totals.safe_bytes / 1_000_000);
            for p in &b.profiles {
                if p.totals.total_bytes < 1024 * 1024 { continue; }
                println!("   · profile '{}': {} MB total  (safe {} / review {} / protected {})",
                    p.profile_name,
                    p.totals.total_bytes / 1_000_000,
                    p.totals.safe_bytes / 1_000_000,
                    p.totals.review_bytes / 1_000_000,
                    p.totals.protected_bytes / 1_000_000);
                let mut items = p.items.clone();
                items.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
                for i in items.iter().take(6) {
                    if i.size_bytes < 1024 * 1024 { continue; }
                    let flag = if i.contains_session { " [session]" } else { "" };
                    println!("       {:>5} MB  [{:?}]{}  {}  ({})",
                        i.size_bytes / 1_000_000, i.class, flag, i.label, i.category);
                }
            }
        }
        println!();
    }
}
