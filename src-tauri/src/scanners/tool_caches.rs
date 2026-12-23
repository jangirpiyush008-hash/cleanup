// v4: caches of developer tools that the older scanners don't cover. One
// table, one loop: each entry names the exact folder the tool documents as
// its cache. Installed tools, virtual environments, package stores that
// projects link into, and configuration are not in it.

use crate::models::{Category, RiskLevel, ScanError, ScanItem};
use crate::scanners::{ScanContext, ScanOutcome, Scanner};
use std::path::Path;

pub struct ToolCachesScanner;

pub struct Tool {
    pub label: &'static str,
    /// Relative to home; the first existing one per platform is used.
    pub paths: &'static [&'static str],
    pub risk: RiskLevel,
    pub category: Category,
    pub explanation: &'static str,
    pub recovery: &'static str,
    pub app: Option<&'static str>,
}

use Category::{DeveloperCache as Dev, PackageManager as Pkg, Xcode};
use RiskLevel::{Review, SafeToClean as Safe};

pub const TOOLS: &[Tool] = &[
    Tool { label: "Bun package cache", paths: &[".bun/install/cache"], risk: Safe, category: Pkg, explanation: "Packages Bun downloaded. Projects keep their own copies.", recovery: "Bun downloads them again on the next install.", app: None },
    Tool { label: "Go build cache", paths: &["Library/Caches/go-build", ".cache/go-build", "AppData/Local/go-build"], risk: Safe, category: Dev, explanation: "Compiled Go packages and test results.", recovery: "Go rebuilds them; the next build is slower.", app: None },
    Tool { label: "Poetry download cache", paths: &["Library/Caches/pypoetry/artifacts", ".cache/pypoetry/artifacts", "AppData/Local/pypoetry/Cache/artifacts"], risk: Safe, category: Pkg, explanation: "Packages Poetry downloaded. Virtual environments live elsewhere and are not touched.", recovery: "Poetry downloads them again when needed.", app: None },
    Tool { label: "Poetry index cache", paths: &["Library/Caches/pypoetry/cache", ".cache/pypoetry/cache"], risk: Safe, category: Pkg, explanation: "Poetry's copies of package index pages.", recovery: "Fetched again when needed.", app: None },
    Tool { label: "Deno cache", paths: &["Library/Caches/deno", ".cache/deno"], risk: Review, category: Dev, explanation: "Modules Deno downloaded, plus compiled code. It can also hold local storage written by your scripts.", recovery: "Modules download again. Script storage is only in the Trash.", app: None },
    Tool { label: "Swift Package Manager cache", paths: &["Library/Caches/org.swift.swiftpm"], risk: Safe, category: Dev, explanation: "Copies of Swift package repositories.", recovery: "Fetched again the next time packages are resolved.", app: Some("Xcode") },
    Tool { label: "Gradle distributions", paths: &[".gradle/wrapper/dists"], risk: Review, category: Dev, explanation: "Gradle versions downloaded by project wrappers.", recovery: "Each project downloads the version it needs again.", app: None },
    Tool { label: "Android build cache", paths: &[".android/build-cache", ".android/cache"], risk: Safe, category: Dev, explanation: "Android tools' download and build cache. The SDK and emulators are not touched.", recovery: "Rebuilt by the Android tools.", app: Some("Android Studio") },
    Tool { label: "Xcode device support", paths: &["Library/Developer/Xcode/iOS DeviceSupport"], risk: Review, category: Xcode, explanation: "Debug symbols copied from each iOS version you connected. Needed to read crash logs from those versions.", recovery: "Copied again when you connect a device with that version.", app: Some("Xcode") },
    Tool { label: "Xcode documentation cache", paths: &["Library/Developer/Xcode/DocumentationCache"], risk: Safe, category: Xcode, explanation: "Downloaded documentation index.", recovery: "Xcode downloads it again.", app: Some("Xcode") },
    Tool { label: "Windsurf cached data", paths: &["Library/Application Support/Windsurf/CachedData", "AppData/Roaming/Windsurf/CachedData"], risk: Safe, category: Dev, explanation: "Windsurf's compiled editor code, per version.", recovery: "Rebuilt when Windsurf starts.", app: Some("Windsurf") },
    Tool { label: "Visual Studio Code extension downloads", paths: &["Library/Application Support/Code/CachedExtensionVSIXs", "AppData/Roaming/Code/CachedExtensionVSIXs"], risk: Safe, category: Dev, explanation: "Installer files of extensions that are already installed.", recovery: "Downloaded again on the next extension update.", app: Some("Visual Studio Code") },
    Tool { label: "Cursor extension downloads", paths: &["Library/Application Support/Cursor/CachedExtensionVSIXs"], risk: Safe, category: Dev, explanation: "Installer files of extensions that are already installed.", recovery: "Downloaded again on the next extension update.", app: Some("Cursor") },
    Tool { label: "node-gyp headers", paths: &["Library/Caches/node-gyp", ".cache/node-gyp"], risk: Safe, category: Pkg, explanation: "Node.js headers downloaded to compile native packages.", recovery: "Downloaded again when a native package is built.", app: None },
    Tool { label: "TypeScript type cache", paths: &["Library/Caches/typescript", ".cache/typescript"], risk: Safe, category: Dev, explanation: "Type definitions editors download in the background.", recovery: "Downloaded again by your editor.", app: None },
    Tool { label: "pre-commit environments", paths: &[".cache/pre-commit"], risk: Review, category: Dev, explanation: "Tool environments pre-commit installed for your repositories' hooks.", recovery: "Reinstalled the next time a hook runs.", app: None },
    Tool { label: "Composer cache", paths: &["Library/Caches/composer", ".cache/composer", ".composer/cache"], risk: Safe, category: Pkg, explanation: "Packages Composer downloaded.", recovery: "Downloaded again on the next install.", app: None },
    Tool { label: "Puppeteer browsers", paths: &[".cache/puppeteer"], risk: Review, category: Dev, explanation: "Whole browsers Puppeteer installed. Scripts that use them fail until they are installed again.", recovery: "`npx puppeteer browsers install` brings them back.", app: None },
    Tool { label: "Cypress app", paths: &["Library/Caches/Cypress", ".cache/Cypress"], risk: Review, category: Dev, explanation: "The installed Cypress test runner. Tests fail until it is installed again.", recovery: "`npx cypress install` brings it back.", app: Some("Cypress") },
    Tool { label: "Hugging Face models", paths: &[".cache/huggingface/hub"], risk: Review, category: Dev, explanation: "Downloaded models and datasets. They can be large and slow to download again, and some need access approval.", recovery: "Downloaded again on first use.", app: None },
];

const MIN: u64 = 20 * 1024 * 1024;

pub fn find(ctx: &ScanContext, home: &Path, min: u64) -> ScanOutcome {
    let mut out = ScanOutcome { items: vec![], errors: vec![] };
    for t in TOOLS {
        for rel in t.paths {
            if ctx.is_cancelled() {
                return out;
            }
            let full = rel.split('/').fold(home.to_path_buf(), |p, c| p.join(c));
            // A link here means the user moved the cache; leave it alone.
            match std::fs::symlink_metadata(&full) {
                Ok(m) if m.is_dir() => {}
                _ => continue,
            }
            match ctx.measured_size(&full) {
                Ok(size) if size >= min => out.items.push(ScanItem::new(
                    full.to_string_lossy().into_owned(), size, t.label, t.category, t.risk, t.explanation, t.recovery, t.app.map(Into::into),
                )),
                Ok(_) => {}
                Err(e) => out.errors.push(ScanError { scanner: "Developer tool caches".into(), path: full.to_string_lossy().into_owned(), reason: e.to_string() }),
            }
        }
    }
    out
}

impl Scanner for ToolCachesScanner {
    fn name(&self) -> &'static str { "Developer tool caches" }
    fn scan(&self, ctx: &ScanContext) -> ScanOutcome {
        find(ctx, &crate::platform::home(), MIN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_listed_caches_only_and_skips_links() {
        let h = std::env::temp_dir().join(format!("mc-tools-{}", uuid::Uuid::new_v4()));
        for d in [".bun/install/cache", ".bun/bin", "Library/Caches/pypoetry/virtualenvs"] {
            std::fs::create_dir_all(h.join(d)).unwrap();
            std::fs::write(h.join(d).join("f"), b"12345").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(h.join(".bun/bin"), h.join("Library/Caches/go-build")).unwrap();
        let r = find(&ScanContext::for_tests(), &h, 1);
        assert_eq!(r.items.iter().map(|i| i.display_name.as_str()).collect::<Vec<_>>(), ["Bun package cache"]);
        std::fs::remove_dir_all(h).unwrap();
    }

    #[test]
    fn installed_browsers_and_models_are_never_marked_safe() {
        for t in TOOLS.iter().filter(|t| ["Puppeteer", "Cypress", "Hugging", "Deno"].iter().any(|n| t.label.starts_with(n))) {
            assert_eq!(t.risk, Review, "{}", t.label);
        }
    }
}
