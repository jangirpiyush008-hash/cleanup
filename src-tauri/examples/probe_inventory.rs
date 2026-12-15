fn main() {
    use maccleanup_lib::scanners::{application_inventory, ScanContext};
    let ctx = ScanContext::for_tests();
    let inv = application_inventory::build(&ctx);
    println!("Platform: {}", inv.platform);
    println!("Applications discovered: {}", inv.applications.len());
    println!("Coverage: inspected={} skipped_perm={} elapsed={}ms",
             inv.coverage.paths_inspected,
             inv.coverage.paths_skipped_permission,
             inv.coverage.elapsed_ms);
    println!();
    println!("Top 20 by total storage footprint:");
    let mut apps = inv.applications.clone();
    apps.sort_by(|a, b| b.total_bytes.cmp(&a.total_bytes));
    for a in apps.iter().take(20) {
        println!("  {:>10} MB  {:<40}  id={:<40}  data={} MB",
                 a.total_bytes / 1_000_000,
                 a.display_name.chars().take(40).collect::<String>(),
                 a.bundle_id.as_deref().unwrap_or("-").chars().take(40).collect::<String>(),
                 a.data.total_data_bytes / 1_000_000);
    }
}
