//! SigmaOS-dots-configuration — dotfiles manager.
//!
//! Manages the mapping between a dotfiles repo and live config
//! paths: link planning, conflict detection (existing file vs
//! symlink), orphan detection (symlink pointing outside repo),
//! and apply simulation. Inspired by GNU stow and chezmoi.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotfileMapping {
    pub source: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetState {
    /// No file/symlink at target — safe to link.
    Absent,
    /// Existing symlink already pointing at `source` (or repo).
    Linked { points_to: PathBuf },
    /// Real file/dir occupying the target — conflict.
    Occupied { is_dir: bool },
}

#[derive(Debug, Default)]
pub struct DotfilesManager {
    mappings: Vec<DotfileMapping>,
}

impl DotfilesManager {
    pub fn new() -> Self {
        Self {
            mappings: Vec::new(),
        }
    }

    pub fn add_link(&mut self, src: &str, tgt: &str) {
        self.mappings.push(DotfileMapping {
            source: src.into(),
            target: tgt.into(),
        });
    }

    pub fn mappings(&self) -> &[DotfileMapping] {
        &self.mappings
    }

    pub fn count(&self) -> usize {
        self.mappings.len()
    }

    /// Inspect the live state of a target path.
    pub fn inspect(&self, target: &str) -> TargetState {
        let p = PathBuf::from(shellexpand(target));
        match std::fs::symlink_metadata(&p) {
            Err(_) => TargetState::Absent,
            Ok(md) => {
                if md.file_type().is_symlink() {
                    let dest = std::fs::read_link(&p).unwrap_or_default();
                    TargetState::Linked { points_to: dest }
                } else {
                    TargetState::Occupied {
                        is_dir: md.is_dir(),
                    }
                }
            }
        }
    }

    /// Classify every mapping: ready / already-linked / conflict.
    pub fn plan(&self, repo_root: &Path) -> (usize, usize, Vec<String>) {
        let mut ready = 0;
        let mut linked = 0;
        let mut conflicts = Vec::new();
        for m in &self.mappings {
            let src_abs = repo_root.join(&m.source);
            match self.inspect(&m.target) {
                TargetState::Absent => {
                    if src_abs.exists() {
                        ready += 1;
                    }
                }
                TargetState::Linked { points_to } => {
                    // counts as linked if it resolves into repo_root
                    let resolved = if points_to.is_absolute() {
                        points_to.clone()
                    } else {
                        Path::new(&m.target)
                            .parent()
                            .map(|d| d.join(&points_to))
                            .unwrap_or_else(|| points_to.clone())
                    };
                    if resolved.starts_with(repo_root) {
                        linked += 1;
                    } else {
                        conflicts.push(format!(
                            "{} -> {} (foreign symlink)",
                            m.target,
                            points_to.display()
                        ));
                    }
                }
                TargetState::Occupied { .. } => {
                    conflicts.push(format!("{} (occupied)", m.target));
                }
            }
        }
        (ready, linked, conflicts)
    }

    /// Find symlinks under `home/.config` pointing outside the repo.
    pub fn orphans(&self, repo_root: &Path, config_dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(config_dir) else {
            return out;
        };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if !md.file_type().is_symlink() {
                continue;
            }
            let Ok(dest) = std::fs::read_link(&p) else {
                continue;
            };
            let abs = if dest.is_absolute() {
                dest
            } else {
                p.parent().map(|d| d.join(&dest)).unwrap_or(dest)
            };
            if !abs.starts_with(repo_root) {
                out.push(p);
            }
        }
        out
    }
}

fn shellexpand(s: &str) -> String {
    if let Some(rest) = s.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}/{rest}");
        }
    }
    s.to_string()
}

/// Unique set of target parent dirs (needed before linking).
pub fn needed_dirs(mappings: &[DotfileMapping]) -> BTreeSet<String> {
    mappings
        .iter()
        .filter_map(|m| {
            Path::new(&m.target)
                .parent()
                .map(|p| p.to_string_lossy().to_string())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_dotfiles_manager_aaa() {
        let mut dm = DotfilesManager::new();
        dm.add_link("configs/a.toml", "~/.config/a/a.toml");
        assert_eq!(dm.count(), 1);
    }

    #[test]
    fn inspect_states() {
        let dm = DotfilesManager::new();
        assert_eq!(dm.inspect("/nonexistent/path-xyz"), TargetState::Absent);
        let f = std::env::temp_dir().join("dc-occ");
        fs::write(&f, "x").unwrap();
        assert!(matches!(
            dm.inspect(f.to_str().unwrap()),
            TargetState::Occupied { is_dir: false }
        ));
        fs::remove_file(&f).ok();
    }

    #[test]
    fn needed_dirs_unique() {
        let mut dm = DotfilesManager::new();
        dm.add_link("a", "~/.config/x/a");
        dm.add_link("b", "~/.config/x/b");
        dm.add_link("c", "~/.config/y/c");
        let dirs = needed_dirs(dm.mappings());
        assert_eq!(dirs.len(), 2);
    }
}
