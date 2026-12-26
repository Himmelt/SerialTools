//! 更新源与项目参数（由应用注入，库本身不硬编码任何项目常量）。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 在线更新源：GitHub（默认）或 AtomGit（国内可选）。不做自动切换 / 自动回退。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateSource {
    #[default]
    GitHub,
    AtomGit,
}

impl UpdateSource {
    pub const ALL: [UpdateSource; 2] = [Self::GitHub, Self::AtomGit];

    pub fn id(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::AtomGit => "atomgit",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::AtomGit => "AtomGit",
        }
    }

    pub fn route_label(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub · 官方线路",
            Self::AtomGit => "AtomGit · 国内线路",
        }
    }

    /// 从配置字符串解析；未知值回退默认 GitHub。
    pub fn from_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "atomgit" => Self::AtomGit,
            _ => Self::GitHub,
        }
    }
}

/// 应用的更新参数。所有项目相关的常量都从这里注入。
#[derive(Clone, Debug)]
pub struct UpdateSpec {
    /// 应用名（用于缓存文件名，如 `SerialTools`）。
    pub app_name: String,
    /// 当前版本（如 `0.1.0`）。
    pub current_version: String,
    /// 外壳附件后缀（`SerialTools-<ver>-win-x64-<suffix>.exe`）。
    pub asset_suffix: String,
    /// GitHub `owner/repo`。
    pub github_repo: String,
    /// AtomGit `owner/repo`。
    pub atomgit_repo: String,
    /// 更新缓存目录（绝对路径）。
    pub cache_dir: PathBuf,
}

impl UpdateSpec {
    pub fn with_version(&self, version: &str) -> Self {
        let mut next = self.clone();
        next.current_version = version.trim().trim_start_matches(['v', 'V']).to_string();
        next
    }

    pub fn repo_slug(&self, source: UpdateSource) -> &str {
        match source {
            UpdateSource::GitHub => &self.github_repo,
            UpdateSource::AtomGit => &self.atomgit_repo,
        }
    }

    pub fn repo_url(&self, source: UpdateSource) -> String {
        let slug = self.repo_slug(source);
        match source {
            UpdateSource::GitHub => format!("https://github.com/{slug}"),
            UpdateSource::AtomGit => format!("https://atomgit.com/{slug}"),
        }
    }

    pub fn releases_url(&self, source: UpdateSource) -> String {
        format!("{}/releases", self.repo_url(source))
    }

    pub fn latest_api_url(&self, source: UpdateSource) -> String {
        let slug = self.repo_slug(source);
        match source {
            UpdateSource::GitHub => {
                format!("https://api.github.com/repos/{slug}/releases/latest")
            }
            UpdateSource::AtomGit => format!(
                "https://api.atomgit.com/api/v5/repos/{slug}/releases/latest?type=latest"
            ),
        }
    }

    pub fn releases_api_url(&self, source: UpdateSource) -> String {
        let slug = self.repo_slug(source);
        match source {
            UpdateSource::GitHub => {
                format!("https://api.github.com/repos/{slug}/releases?per_page=100")
            }
            UpdateSource::AtomGit => {
                format!("https://api.atomgit.com/api/v5/repos/{slug}/releases?per_page=100")
            }
        }
    }

    /// 附件名匹配后缀：`-<asset_suffix>.exe`。
    pub fn asset_suffix_tail(&self) -> String {
        format!("-{}.exe", self.asset_suffix)
    }

    /// 缓存文件名：`<app>-<version>-win-x64-<suffix>.exe`。
    pub fn cache_file_name(&self, version: &str) -> String {
        format!(
            "{}-{}-win-x64-{}.exe",
            safe_component(&self.app_name),
            safe_component(version),
            safe_component(&self.asset_suffix)
        )
    }

    pub fn cache_meta_path(exe: &Path) -> PathBuf {
        let mut name = exe.as_os_str().to_os_string();
        name.push(".json");
        PathBuf::from(name)
    }
}

fn safe_component(input: &str) -> String {
    input
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn test_spec() -> UpdateSpec {
    UpdateSpec {
        app_name: "DemoApp".into(),
        current_version: "0.1.0".into(),
        asset_suffix: "shell".into(),
        github_repo: "owner/demo".into(),
        atomgit_repo: "owner/demo".into(),
        cache_dir: std::env::temp_dir().join("serialtools-update-kit-tests"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_defaults_to_github_and_has_no_auto() {
        assert_eq!(UpdateSource::default(), UpdateSource::GitHub);
        assert_eq!(UpdateSource::ALL.len(), 2);
        assert_eq!(UpdateSource::from_id("atomgit"), UpdateSource::AtomGit);
        assert_eq!(UpdateSource::from_id("github"), UpdateSource::GitHub);
        assert_eq!(UpdateSource::from_id("auto"), UpdateSource::GitHub);
        assert_eq!(UpdateSource::from_id("unknown"), UpdateSource::GitHub);
        let json = serde_json::to_string(&UpdateSource::AtomGit).unwrap();
        assert_eq!(json, "\"atomgit\"");
        let parsed: UpdateSource = serde_json::from_str("\"github\"").unwrap();
        assert_eq!(parsed, UpdateSource::GitHub);
    }

    #[test]
    fn spec_builds_urls_and_cache_names() {
        let spec = test_spec();
        assert_eq!(spec.repo_url(UpdateSource::GitHub), "https://github.com/owner/demo");
        assert_eq!(spec.repo_url(UpdateSource::AtomGit), "https://atomgit.com/owner/demo");
        assert_eq!(
            spec.latest_api_url(UpdateSource::GitHub),
            "https://api.github.com/repos/owner/demo/releases/latest"
        );
        assert!(spec
            .latest_api_url(UpdateSource::AtomGit)
            .contains("/api/v5/repos/owner/demo/releases/latest"));
        assert_eq!(
            spec.cache_file_name("0.2.0"),
            "DemoApp-0.2.0-win-x64-shell.exe"
        );
        assert_eq!(spec.asset_suffix_tail(), "-shell.exe");
    }
}
