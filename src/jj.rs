//! Thin wrapper around the `jj` CLI.
//!
//! jj's external merge-tool interface only supports 2-sided conflicts, so we
//! read conflicts straight from the repo instead. All commands run from the
//! workspace root, so every path here is root-relative with `/` separators.

use std::path::{Component, Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail};

#[derive(Clone)]
pub struct Repo {
    pub root: PathBuf,
}

#[derive(Debug, Clone)]
pub struct ListedConflict {
    pub path: String,
    /// jj's description, e.g. "3-sided conflict including 1 deletion".
    pub description: String,
}

impl Repo {
    pub fn discover() -> Result<Repo> {
        let out = run_in(&std::env::current_dir()?, &["root"])?;
        let root = PathBuf::from(out.trim_end());
        let root = root.canonicalize().unwrap_or(root);
        Ok(Repo { root })
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        run_in(&self.root, args)
    }

    /// Every conflicted path in the working-copy commit.
    pub fn list_conflicts(&self) -> Result<Vec<ListedConflict>> {
        let out = match self.run(&["resolve", "--list"]) {
            Ok(o) => o,
            // jj exits non-zero when there is nothing to resolve.
            Err(e) if format!("{e:#}").contains("No conflicts found") => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        Ok(out.lines().filter_map(parse_list_line).collect())
    }

    /// The file's content with conflicts materialized as snapshot markers.
    pub fn show_conflict(&self, path: &str) -> Result<String> {
        self.run(&[
            "file",
            "show",
            "-r",
            "@",
            "--config",
            "ui.conflict-marker-style=snapshot",
            &fileset(path),
        ])
    }

    /// Full description of a commit.
    pub fn commit_message(&self, commit_id: &str) -> Result<String> {
        self.run(&[
            "log",
            "--ignore-working-copy",
            "--no-graph",
            "-r",
            commit_id,
            "-T",
            "description",
        ])
    }

    /// Full commit hash and the names of all (local and remote) bookmarks on it.
    pub fn commit_refs(&self, commit_id: &str) -> Result<(String, Vec<String>)> {
        let out = self.run(&[
            "log",
            "--ignore-working-copy",
            "--no-graph",
            "-r",
            commit_id,
            "-T",
            r#"commit_id ++ "\n" ++ bookmarks.map(|b| b.name()).join("\n") ++ "\n" ++ remote_bookmarks.map(|b| b.name()).join("\n") ++ "\n""#,
        ])?;
        let mut lines = out.lines();
        let sha = lines.next().unwrap_or_default().trim().to_string();
        let mut names: Vec<String> = Vec::new();
        for l in lines.map(str::trim).filter(|l| !l.is_empty()) {
            // Local bookmarks may carry a `*` (ahead of remote) or `?` (conflicted) marker.
            let name = l.trim_end_matches(['*', '?']).to_string();
            if !names.contains(&name) {
                names.push(name);
            }
        }
        Ok((sha, names))
    }

    /// `(name, url)` for each git remote.
    pub fn git_remotes(&self) -> Result<Vec<(String, String)>> {
        let out = self.run(&["git", "remote", "list", "--ignore-working-copy"])?;
        Ok(out
            .lines()
            .filter_map(|l| {
                let (name, url) = l.split_once(char::is_whitespace)?;
                Some((name.to_string(), url.trim().to_string()))
            })
            .collect())
    }

    pub fn abs_path(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    /// Turns a user-supplied (cwd-relative) path into a root-relative one.
    pub fn relativize(&self, cwd: &Path, user_path: &Path) -> Result<String> {
        let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
        let abs = normalize(&cwd.join(user_path));
        let rel = abs
            .strip_prefix(&self.root)
            .with_context(|| format!("{} is outside the repo", user_path.display()))?;
        let parts: Vec<_> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        Ok(parts.join("/"))
    }
}

fn run_in(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("jj")
        .args(args)
        .args(["--color", "never", "--no-pager"])
        .current_dir(dir)
        .output()
        .context("failed to run `jj`; is it installed and on PATH?")?;
    if !out.status.success() {
        bail!(
            "`jj {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    String::from_utf8(out.stdout).context("jj output was not UTF-8")
}

/// A fileset matching exactly one root-relative path.
fn fileset(path: &str) -> String {
    let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
    format!("root-file:\"{escaped}\"")
}

/// Parses `path<spaces>N-sided conflict[ including ...]`.
fn parse_list_line(line: &str) -> Option<ListedConflict> {
    let idx = line.find("-sided conflict")?;
    // Walk back over the digits and the whitespace separating them from the path.
    let before = &line[..idx];
    let digits_start = before.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let path = before[..digits_start].trim_end();
    if path.is_empty() {
        return None;
    }
    Some(ListedConflict {
        path: path.to_string(),
        description: line[digits_start..].trim().to_string(),
    })
}

/// Lexically resolves `.` and `..` (the path may not exist on disk).
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_list_lines() {
        let c = parse_list_line("del.txt     3-sided conflict including 1 deletion").unwrap();
        assert_eq!(c.path, "del.txt");
        assert_eq!(c.description, "3-sided conflict including 1 deletion");
        let c = parse_list_line("dir/a file 2.txt    12-sided conflict").unwrap();
        assert_eq!(c.path, "dir/a file 2.txt");
        assert_eq!(c.description, "12-sided conflict");
        assert!(parse_list_line("Warning: something").is_none());
    }

    #[test]
    fn relativizes_paths() {
        let repo = Repo {
            root: PathBuf::from("/r"),
        };
        assert_eq!(
            repo.relativize(Path::new("/r/sub"), Path::new("../a/b.txt"))
                .unwrap(),
            "a/b.txt"
        );
        assert_eq!(
            repo.relativize(Path::new("/r"), Path::new("./x")).unwrap(),
            "x"
        );
        assert!(
            repo.relativize(Path::new("/r"), Path::new("../out"))
                .is_err()
        );
    }

    #[test]
    fn escapes_filesets() {
        assert_eq!(fileset(r#"a "b".txt"#), r#"root-file:"a \"b\".txt""#);
    }
}
