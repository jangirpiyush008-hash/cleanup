fn main() {
    use maccleanup_lib::scanners::{messaging_apps, ScanContext};
    let ctx = ScanContext::for_tests();
    let r = messaging_apps::build(&ctx);
    println!("Platform: {}", r.platform);
    println!();
    for app in &r.apps {
        let state = match (app.installed, app.is_running) {
            (false, _) => "not installed",
            (true, true) => "installed, running",
            (true, false) => "installed, not running",
        };
        println!("── {} [{}] ──", app.app_name, state);
        for p in &app.roots_found { println!("   ✓ {}", p); }
        for p in &app.roots_skipped_permission { println!("   ✗ (perm) {}", p); }
        if app.installed {
            println!("   totals:  protected={} MB  review={} MB  safe={} MB  total={} MB",
                     app.totals.protected_bytes / 1_000_000,
                     app.totals.review_bytes / 1_000_000,
                     app.totals.safe_bytes / 1_000_000,
                     app.totals.total_bytes / 1_000_000);
            for i in &app.items {
                if i.size_bytes < 1024 * 1024 { continue; } // skip sub-1MB noise
                println!("     {:>7} MB  [{:?}]  {}  ({})",
                         i.size_bytes / 1_000_000, i.class, i.label, i.category);
            }
        }
        println!();
    }
}
