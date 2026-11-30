mod conflict;
mod edit;
mod github;
mod jj;
mod menus;
mod model;
mod resolution;
mod ui;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::Parser;

/// Resolve N-sided jj conflicts in a GUI.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Conflicted files to resolve (relative to the current directory).
    /// Defaults to every file reported by `jj resolve --list`.
    paths: Vec<PathBuf>,

    /// Open a freshly generated demo repo with several 4-sided conflicts
    /// (built in a temp dir by scripts/make-demo-repo.sh). For UI work.
    #[arg(long)]
    demo: bool,

    /// Render off-screen to this PNG and exit instead of opening a window.
    /// Requires `--features shots`.
    #[arg(long, value_name = "PNG")]
    screenshot: Option<PathBuf>,

    /// With --screenshot: keystrokes to replay first, one sequence per flag,
    /// e.g. `--keys "j 2" --keys cmd-e`.
    #[arg(long = "keys", value_name = "KEYS")]
    keys: Vec<String>,

    /// With --screenshot: window size in points, e.g. 1500x950.
    #[arg(long, value_name = "WxH", default_value = "1500x950")]
    size: String,
}

/// Builds the demo repo in a fresh temp dir and returns its path.
fn make_demo_repo() -> Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("manydiff-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let out = std::process::Command::new("bash")
        .arg("-c")
        .arg(include_str!("../scripts/make-demo-repo.sh"))
        .arg("make-demo-repo")
        .arg(&dir)
        .output()?;
    if !out.status.success() {
        anyhow::bail!(
            "building demo repo failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(dir)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("manydiff: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode> {
    let mut args = Args::parse();
    if let Some(out) = &args.screenshot {
        args.screenshot = Some(std::path::absolute(out)?);
    }
    if args.demo {
        std::env::set_current_dir(make_demo_repo()?)?;
    }
    let repo = jj::Repo::discover()?;
    let listed = repo.list_conflicts()?;

    let wanted: Vec<jj::ListedConflict> = if args.paths.is_empty() {
        listed
    } else {
        let cwd = std::env::current_dir()?;
        let mut wanted = Vec::new();
        for p in &args.paths {
            let rel = match repo.relativize(&cwd, p) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("manydiff: skipping {}: {e:#}", p.display());
                    continue;
                }
            };
            match listed.iter().find(|c| c.path == rel) {
                Some(c) => wanted.push(c.clone()),
                None => eprintln!("manydiff: skipping {}: not conflicted", p.display()),
            }
        }
        wanted
    };

    let mut session = model::Session::new(repo);
    for c in &wanted {
        if let Err(e) = session.load(&c.path, &c.description) {
            eprintln!("manydiff: skipping {}: {e:#}", c.path);
        }
    }
    if session.files.is_empty() {
        eprintln!("manydiff: nothing to resolve");
        return Ok(ExitCode::from(1));
    }

    if let Some(out) = &args.screenshot {
        return screenshot(session, &args, out);
    }

    let all_resolved = ui::run(session);
    Ok(if all_resolved {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

#[cfg(feature = "shots")]
fn screenshot(session: model::Session, args: &Args, out: &std::path::Path) -> Result<ExitCode> {
    let (w, h) = args
        .size
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .ok_or_else(|| anyhow::anyhow!("--size must look like 1500x950"))?;
    ui::screenshot(session, &args.keys, (w, h), out)?;
    eprintln!("wrote {}", out.display());
    Ok(ExitCode::SUCCESS)
}

#[cfg(not(feature = "shots"))]
fn screenshot(_: model::Session, _: &Args, _: &std::path::Path) -> Result<ExitCode> {
    anyhow::bail!("--screenshot needs a build with `--features shots`")
}
