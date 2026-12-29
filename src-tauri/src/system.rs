use crate::config::AppConfig;
use crate::AppState;
use serde::{Deserialize, Serialize};
use std::path::Path;
use tauri::State;

#[derive(Debug, Serialize, Deserialize)]
pub struct SystemInfo {
    pub os: String,
    pub kernel: String,
    pub hostname: String,
    pub default_shell: String,
    pub user: String,
}

pub fn resolve_local_hostname() -> String {
    resolve_local_hostname_from(
        Path::new("/proc/sys/kernel/hostname"),
        Path::new("/etc/hostname"),
    )
}

fn resolve_local_hostname_from(proc_hostname_path: &Path, etc_hostname_path: &Path) -> String {
    for candidate in [proc_hostname_path, etc_hostname_path] {
        if let Ok(content) = std::fs::read_to_string(candidate) {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    "localhost".to_string()
}

#[tauri::command]
pub fn get_system_info() -> SystemInfo {
    let os = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|c| {
            for line in c.lines() {
                if line.starts_with("PRETTY_NAME=") {
                    return Some(
                        line.trim_start_matches("PRETTY_NAME=")
                            .trim_matches('"')
                            .to_string(),
                    );
                }
            }
            None
        })
        .unwrap_or_else(|| "Linux".to_string());

    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "Unknown Kernel".to_string());

    let hostname = resolve_local_hostname();

    let default_shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
    let user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());

    SystemInfo {
        os,
        kernel,
        hostname,
        default_shell,
        user,
    }
}

#[tauri::command]
pub async fn pick_wallpaper_file(state: State<'_, AppState>) -> Result<Option<String>, String> {
    let locale = crate::messages::current_locale(&state.config_manager);
    tokio::task::spawn_blocking(move || {
        let initial_dir = dirs::picture_dir()
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("/")));
        let initial_filename = format!("{}/", initial_dir.to_string_lossy().trim_end_matches('/'));

        let zenity_bin = if Path::new("/usr/bin/zenity").is_file() {
            "/usr/bin/zenity"
        } else {
            "zenity"
        };
        let zenity_title = crate::messages::pick(
            locale,
            "--title=Select wallpaper image",
            "--title=壁紙画像を選択",
        );
        let zenity_image_filter = crate::messages::pick(
            locale,
            "--file-filter=Image files (*.png, *.jpg, *.jpeg, *.webp, *.svg, *.bmp) | *.png *.jpg *.jpeg *.webp *.gif *.svg *.bmp *.PNG *.JPG *.JPEG *.WEBP *.SVG *.BMP",
            "--file-filter=画像ファイル (*.png, *.jpg, *.jpeg, *.webp, *.svg, *.bmp) | *.png *.jpg *.jpeg *.webp *.gif *.svg *.bmp *.PNG *.JPG *.JPEG *.WEBP *.SVG *.BMP",
        );
        let zenity_all_filter = crate::messages::pick(
            locale,
            "--file-filter=All files (*) | *",
            "--file-filter=すべてのファイル (*) | *",
        );
        if let Ok(output) = std::process::Command::new(zenity_bin)
            .args([
                "--file-selection",
                zenity_title,
                &format!("--filename={}", initial_filename),
                zenity_image_filter,
                zenity_all_filter,
            ])
            .output()
        {
            if output.status.success() {
                let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !path.is_empty() {
                    crate::config::validate_wallpaper_file_path_for_locale(&path, locale)?;
                    return Ok(Some(path));
                }
            }
            return Ok(None);
        }

        let kdialog_bin = if Path::new("/usr/bin/kdialog").is_file() {
            "/usr/bin/kdialog"
        } else {
            "kdialog"
        };
        let kdialog_filter = crate::messages::pick(
            locale,
            "*.png *.jpg *.jpeg *.webp *.gif *.svg *.bmp *.PNG *.JPG *.JPEG *.WEBP|Image files (*.png *.jpg *.jpeg *.webp)\n*|All files (*)",
            "*.png *.jpg *.jpeg *.webp *.gif *.svg *.bmp *.PNG *.JPG *.JPEG *.WEBP|画像ファイル (*.png *.jpg *.jpeg *.webp)\n*|すべてのファイル (*)",
        );
        if let Ok(output) = std::process::Command::new(kdialog_bin)
            .args(["--getopenfilename", &initial_filename, kdialog_filter])
            .output()
        {
            if output.status.success() {
                let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !path.is_empty() {
                    crate::config::validate_wallpaper_file_path_for_locale(&path, locale)?;
                    return Ok(Some(path));
                }
            }
            return Ok(None);
        }

        Err(crate::messages::pick(
            locale,
            "Failed to open file picker dialog. Please enter the path manually.",
            "ファイル選択ダイアログを開けませんでした。パスを手動で入力してください。",
        )
        .to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn validate_wallpaper_path(state: State<'_, AppState>, path: String) -> Result<(), String> {
    let locale = crate::messages::current_locale(&state.config_manager);
    crate::config::validate_wallpaper_file_path_for_locale(&path, locale)
}

#[tauri::command]
pub fn save_wallpaper_file(
    state: State<'_, AppState>,
    file_name: String,
    file_data: Vec<u8>,
) -> Result<String, String> {
    let locale = crate::messages::current_locale(&state.config_manager);
    state
        .config_manager
        .save_wallpaper_data_for_locale(&file_name, &file_data, locale)
}

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> AppConfig {
    state.config_manager.load()
}

#[tauri::command]
pub fn save_config(state: State<'_, AppState>, config: AppConfig) -> Result<(), String> {
    state.config_manager.save(&config)?;
    let normalized = config.history.normalized();
    state
        .history_store
        .set_retention_policy((&normalized).into());
    let _ = state.history_store.prune_expired_and_oversized();
    Ok(())
}

#[tauri::command]
pub fn log_kitty_debug(msg: String) {
    use std::io::Write;
    const MAX_LOG_SIZE: u64 = 10 * 1024 * 1024; // 10MB
    const MAX_MSG_LEN: usize = 4096;

    let log_path = "/tmp/waddle_kitty_debug.log";
    if let Ok(metadata) = std::fs::symlink_metadata(log_path) {
        if metadata.file_type().is_symlink() || metadata.len() > MAX_LOG_SIZE {
            let _ = std::fs::remove_file(log_path);
        }
    }

    let end_idx = if msg.len() > MAX_MSG_LEN {
        match msg
            .char_indices()
            .take_while(|(idx, _)| *idx <= MAX_MSG_LEN)
            .last()
        {
            Some((idx, ch)) => {
                let next = idx + ch.len_utf8();
                if next <= MAX_MSG_LEN {
                    next
                } else {
                    idx
                }
            }
            None => 0,
        }
    } else {
        msg.len()
    };
    let trimmed = &msg[..end_idx];

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(log_path)
        {
            let _ = writeln!(f, "{}", trimmed);
        }
    }
    #[cfg(not(unix))]
    {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
        {
            let _ = writeln!(f, "{}", trimmed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn test_resolve_local_hostname_prefers_proc_and_falls_back() {
        let dir = std::env::temp_dir().join(format!("waddle_sys_test_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let proc_path = dir.join("proc_hostname");
        let etc_path = dir.join("etc_hostname");

        // Missing both -> localhost
        assert_eq!(
            resolve_local_hostname_from(&proc_path, &etc_path),
            "localhost"
        );

        // Empty proc + populated etc -> etc
        std::fs::write(&proc_path, "   \n").unwrap();
        std::fs::write(&etc_path, "etc-host\n").unwrap();
        assert_eq!(
            resolve_local_hostname_from(&proc_path, &etc_path),
            "etc-host"
        );

        // Populated proc overrides etc (runtime hostname priority)
        std::fs::write(&proc_path, "runtime-host\n").unwrap();
        assert_eq!(
            resolve_local_hostname_from(&proc_path, &etc_path),
            "runtime-host"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
