mod conflict;
mod edit;
mod github;
mod inline;
mod jj;
mod menus;
mod model;
mod picks;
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
    let args = Args::parse();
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

    let all_resolved = ui::run(session);
    Ok(if all_resolved {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}
