//! UI-independent session state: loaded files, choices, saving.

use std::collections::{HashMap, HashSet};

use anyhow::{Context as _, Result, bail};

use crate::conflict::{self, ConflictFile};
use crate::jj::Repo;
use crate::resolution::{Rendered, Resolution, render};

pub struct FileState {
    /// Root-relative path.
    pub path: String,
    /// jj's summary, e.g. "3-sided conflict".
    pub description: String,
    pub conflict: ConflictFile,
    pub resolutions: Vec<Resolution>,
    /// Indices of unconflicted segments edited by hand (see `edit.rs`).
    pub edited_context: HashSet<usize>,
    /// On-disk bytes at load time (or last save), to detect outside edits.
    disk_snapshot: Option<Vec<u8>>,
    pub saved_resolved: bool,
}

impl FileState {
    pub fn resolved_count(&self) -> usize {
        self.resolutions.iter().filter(|r| r.is_resolved()).count()
    }

    pub fn is_fully_resolved(&self) -> bool {
        self.resolutions.iter().all(Resolution::is_resolved)
    }

    pub fn render(&self) -> Rendered {
        render(&self.conflict, &self.resolutions, &self.edited_context)
    }

    #[cfg(test)]
    pub fn for_test(conflict: ConflictFile, resolutions: Vec<Resolution>) -> FileState {
        FileState {
            path: "test".into(),
            description: String::new(),
            conflict,
            resolutions,
            edited_context: HashSet::new(),
            disk_snapshot: None,
            saved_resolved: false,
        }
    }
}

pub struct Session {
    pub repo: Repo,
    pub files: Vec<FileState>,
    messages: HashMap<String, String>,
}

impl Session {
    pub fn new(repo: Repo) -> Session {
        Session {
            repo,
            files: Vec::new(),
            messages: HashMap::new(),
        }
    }

    pub fn load(&mut self, path: &str, description: &str) -> Result<()> {
        let content = self.repo.show_conflict(path)?;
        let conflict = conflict::parse(&content).with_context(|| format!("parsing {path}"))?;
        if conflict.hunk_count() == 0 {
            bail!("{path}: no conflict markers found");
        }
        let disk_snapshot = std::fs::read(self.repo.abs_path(path)).ok();
        self.files.push(FileState {
            path: path.to_string(),
            description: description.to_string(),
            resolutions: vec![Resolution::Unresolved; conflict.hunk_count()],
            conflict,
            edited_context: HashSet::new(),
            disk_snapshot,
            saved_resolved: false,
        });
        Ok(())
    }

    /// Full commit description, fetched lazily and cached.
    pub fn commit_message(&mut self, commit_id: &str) -> String {
        if let Some(m) = self.messages.get(commit_id) {
            return m.clone();
        }
        let msg = match self.repo.commit_message(commit_id) {
            Ok(m) if m.trim().is_empty() => "(no description)".to_string(),
            Ok(m) => m.trim_end().to_string(),
            Err(e) => format!("could not load message: {e:#}"),
        };
        self.messages.insert(commit_id.to_string(), msg.clone());
        msg
    }

    /// A message previously fetched with [`Session::commit_message`].
    pub fn cached_message(&self, commit_id: &str) -> Option<String> {
        self.messages.get(commit_id).cloned()
    }

    /// Writes the rendered file to the working copy. Unresolved hunks are
    /// written back as conflict markers so jj keeps tracking them.
    pub fn save(&mut self, file_ix: usize) -> Result<()> {
        let f = &mut self.files[file_ix];
        let abs = self.repo.abs_path(&f.path);
        let current = std::fs::read(&abs).ok();
        if current != f.disk_snapshot {
            bail!(
                "{} changed on disk since it was loaded; restart manydiff to pick up the changes",
                f.path
            );
        }
        let text = f.render().text;
        std::fs::write(&abs, &text).with_context(|| format!("writing {}", abs.display()))?;
        f.disk_snapshot = Some(text.into_bytes());
        f.saved_resolved = f.is_fully_resolved();
        Ok(())
    }

    pub fn all_saved_resolved(&self) -> bool {
        self.files.iter().all(|f| f.saved_resolved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// End-to-end against a real jj repo built by scripts/make-demo-repo.sh.
    #[test]
    fn resolve_and_save_demo_repo() {
        let tmp = std::env::temp_dir().join(format!("manydiff-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/make-demo-repo.sh");
        let ok = Command::new("bash").arg(script).arg(&tmp).output().unwrap();
        assert!(
            ok.status.success(),
            "{}",
            String::from_utf8_lossy(&ok.stderr)
        );

        let repo = Repo {
            root: tmp.canonicalize().unwrap(),
        };
        let listed = repo.list_conflicts().unwrap();
        assert_eq!(listed.len(), 3);
        let mut s = Session::new(repo);
        for c in &listed {
            s.load(&c.path, &c.description).unwrap();
        }
        let cfg = s
            .files
            .iter()
            .position(|f| f.path == "config.toml")
            .unwrap();
        let f = &s.files[cfg];
        assert_eq!(f.conflict.hunk_count(), 2);
        assert!(f.conflict.hunks().all(|h| h.sides.len() == 4));
        let commit = f.conflict.hunks().next().unwrap().sides[0]
            .label
            .commit_id
            .clone()
            .unwrap();
        assert!(s.commit_message(&commit).contains("metrics exporter"));

        // Save one file partially: jj must still see it conflicted.
        s.files[cfg].resolutions[0] = Resolution::Sides(vec![0]);
        s.save(cfg).unwrap();
        assert!(!s.files[cfg].saved_resolved);
        let left = s.repo.list_conflicts().unwrap();
        assert!(left.iter().any(|c| c.path == "config.toml"));

        // Resolve everything and save.
        for i in 0..s.files.len() {
            let n = s.files[i].resolutions.len();
            for h in 0..n {
                if !s.files[i].resolutions[h].is_resolved() {
                    s.files[i].resolutions[h] = Resolution::Sides(vec![1, 3]);
                }
            }
            s.save(i).unwrap();
        }
        assert!(s.all_saved_resolved());
        assert!(s.repo.list_conflicts().unwrap().is_empty());
        let cfg_text = std::fs::read_to_string(tmp.join("config.toml")).unwrap();
        assert!(cfg_text.contains("port = 9000"), "{cfg_text}");
        assert!(!cfg_text.contains("<<<<<<<"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
