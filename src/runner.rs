use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::node::{NodeEnv, PackageScripts};

#[derive(Debug, Clone)]
pub struct CheckResult {
    pub tool: String,
    pub command_display: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub elapsed: Duration,
    pub cached: bool,
}

impl CheckResult {
    pub fn is_error(&self) -> bool {
        self.exit_code != 0
    }
}

pub struct RunConfig {
    pub target: PathBuf,
    pub path_env: String,
    pub scope_files: Vec<PathBuf>,
    pub fix: bool,
    pub verbose: bool,
}

pub fn run_checks(
    config: Arc<RunConfig>,
    env: &NodeEnv,
    scripts: &PackageScripts,
    cached_lint: Option<CheckResult>,
    cached_typecheck: Option<CheckResult>,
) -> (Option<CheckResult>, Option<CheckResult>) {
    let lint_handle = if scripts.has_lint && cached_lint.is_none() {
        let cfg = Arc::clone(&config);
        let path = config.path_env.clone();
        let _target = config.target.clone();
        let fix = config.fix;
        Some(std::thread::spawn(move || {
            run_npm_script(&cfg.target, "lint", &path, &cfg.scope_files, fix)
        }))
    } else {
        None
    };

    let typecheck_handle = if scripts.has_typecheck && cached_typecheck.is_none() {
        let cfg = Arc::clone(&config);
        let path = config.path_env.clone();
        Some(std::thread::spawn(move || {
            run_npm_script(&cfg.target, "typecheck", &path, &[], false)
        }))
    } else if !scripts.has_typecheck && cached_typecheck.is_none() {
        if let Some(tsc) = crate::node::tsc_binary(env) {
            let cfg = Arc::clone(&config);
            let path = config.path_env.clone();
            Some(std::thread::spawn(move || {
                run_tsc_direct(&cfg.target, &tsc, &path)
            }))
        } else {
            None
        }
    } else {
        None
    };

    let lint_result = match lint_handle {
        Some(h) => Some(h.join().unwrap_or_else(|_| CheckResult {
            tool: "eslint".into(),
            command_display: "eslint".into(),
            exit_code: 2,
            stdout: String::new(),
            stderr: "thread panicked".into(),
            elapsed: Duration::ZERO,
            cached: false,
        })),
        None => cached_lint,
    };

    let typecheck_result = match typecheck_handle {
        Some(h) => Some(h.join().unwrap_or_else(|_| CheckResult {
            tool: "tsc".into(),
            command_display: "tsc --noEmit".into(),
            exit_code: 2,
            stdout: String::new(),
            stderr: "thread panicked".into(),
            elapsed: Duration::ZERO,
            cached: false,
        })),
        None => cached_typecheck,
    };

    (lint_result, typecheck_result)
}

fn run_npm_script(
    target: &Path,
    script: &str,
    path_env: &str,
    scope_files: &[PathBuf],
    fix: bool,
) -> CheckResult {
    let start = Instant::now();

    let mut args = vec!["run", script, "--"];
    let fix_flag;
    if fix && script == "lint" {
        fix_flag = "--fix".to_string();
        args.push(&fix_flag);
    }

    let file_args: Vec<String> = scope_files
        .iter()
        .filter(|f| {
            f.extension()
                .map(|e| matches!(e.to_str(), Some("ts") | Some("tsx") | Some("js") | Some("jsx")))
                .unwrap_or(false)
        })
        .map(|f| f.display().to_string())
        .collect();

    let mut cmd = Command::new("npm");
    cmd.args(&args)
        .current_dir(target)
        .env("PATH", path_env)
        .env("FORCE_COLOR", "0");

    if !file_args.is_empty() {
        cmd.args(&file_args);
    }

    let output = cmd.output().unwrap_or_else(|e| {
        std::process::Output {
            status: std::process::ExitStatus::default(),
            stdout: Vec::new(),
            stderr: format!("failed to run npm: {}", e).into_bytes(),
        }
    });

    let tool = if script == "lint" { "eslint" } else { "tsc" };
    let cmd_str = if script == "lint" { "eslint".to_string() } else { "tsc --noEmit".to_string() };

    CheckResult {
        tool: tool.to_string(),
        command_display: cmd_str,
        exit_code: output.status.code().unwrap_or(1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        elapsed: start.elapsed(),
        cached: false,
    }
}

fn run_tsc_direct(target: &Path, tsc: &Path, path_env: &str) -> CheckResult {
    let start = Instant::now();
    let output = Command::new(tsc)
        .args(["--noEmit"])
        .current_dir(target)
        .env("PATH", path_env)
        .env("FORCE_COLOR", "0")
        .output()
        .unwrap_or_else(|e| std::process::Output {
            status: std::process::ExitStatus::default(),
            stdout: Vec::new(),
            stderr: format!("failed to run tsc: {}", e).into_bytes(),
        });

    CheckResult {
        tool: "tsc".to_string(),
        command_display: "tsc --noEmit".to_string(),
        exit_code: output.status.code().unwrap_or(1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        elapsed: start.elapsed(),
        cached: false,
    }
}
