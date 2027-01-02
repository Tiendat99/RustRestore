//! Pre-format readiness checklist evaluator and plain-text report formatter.

use std::fmt::Write as _;

#[derive(Clone, Debug, Default)]
pub struct ReadinessInput {
    pub backup_root: String,
    pub same_drive_as_os: bool,
    pub cloud_synced: bool,
    pub encrypted_enabled: bool,
    pub has_snapshot: bool,
    pub latest_snapshot_name: Option<String>,
    pub latest_snapshot_encrypted: bool,
    pub latest_snapshot_incomplete: bool,
    pub wifi_selected: bool,
    pub chromium_selected: bool,
    pub ssh_selected: bool,
    pub package_list_selected: bool,
    pub winget_count: usize,
    pub scoop_count: usize,
    pub choco_count: usize,
    pub is_admin: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckLevel {
    Pass,
    Warn,
    Fail,
    Info,
}

impl CheckLevel {
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warn => "WARN",
            Self::Fail => "FAIL",
            Self::Info => "INFO",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadinessCheck {
    pub level: CheckLevel,
    pub title: String,
    pub detail: String,
}

pub fn evaluate_readiness(input: &ReadinessInput) -> Vec<ReadinessCheck> {
    let mut checks = Vec::with_capacity(7);

    // 1. Destination drive check
    let dest_label = input.backup_root.trim();
    if dest_label.is_empty() {
        checks.push(ReadinessCheck {
            level: CheckLevel::Fail,
            title: "Destination drive".to_string(),
            detail: "No backup destination is configured. Choose an external drive or separate partition before formatting Windows.".to_string(),
        });
    } else if input.same_drive_as_os {
        checks.push(ReadinessCheck {
            level: CheckLevel::Fail,
            title: "Destination drive".to_string(),
            detail: format!(
                "Backup root '{dest_label}' is on the OS drive. Formatting or wiping Windows will destroy this backup — choose an external drive or separate partition."
            ),
        });
    } else {
        checks.push(ReadinessCheck {
            level: CheckLevel::Pass,
            title: "Destination drive".to_string(),
            detail: format!("Backup root '{dest_label}' is not on the OS drive."),
        });
    }

    // 2. Cloud-sync exposure check
    if input.cloud_synced && !input.encrypted_enabled && !input.latest_snapshot_encrypted {
        checks.push(ReadinessCheck {
            level: CheckLevel::Warn,
            title: "Cloud-sync exposure".to_string(),
            detail: format!(
                "Backup root '{dest_label}' appears to be inside a cloud-synced folder without encryption. Sensitive files may be uploaded in plaintext — enable password encryption or use a local off-OS drive."
            ),
        });
    } else if input.cloud_synced {
        checks.push(ReadinessCheck {
            level: CheckLevel::Info,
            title: "Cloud-sync exposure".to_string(),
            detail: format!(
                "Backup root '{dest_label}' is inside a cloud-synced folder, but encryption is active. Confirm large archive uploads finish before formatting."
            ),
        });
    } else {
        checks.push(ReadinessCheck {
            level: CheckLevel::Pass,
            title: "Cloud-sync exposure".to_string(),
            detail: "Backup root does not appear to be inside a cloud-synced folder.".to_string(),
        });
    }

    // 3. Verified snapshot present
    if !input.has_snapshot {
        checks.push(ReadinessCheck {
            level: CheckLevel::Fail,
            title: "Backup snapshot".to_string(),
            detail: "No backup snapshot was found at the current destination. Run a full backup and verify it before formatting Windows."
                .to_string(),
        });
    } else {
        let snap_name = input
            .latest_snapshot_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("latest snapshot");
        let enc_label = if input.latest_snapshot_encrypted {
            "encrypted"
        } else {
            "unencrypted"
        };
        if input.latest_snapshot_incomplete {
            checks.push(ReadinessCheck {
                level: CheckLevel::Warn,
                title: "Backup snapshot".to_string(),
                detail: format!(
                    "Latest snapshot '{snap_name}' ({enc_label}) is marked incomplete. Re-run the backup and verify integrity before formatting."
                ),
            });
        } else {
            checks.push(ReadinessCheck {
                level: CheckLevel::Pass,
                title: "Backup snapshot".to_string(),
                detail: format!(
                    "Latest snapshot '{snap_name}' ({enc_label}) is present. Run Verify if you have not checked it recently."
                ),
            });
        }
    }

    // 4. WiFi plaintext key risk
    if input.wifi_selected && !input.encrypted_enabled {
        checks.push(ReadinessCheck {
            level: CheckLevel::Warn,
            title: "WiFi profiles".to_string(),
            detail: "WiFi profiles are selected without encryption. Saved WiFi passwords will be exported in plaintext XML — enable backup encryption before storing on shared or removable media."
                .to_string(),
        });
    } else if input.wifi_selected {
        checks.push(ReadinessCheck {
            level: CheckLevel::Pass,
            title: "WiFi profiles".to_string(),
            detail: "WiFi profiles are selected with backup encryption enabled.".to_string(),
        });
    } else {
        checks.push(ReadinessCheck {
            level: CheckLevel::Info,
            title: "WiFi profiles".to_string(),
            detail: "WiFi profiles are not selected in the current backup.".to_string(),
        });
    }

    // 5. Browser DPAPI passwords & cookies
    if input.chromium_selected {
        checks.push(ReadinessCheck {
            level: CheckLevel::Warn,
            title: "Browser passwords & cookies".to_string(),
            detail: "Chromium browser profile(s) are selected. Windows DPAPI ties saved passwords and cookies to the current OS install — they will NOT decrypt after formatting. Export passwords to CSV or enable encrypted browser Sync first."
                .to_string(),
        });
    } else {
        checks.push(ReadinessCheck {
            level: CheckLevel::Info,
            title: "Browser passwords & cookies".to_string(),
            detail: "No Chromium browser profile is selected. If you use any browser, verify passwords are synced or exported before formatting."
                .to_string(),
        });
    }

    // 6. Package manager reinstall list
    let total_pkgs = input.winget_count + input.scoop_count + input.choco_count;
    let admin_note = if input.is_admin {
        "Current session is running as Administrator."
    } else {
        "Current session is NOT elevated — Chocolatey reinstalls will require Administrator."
    };
    if total_pkgs > 0 || input.package_list_selected {
        checks.push(ReadinessCheck {
            level: CheckLevel::Pass,
            title: "Package manager reinstall list".to_string(),
            detail: format!(
                "Package list ready (winget: {}, scoop: {}, choco: {}). Note: add custom Scoop buckets before restoring Scoop apps; Chocolatey requires Admin. {}",
                input.winget_count, input.scoop_count, input.choco_count, admin_note
            ),
        });
    } else {
        checks.push(ReadinessCheck {
            level: CheckLevel::Warn,
            title: "Package manager reinstall list".to_string(),
            detail: format!(
                "No package list is selected and no packages were found in the latest snapshot. Enable 'Installed Apps list' to export winget/scoop/choco lists. Note: add custom Scoop buckets before restoring Scoop apps; Chocolatey requires Admin. {admin_note}"
            ),
        });
    }

    // 7. Manual pre-format checklist
    let ssh_note = if input.ssh_selected {
        "SSH/GPG keys (SSH is selected in your backup — also verify any GPG keys and keep the backup encrypted)"
    } else {
        "SSH/GPG keys (SSH is not currently selected in your backup)"
    };
    checks.push(ReadinessCheck {
        level: CheckLevel::Info,
        title: "Manual pre-format checklist".to_string(),
        detail: format!(
            "Verify outside this PC before formatting:\n  - BitLocker recovery key (saved to Microsoft account or offline)\n  - 2FA / Authenticator backup codes\n  - {ssh_note}\n  - Windows/Office license key or linked account"
        ),
    });

    checks
}

pub fn format_readiness_report(input: &ReadinessInput) -> String {
    let checks = evaluate_readiness(input);
    let mut pass_count = 0usize;
    let mut warn_count = 0usize;
    let mut fail_count = 0usize;
    let mut info_count = 0usize;

    let mut out = String::new();
    out.push_str("Pre-Format Readiness Checklist\n");
    out.push_str("==============================\n");
    if !input.backup_root.trim().is_empty() {
        let _ = writeln!(out, "Destination: {}", input.backup_root.trim());
    }
    out.push('\n');

    for check in &checks {
        match check.level {
            CheckLevel::Pass => pass_count += 1,
            CheckLevel::Warn => warn_count += 1,
            CheckLevel::Fail => fail_count += 1,
            CheckLevel::Info => info_count += 1,
        }
        let _ = writeln!(out, "[{}] {}", check.level.tag(), check.title);
        for line in check.detail.lines() {
            let _ = writeln!(out, "  {line}");
        }
        out.push('\n');
    }

    let _ = writeln!(
        out,
        "Summary: {pass_count} pass, {warn_count} warn, {fail_count} fail, {info_count} info"
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risky_config_flags_failures_and_warnings() {
        let input = ReadinessInput {
            backup_root: r"C:\Users\alice\OneDrive\Backups".to_string(),
            same_drive_as_os: true,
            cloud_synced: true,
            encrypted_enabled: false,
            has_snapshot: false,
            latest_snapshot_name: None,
            latest_snapshot_encrypted: false,
            latest_snapshot_incomplete: false,
            wifi_selected: true,
            chromium_selected: true,
            ssh_selected: true,
            package_list_selected: false,
            winget_count: 0,
            scoop_count: 0,
            choco_count: 0,
            is_admin: false,
        };

        let checks = evaluate_readiness(&input);
        assert_eq!(checks.len(), 7);
        assert_eq!(checks[0].level, CheckLevel::Fail); // Destination drive
        assert_eq!(checks[1].level, CheckLevel::Warn); // Cloud-sync exposure
        assert_eq!(checks[2].level, CheckLevel::Fail); // No snapshot
        assert_eq!(checks[3].level, CheckLevel::Warn); // Unencrypted WiFi
        assert_eq!(checks[4].level, CheckLevel::Warn); // Chromium DPAPI
        assert_eq!(checks[5].level, CheckLevel::Warn); // No package list
        assert_eq!(checks[6].level, CheckLevel::Info); // Manual checklist
        assert!(checks[6].detail.contains("BitLocker recovery key"));
        assert!(checks[6]
            .detail
            .contains("2FA / Authenticator backup codes"));
        assert!(checks[6].detail.contains("SSH is selected"));
        assert!(checks[6].detail.contains("Windows/Office license"));

        let report = format_readiness_report(&input);
        assert!(report.contains("[FAIL]"));
        assert!(report.contains("[WARN]"));
        assert!(report.contains("[INFO]"));
        assert!(report.contains("Summary: 0 pass, 4 warn, 2 fail, 1 info"));
    }

    #[test]
    fn healthy_encrypted_off_drive_config_has_no_failures() {
        let input = ReadinessInput {
            backup_root: r"D:\RustRestoreBackups".to_string(),
            same_drive_as_os: false,
            cloud_synced: false,
            encrypted_enabled: true,
            has_snapshot: true,
            latest_snapshot_name: Some("Backup_Latest".to_string()),
            latest_snapshot_encrypted: true,
            latest_snapshot_incomplete: false,
            wifi_selected: true,
            chromium_selected: false,
            ssh_selected: false,
            package_list_selected: true,
            winget_count: 25,
            scoop_count: 8,
            choco_count: 3,
            is_admin: true,
        };

        let checks = evaluate_readiness(&input);
        assert_eq!(checks[0].level, CheckLevel::Pass);
        assert_eq!(checks[1].level, CheckLevel::Pass);
        assert_eq!(checks[2].level, CheckLevel::Pass);
        assert!(checks[2].detail.contains("Backup_Latest"));
        assert!(checks[2].detail.contains("encrypted"));
        assert_eq!(checks[3].level, CheckLevel::Pass);
        assert_eq!(checks[4].level, CheckLevel::Info);
        assert_eq!(checks[5].level, CheckLevel::Pass);
        assert!(checks[5].detail.contains("winget: 25"));
        assert!(checks[5].detail.contains("scoop: 8"));
        assert!(checks[5].detail.contains("choco: 3"));
        assert!(checks[5].detail.contains("Scoop buckets"));
        assert!(checks[5].detail.contains("Chocolatey requires Admin"));
        assert_eq!(checks[6].level, CheckLevel::Info);

        let report = format_readiness_report(&input);
        assert!(report.contains("[PASS]"));
        assert!(!report.contains("[FAIL]"));
        assert!(!report.contains("[WARN]"));
        assert!(report.contains("Summary: 5 pass, 0 warn, 0 fail, 2 info"));
    }

    #[test]
    fn incomplete_snapshot_and_cloud_encrypted_report_warnings_and_info() {
        let input = ReadinessInput {
            backup_root: r"E:\OneDrive\Backups".to_string(),
            same_drive_as_os: false,
            cloud_synced: true,
            encrypted_enabled: false,
            has_snapshot: true,
            latest_snapshot_name: Some("Backup_20270101".to_string()),
            latest_snapshot_encrypted: true,
            latest_snapshot_incomplete: true,
            wifi_selected: false,
            chromium_selected: false,
            ssh_selected: false,
            package_list_selected: false,
            winget_count: 10,
            scoop_count: 0,
            choco_count: 0,
            is_admin: false,
        };

        let checks = evaluate_readiness(&input);
        assert_eq!(checks[0].level, CheckLevel::Pass);
        assert_eq!(checks[1].level, CheckLevel::Info); // cloud-synced but latest snapshot encrypted
        assert_eq!(checks[2].level, CheckLevel::Warn); // incomplete snapshot
        assert!(checks[2].detail.contains("Backup_20270101"));
        assert!(checks[2].detail.contains("incomplete"));
        assert_eq!(checks[5].level, CheckLevel::Pass); // has winget_count > 0
        assert!(checks[5].detail.contains("NOT elevated"));

        let report = format_readiness_report(&input);
        assert!(report.contains("Summary: 2 pass, 1 warn, 0 fail, 4 info"));
    }

    #[test]
    fn empty_backup_root_fails_destination_check() {
        let input = ReadinessInput {
            backup_root: "   ".to_string(),
            same_drive_as_os: false,
            ..Default::default()
        };

        let checks = evaluate_readiness(&input);
        assert_eq!(checks[0].level, CheckLevel::Fail);
        assert!(checks[0].detail.contains("No backup destination"));
    }
}
