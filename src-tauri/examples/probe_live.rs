fn main() {
    let r = maccleanup_lib::platform::permissions::probe_all();
    println!("Platform: {}", r.platform);
    println!("Summary:  {}", r.overall_summary);
    for p in &r.permissions {
        println!();
        println!("  [{}] {}  →  {}", p.id, p.name, p.status.label());
        println!("    requires relaunch: {}", p.requires_relaunch);
        if let Some(l) = &p.deep_link { println!("    deep link: {}", l); }
    }
}
// Added for Phase 4 to verify app inventory live.
