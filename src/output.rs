use serde::Serialize;
use serde_json::json;

use crate::runner::CheckResult;
use crate::secrets::ScanResult as SecretScanResult;

#[derive(Serialize)]
pub struct NdjsonDiagnostic<'a> {
    #[serde(rename = "type")]
    pub kind: &'a str,
    pub tool: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub col: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<&'a str>,
}

pub fn print_human(results: &[Option<CheckResult>], verbose: bool) -> (u32, u32) {
    let mut total_errors = 0u32;
    let mut total_warnings = 0u32;

    for result in results.iter().flatten() {
        let (errors, warnings) = count_diagnostics(result);
        total_errors += errors;
        total_warnings += warnings;

        let check = if result.is_error() { "✗" } else { "✓" };
        let elapsed = format!("{:.2}s", result.elapsed.as_secs_f64());
        let cached_tag = if result.cached { " (cached)" } else { "" };

        let counts = match (errors, warnings) {
            (0, 0) => String::new(),
            (e, 0) => format!("  {} error{}", e, if e == 1 { "" } else { "s" }),
            (0, w) => format!("  {} warning{}", w, if w == 1 { "" } else { "s" }),
            (e, w) => format!(
                "  {} error{}  {} warning{}",
                e,
                if e == 1 { "" } else { "s" },
                w,
                if w == 1 { "" } else { "s" }
            ),
        };

        eprintln!(
            "  {}  {:<12}  {:<16}{:>6}{}{}",
            check, result.tool, result.command_display, elapsed, counts, cached_tag
        );

        if result.is_error() || verbose {
            let combined = format!("{}{}", result.stdout, result.stderr);
            for line in combined.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty()
                    && !trimmed.starts_with('>')
                    && !trimmed.starts_with("npm warn")
                {
                    eprintln!("    {}", trimmed);
                }
            }
        }
    }

    (total_errors, total_warnings)
}

pub fn print_ndjson(results: &[Option<CheckResult>]) -> (u32, u32) {
    let mut total_errors = 0u32;
    let mut total_warnings = 0u32;

    for result in results.iter().flatten() {
        let start = json!({"type": "start", "tool": result.tool});
        println!("{}", start);

        let (errors, warnings) = count_diagnostics(result);
        total_errors += errors;
        total_warnings += warnings;

        let combined = format!("{}{}", result.stdout, result.stderr);
        for line in combined.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed.starts_with('>')
                || trimmed.starts_with("npm warn")
            {
                continue;
            }
            if let Some(diag) = parse_diagnostic_line(trimmed, &result.tool) {
                println!("{}", serde_json::to_string(&diag).unwrap());
            }
        }

        let result_line = json!({
            "type": "result",
            "tool": result.tool,
            "exit_code": result.exit_code,
            "errors": errors,
            "warnings": warnings,
            "elapsed_ms": result.elapsed.as_millis(),
            "cached": result.cached,
        });
        println!("{}", result_line);
    }

    (total_errors, total_warnings)
}

pub fn print_summary_human(errors: u32, warnings: u32) {
    eprintln!();
    if errors == 0 && warnings == 0 {
        eprintln!("  ✓ all checks passed");
    } else if errors == 0 {
        eprintln!(
            "  ⚠ {} warning{}",
            warnings,
            if warnings == 1 { "" } else { "s" }
        );
    } else {
        eprintln!(
            "  ✗ {} error{}  {} warning{}",
            errors,
            if errors == 1 { "" } else { "s" },
            warnings,
            if warnings == 1 { "" } else { "s" }
        );
    }
}

pub fn print_summary_ndjson(errors: u32, warnings: u32, exit_code: i32) {
    let summary = json!({
        "type": "summary",
        "exit_code": exit_code,
        "errors": errors,
        "warnings": warnings,
    });
    println!("{}", summary);
}

pub fn print_secrets_human(result: &SecretScanResult) -> u32 {
    let n = result.findings.len() as u32;
    let check = if n > 0 { "✗" } else { "✓" };
    let elapsed = format!("{:.2}s", result.elapsed.as_secs_f64());
    let summary = if n == 0 {
        format!("  clean  ({} files)", result.files_scanned)
    } else {
        format!("  {} finding{}", n, if n == 1 { "" } else { "s" })
    };
    eprintln!("  {}  {:<12}  {:<16}{:>6}{}", check, "secrets", "pattern scan", elapsed, summary);
    for f in &result.findings {
        eprintln!("    {}:{}  {}", f.file.display(), f.line, f.kind);
    }
    n
}

pub fn print_secrets_ndjson(result: &SecretScanResult) {
    let start = json!({"type": "start", "tool": "secrets"});
    println!("{}", start);
    for f in &result.findings {
        let line = json!({
            "type": "secret_finding",
            "file": f.file.display().to_string(),
            "line": f.line,
            "kind": f.kind,
        });
        println!("{}", line);
    }
    let result_line = json!({
        "type": "result",
        "tool": "secrets",
        "findings": result.findings.len(),
        "files_scanned": result.files_scanned,
        "elapsed_ms": result.elapsed.as_millis(),
    });
    println!("{}", result_line);
}

fn count_diagnostics(result: &CheckResult) -> (u32, u32) {
    if result.exit_code == 0 {
        let warnings = count_pattern(&result.stdout, "warning") as u32;
        return (0, warnings);
    }
    let combined = format!("{}{}", result.stdout, result.stderr);
    let errors = count_pattern(&combined, "error") as u32;
    let warnings = count_pattern(&combined, "warning") as u32;
    (errors, warnings)
}

fn count_pattern(text: &str, pattern: &str) -> usize {
    text.lines()
        .filter(|l| {
            let lower = l.to_lowercase();
            lower.contains(pattern) && !lower.starts_with("npm warn")
        })
        .count()
}

fn parse_diagnostic_line<'a>(
    line: &'a str,
    tool: &'a str,
) -> Option<serde_json::Value> {
    if line.contains(".ts") || line.contains(".js") || line.contains(".tsx") || line.contains(".jsx") {
        return Some(json!({
            "type": "diagnostic",
            "tool": tool,
            "message": line,
        }));
    }
    None
}
