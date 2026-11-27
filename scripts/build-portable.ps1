[CmdletBinding()]
param(
    [switch]$SkipTests,
    [string]$OutputDir = "..\Rust Restore",
    [switch]$VerifyLive,
    [switch]$WriteChecksums,
    [switch]$Offline
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Resolve-CargoPath {
    $cmd = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cmd) {
        return $cmd.Source
    }

    $candidates = New-Object System.Collections.Generic.List[string]
    if (-not [string]::IsNullOrWhiteSpace($env:CARGO_HOME)) {
        $candidates.Add((Join-Path $env:CARGO_HOME "bin\cargo.exe"))
    }
    if (-not [string]::IsNullOrWhiteSpace($env:USERPROFILE)) {
        $candidates.Add((Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"))
    }

    foreach ($fallback in $candidates) {
        if (Test-Path $fallback) {
            $cargoBin = Split-Path -Parent $fallback
            $pathEntries = @($env:PATH -split ';')
            if ($pathEntries -notcontains $cargoBin) {
                $env:PATH = "$cargoBin;$env:PATH"
            }
            return $fallback
        }
    }
    throw "Unable to find cargo.exe on PATH or in .cargo\bin"
}

function Invoke-Cargo {
    param(
        [Parameter(Mandatory)][string]$CargoExe,
        [Parameter(Mandatory)][string[]]$Arguments
    )
    Write-Host ">> cargo $($Arguments -join ' ')" -ForegroundColor Cyan
    & $CargoExe @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "cargo $($Arguments[0]) failed with exit code $LASTEXITCODE"
    }
}

function Get-CargoPackageVersion {
    param([Parameter(Mandatory)][string]$CargoTomlPath)
    if (-not (Test-Path $CargoTomlPath)) {
        return $null
    }
    $inPackage = $false
    foreach ($line in Get-Content -Path $CargoTomlPath -Encoding UTF8) {
        $trimmed = $line.Trim()
        if ($trimmed -match '^\[(.+)\]$') {
            $inPackage = ($Matches[1] -eq 'package')
            continue
        }
        if ($inPackage -and $trimmed -match '^version\s*=\s*"([^"]+)"') {
            return $Matches[1]
        }
    }
    return $null
}

function Get-PeImportedDlls {
    param([Parameter(Mandatory)][string]$ExePath)

    [byte[]]$bytes = [System.IO.File]::ReadAllBytes($ExePath)
    if ($bytes.Length -lt 64 -or $bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) {
        throw "Not a valid PE file (missing MZ header): $ExePath"
    }

    $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
    if ($peOffset -le 0 -or ($peOffset + 24) -ge $bytes.Length) {
        throw "Invalid PE header offset in $ExePath"
    }
    if ($bytes[$peOffset] -ne 0x50 -or $bytes[$peOffset + 1] -ne 0x45 -or $bytes[$peOffset + 2] -ne 0 -or $bytes[$peOffset + 3] -ne 0) {
        throw "Invalid PE signature in $ExePath"
    }

    $numSections = [BitConverter]::ToUInt16($bytes, $peOffset + 6)
    $optHeaderSize = [BitConverter]::ToUInt16($bytes, $peOffset + 20)
    $optOffset = $peOffset + 24
    $magic = [BitConverter]::ToUInt16($bytes, $optOffset)

    $ddImportOffset = switch ($magic) {
        0x20B { $optOffset + 120 }
        0x10B { $optOffset + 104 }
        default { throw "Unsupported PE optional header magic: 0x$($magic.ToString('X'))" }
    }

    [uint32]$importRva = [BitConverter]::ToUInt32($bytes, $ddImportOffset)
    if ($importRva -eq 0) {
        return @()
    }

    $secTableOffset = $optOffset + $optHeaderSize
    $sections = New-Object System.Collections.Generic.List[object]
    for ($i = 0; $i -lt $numSections; $i++) {
        $sOff = $secTableOffset + ($i * 40)
        $vSize = [BitConverter]::ToUInt32($bytes, $sOff + 8)
        $vAddr = [BitConverter]::ToUInt32($bytes, $sOff + 12)
        $rSize = [BitConverter]::ToUInt32($bytes, $sOff + 16)
        $rOff = [BitConverter]::ToUInt32($bytes, $sOff + 20)
        $span = [Math]::Max($vSize, $rSize)
        $sections.Add([PSCustomObject]@{
            VirtualAddress = $vAddr
            EndAddress     = [uint64]$vAddr + [uint64]$span
            RawOffset      = $rOff
        })
    }

    $resolveRva = {
        param([uint32]$Rva)
        foreach ($sec in $sections) {
            if ($Rva -ge $sec.VirtualAddress -and $Rva -lt $sec.EndAddress) {
                return [int]($Rva - $sec.VirtualAddress + $sec.RawOffset)
            }
        }
        throw "Unable to map RVA 0x$($Rva.ToString('X')) to file offset"
    }

    $descOffset = & $resolveRva $importRva
    $dlls = New-Object System.Collections.Generic.List[string]
    $seen = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::OrdinalIgnoreCase)

    while (($descOffset + 20) -le $bytes.Length) {
        [uint32]$nameRva = [BitConverter]::ToUInt32($bytes, $descOffset + 12)
        if ($nameRva -eq 0) {
            break
        }
        $strOffset = & $resolveRva $nameRva
        $endOffset = $strOffset
        while ($endOffset -lt $bytes.Length -and $bytes[$endOffset] -ne 0) {
            $endOffset++
        }
        $dllName = [System.Text.Encoding]::ASCII.GetString($bytes, $strOffset, $endOffset - $strOffset)
        if ($seen.Add($dllName)) {
            $dlls.Add($dllName)
        }
        $descOffset += 20
    }

    return $dlls.ToArray()
}

function Test-StandardWindowsImports {
    param([Parameter(Mandatory)][string]$ExePath)

    $imports = @(Get-PeImportedDlls -ExePath $ExePath)
    if ($imports.Count -eq 0) {
        throw "No PE imports found in $ExePath (unexpected binary format)"
    }

    $sys32 = Join-Path $env:SystemRoot "System32"
    $downlevel = Join-Path $sys32 "downlevel"
    $forbiddenPattern = '^(libgcc|libwinpthread|libstdc\+\+|vcruntime|msvcp|concrt|cygwin)'

    $unexpected = @()
    foreach ($dll in $imports) {
        if ($dll -imatch $forbiddenPattern) {
            $unexpected += $dll
            continue
        }
        $isApiSet = ($dll -imatch '^(api|ext)-ms-win-.*\.dll$')
        $inSys32 = Test-Path (Join-Path $sys32 $dll)
        $inDownlevel = Test-Path (Join-Path $downlevel $dll)
        if (-not ($isApiSet -or $inSys32 -or $inDownlevel)) {
            $unexpected += $dll
        }
    }

    Write-Host "PE DLL Imports ($($imports.Count)): $($imports -join ', ')"
    if ($unexpected.Count -gt 0) {
        throw "Non-system DLL imports detected: $($unexpected -join ', ')"
    }
}

function Test-VersionInfo {
    param(
        [Parameter(Mandatory)][string]$ExePath,
        [string]$ExpectedVersionPrefix
    )

    $vi = (Get-Item -Path $ExePath).VersionInfo
    Write-Host ("VersionInfo: ProductName='{0}', FileVersion='{1}', ProductVersion='{2}', FileDescription='{3}', LegalCopyright='{4}'" -f `
        $vi.ProductName, $vi.FileVersion, $vi.ProductVersion, $vi.FileDescription, $vi.LegalCopyright)

    if ([string]::IsNullOrWhiteSpace($vi.ProductName) -or $vi.ProductName -ne "Rust Restore") {
        throw "Unexpected VersionInfo.ProductName: '$($vi.ProductName)' (expected 'Rust Restore')"
    }
    if ([string]::IsNullOrWhiteSpace($vi.FileVersion)) {
        throw "VersionInfo.FileVersion is empty"
    }
    if ([string]::IsNullOrWhiteSpace($vi.ProductVersion)) {
        throw "VersionInfo.ProductVersion is empty"
    }
    if ([string]::IsNullOrWhiteSpace($vi.FileDescription)) {
        throw "VersionInfo.FileDescription is empty"
    }
    if ([string]::IsNullOrWhiteSpace($vi.LegalCopyright)) {
        throw "VersionInfo.LegalCopyright is empty"
    }
    if ($ExpectedVersionPrefix -and (-not $vi.FileVersion.StartsWith($ExpectedVersionPrefix))) {
        throw "VersionInfo.FileVersion '$($vi.FileVersion)' does not match Cargo.toml version '$ExpectedVersionPrefix'"
    }
    if ($ExpectedVersionPrefix -and (-not $vi.ProductVersion.StartsWith($ExpectedVersionPrefix))) {
        throw "VersionInfo.ProductVersion '$($vi.ProductVersion)' does not match Cargo.toml version '$ExpectedVersionPrefix'"
    }
}

function Ensure-WinVerifyHelper {
    if (-not ("RustRestoreWinVerify" -as [type])) {
        Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class RustRestoreWinVerify {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetClassNameW(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder lpString, int nMaxCount);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool PostMessageW(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);

    public static IntPtr FindProcessWindowByClass(int pid, string targetClass, out string title, out bool visible) {
        IntPtr found = IntPtr.Zero;
        string foundTitle = "";
        bool foundVisible = false;
        EnumWindows((hWnd, lParam) => {
            uint winPid = 0;
            GetWindowThreadProcessId(hWnd, out winPid);
            if (winPid == (uint)pid) {
                var cls = new StringBuilder(256);
                GetClassNameW(hWnd, cls, cls.Capacity);
                if (string.Equals(cls.ToString(), targetClass, StringComparison.Ordinal)) {
                    var txt = new StringBuilder(512);
                    GetWindowTextW(hWnd, txt, txt.Capacity);
                    found = hWnd;
                    foundTitle = txt.ToString();
                    foundVisible = IsWindowVisible(hWnd);
                    return false;
                }
            }
            return true;
        }, IntPtr.Zero);
        title = foundTitle;
        visible = foundVisible;
        return found;
    }
}
"@
    }
}

function Test-LiveWindow {
    param([Parameter(Mandatory)][string]$ExePath)

    Ensure-WinVerifyHelper
    Write-Host "Launching live GUI verification: $ExePath" -ForegroundColor Cyan

    $proc = Start-Process -FilePath $ExePath -PassThru
    try {
        $deadline = (Get-Date).AddSeconds(20)
        $hwnd = [IntPtr]::Zero
        $title = ""
        $visible = $false

        while ((Get-Date) -lt $deadline) {
            if ($proc.HasExited) {
                throw "Rust Restore.exe exited prematurely with code $($proc.ExitCode)"
            }
            $hwnd = [RustRestoreWinVerify]::FindProcessWindowByClass($proc.Id, "RustRestoreMainWindow", [ref]$title, [ref]$visible)
            if ($hwnd -ne [IntPtr]::Zero -and $visible) {
                break
            }
            Start-Sleep -Milliseconds 150
        }

        if ($hwnd -eq [IntPtr]::Zero -or -not $visible) {
            throw "Timed out waiting for visible window class 'RustRestoreMainWindow'"
        }

        try {
            $null = $proc.WaitForInputIdle(15000)
        } catch {
            # Ignore WaitForInputIdle errors if message loop is already tearing down
        }

        # Re-read title in case window finished initial population
        $hwnd = [RustRestoreWinVerify]::FindProcessWindowByClass($proc.Id, "RustRestoreMainWindow", [ref]$title, [ref]$visible)
        if ($title -notlike "*Rust Restore*") {
            throw "Unexpected main window title: '$title'"
        }
        Write-Host "Verified window: Class='RustRestoreMainWindow', HWND=0x$($hwnd.ToInt64().ToString('X')), Title='$title'"

        # WM_CLOSE = 0x0010
        $posted = [RustRestoreWinVerify]::PostMessageW($hwnd, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
        if (-not $posted) {
            throw "PostMessageW(WM_CLOSE) failed"
        }

        if (-not $proc.WaitForExit(10000)) {
            throw "Rust Restore.exe did not exit cleanly within 10 seconds after WM_CLOSE"
        }
        if ($proc.ExitCode -ne 0) {
            throw "Rust Restore.exe exited with non-zero code: $($proc.ExitCode)"
        }
        Write-Host "Live GUI closed cleanly via WM_CLOSE (ExitCode = 0)" -ForegroundColor Green
    } finally {
        if ($proc -and -not $proc.HasExited) {
            try { $proc.Kill() } catch {}
        }
    }
}

function Get-DefaultPortableReadmeText {
    return @"
Rust Restore - Portable Windows C: Backup & Restore Tool
===========================================================

1. QUICK START
   - Double-click "Rust Restore.exe" to launch the Windows GUI (no installation needed).
   - Right-click -> "Run as administrator" only if restoring C:\Windows\System32\drivers\etc\hosts,
     HKLM registry keys (HKLM_Run.reg), or %ProgramData%\Windhawk.
   - Top Bar: choose your Backup Folder ("Browse..." / "Open"), click "Check Update" to manually
     check GitHub Releases & self-update (verified via SHA-256), toggle "Theme: Dark" / "Theme: Light",
     or switch among 8 UI languages (saved to rust-restore-ui.json).

2. TAB 1 - BACKUP (Save from C:)
   - Live-probes 32 built-in Windows C: targets across 9 categories:
     * Apps (Installed Apps CSV/TXT + WingetApps.json + Microsoft Store list)
     * User Folders (Desktop, Documents, Downloads, Pictures)
     * Browsers (Brave, Chrome, Edge, Coc Coc, Firefox bookmarks/extensions/settings)
     * Gaming (Steam config/userdata/library list & game saves)
     * System (Env vars + PATH, hosts file, Explorer/Theme/Startup registry, fonts, scheduled tasks, sys ref)
     * Network (WiFi profiles & passwords, adapter/IP/DNS reference)
     * Dev (.ssh, .gitconfig, VS Code, Cursor, .gemini, Windows Terminal, PowerShell)
     * AppData & Licenses (Windhawk, UniGetUI, LocalSend, Sticky Notes, activation info)
   - Toolbar actions: "Recommended", "All", "None", "Rescan C:", and "Expand / Collapse All"
     (expands or collapses all expandable items in the list at once).
   - Click '>' or double-click any item to drill down up to 5 tree levels, or right-click a row
     to back up only that single item or open its source folder on C:.
   - Use "Pick AppData Folders..." and "Custom Paths..." to add extra folders or files.
   - Click "Start Backup" to save a timestamped Backup_YYYY-MM-DD_HHMMSS snapshot (or update
     Backup_Latest when Incremental Sync mode is selected) with backup_manifest.json.

3. TAB 2 - RESTORE (Apply to C:)
   - Pick any discovered Backup_* or Backup_Latest snapshot from the dropdown (or click "Refresh").
   - Use "Restorable", "All", "None", "Expand / Collapse All", or "Pick Winget Apps...".
   - Right-click any item to restore only that item, edit custom restore paths, delete an item from
     the snapshot, or open backup/target folders.
   - Close running browsers or Steam before restoring their profiles, then click "Restore Selected".

4. TAB 3 - ADVANCED (Sync, Security & Auto)
   - Backup Mode: Timestamped Snapshot or Incremental Sync (Backup_Latest - skips unchanged files).
   - Password-Protected Encryption: Compress (MSZIP) & AES-256-GCM encrypt backups into
     snapshot.rrbak, or encrypt / unlock & decrypt / delete existing snapshots.
   - Scheduled Auto-Backup: Register a Windows Task Scheduler job (Daily, Weekly, At Windows Logon)
     with Keep Last snapshot retention (All, 3, 5, 10), "Run Now", and AutoBackup.log.
   - Package Managers & Logs: Check Winget, Scoop, and Chocolatey availability.

SECURITY & PRIVACY NOTES:
- Chromium Browser Passwords: Brave, Chrome, Edge, and Coc Coc encrypt saved passwords with
  Windows DPAPI tied to the original Windows installation. Export passwords to CSV or enable
  browser Sync before wiping C:.
- WiFi Profiles: Exporting WiFi profiles uses "netsh ... key=clear", storing plaintext WiFi keys
  in Network\WiFi. Keep snapshots on trusted or AES-256 encrypted storage.
"@
}

$RepoRoot = Split-Path -Parent $PSScriptRoot
if ([System.IO.Path]::IsPathRooted($OutputDir)) {
    $ResolvedOutputDir = [System.IO.Path]::GetFullPath($OutputDir)
} else {
    $ResolvedOutputDir = [System.IO.Path]::GetFullPath((Join-Path $RepoRoot $OutputDir))
}

$CargoExe = Resolve-CargoPath
$OfflineArgs = if ($Offline) { @("--offline") } else { @() }
$ExpectedVersion = Get-CargoPackageVersion -CargoTomlPath (Join-Path $RepoRoot "Cargo.toml")

Push-Location $RepoRoot
try {
    if (-not $SkipTests) {
        Invoke-Cargo -CargoExe $CargoExe -Arguments @("fmt", "--check")
        Invoke-Cargo -CargoExe $CargoExe -Arguments (@("clippy") + $OfflineArgs + @("--locked", "--all-targets", "--", "-D", "warnings"))
        Invoke-Cargo -CargoExe $CargoExe -Arguments (@("test") + $OfflineArgs + @("--locked"))
    }

    Invoke-Cargo -CargoExe $CargoExe -Arguments (@("build", "--release") + $OfflineArgs + @("--locked"))

    $ExeCandidates = @(
        (Join-Path $RepoRoot "target\x86_64-pc-windows-gnu\release\rust-restore.exe"),
        (Join-Path $RepoRoot "target\release\rust-restore.exe")
    )
    $BuiltExe = $ExeCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $BuiltExe) {
        throw "Built release binary not found in target\x86_64-pc-windows-gnu\release or target\release"
    }

    $BuiltSize = (Get-Item $BuiltExe).Length
    Write-Host ("Built binary: {0} ({1:N0} bytes / {2:N2} KiB)" -f $BuiltExe, $BuiltSize, ($BuiltSize / 1024.0))

    Test-VersionInfo -ExePath $BuiltExe -ExpectedVersionPrefix $ExpectedVersion
    Test-StandardWindowsImports -ExePath $BuiltExe

    if (-not (Test-Path $ResolvedOutputDir)) {
        New-Item -ItemType Directory -Force -Path $ResolvedOutputDir | Out-Null
    }

    $StagedExe = Join-Path $ResolvedOutputDir "Rust Restore.exe"
    Copy-Item -Path $BuiltExe -Destination $StagedExe -Force

    $LicenseSrc = Join-Path $RepoRoot "LICENSE"
    $LicenseDst = Join-Path $ResolvedOutputDir "LICENSE"
    if (Test-Path $LicenseSrc) {
        Copy-Item -Path $LicenseSrc -Destination $LicenseDst -Force
    }

    $ReadmeSrc = Join-Path $RepoRoot "README.txt"
    $ReadmeDst = Join-Path $ResolvedOutputDir "README.txt"
    if (Test-Path $ReadmeSrc) {
        Copy-Item -Path $ReadmeSrc -Destination $ReadmeDst -Force
    } else {
        $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
        $readmeText = (Get-DefaultPortableReadmeText) -replace "`r?`n", "`r`n"
        [System.IO.File]::WriteAllText($ReadmeDst, $readmeText, $utf8NoBom)
    }

    if ($WriteChecksums) {
        $checksumFiles = @("Rust Restore.exe", "README.txt", "LICENSE")
        $lines = New-Object System.Collections.Generic.List[string]
        foreach ($name in $checksumFiles) {
            $full = Join-Path $ResolvedOutputDir $name
            if (Test-Path $full) {
                $hash = (Get-FileHash -Path $full -Algorithm SHA256).Hash.ToLowerInvariant()
                $lines.Add("$hash  $name")
            }
        }
        $sumsPath = Join-Path $ResolvedOutputDir "SHA256SUMS.txt"
        $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
        [System.IO.File]::WriteAllText($sumsPath, (($lines -join "`n") + "`n"), $utf8NoBom)
    }

    Write-Host "Staged portable bundle in: $ResolvedOutputDir" -ForegroundColor Green

    if ($VerifyLive) {
        Test-VersionInfo -ExePath $StagedExe -ExpectedVersionPrefix $ExpectedVersion
        Test-StandardWindowsImports -ExePath $StagedExe
        Test-LiveWindow -ExePath $StagedExe
    }
} finally {
    Pop-Location
}
