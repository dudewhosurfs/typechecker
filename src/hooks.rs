use anyhow::{Context, Result};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const MARKER: &str = "# typechecker-hook";
const HOOK_SCRIPT: &str = r#"#!/bin/sh
# typechecker-hook
typechecker --scope push "$(git rev-parse --show-toplevel)"
"#;

pub fn install(common_dir: &Path) -> Result<()> {
    let hooks_dir = common_dir.join("hooks");
    fs::create_dir_all(&hooks_dir).context("failed to create hooks directory")?;

    let hook_path = hooks_dir.join("pre-push");

    if hook_path.exists() {
        let existing = fs::read_to_string(&hook_path).unwrap_or_default();
        if existing.contains(MARKER) {
            eprintln!("typechecker pre-push hook already installed");
            return Ok(());
        }
        eprintln!(
            "warning: existing pre-push hook found at {}",
            hook_path.display()
        );
        eprintln!("  backing up to pre-push.bak and prepending typechecker hook");
        fs::copy(&hook_path, hooks_dir.join("pre-push.bak"))
            .context("failed to backup existing hook")?;

        let new_content = format!("{}\n{}", HOOK_SCRIPT.trim_end(), existing);
        fs::write(&hook_path, new_content).context("failed to write hook")?;
    } else {
        fs::write(&hook_path, HOOK_SCRIPT).context("failed to write hook")?;
    }

    let mut perms = fs::metadata(&hook_path)?.permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&hook_path, perms).context("failed to chmod hook")?;

    eprintln!(
        "  ✓ installed pre-push hook at {}",
        hook_path.display()
    );
    eprintln!("    runs: typechecker --scope push <worktree-root>");
    Ok(())
}

pub fn uninstall(common_dir: &Path) -> Result<()> {
    let hook_path = common_dir.join("hooks").join("pre-push");

    if !hook_path.exists() {
        eprintln!("no pre-push hook found");
        return Ok(());
    }

    let content = fs::read_to_string(&hook_path).unwrap_or_default();
    if !content.contains(MARKER) {
        eprintln!("pre-push hook exists but was not installed by typechecker — leaving it alone");
        return Ok(());
    }

    let lines: Vec<&str> = content
        .lines()
        .filter(|l| !l.contains(MARKER) && !l.contains("typechecker --scope"))
        .collect();

    let new_content = lines.join("\n");
    if new_content.trim().is_empty() || new_content.trim() == "#!/bin/sh" {
        fs::remove_file(&hook_path).context("failed to remove hook")?;
        eprintln!("  ✓ removed pre-push hook");
    } else {
        fs::write(&hook_path, new_content).context("failed to update hook")?;
        eprintln!("  ✓ removed typechecker from pre-push hook (other hooks preserved)");
    }
    Ok(())
}
