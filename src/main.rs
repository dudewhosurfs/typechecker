mod cache;
mod git;
mod hooks;
mod node;
mod output;
mod runner;
mod secrets;

use anyhow::Result;
use clap::Parser;
use std::path::PathBuf;
use std::process;
use std::sync::Arc;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "typechecker",
    about = "Parallel pre-CI lint + typecheck with worktree-native node_modules resolution and content-addressable cache",
    version
)]
struct Cli {
    #[arg(value_name = "PATH", help = "Target directory [default: CWD]")]
    path: Option<PathBuf>,

    #[arg(
        long,
        value_name = "SCOPE",
        default_value = "all",
        help = "File scope: all | staged | push | diff=<BASE>"
    )]
    scope: String,

    #[arg(long, help = "Run auto-fixers (eslint --fix)")]
    fix: bool,

    #[arg(long, help = "Emit NDJSON diagnostics to stdout")]
    json: bool,

    #[arg(long, help = "Skip cache lookup and write")]
    no_cache: bool,

    #[arg(long, help = "Install pre-push git hook in target repo")]
    install_hook: bool,

    #[arg(long, help = "Remove pre-push git hook")]
    uninstall_hook: bool,

    #[arg(short, long, help = "Print subprocess output even when checks pass")]
    verbose: bool,
}

fn main() {
    let cli = Cli::parse();

    let exit_code = match run(cli) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {:#}", e);
            2
        }
    };

    process::exit(exit_code);
}

fn run(cli: Cli) -> Result<i32> {
    let target = match &cli.path {
        Some(p) => p.canonicalize()?,
        None => std::env::current_dir()?,
    };

    let git = git::resolve(&target)?;

    if cli.install_hook {
        hooks::install(&git.common_dir)?;
        return Ok(0);
    }

    if cli.uninstall_hook {
        hooks::uninstall(&git.common_dir)?;
        return Ok(0);
    }

    if target.join("package.json").exists() {
        run_node_checks(&target, &cli, &git)
    } else if target.join("Cargo.toml").exists() {
        run_cargo_check(&target, &cli, &git)
    } else if target.join("pyproject.toml").exists() || target.join("setup.py").exists() {
        run_python_checks(&target, &cli, &git)
    } else {
        eprintln!("error: no recognizable project at {}", target.display());
        Ok(2)
    }
}

fn run_node_checks(target: &std::path::Path, cli: &Cli, git: &git::GitContext) -> Result<i32> {
    let env = node::NodeEnv::resolve(target, git)?;
    let scripts = node::read_scripts(target)?;
    let path_env = env.path_env();

    let scope_files = if cli.scope != "all" {
        git::changed_files(target, &cli.scope).unwrap_or_default()
    } else {
        vec![]
    };

    if !scope_files.is_empty() && cli.scope != "all" {
        let ts_files: usize = scope_files
            .iter()
            .filter(|f| {
                f.extension()
                    .map(|e| matches!(e.to_str(), Some("ts") | Some("tsx") | Some("js") | Some("jsx")))
                    .unwrap_or(false)
            })
            .count();
        if ts_files == 0 {
            if cli.verbose {
                eprintln!("  no TypeScript/JavaScript files changed in scope \u{2014} skipping");
            }
            return Ok(0);
        }
        eprintln!("  scope: {} ({} TS/JS files)", cli.scope, ts_files);
    }

    let tree_hash = match cli.scope.as_str() {
        "staged" => git::staged_tree_hash(target).unwrap_or_default(),
        _ => git::tree_hash(target).unwrap_or_default(),
    };

    let repo_id = cache::repo_id(&git.worktree_root);
    let disk_cache = if cli.no_cache { None } else { cache::Cache::open(&repo_id) };

    let eslint_ver = cache::tool_version("eslint");
    let tsc_ver = cache::tool_version("tsc");
    let tsconfig = target.join("tsconfig.json");
    let eslint_cfg = find_eslint_config(target);

    let lint_key = disk_cache.as_ref().map(|_| {
        let cfg_refs: Vec<&std::path::Path> = eslint_cfg.iter().map(|p| p.as_path()).collect();
        cache::build_key(&tree_hash, &eslint_ver, &cfg_refs)
    });

    let typecheck_key = disk_cache.as_ref().map(|_| {
        cache::build_key(&tree_hash, &tsc_ver, &[tsconfig.as_path()])
    });

    let cached_lint = lint_key.as_ref().and_then(|k| {
        disk_cache.as_ref().and_then(|c| c.get("lint", k))
    });
    let cached_typecheck = typecheck_key.as_ref().and_then(|k| {
        disk_cache.as_ref().and_then(|c| c.get("typecheck", k))
    });

    let secrets_root = git.worktree_root.clone();
    let secrets_scope: Option<Vec<PathBuf>> = if scope_files.is_empty() {
        None
    } else {
        Some(scope_files.clone())
    };
    let secrets_handle = std::thread::spawn(move || {
        secrets::scan(&secrets_root, secrets_scope.as_deref())
    });

    let run_config = Arc::new(runner::RunConfig {
        target: target.to_path_buf(),
        path_env,
        scope_files,
        fix: cli.fix,
        verbose: cli.verbose,
    });

    let (lint_result, typecheck_result) =
        runner::run_checks(run_config, &env, &scripts, cached_lint, cached_typecheck);

    let secrets_result = secrets_handle.join().unwrap_or_else(|_| secrets::ScanResult {
        findings: vec![],
        files_scanned: 0,
        elapsed: Duration::ZERO,
    });

    if let (Some(lr), Some(k)) = (&lint_result, &lint_key) {
        if !lr.cached {
            if let Some(c) = &disk_cache {
                c.put("lint", k, lr);
            }
        }
    }
    if let (Some(tr), Some(k)) = (&typecheck_result, &typecheck_key) {
        if !tr.cached {
            if let Some(c) = &disk_cache {
                c.put("typecheck", k, tr);
            }
        }
    }

    let check_results = vec![lint_result, typecheck_result];

    let secret_errors = if cli.json {
        output::print_secrets_ndjson(&secrets_result);
        secrets_result.findings.len() as u32
    } else {
        output::print_secrets_human(&secrets_result)
    };

    let (lint_errors, warnings) = if cli.json {
        output::print_ndjson(&check_results)
    } else {
        output::print_human(&check_results, cli.verbose)
    };

    let total_errors = secret_errors + lint_errors;
    if cli.json {
        output::print_summary_ndjson(total_errors, warnings, if total_errors > 0 { 1 } else { 0 });
    } else {
        output::print_summary_human(total_errors, warnings);
    }

    if total_errors > 0 { Ok(1) } else { Ok(0) }
}

fn run_cargo_check(target: &std::path::Path, cli: &Cli, git: &git::GitContext) -> Result<i32> {
    use std::process::Command;
    use std::time::Instant;

    let secrets_root = git.worktree_root.clone();
    let secrets_handle = std::thread::spawn(move || secrets::scan(&secrets_root, None));

    let start = Instant::now();
    let output = Command::new("cargo")
        .arg("check")
        .current_dir(target)
        .output()?;
    let elapsed = start.elapsed();
    let exit_code = output.status.code().unwrap_or(1);

    let secrets_result = secrets_handle.join().unwrap_or_else(|_| secrets::ScanResult {
        findings: vec![],
        files_scanned: 0,
        elapsed: Duration::ZERO,
    });

    let result = runner::CheckResult {
        tool: "cargo".to_string(),
        command_display: "cargo check".to_string(),
        exit_code,
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        elapsed,
        cached: false,
    };

    let secret_errors = if cli.json {
        output::print_secrets_ndjson(&secrets_result);
        secrets_result.findings.len() as u32
    } else {
        output::print_secrets_human(&secrets_result)
    };

    let results = vec![Some(result)];
    let (errors, warnings) = if cli.json {
        output::print_ndjson(&results)
    } else {
        output::print_human(&results, cli.verbose)
    };

    let total_errors = secret_errors + errors;
    if !cli.json {
        output::print_summary_human(total_errors, warnings);
    }

    if total_errors > 0 { Ok(1) } else { Ok(0) }
}

fn run_python_checks(target: &std::path::Path, cli: &Cli, git: &git::GitContext) -> Result<i32> {
    use std::process::Command;
    use std::time::Instant;

    let secrets_root = git.worktree_root.clone();
    let secrets_handle = std::thread::spawn(move || secrets::scan(&secrets_root, None));

    let mut results = vec![];

    if let Ok(ruff) = which("ruff") {
        let start = Instant::now();
        let mut args = vec!["check", "."];
        if cli.fix { args.push("--fix"); }
        let output = Command::new(ruff).args(&args).current_dir(target).output()?;
        results.push(Some(runner::CheckResult {
            tool: "ruff".to_string(),
            command_display: "ruff check .".to_string(),
            exit_code: output.status.code().unwrap_or(1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            elapsed: start.elapsed(),
            cached: false,
        }));
    }

    if let Ok(mypy) = which("mypy") {
        let start = Instant::now();
        let output = Command::new(mypy).arg(".").current_dir(target).output()?;
        results.push(Some(runner::CheckResult {
            tool: "mypy".to_string(),
            command_display: "mypy .".to_string(),
            exit_code: output.status.code().unwrap_or(1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            elapsed: start.elapsed(),
            cached: false,
        }));
    }

    let secrets_result = secrets_handle.join().unwrap_or_else(|_| secrets::ScanResult {
        findings: vec![],
        files_scanned: 0,
        elapsed: Duration::ZERO,
    });

    let secret_errors = if cli.json {
        output::print_secrets_ndjson(&secrets_result);
        secrets_result.findings.len() as u32
    } else {
        output::print_secrets_human(&secrets_result)
    };

    let (errors, warnings) = if cli.json {
        output::print_ndjson(&results)
    } else {
        output::print_human(&results, cli.verbose)
    };

    let total_errors = secret_errors + errors;
    if !cli.json {
        output::print_summary_human(total_errors, warnings);
    }

    if total_errors > 0 { Ok(1) } else { Ok(0) }
}

fn which(name: &str) -> Result<PathBuf> {
    let out = std::process::Command::new("which").arg(name).output()?;
    if out.status.success() {
        Ok(PathBuf::from(
            String::from_utf8_lossy(&out.stdout).trim(),
        ))
    } else {
        anyhow::bail!("{} not found", name)
    }
}

fn find_eslint_config(target: &std::path::Path) -> Vec<PathBuf> {
    ["eslint.config.js", "eslint.config.mjs", "eslint.config.ts", ".eslintrc.js", ".eslintrc.json", ".eslintrc"]
        .iter()
        .map(|f| target.join(f))
        .filter(|p| p.exists())
        .collect()
}
