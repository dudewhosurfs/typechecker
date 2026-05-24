use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct GitContext {
    pub worktree_root: PathBuf,
    pub common_dir: PathBuf,
    pub main_worktree: PathBuf,
}

pub fn resolve(target: &Path) -> Result<GitContext> {
    let worktree_root_str = run_git(target, &["rev-parse", "--show-toplevel"])
        .context("not a git repository")?;
    let common_dir_str = run_git(target, &["rev-parse", "--git-common-dir"])
        .context("could not determine git common dir")?;
    let worktree_root = PathBuf::from(&worktree_root_str);
    let common_dir = if Path::new(&common_dir_str).is_absolute() {
        PathBuf::from(&common_dir_str)
    } else {
        worktree_root.join(&common_dir_str)
    };
    let main_worktree = first_worktree(target)?;
    Ok(GitContext {
        worktree_root,
        common_dir,
        main_worktree,
    })
}

pub fn tree_hash(target: &Path) -> Result<String> {
    run_git(target, &["rev-parse", "HEAD"]).context("could not get HEAD tree hash")
}

pub fn staged_tree_hash(target: &Path) -> Result<String> {
    run_git(target, &["write-tree"]).context("could not compute staged tree hash")
}

pub fn changed_files(target: &Path, scope: &str) -> Result<Vec<PathBuf>> {
    let args: Vec<&str> = match scope {
        "staged" => vec!["diff", "--name-only", "--staged", "--diff-filter=ACMR"],
        "push" => vec!["diff", "--name-only", "@{push}", "--diff-filter=ACMR"],
        s if s.starts_with("diff=") => {
            let base = s.trim_start_matches("diff=");
            return changed_files_vs(target, base);
        }
        _ => return Ok(vec![]),
    };
    let out = run_git_raw(target, &args)?;
    Ok(parse_file_list(&out, target))
}

fn changed_files_vs(target: &Path, base: &str) -> Result<Vec<PathBuf>> {
    let out = run_git_raw(
        target,
        &["diff", "--name-only", base, "--diff-filter=ACMR"],
    )?;
    Ok(parse_file_list(&out, target))
}

fn parse_file_list(output: &str, root: &Path) -> Vec<PathBuf> {
    output
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| root.join(l))
        .collect()
}

fn first_worktree(target: &Path) -> Result<PathBuf> {
    let out = run_git_raw(target, &["worktree", "list", "--porcelain"])?;
    for line in out.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            return Ok(PathBuf::from(path.trim()));
        }
    }
    anyhow::bail!("no worktrees found");
}

fn run_git(cwd: &Path, args: &[&str]) -> Result<String> {
    run_git_raw(cwd, args).map(|s| s.trim().to_string())
}

fn run_git_raw(cwd: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .context("failed to run git")?;
    if !out.status.success() {
        anyhow::bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
