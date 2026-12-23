// v4: the user's own protection rules. They can only ever make MacBot
// touch less: there is no rule that unlocks something the built-in
// protection refuses.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProtectionRules {
    /// Folders and files never offered for cleanup (nor any folder that
    /// contains one of them).
    #[serde(default)]
    pub paths: Vec<String>,
    /// App names or bundle identifiers whose data is never offered.
    #[serde(default)]
    pub apps: Vec<String>,
}

fn key(p: &Path) -> PathBuf {
    let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        PathBuf::from(c.to_string_lossy().to_lowercase()) // case-insensitive by default
    } else {
        c
    }
}

impl ProtectionRules {
    /// Reason this item is off-limits, if a rule covers it.
    pub fn blocks(&self, path: &Path, app: Option<&str>) -> Option<String> {
        let p = key(path);
        for r in &self.paths {
            let rule = key(Path::new(r));
            if p.starts_with(&rule) {
                return Some(format!("You protected {}.", r));
            }
            if rule.starts_with(&p) {
                return Some(format!("It contains {}, which you protected.", r));
            }
        }
        for a in self.apps.iter().filter(|a| a.trim().len() >= 2) {
            let a_l = a.trim().to_lowercase();
            let named = app.map_or(false, |x| x.to_lowercase() == a_l);
            let in_path = path.components().any(|c| c.as_os_str().to_string_lossy().to_lowercase().trim_end_matches(".app") == a_l);
            if named || in_path {
                return Some(format!("You protected the app {}.", a));
            }
        }
        None
    }

    /// Clean and validate rules coming from the settings screen.
    pub fn sanitized(mut self) -> Result<Self, String> {
        for p in &mut self.paths {
            *p = p.trim().to_string();
            if !Path::new(p.as_str()).is_absolute() {
                return Err(format!("\"{}\" is not a full path.", p));
            }
        }
        self.apps = self.apps.into_iter().map(|a| a.trim().to_string()).filter(|a| a.len() >= 2).collect();
        self.paths.sort();
        self.paths.dedup();
        self.apps.sort();
        self.apps.dedup();
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_inside_and_ancestors_but_not_siblings() {
        let r = ProtectionRules { paths: vec!["/h/Library/Caches/Keep".into()], apps: vec![] };
        assert!(r.blocks(Path::new("/h/Library/Caches/Keep"), None).is_some());
        assert!(r.blocks(Path::new("/h/Library/Caches/Keep/a/b"), None).is_some());
        assert!(r.blocks(Path::new("/h/Library/Caches"), None).unwrap().contains("contains"));
        assert!(r.blocks(Path::new("/h/Library/Caches/Keeper"), None).is_none());
    }

    #[test]
    fn app_rules_match_name_or_folder() {
        let r = ProtectionRules { paths: vec![], apps: vec!["Slack".into(), "com.foo.Bar".into()] };
        assert!(r.blocks(Path::new("/h/x"), Some("slack")).is_some());
        assert!(r.blocks(Path::new("/h/Library/Caches/com.foo.bar"), None).is_some());
        assert!(r.blocks(Path::new("/h/Library/Caches/other"), Some("Other")).is_none());
    }

    #[test]
    fn relative_paths_are_refused() {
        assert!(ProtectionRules { paths: vec!["Library/x".into()], apps: vec![] }.sanitized().is_err());
        let ok = ProtectionRules { paths: vec!["/a".into(), "/a".into()], apps: vec!["x".into(), " Slack ".into()] }.sanitized().unwrap();
        assert_eq!((ok.paths.len(), ok.apps), (1, vec!["Slack".to_string()]));
    }
}
