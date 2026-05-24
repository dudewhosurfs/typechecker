use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::runner::CheckResult;

#[derive(Serialize, Deserialize)]
struct CachedResult {
    key: String,
    tool: String,
    command_display: String,
    exit_code: i32,
    stdout: String,
    stderr: String,
    elapsed_ms: u64,
}

impl CachedResult {
    fn to_check_result(&self) -> CheckResult {
        CheckResult {
            tool: self.tool.clone(),
            command_display: self.command_display.clone(),
            exit_code: self.exit_code,
            stdout: self.stdout.clone(),
            stderr: self.stderr.clone(),
            elapsed: Duration::from_millis(self.elapsed_ms),
            cached: true,
        }
    }
}

pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    pub fn open(repo_id: &str) -> Option<Self> {
        let base = dirs::cache_dir()?.join("typechecker").join(repo_id);
        fs::create_dir_all(&base).ok()?;
        Some(Cache { dir: base })
    }

    pub fn get(&self, tool: &str, key: &str) -> Option<CheckResult> {
        let path = self.entry_path(tool, key);
        let content = fs::read_to_string(path).ok()?;
        let cached: CachedResult = serde_json::from_str(&content).ok()?;
        if cached.key == key {
            Some(cached.to_check_result())
        } else {
            None
        }
    }

    pub fn put(&self, tool: &str, key: &str, result: &CheckResult) {
        let cached = CachedResult {
            key: key.to_string(),
            tool: result.tool.clone(),
            command_display: result.command_display.clone(),
            exit_code: result.exit_code,
            stdout: result.stdout.clone(),
            stderr: result.stderr.clone(),
            elapsed_ms: result.elapsed.as_millis() as u64,
        };
        if let Ok(json) = serde_json::to_string(&cached) {
            let _ = fs::write(self.entry_path(tool, key), json);
        }
    }

    fn entry_path(&self, tool: &str, key: &str) -> PathBuf {
        self.dir.join(tool).with_extension(format!("{}.json", &key[..16]))
    }
}

pub fn build_key(
    tree_hash: &str,
    tool_version: &str,
    config_paths: &[&Path],
) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(tree_hash.as_bytes());
    hasher.update(tool_version.as_bytes());
    for path in config_paths {
        if let Ok(content) = fs::read(path) {
            hasher.update(&content);
        }
    }
    hasher.finalize().to_hex().to_string()
}

pub fn repo_id(worktree_root: &Path) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(worktree_root.to_string_lossy().as_bytes());
    hasher.finalize().to_hex()[..16].to_string()
}

pub fn tool_version(bin: &str) -> String {
    std::process::Command::new("sh")
        .args(["-c", &format!("{} --version 2>/dev/null || echo unknown", bin)])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string())
}
