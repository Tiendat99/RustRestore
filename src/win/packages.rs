use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::path::read_text_no_bom;
use super::process::{hidden_cmd, run_cmd_capture_timeout};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WingetPackage {
    pub id: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PackageSource {
    Winget,
    Scoop,
    Chocolatey,
}

impl PackageSource {
    pub fn label(self) -> &'static str {
        match self {
            PackageSource::Winget => "Winget",
            PackageSource::Scoop => "Scoop",
            PackageSource::Chocolatey => "Choco",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppPackage {
    pub source: PackageSource,
    pub id: String,
    pub version: Option<String>,
    pub extra: Option<String>,
}

impl AppPackage {
    pub fn key(&self) -> String {
        format!("{}:{}", self.source.label(), self.id)
    }

    pub fn display_label(&self) -> String {
        match &self.extra {
            Some(ex) if !ex.is_empty() => format!("[{}] {} ({})", self.source.label(), self.id, ex),
            _ => format!("[{}] {}", self.source.label(), self.id),
        }
    }
}

/// Check if `winget` CLI is available.
pub fn has_winget() -> bool {
    let mut cmd = hidden_cmd("winget");
    cmd.arg("--version");
    run_cmd_capture_timeout(cmd, Duration::from_secs(6), None)
        .map(|(ok, _, _, _)| ok)
        .unwrap_or(false)
}

/// Check if `scoop` CLI is available.
pub fn has_scoop() -> bool {
    let mut cmd = hidden_cmd("cmd");
    cmd.args(["/c", "scoop", "--version"]);
    run_cmd_capture_timeout(cmd, Duration::from_secs(6), None)
        .map(|(ok, _, _, _)| ok)
        .unwrap_or(false)
}

/// Check if `choco` (Chocolatey) CLI is available.
pub fn has_choco() -> bool {
    let mut cmd = hidden_cmd("cmd");
    cmd.args(["/c", "choco", "--version"]);
    run_cmd_capture_timeout(cmd, Duration::from_secs(6), None)
        .map(|(ok, _, _, _)| ok)
        .unwrap_or(false)
}

/// Parse packages from `winget export` JSON output (handles UTF-8 BOM).
pub fn parse_winget_packages(json_path: &Path) -> Vec<WingetPackage> {
    let Ok(content) = read_text_no_bom(json_path) else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<Value>(&content) else {
        return Vec::new();
    };

    let mut seen = HashSet::new();
    let mut result = Vec::new();

    if let Some(sources) = root.get("Sources").and_then(|s| s.as_array()) {
        for source in sources {
            if let Some(pkgs) = source.get("Packages").and_then(|p| p.as_array()) {
                for pkg in pkgs {
                    if let Some(id) = pkg.get("PackageIdentifier").and_then(|v| v.as_str()) {
                        if seen.insert(id.to_string()) {
                            let version = pkg
                                .get("Version")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string());
                            result.push(WingetPackage {
                                id: id.to_string(),
                                version,
                            });
                        }
                    }
                }
            }
        }
    }

    result.sort_by_key(|a| a.id.to_ascii_lowercase());
    result
}

/// Parse packages from `scoop export` JSON output (`ScoopApps.json`).
pub fn parse_scoop_packages(json_path: &Path) -> Vec<AppPackage> {
    let Ok(content) = read_text_no_bom(json_path) else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<Value>(&content) else {
        return Vec::new();
    };
    let Some(apps) = root.get("apps").and_then(|v| v.as_array()) else {
        return Vec::new();
    };

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for app in apps {
        let Some(name) = app.get("Name").and_then(|v| v.as_str()) else {
            continue;
        };
        if name.trim().is_empty() || !seen.insert(name.to_ascii_lowercase()) {
            continue;
        }
        let version = app
            .get("Version")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let bucket = app
            .get("Source")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        out.push(AppPackage {
            source: PackageSource::Scoop,
            id: name.to_string(),
            version,
            extra: bucket,
        });
    }
    out.sort_by_key(|a| a.id.to_ascii_lowercase());
    out
}

/// Parse Chocolatey packages from `ChocoApps.json` (array of `{id, version}`).
pub fn parse_choco_packages(json_path: &Path) -> Vec<AppPackage> {
    let Ok(content) = read_text_no_bom(json_path) else {
        return Vec::new();
    };
    let Ok(items) = serde_json::from_str::<Vec<WingetPackage>>(&content) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for pkg in items {
        if pkg.id.trim().is_empty() || !seen.insert(pkg.id.to_ascii_lowercase()) {
            continue;
        }
        out.push(AppPackage {
            source: PackageSource::Chocolatey,
            id: pkg.id,
            version: pkg.version,
            extra: None,
        });
    }
    out.sort_by_key(|a| a.id.to_ascii_lowercase());
    out
}
