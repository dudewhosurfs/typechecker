use anyhow::{Context, Result};
use std::fs;
use std::os::unix::fs as unix_fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::git::GitContext;

pub struct NodeEnv {
    pub modules_root: PathBuf,
    pub bin_dir: PathBuf,
    pub target: PathBuf,
    symlink: Option<PathBuf>,
}

impl NodeEnv {
    pub fn resolve(target: &Path, git: &GitContext) -> Result<Self> {
        let modules_root = find_modules_root(target, &git.worktree_root, &git.main_worktree)
            .context("Cannot find node_modules. Run npm install in the main checkout first.")?;

        let symlink = if !target.join("node_modules").exists() && modules_root != target {
            let link_path = target.join("node_modules");
            unix_fs::symlink(&modules_root.join("node_modules"), &link_path)
                .context("failed to create node_modules symlink")?;
            Some(link_path)
        } else {
            None
        };

        let bin_dir = modules_root.join("node_modules").join(".bin");
        Ok(NodeEnv {
            modules_root,
            bin_dir,
            target: target.to_path_buf(),
            symlink,
        })
    }

    pub fn path_env(&self) -> String {
        let current = std::env::var("PATH").unwrap_or_default();
        format!("{}:{}", self.bin_dir.display(), current)
    }
}

impl Drop for NodeEnv {
    fn drop(&mut self) {
        if let Some(ref link) = self.symlink {
            if link.is_symlink() {
                let _ = fs::remove_file(link);
            }
        }
    }
}

pub struct PackageScripts {
    pub has_lint: bool,
    pub has_typecheck: bool,
    pub lint_cmd: Option<String>,
    pub typecheck_cmd: Option<String>,
}

pub fn read_scripts(target: &Path) -> Result<PackageScripts> {
    let pkg_path = target.join("package.json");
    let content = fs::read_to_string(&pkg_path)
        .with_context(|| format!("cannot read {}", pkg_path.display()))?;
    let json: serde_json::Value =
        serde_json::from_str(&content).context("invalid package.json")?;

    let scripts = json.get("scripts");
    let get = |key: &str| -> Option<String> {
        scripts
            .and_then(|s| s.get(key))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    };

    let lint_cmd = get("lint");
    let typecheck_cmd = get("typecheck");

    Ok(PackageScripts {
        has_lint: lint_cmd.is_some(),
        has_typecheck: typecheck_cmd.is_some(),
        lint_cmd,
        typecheck_cmd,
    })
}

pub fn tsc_binary(env: &NodeEnv) -> Option<PathBuf> {
    let local = env.bin_dir.join("tsc");
    if local.exists() {
        return Some(local);
    }
    which("tsc")
}

fn which(name: &str) -> Option<PathBuf> {
    Command::new("which")
        .arg(name)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
}

fn find_modules_root(target: &Path, git_root: &Path, main_worktree: &Path) -> Option<PathBuf> {
    let mut dir = target.to_path_buf();
    loop {
        if dir.join("node_modules").is_dir() {
            return Some(dir.clone());
        }
        if dir == git_root {
            break;
        }
        match dir.parent() {
            Some(p) => dir = p.to_path_buf(),
            None => break,
        }
    }
    if main_worktree.join("node_modules").is_dir() {
        return Some(main_worktree.to_path_buf());
    }
    None
}
