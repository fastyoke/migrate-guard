//! Floor computation, reference rewriting, and renumber application.

use crate::config::{Config, DirSpec};
use crate::error::Result;
use crate::git::{self, GitCmd};
use crate::model::{plan_renumber, Rename};
use crate::MigrationFile;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyMode {
    DryRun,
    Commit,
}

/// The floor above which this branch's new files must be numbered, for one dir.
/// `dir` is RELATIVE to the repo root. Max version across (a) base_ref's dir,
/// (b) every OTHER local branch's dir, (c) the working tree minus the topic's
/// own new files.
pub fn compute_floor(
    git: &GitCmd,
    base_ref: &str,
    current_branch: &str,
    dir: &Path,
    topic_new: &[MigrationFile],
) -> Result<u64> {
    let topic_names: std::collections::HashSet<_> =
        topic_new.iter().map(|f| f.filename.clone()).collect();

    let mut floor = 0u64;
    // (a) base ref
    for f in git::branch_migration_files(git, base_ref, dir)? {
        floor = floor.max(f.version);
    }
    // (b) other branches
    for b in git::local_branches(git)? {
        if b == current_branch {
            continue;
        }
        for f in git::branch_migration_files(git, &b, dir)? {
            floor = floor.max(f.version);
        }
    }
    // (c) working tree minus topic's own new files
    for f in crate::scan_dir("", &git.repo.join(dir))?.files {
        if !topic_names.contains(&f.filename) {
            floor = floor.max(f.version);
        }
    }
    Ok(floor)
}

/// Rewrite exact-filename references in files matched by `globs`, replacing
/// `old` with `new`. Returns (path, line_number) of each rewrite. In DryRun no
/// file is written.
pub fn rewrite_references(
    root: &Path,
    globs: &[String],
    old: &str,
    new: &str,
    mode: ApplyMode,
) -> Result<Vec<(String, usize)>> {
    let mut hits = Vec::new();
    for pattern in globs {
        let full = root.join(pattern);
        let entries = match glob::glob(&full.to_string_lossy()) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let text = std::fs::read_to_string(&entry)?;
            if !text.contains(old) {
                continue;
            }
            for (i, line) in text.lines().enumerate() {
                if line.contains(old) {
                    hits.push((entry.display().to_string(), i + 1));
                }
            }
            if mode == ApplyMode::Commit {
                std::fs::write(&entry, text.replace(old, new))?;
            }
        }
    }
    Ok(hits)
}

/// The full plan for one directory: (renames, reference-rewrite hits).
pub struct DirPlan {
    pub role: String,
    pub renames: Vec<Rename>,
    pub reference_hits: Vec<(String, usize)>,
}

/// Compute + optionally apply the renumber across all configured dirs.
pub fn apply(root: &Path, cfg: &Config, current_branch: &str, mode: ApplyMode) -> Result<Vec<DirPlan>> {
    let gitcmd = GitCmd { program: cfg.git.clone(), repo: root.to_path_buf() };
    let mut plans = Vec::new();

    for DirSpec { role, path } in &cfg.dirs {
        let abs_dir = root.join(path);
        if !abs_dir.exists() {
            continue; // tolerated-absent, like build.rs
        }
        // git functions take a repo-relative dir (Task 5 contract).
        let topic_new = git::topic_new_files(&gitcmd, &cfg.base_ref, path)?;
        let floor = compute_floor(&gitcmd, &cfg.base_ref, current_branch, path, &topic_new)?;
        let renames = plan_renumber(&topic_new, floor);

        let mut reference_hits = Vec::new();
        for r in &renames {
            let old = r.from.file_name().unwrap().to_string_lossy().into_owned();
            let new = r.to.file_name().unwrap().to_string_lossy().into_owned();
            reference_hits.extend(rewrite_references(root, &cfg.reference_globs, &old, &new, mode)?);
            if mode == ApplyMode::Commit {
                let from = r.from.strip_prefix(root).unwrap_or(&r.from).to_string_lossy().into_owned();
                let to = r.to.strip_prefix(root).unwrap_or(&r.to).to_string_lossy().into_owned();
                let out = std::process::Command::new(&cfg.git)
                    .args(["mv", &from, &to])
                    .current_dir(root)
                    .output()?;
                if !out.status.success() {
                    std::fs::rename(&r.from, &r.to)?;
                }
            }
        }
        plans.push(DirPlan { role: role.clone(), renames, reference_hits });
    }
    Ok(plans)
}
