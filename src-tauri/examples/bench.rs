// Phase 14 benchmark. One operation per process, so every run reports its
// own wall time and peak memory. Drive it with `scripts/bench.sh`, which
// handles cold (OS cache dropped) vs warm runs.
//
//   cargo run --release --example bench -- fixture <dir>     build a synthetic home
//   cargo run --release --example bench -- <op> [root]       run one op, print JSON
//
// ops: scan-quick, scan-deep (use $HOME), scan-folder, storage, duplicates,
//      near, media (use [root], default $HOME), apps, browsers, messaging,
//      whatsapp (use $HOME).
//
// Read-only except `fixture`, which only writes inside the folder you give.

use maccleanup_lib::commands::scan_blocking;
use maccleanup_lib::models::ScanMode;
use maccleanup_lib::scanners::{
    application_inventory, browser_data, duplicates, messaging_apps, near_duplicates, photo_library,
    storage_explorer, whatsapp_analyzer, ScanContext,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

fn ctx(mode: ScanMode, root: Option<PathBuf>) -> ScanContext {
    ScanContext::new("bench".into(), mode, root, Arc::new(AtomicBool::new(false)), None)
}

/// Peak resident memory of this process, in MB (Linux /proc; macOS via
/// getrusage is not wired up — prints 0 there).
fn peak_rss_mb() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmHWM:")).map(|l| l.to_string()))
        .and_then(|l| l.split_whitespace().nth(1).and_then(|k| k.parse::<f64>().ok()))
        .map(|kb| kb / 1024.0)
        .unwrap_or(0.0)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let op = args.first().map(String::as_str).unwrap_or("help");
    let home = maccleanup_lib::platform::home();
    let root = args.get(1).map(PathBuf::from).unwrap_or_else(|| home.clone());

    if op == "fixture" {
        let dir = args.get(1).map(PathBuf::from).expect("fixture <dir>");
        fixture(&dir);
        return;
    }

    let t = Instant::now();
    // (items found, files looked at, bytes accounted)
    let (items, files, bytes): (u64, u64, u64) = match op {
        "scan-quick" | "scan-deep" | "scan-folder" => {
            let mode = match op {
                "scan-quick" => ScanMode::Quick,
                "scan-deep" => ScanMode::Deep,
                _ => ScanMode::CustomFolder,
            };
            let r = if mode == ScanMode::CustomFolder {
                let c = ctx(mode, Some(root.clone())).with_large_file_threshold(10 * 1024 * 1024);
                scan_blocking(&c, mode, chrono::Utc::now())
            } else {
                scan_blocking(&ctx(mode, None), mode, chrono::Utc::now())
            };
            (r.items.len() as u64, r.coverage.paths_inspected as u64, r.coverage.bytes_accounted as u64)
        }
        "storage" => {
            let c = ctx(ScanMode::CustomFolder, Some(root.clone()));
            let r = storage_explorer::explore(&c, &root, storage_explorer::ExploreOptions::clamped(Some(3), Some(12)));
            (r.tree.children.len() as u64, r.tree.file_count, r.tree.allocated_bytes)
        }
        "duplicates" => {
            let roots = [duplicates::DupRoot { label: "root".into(), path: root.clone() }];
            let r = duplicates::build_with(&ctx(ScanMode::Deep, None), &roots, &duplicates::DupOptions::default());
            (r.stats.groups, r.stats.files_considered, r.stats.bytes_hashed)
        }
        "near" => {
            let roots = [near_duplicates::NearRoot { label: "root".into(), path: root.clone() }];
            let r = near_duplicates::build_with(&ctx(ScanMode::Deep, None), &roots, &near_duplicates::NearOptions::default());
            (r.stats.groups, r.stats.images_found, r.stats.decoded)
        }
        "media" => {
            let roots = [photo_library::MediaRoot { label: "root".into(), path: root.clone() }];
            let r = photo_library::build_with_roots(&ctx(ScanMode::Deep, None), &roots);
            let f: u64 = r.roots.iter().map(|x| x.media_files).sum();
            let b: u64 = r.roots.iter().map(|x| x.media_bytes).sum();
            (r.libraries.len() as u64, f, b)
        }
        "apps" => {
            let r = application_inventory::build(&ctx(ScanMode::Deep, None));
            (r.applications.len() as u64, 0, 0)
        }
        "browsers" => {
            let r = browser_data::build(&ctx(ScanMode::Deep, None));
            (r.browsers.len() as u64, 0, 0)
        }
        "messaging" => {
            let r = messaging_apps::build(&ctx(ScanMode::Deep, None));
            (r.apps.len() as u64, 0, 0)
        }
        "whatsapp" => {
            let _ = whatsapp_analyzer::build(&ctx(ScanMode::Deep, None));
            (0, 0, 0)
        }
        _ => {
            eprintln!("usage: bench fixture <dir> | bench <op> [root]   (see the header of examples/bench.rs)");
            std::process::exit(2);
        }
    };
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "{{\"op\":\"{}\",\"ms\":{:.1},\"peak_rss_mb\":{:.1},\"items\":{},\"files\":{},\"bytes\":{}}}",
        op, ms, peak_rss_mb(), items, files, bytes
    );
}

// ─── Synthetic home ────────────────────────────────────────────────
// Deterministic (xorshift), no extra crates. About 0.6 GB on disk.

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        let mut v = Vec::with_capacity(n + 8);
        while v.len() < n {
            v.extend_from_slice(&self.next().to_le_bytes());
        }
        v.truncate(n);
        v
    }
}

fn put(path: &Path, data: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

fn fixture(dir: &Path) {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let t = Instant::now();

    // Documents: many small files in many folders (stat-heavy).
    for d in 0..2000 {
        for f in 0..10 {
            let n = 512 + (rng.next() % 6000) as usize;
            put(&dir.join(format!("Documents/proj{:04}/note{}.txt", d, f)), &rng.bytes(n));
        }
    }
    // Downloads: 200 × 1.25 MB (above the 1 MB duplicate minimum), 40 of
    // them exact copies of others.
    let mut originals = Vec::new();
    for i in 0..160 {
        let data = rng.bytes(1280 * 1024);
        put(&dir.join(format!("Downloads/file{:03}.zip", i)), &data);
        if i % 4 == 0 {
            originals.push(data);
        }
    }
    for (i, data) in originals.iter().enumerate() {
        put(&dir.join(format!("Downloads/copies/file{:03} copy.zip", i)), data);
    }
    // Movies: 5 × 40 MB (large files).
    for i in 0..5 {
        put(&dir.join(format!("Movies/clip{}.mov", i)), &rng.bytes(40 * 1024 * 1024));
    }
    // Pictures: 240 distinct 320×240 images + 60 resized near copies
    // (288×216 PNG, above the 32 KB similar-photo minimum).
    for i in 0..240u32 {
        let (a, b, c) = ((rng.next() % 7 + 1) as u32, (rng.next() % 5 + 1) as u32, rng.next() as u8);
        let img = image::RgbImage::from_fn(320, 240, |x, y| {
            image::Rgb([((x * a + y) % 256) as u8, ((y * b + x / 2) % 256) as u8, c.wrapping_add(((x ^ y) % 64) as u8)])
        });
        let p = dir.join(format!("Pictures/IMG_{:04}.png", i));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        img.save(&p).unwrap();
        if i % 4 == 0 {
            let small = image::imageops::resize(&img, 288, 216, image::imageops::FilterType::Triangle);
            std::fs::create_dir_all(dir.join("Pictures/edited")).unwrap();
            small.save(dir.join(format!("Pictures/edited/IMG_{:04}-small.png", i))).unwrap();
        }
    }
    // Developer caches the Quick/Deep scanners look for.
    for i in 0..60 {
        put(&dir.join(format!(".npm/_cacache/content-v2/sha512/{:02x}/blob{}", i, i)), &rng.bytes(256 * 1024));
    }
    for i in 0..200 {
        put(&dir.join(format!(".cache/app{}/data{}.bin", i % 20, i)), &rng.bytes(64 * 1024));
    }
    eprintln!("fixture ready in {:.1} s: {}", t.elapsed().as_secs_f64(), dir.display());
}
