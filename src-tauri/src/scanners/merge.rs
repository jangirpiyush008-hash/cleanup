// v4: the step every scan result goes through before the user sees it.
//
//   merge    one path, one row. Several scanners can find the same folder
//            (the generic cache scanner and a tool's own scanner), and one
//            finding can sit inside another; either would count bytes twice
//            and made cleanup refuse the selection.
//   enrich   measure (allocated blocks, newest change), attribute to an
//            app, classify, fingerprint, and work out eligibility with the
//            same rules cleanup applies.

use crate::discovery::attribution::{AppIndex, Attribution, APP_DATA_KINDS};
use crate::models::{RiskLevel, SafetyClass, ScanItem};
use crate::safety::authorize::{Authorizer, CleanupScope};
use crate::safety::rules::ProtectionRules;
use std::collections::HashMap;
use std::path::Path;

/// Scanners that list whatever they find in a place. A dedicated scanner's
/// description wins over theirs.
fn is_generic(scanner: &str) -> bool {
    matches!(scanner, "Application caches" | "Large files" | "Uninstalled app leftovers" | "Application logs" | "Temporary files")
}

fn severity(r: RiskLevel) -> u8 {
    match r {
        RiskLevel::SafeToClean => 0,
        RiskLevel::Review => 1,
        RiskLevel::Protected => 2,
    }
}

pub fn merge(items: Vec<ScanItem>) -> Vec<ScanItem> {
    // 1. Same path.
    let mut order: Vec<String> = Vec::new();
    let mut by_path: HashMap<String, ScanItem> = HashMap::new();
    for item in items {
        match by_path.remove(&item.path) {
            None => {
                order.push(item.path.clone());
                by_path.insert(item.path.clone(), item);
            }
            Some(old) => {
                let (mut keep, other) = match (is_generic(&old.scanner), is_generic(&item.scanner)) {
                    (true, false) => (item, old),
                    (false, true) => (old, item),
                    // Two of a kind: the more careful one wins.
                    _ if severity(item.risk) > severity(old.risk) => (item, old),
                    _ => (old, item),
                };
                // Protected always wins, whoever says it.
                if other.risk == RiskLevel::Protected {
                    keep.risk = RiskLevel::Protected;
                    keep.classification = SafetyClass::Protected;
                    keep.explanation = other.explanation.clone();
                }
                for s in std::iter::once(other.scanner.clone()).chain(other.also_found_by) {
                    if !s.is_empty() && s != keep.scanner && !keep.also_found_by.contains(&s) {
                        keep.also_found_by.push(s);
                    }
                }
                by_path.insert(keep.path.clone(), keep);
            }
        }
    }
    let mut out: Vec<ScanItem> = order.into_iter().filter_map(|p| by_path.remove(&p)).collect();

    // 2. One inside another. Protected rows are information only and never
    //    absorb or lose anything, but a selectable row may not contain one.
    let mut drop = vec![false; out.len()];
    let mut idx: Vec<usize> = (0..out.len()).collect();
    idx.sort_by(|&a, &b| Path::new(&out[a].path).cmp(Path::new(&out[b].path)));
    for (n, &i) in idx.iter().enumerate() {
        if drop[i] {
            continue;
        }
        // Paths are compared by component, so everything below `i` follows it.
        let inside: Vec<usize> =
            idx[n + 1..].iter().copied().take_while(|&j| Path::new(&out[j].path).starts_with(&out[i].path)).filter(|&j| !drop[j]).collect();
        if inside.is_empty() || out[i].risk == RiskLevel::Protected {
            continue;
        }
        if inside.iter().any(|&j| out[j].risk == RiskLevel::Protected) {
            out[i].risk = RiskLevel::Protected;
            out[i].classification = SafetyClass::Protected;
            out[i].explanation = format!("{} It contains something protected, so it is not offered as a whole.", out[i].explanation);
        } else if is_generic(&out[i].scanner) && inside.iter().any(|&j| !is_generic(&out[j].scanner)) {
            drop[i] = true; // the specific findings inside say more
        } else {
            for j in inside {
                drop[j] = true;
            }
        }
    }
    let mut k = 0;
    out.retain(|_| {
        k += 1;
        !drop[k - 1]
    });
    out
}

/// The app that owns a path below ~/Library, if it can be told.
pub fn owner_of(path: &Path, home: &Path, index: &AppIndex) -> Option<(String, String)> {
    for (rel, _) in APP_DATA_KINDS {
        let Ok(rest) = path.strip_prefix(home.join(rel)) else { continue };
        let name = rest.components().next()?.as_os_str().to_string_lossy().into_owned();
        if let Attribution::App { index: i, .. } = index.attribute_name(&name) {
            let app = &index.apps[i];
            let stem = app.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| app.name.clone());
            return Some((app.name.clone(), stem));
        }
    }
    None
}

pub fn enrich(item: &mut ScanItem, rules: &ProtectionRules, scope: &CleanupScope, apps: Option<(&AppIndex, &Path)>, strict: bool) {
    let path = Path::new(&item.path).to_path_buf();
    if let Ok(m) = crate::safety::measure::measure_tree(&path) {
        item.size = m.logical;
        item.allocated = m.allocated;
        item.modified = m.newest;
        item.file_count = Some(m.files);
        item.incomplete = m.unreadable > 0;
    }
    if let (None, Some((index, home))) = (&item.app, apps) {
        if let Some((name, stem)) = owner_of(&path, home, index) {
            item.app = Some(name);
            if item.requires_app_closed.is_none() {
                item.requires_app_closed = Some(stem);
            }
        }
    }
    item.classification = match item.classification {
        SafetyClass::Unclassified => SafetyClass::Unclassified,
        _ => item.risk.into(),
    };
    item.fingerprint = if strict { crate::safety::fingerprint::capture_strict(&path) } else { crate::safety::fingerprint::capture(&path) };
    item.skip_reason = Authorizer::static_refusal(rules, scope, item);
    if item.skip_reason.is_none() && item.fingerprint.is_none() {
        item.skip_reason = Some("It could not be read, so it can't be verified later.".into());
    }
    item.eligible = item.skip_reason.is_none();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Category;

    fn it(path: &str, scanner: &str, risk: RiskLevel) -> ScanItem {
        let mut i = ScanItem::new(path.into(), 10, scanner, Category::Other, risk, "why", "", None);
        i.scanner = scanner.into();
        i
    }
    use RiskLevel::*;

    // Regression: ~/Library/Caches/pip was reported by two scanners; the
    // duplicate id made every cleanup containing it fail (and overflowed).
    #[test]
    fn same_path_is_one_row_and_the_dedicated_scanner_wins() {
        for order in [["Application caches", "Developer caches"], ["Developer caches", "Application caches"]] {
            let items = order.iter().map(|s| it("/h/Library/Caches/pip", s, if *s == "Developer caches" { SafeToClean } else { Review })).collect();
            let m = merge(items);
            assert_eq!(m.len(), 1);
            assert_eq!((m[0].scanner.as_str(), m[0].risk), ("Developer caches", SafeToClean));
            assert_eq!(m[0].also_found_by, vec!["Application caches"]);
        }
    }

    #[test]
    fn protected_wins_over_everything() {
        let m = merge(vec![it("/h/x", "Developer caches", SafeToClean), it("/h/x", "Large files", Protected)]);
        assert_eq!((m.len(), m[0].risk, m[0].classification), (1, Protected, SafetyClass::Protected));
    }

    #[test]
    fn nested_findings_are_never_counted_twice() {
        // Specific inside generic: the specific one is kept.
        let m = merge(vec![it("/h/C/Google", "Application caches", Review), it("/h/C/Google/Chrome", "Browser caches", SafeToClean)]);
        assert_eq!(m.iter().map(|i| i.path.as_str()).collect::<Vec<_>>(), ["/h/C/Google/Chrome"]);
        // Otherwise the outer one covers it.
        let m = merge(vec![it("/h/D", "Developer caches", Review), it("/h/D/a", "Developer caches", Review), it("/h/Da", "Developer caches", Review)]);
        assert_eq!(m.iter().map(|i| i.path.as_str()).collect::<Vec<_>>(), ["/h/D", "/h/Da"]);
    }

    #[test]
    fn a_folder_containing_something_protected_is_not_offered() {
        let m = merge(vec![it("/h/D", "Developer caches", Review), it("/h/D/keep", "Large files", Protected)]);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].risk, Protected);
    }

    #[test]
    fn enrich_measures_and_explains_ineligibility() {
        let d = std::env::temp_dir().join(format!("mc-enrich-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("f"), vec![0u8; 4096]).unwrap();
        let p = d.to_string_lossy().into_owned();
        let mut i = it(&p, "Temporary files", SafeToClean);
        enrich(&mut i, &Default::default(), &CleanupScope::Standard, None, false);
        assert!(i.eligible, "{:?}", i.skip_reason);
        assert_eq!((i.size, i.file_count), (4096, Some(1)));
        let rules = ProtectionRules { paths: vec![p], apps: vec![] };
        enrich(&mut i, &rules, &CleanupScope::Standard, None, false);
        assert!(!i.eligible && i.skip_reason.unwrap().contains("You protected"));
        std::fs::remove_dir_all(d).unwrap();
    }
}
