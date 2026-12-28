use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run_git(repo_root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo_root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn emit_rerun_if_exists(repo_root: &Path, git_path_arg: &str) {
    if let Some(rel_or_abs) = run_git(repo_root, &["rev-parse", "--git-path", git_path_arg]) {
        let p = Path::new(&rel_or_abs);
        let full = if p.is_absolute() {
            p.to_path_buf()
        } else {
            repo_root.join(p)
        };
        if full.exists() {
            println!("cargo:rerun-if-changed={}", full.display());
        }
    }
}

fn main() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").map(PathBuf::from).ok();
    let repo_root = manifest_dir
        .as_deref()
        .and_then(|dir| dir.parent())
        .map(Path::to_path_buf);

    let (commit, commit_date, dirty) = match repo_root.as_deref() {
        Some(root) => {
            emit_rerun_if_exists(root, "HEAD");
            emit_rerun_if_exists(root, "index");
            if let Some(sym_ref) = run_git(root, &["symbolic-ref", "-q", "HEAD"]) {
                emit_rerun_if_exists(root, &sym_ref);
            }

            let commit = run_git(root, &["rev-parse", "--short=7", "HEAD"])
                .unwrap_or_else(|| "unknown".to_string());
            let commit_date = run_git(root, &["log", "-1", "--format=%cs"])
                .unwrap_or_else(|| "unknown".to_string());
            let dirty = Command::new("git")
                .args(["status", "--porcelain", "--untracked-files=no"])
                .current_dir(root)
                .output()
                .ok()
                .filter(|out| out.status.success())
                .and_then(|out| String::from_utf8(out.stdout).ok())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);

            (commit, commit_date, dirty)
        }
        None => ("unknown".to_string(), "unknown".to_string(), false),
    };

    println!("cargo:rustc-env=WADDLE_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=WADDLE_BUILD_COMMIT_DATE={commit_date}");
    println!("cargo:rustc-env=WADDLE_BUILD_DIRTY={dirty}");

    tauri_build::build()
}
