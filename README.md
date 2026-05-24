# typechecker

A fast, worktree-native pre-CI tool for TypeScript, Rust, and Python projects. Runs **lint**, **typecheck**, and **secrets scanning** in parallel before code ever reaches CI/CD.

---

## Why

CI/CD pipelines are slow and expensive. Pushing broken or insecure code burns minutes waiting for a runner to tell you something that could have been caught locally in seconds. `typechecker` is a single static binary that runs all three checks at once — secrets scan, lint, and typecheck — directly on your machine, with caching so repeat runs are near-instant.

It is specifically designed for **git worktree workflows** where multiple branches or AI coding agents share a single repository checkout. It resolves `node_modules` correctly across worktrees without requiring `npm install` in each one.

---

## Features

- **Parallel execution** — lint, typecheck, and secrets scan run as concurrent threads; wall time is the slowest tool, not their sum
- **Content-addressable cache** — results are keyed on the git tree hash + tool version; unchanged code replays from cache in ~0.2s (~38× faster on cache hits)
- **Worktree-native** — finds `node_modules` by walking up to the git repo boundary, then falling back to the main worktree via `git worktree list`; works correctly from any linked worktree without `npm install`
- **Scope modes** — `--scope staged/push/diff=BASE` restricts lint and secrets scan to only the files that changed, making pre-push checks fast on large codebases
- **Secrets scanning** — 41+ patterns covering cloud provider keys, tokens, private keys, database URIs with credentials, and hardcoded assignment patterns; never prints the matched value
- **NDJSON output** — `--json` emits a machine-readable stream for AI agents and scripts to parse
- **Git hook installer** — `--install-hook` writes a pre-push hook to `--git-common-dir` so it fires for every worktree in the repo
- **Multi-language** — TypeScript/JavaScript (ESLint + tsc via npm scripts), Rust (`cargo check`), Python (`ruff` + `mypy`)

---

## Installation

### Prerequisites

- [Rust toolchain](https://rustup.rs) (stable, 1.80+)
- Git 2.5+
- For TypeScript/JavaScript projects: Node.js and npm

### Build from source

```bash
git clone https://gitea.harebase.net:30443/dudewhosurfs/typechecker
cd typechecker
cargo build --release
```

Install the binary to your PATH:

```bash
# User-local (recommended)
cp target/release/typechecker ~/.local/bin/

# Or system-wide
sudo cp target/release/typechecker /usr/local/bin/
```

Verify:

```bash
typechecker --version
```

> **Platform note:** `typechecker` targets Linux and macOS. Windows is not currently supported due to Unix-specific symlink and file permission handling.

---

## Usage

```
typechecker [PATH] [OPTIONS]

Arguments:
  [PATH]    Target project directory  [default: current working directory]

Options:
      --scope <SCOPE>   File scope: all | staged | push | diff=<BASE>  [default: all]
      --fix             Run auto-fixers (eslint --fix)
      --json            Emit NDJSON diagnostics to stdout
      --no-cache        Skip cache lookup and write
      --install-hook    Install pre-push git hook in target repo
      --uninstall-hook  Remove pre-push git hook
  -v, --verbose         Print full tool output even when checks pass
  -h, --help            Print help
  -V, --version         Print version
```

### Examples

```bash
# Check the current directory
typechecker

# Check a specific path (useful for git worktrees)
typechecker /path/to/project

# Only check files not yet pushed to the remote branch — fastest for pre-push
typechecker --scope push /path/to/project

# Only check files currently staged for commit
typechecker --scope staged

# Check files changed since a base ref
typechecker --scope diff=main

# Bypass the cache and run fresh
typechecker --no-cache /path/to/project

# Auto-fix lint issues
typechecker --fix /path/to/project

# Machine-readable NDJSON output
typechecker --json /path/to/project

# Install a pre-push git hook
typechecker --install-hook /path/to/project

# Remove the pre-push hook
typechecker --uninstall-hook /path/to/project
```

### Output

On a clean run:

```
  ✓  secrets       pattern scan     0.06s  clean  (166 files)
  ✓  eslint        eslint           1.24s
  ✓  tsc           tsc --noEmit     2.87s

  ✓ all checks passed
```

On a run with findings:

```
  ✗  secrets       pattern scan     0.08s  2 findings
    src/lib/api.ts:14   AWS Access Key ID
    config/db.ts:3      PostgreSQL URI w/ credentials
  ✓  eslint        eslint           1.24s  3 warnings
  ✓  tsc           tsc --noEmit     2.87s

  ✗ 2 errors  3 warnings
```

On a cached second run (no code changes):

```
  ✓  secrets       pattern scan     0.06s  clean  (166 files)
  ✓  eslint        eslint           1.24s (cached)
  ✓  tsc           tsc --noEmit     2.87s (cached)

  ✓ all checks passed
real  0m0.18s
```

---

## Secrets scanning

`typechecker` scans every tracked file (`git ls-files`) for 41+ secret patterns. When using `--scope push` or `--scope staged`, only the changed files are scanned.

**What is detected:**

| Category | Examples |
|---|---|
| Cloud — AWS | Access Key IDs (`AKIA*`), Secret Access Keys |
| Cloud — GCP | Google API Keys (`AIza*`), OAuth Client IDs |
| Version control | GitHub (`ghp_`, `gho_`, `ghs_`, `github_pat_`), GitLab (`glpat-`) |
| Payment | Stripe (`sk_live_`, `rk_live_`), Square |
| Communication | Slack tokens/webhooks, Discord webhooks, SendGrid, Mailgun, Twilio |
| AI APIs | Anthropic (`sk-ant-api*`), OpenAI (`sk-*`, `sk-proj-*`), Hugging Face (`hf_`) |
| Package registries | NPM tokens (`npm_*`) |
| Private keys | RSA, DSA, EC, OpenSSH, PGP PEM headers |
| Tokens | JWTs (`eyJ*.eyJ*`) |
| Database URIs | MongoDB, PostgreSQL, MySQL, Redis with embedded credentials |
| URLs | HTTP Basic Auth (`https://user:pass@host`) |
| Hardcoded assignments | `password =`, `api_key =`, `secret_key =`, `private_key =` |

**What is never revealed:** the matched value is never printed. Output is always `file:line  Secret Kind` only.

### Suppressing false positives

Add a suppression marker on the same line to skip it:

```typescript
// Accepted by typechecker and gitleaks
const EXAMPLE = "ghp_ExampleValueForDocumentation"; // typechecker-ignore-secrets
const EXAMPLE = "ghp_ExampleValueForDocumentation"; // gitleaks:allow
```

Tier-2 patterns (hardcoded assignments) are also automatically suppressed on lines that reference `process.env.`, `os.environ`, `${}`, `getenv(`, and similar environment variable patterns — since those lines reference secrets rather than embed them.

---

## Git hook integration

```bash
typechecker --install-hook /path/to/project
```

This writes a pre-push hook to the repository's shared `.git/hooks/pre-push` (resolved via `--git-common-dir`). Because it uses the shared hooks directory, the hook fires correctly for **every linked worktree** sharing that repository — not just the main checkout.

The installed hook runs:

```sh
#!/bin/sh
# typechecker-hook
typechecker --scope push "$(git rev-parse --show-toplevel)"
```

To remove it:

```bash
typechecker --uninstall-hook /path/to/project
```

---

## How the cache works

Results are cached in `~/.cache/typechecker/<repo-id>/<tool>/`.

The cache key is:

```
blake3(git_tree_hash + tool_version + config_file_hashes)
```

- `git_tree_hash` — the commit hash of `HEAD` (or the staged index tree hash for `--scope staged`). Changes the moment any file in the repo is modified and committed.
- `tool_version` — invalidated automatically when you upgrade ESLint, tsc, etc.
- `config_file_hashes` — invalidated when `tsconfig.json` or `eslint.config.*` changes.

A cache hit replays the stored output without spawning any subprocess. Use `--no-cache` to force a fresh run.

---

## Supported project types

Detection is automatic based on what files exist in the target directory:

| Marker file | Tools used |
|---|---|
| `package.json` | ESLint (`npm run lint`), tsc (`npm run typecheck` or direct `tsc --noEmit`) |
| `Cargo.toml` | `cargo check` |
| `pyproject.toml` / `setup.py` | `ruff check .` and/or `mypy .` (whichever is installed) |

For TypeScript/JavaScript projects, `typechecker` reads your `package.json` scripts and only runs `lint` or `typecheck` if those scripts exist. If there is no `typecheck` script but `tsc` is available in `node_modules/.bin`, it falls back to `tsc --noEmit` directly.

---

## NDJSON output

With `--json`, each tool emits newline-delimited JSON to stdout suitable for parsing by scripts or AI agents:

```jsonc
{"type":"start","tool":"secrets"}
{"type":"secret_finding","file":"src/config.ts","line":14,"kind":"AWS Access Key ID"}
{"type":"result","tool":"secrets","findings":1,"files_scanned":166,"elapsed_ms":62}
{"type":"start","tool":"eslint"}
{"type":"result","tool":"eslint","exit_code":0,"errors":0,"warnings":3,"elapsed_ms":1240,"cached":false}
{"type":"start","tool":"tsc"}
{"type":"result","tool":"tsc","exit_code":0,"errors":0,"warnings":0,"elapsed_ms":2870,"cached":false}
{"type":"summary","exit_code":1,"errors":1,"warnings":3}
```

---

## License

MIT — free to use, modify, and distribute. See [LICENSE](LICENSE).
