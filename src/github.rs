//! Best-effort lookup of the GitHub PR behind a commit, via the `gh` CLI.
//!
//! Strategy per commit: first any bookmark on it (`gh pr list --head <name>`),
//! which also finds PRs whose head was later rewritten, then a search for the
//! full commit hash. Missing `gh`, no GitHub remote, or no match all simply
//! yield `None`.

use std::process::Command;

use crate::jj::Repo;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrInfo {
    pub number: u64,
    pub title: String,
    pub url: String,
    /// OPEN, CLOSED or MERGED.
    pub state: String,
}

#[derive(Clone)]
pub struct GitHub {
    /// `owner/name` for each GitHub remote, upstream-like remotes first.
    repos: Vec<String>,
}

impl GitHub {
    /// `None` unless `gh` is installed and the repo has a GitHub remote.
    pub fn discover(repo: &Repo) -> Option<GitHub> {
        Command::new("gh")
            .arg("--version")
            .output()
            .ok()?
            .status
            .success()
            .then_some(())?;
        let mut remotes = repo.git_remotes().ok()?;
        let rank = |name: &str| match name {
            "upstream" => 0,
            "origin" => 1,
            _ => 2,
        };
        remotes.sort_by_key(|(name, _)| rank(name));
        let mut repos: Vec<String> = Vec::new();
        for (_, url) in remotes {
            if let Some(slug) = github_slug(&url) {
                if !repos.contains(&slug) {
                    repos.push(slug);
                }
            }
        }
        (!repos.is_empty()).then_some(GitHub { repos })
    }

    /// Blocking: runs `jj` and `gh`. Call off the UI thread.
    pub fn find_pr(&self, repo: &Repo, commit_id: &str) -> Option<PrInfo> {
        let (sha, bookmarks) = repo.commit_refs(commit_id).ok()?;
        for gh_repo in &self.repos {
            for name in &bookmarks {
                if let Some(pr) = gh_pr_list(gh_repo, &["--head", name]) {
                    return Some(pr);
                }
            }
            if !sha.is_empty() {
                if let Some(pr) = gh_pr_list(gh_repo, &["--search", &sha]) {
                    return Some(pr);
                }
            }
        }
        None
    }
}

fn gh_pr_list(gh_repo: &str, filter: &[&str]) -> Option<PrInfo> {
    let out = Command::new("gh")
        .args([
            "pr", "list", "--repo", gh_repo, "--state", "all", "--limit", "1",
        ])
        .args(filter)
        .args(["--json", "number,title,url,state"])
        .args([
            "--template",
            "{{range .}}{{.number}}\t{{.state}}\t{{.url}}\t{{.title}}\n{{end}}",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_pr_line(String::from_utf8_lossy(&out.stdout).lines().next()?)
}

fn parse_pr_line(line: &str) -> Option<PrInfo> {
    let mut parts = line.splitn(4, '\t');
    Some(PrInfo {
        number: parts.next()?.parse().ok()?,
        state: parts.next()?.to_string(),
        url: parts.next()?.to_string(),
        title: parts.next().unwrap_or_default().to_string(),
    })
}

/// `owner/name` from a GitHub remote URL (ssh, scp-like or https).
fn github_slug(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("git@github.com:")
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .or_else(|| url.strip_prefix("https://github.com/"))
        .or_else(|| url.strip_prefix("http://github.com/"))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    (!owner.is_empty() && !name.is_empty() && parts.next().is_none())
        .then(|| format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(
            github_slug("git@github.com:jj-vcs/jj.git").as_deref(),
            Some("jj-vcs/jj")
        );
        assert_eq!(
            github_slug("https://github.com/jj-vcs/jj").as_deref(),
            Some("jj-vcs/jj")
        );
        assert_eq!(
            github_slug("ssh://git@github.com/a/b.git/").as_deref(),
            Some("a/b")
        );
        assert_eq!(github_slug("https://gitlab.com/a/b"), None);
    }

    #[test]
    fn pr_lines() {
        let pr = parse_pr_line("12\tMERGED\thttps://github.com/a/b/pull/12\tFix: tabs\tin title")
            .unwrap();
        assert_eq!(pr.number, 12);
        assert_eq!(pr.state, "MERGED");
        assert_eq!(pr.title, "Fix: tabs\tin title");
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use std::process::Command;

    /// Hits GitHub through `gh`. Run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn finds_pr_by_bookmark() {
        let tmp = std::env::temp_dir().join(format!("manydiff-gh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let jj = |args: &[&str]| {
            let out = Command::new("jj")
                .args(args)
                .current_dir(&tmp)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap()
        };
        jj(&["git", "init"]);
        jj(&[
            "git",
            "remote",
            "add",
            "origin",
            "https://github.com/jj-vcs/jj.git",
        ]);
        jj(&["describe", "-m", "x"]);
        jj(&["bookmark", "create", "-r", "@", "push-zwtxwtqnvsrv"]);
        let commit = jj(&["log", "--no-graph", "-r", "@", "-T", "commit_id"]);

        let repo = Repo {
            root: tmp.canonicalize().unwrap(),
        };
        let gh = GitHub::discover(&repo).expect("gh + github remote");
        let pr = gh.find_pr(&repo, &commit).expect("PR found");
        assert_eq!(pr.number, 10812);
        assert_eq!(pr.state, "MERGED");
        assert!(pr.url.ends_with("/pull/10812"));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
