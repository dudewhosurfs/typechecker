use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;

#[derive(Debug, Clone)]
pub struct SecretFinding {
    pub file: PathBuf,
    pub line: u32,
    pub kind: String,
}

pub struct ScanResult {
    pub findings: Vec<SecretFinding>,
    pub files_scanned: usize,
    pub elapsed: Duration,
}

struct Pattern {
    name: &'static str,
    re: Regex,
    tier: u8,
}

const RAW_PATTERNS: &[(&str, &str, u8)] = &[
    ("AWS Access Key ID",           r"(?-i)\b(AKIA|AGPA|AIPA|ANPA|ANVA|AROA|ASCA|ASIA)[0-9A-Z]{16}\b",                                       1),
    ("AWS Secret Access Key",       r#"(?i)aws.{0,20}(secret|access).{0,10}key.{0,10}[=:]\s*['"\x22]?[a-zA-Z0-9/+]{40}['"\x22]?"#,              1),
    ("Google API Key",              r"\bAIza[0-9A-Za-z\-_]{35}\b",                                                                              1),
    ("Google OAuth Client ID",      r"\b[0-9]+-[0-9A-Za-z_]{32}\.apps\.googleusercontent\.com\b",                                               1),
    ("GitHub PAT (classic)",        r"\bghp_[A-Za-z0-9]{36}\b",                                                                                 1),
    ("GitHub OAuth Token",          r"\bgho_[A-Za-z0-9]{36}\b",                                                                                 1),
    ("GitHub App Token",            r"\bghs_[A-Za-z0-9]{36}\b",                                                                                 1),
    ("GitHub Refresh Token",        r"\bghr_[A-Za-z0-9]{76}\b",                                                                                 1),
    ("GitHub Fine-Grained PAT",     r"\bgithub_pat_[A-Za-z0-9_]{82}\b",                                                                         1),
    ("GitLab PAT",                  r"\bglpat-[0-9a-zA-Z\-_]{20}\b",                                                                            1),
    ("Gitea Token",                 r"\bgiteap_[A-Za-z0-9]{40}\b",                                                                              1),
    ("Stripe Secret Key",           r"\bsk_live_[0-9a-zA-Z]{24}\b",                                                                             1),
    ("Stripe Restricted Key",       r"\brk_live_[0-9a-zA-Z]{24}\b",                                                                             1),
    ("Square Secret Key",           r"\bsq0csp-[0-9A-Za-z\-_]{43}\b",                                                                          1),
    ("Slack API Token",             r"\bxox[baprs]-[0-9]{10,12}-[0-9]{10,12}-[0-9A-Za-z]{24}\b",                                               1),
    ("Slack Webhook URL",           r"https://hooks\.slack\.com/services/T[0-9A-Z]{8,10}/B[0-9A-Z]{8,10}/[a-zA-Z0-9]{24}",                     1),
    ("Discord Webhook URL",         r"https://discord(?:app)?\.com/api/webhooks/[0-9]{17,19}/[A-Za-z0-9\-_]{68}",                               1),
    ("Twilio Account SID",          r"\bAC[0-9a-fA-F]{32}\b",                                                                                   1),
    ("Twilio Auth Token",           r#"(?i)twilio.{0,20}['"\x22]?[0-9a-fA-F]{32}['"\x22]?"#,                                                 1),
    ("SendGrid API Key",            r"\bSG\.[A-Za-z0-9_\-]{22}\.[A-Za-z0-9_\-]{43}\b",                                                        1),
    ("Mailgun API Key",             r"\bkey-[0-9a-zA-Z]{32}\b",                                                                                  1),
    ("Anthropic API Key",           r"\bsk-ant-api[0-9]{2}-[A-Za-z0-9\-_]{93,}\b",                                                             1),
    ("OpenAI API Key",              r"\bsk-[A-Za-z0-9T]{20}[A-Za-z0-9]{28}\b",                                                                 1),
    ("OpenAI Project Key",          r"\bsk-proj-[A-Za-z0-9\-_]{48,}\b",                                                                        1),
    ("Hugging Face Token",          r"\bhf_[A-Za-z0-9]{37}\b",                                                                                  1),
    ("NPM Access Token",            r"\bnpm_[A-Za-z0-9]{36}\b",                                                                                 1),
    ("RSA Private Key",             r"-----BEGIN RSA PRIVATE KEY-----",                                                                          1),
    ("DSA Private Key",             r"-----BEGIN DSA PRIVATE KEY-----",                                                                          1),
    ("EC Private Key",              r"-----BEGIN EC PRIVATE KEY-----",                                                                           1),
    ("OpenSSH Private Key",         r"-----BEGIN OPENSSH PRIVATE KEY-----",                                                                      1),
    ("PGP Private Key Block",       r"-----BEGIN PGP PRIVATE KEY BLOCK-----",                                                                    1),
    ("Generic Private Key",         r"-----BEGIN PRIVATE KEY-----",                                                                              1),
    ("JWT Token",                   r"eyJ[A-Za-z0-9\-_]{10,}\.eyJ[A-Za-z0-9\-_]{10,}\.[A-Za-z0-9\-_+/]+",                                     1),
    ("MongoDB URI w/ credentials",  r"mongodb(?:\+srv)?://[^:/@\s]{1,64}:[^:/@\s]{8,}@[a-zA-Z0-9.\-_]+",                                       1),
    ("PostgreSQL URI w/ credentials", r"postgres(?:ql)?://[^:/@\s]{1,64}:[^:/@\s]{8,}@[a-zA-Z0-9.\-_]+",                                       1),
    ("MySQL URI w/ credentials",    r"mysql://[^:/@\s]{1,64}:[^:/@\s]{8,}@[a-zA-Z0-9.\-_]+",                                                   1),
    ("Redis URI w/ auth",           r"redis://:?[^:/@\s]{8,}@[a-zA-Z0-9.\-_]+",                                                                1),
    ("HTTP Basic Auth URL",         r"https?://[A-Za-z0-9._\-]{1,64}:[^@/\s]{8,}@[A-Za-z0-9.\-]+",                                             1),
    ("Hardcoded Password",          r#"(?i)\b(?:password|passwd|pwd)\s*[:=]\s*['"][^'"$\{\\]{8,}['"]"#,                                         2),
    ("Hardcoded API Key or Secret", r#"(?i)\b(?:secret_?key|api_?key|auth_?token|access_?token|client_?secret)\s*[:=]\s*['"][A-Za-z0-9+/\-_.]{16,}['"]"#, 2),
    ("Hardcoded Private Key var",   r#"(?i)\b(?:private_?key|priv_?key)\s*[:=]\s*['"][A-Za-z0-9+/=\-_.]{32,}['"]"#,                             2),
];

static PATTERNS: LazyLock<Vec<Pattern>> = LazyLock::new(|| {
    RAW_PATTERNS
        .iter()
        .filter_map(|(name, pat, tier)| {
            Regex::new(pat).ok().map(|re| Pattern { name, re, tier: *tier })
        })
        .collect()
});

const SKIP_DIRS: &[&str] = &[
    "node_modules", ".git", "target", "dist", "build", ".next", ".nuxt",
    ".turbo", "vendor", "__pycache__", ".pytest_cache", ".cache",
    "coverage", ".nyc_output", "storybook-static", ".svelte-kit",
];

const SKIP_EXTENSIONS: &[&str] = &[
    "lock", "png", "jpg", "jpeg", "gif", "svg", "ico",
    "woff", "woff2", "ttf", "eot", "otf", "map", "wasm",
    "pdf", "zip", "tar", "gz", "br", "bz2", "7z", "rar",
];

const SAFE_INDICATORS: &[&str] = &[
    "process.env.",
    "os.environ",
    "std::env::",
    "env::var(",
    "${",
    "process.env[",
    "getenv(",
    "example_api_key",
    "example_token",
    "example_secret",
    "your_api_key",
    "your_secret",
    "YOUR_API_KEY",
    "YOUR_SECRET",
    "<your-",
    "<YOUR_",
    "placeholder",
    "PLACEHOLDER",
    "changeme",
    "CHANGEME",
];

const SUPPRESS_MARKER: &str = "typechecker-ignore-secrets";
const GITLEAKS_MARKER: &str = "gitleaks:allow";

pub fn scan(root: &Path, scope_files: Option<&[PathBuf]>) -> ScanResult {
    let start = Instant::now();

    let files: Vec<PathBuf> = match scope_files {
        Some(f) if !f.is_empty() => f
            .iter()
            .filter(|p| should_scan(p))
            .cloned()
            .collect(),
        _ => git_tracked_files(root),
    };

    let _ = &*PATTERNS;

    let files_scanned = files.len();
    let findings: Vec<SecretFinding> = files
        .iter()
        .flat_map(|f| scan_file(f, root))
        .collect();

    ScanResult {
        findings,
        files_scanned,
        elapsed: start.elapsed(),
    }
}

fn git_tracked_files(root: &Path) -> Vec<PathBuf> {
    let out = Command::new("git")
        .args(["ls-files", "--cached", "--others", "--exclude-standard"])
        .current_dir(root)
        .output()
        .ok();

    match out {
        None => vec![],
        Some(output) => String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| root.join(l))
            .filter(|p| should_scan(p))
            .collect(),
    }
}

fn should_scan(path: &Path) -> bool {
    for component in path.components() {
        let s = component.as_os_str().to_string_lossy();
        if SKIP_DIRS.iter().any(|d| *d == &*s) {
            return false;
        }
    }
    if let Some(ext) = path.extension() {
        let ext = ext.to_string_lossy().to_lowercase();
        if SKIP_EXTENSIONS.iter().any(|e| *e == &*ext) {
            return false;
        }
    }
    if let Some(name) = path.file_name() {
        let name = name.to_string_lossy().to_lowercase();
        if name.ends_with(".min.js") || name.ends_with(".min.css") {
            return false;
        }
    }
    true
}

fn scan_file(path: &Path, root: &Path) -> Vec<SecretFinding> {
    let content = match fs::read(path) {
        Ok(c) => c,
        Err(_) => return vec![],
    };

    let probe_len = content.len().min(512);
    if content[..probe_len].contains(&0u8) {
        return vec![];
    }

    let text = match std::str::from_utf8(&content) {
        Ok(s) => s,
        Err(_) => return vec![],
    };

    let relative = path.strip_prefix(root).unwrap_or(path);
    let mut findings = vec![];

    for (line_idx, line) in text.lines().enumerate() {
        if line.contains(SUPPRESS_MARKER) || line.contains(GITLEAKS_MARKER) {
            continue;
        }

        for pattern in PATTERNS.iter() {
            if pattern.tier == 2 && SAFE_INDICATORS.iter().any(|s| line.contains(s)) {
                continue;
            }

            if pattern.re.is_match(line) {
                findings.push(SecretFinding {
                    file: relative.to_path_buf(),
                    line: (line_idx + 1) as u32,
                    kind: pattern.name.to_string(),
                });
                break;
            }
        }
    }

    findings
}
