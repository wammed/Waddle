use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BuildInfo {
    pub version: String,
    pub commit: String,
    pub commit_date: String,
    pub dirty: bool,
}

impl BuildInfo {
    /// Formats the single-line startup log string written to stderr.
    pub fn format_log_line(&self) -> String {
        if self.commit.is_empty() || self.commit == "unknown" {
            return format!("waddle build: v{}+unknown", self.version);
        }
        let state = if self.dirty { "dirty" } else { "clean" };
        format!(
            "waddle build: v{}+{} ({}, {})",
            self.version, self.commit, self.commit_date, state
        )
    }
}

pub fn current_build_info() -> BuildInfo {
    let commit = option_env!("WADDLE_BUILD_COMMIT")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
        .to_string();
    let commit_date = option_env!("WADDLE_BUILD_COMMIT_DATE")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown")
        .to_string();
    let dirty = option_env!("WADDLE_BUILD_DIRTY")
        .map(|s| s.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    BuildInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        commit,
        commit_date,
        dirty,
    }
}

#[tauri::command]
pub fn get_build_info() -> BuildInfo {
    current_build_info()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_log_line_clean_dirty_and_unknown() {
        let clean = BuildInfo {
            version: "0.1.0".to_string(),
            commit: "fb1d756".to_string(),
            commit_date: "2026-12-28".to_string(),
            dirty: false,
        };
        assert_eq!(
            clean.format_log_line(),
            "waddle build: v0.1.0+fb1d756 (2026-12-28, clean)"
        );

        let dirty = BuildInfo {
            dirty: true,
            ..clean.clone()
        };
        assert_eq!(
            dirty.format_log_line(),
            "waddle build: v0.1.0+fb1d756 (2026-12-28, dirty)"
        );

        let unknown = BuildInfo {
            version: "0.1.0".to_string(),
            commit: "unknown".to_string(),
            commit_date: "unknown".to_string(),
            dirty: false,
        };
        assert_eq!(unknown.format_log_line(), "waddle build: v0.1.0+unknown");
    }

    #[test]
    fn test_get_build_info_returns_cargo_pkg_version() {
        let info = get_build_info();
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
        assert!(!info.commit.is_empty());
        assert!(!info.commit_date.is_empty());
    }
}
