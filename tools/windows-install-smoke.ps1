<#
.SYNOPSIS
  Qimu Windows installer smoke test: fresh install -> launch probe ->
  in-place upgrade -> uninstall (data retained) -> rollback install of
  the old package (pre-upgrade data restored) -> final uninstall.

.DESCRIPTION
  Exercises both NSIS packages (client and server) silently (/S) on a
  real Windows machine / windows CI runner. Nothing here has been
  verified on Windows until this script actually runs there; see
  packaging/README and CHANGES notes for the suggested workflow.

  Safety / idempotency:
  - Refuses to touch an existing installation whose InstallDir is not
    under -WorkRoot, unless -Force is given (protects a real install
    on a developer machine; CI runners are unaffected).
  - Pre-cleans leftovers from a previous run of this script only:
    install dirs under -WorkRoot, and the service-mode data root
    %ProgramData%\QimuServer only when this script's marker file is
    present there.
  - The client data root is redirected through the supported custom
    root pointer (%USERPROFILE%\.qimu-data-root.json); any previous
    pointer content is backed up and restored at the end.
  - Data directories are retained after uninstall (asserted). Pass
    -PurgeData to delete the smoke data at the end (CI), otherwise
    the paths are logged and left in place.
  - Exit code 0 = all assertions passed, 1 = assertion failure,
    2 = precondition / usage error.

  This file is pure ASCII for Windows PowerShell 5.1 (same rule as
  packaging/server-host.ps1); Chinese names are built from code
  points below.

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\windows-install-smoke.ps1 `
    -ClientSetupOld old\setup-client.exe -ClientSetupNew new\setup-client.exe `
    -ServerSetupOld old\setup-server.exe -ServerSetupNew new\setup-server.exe -PurgeData

  Old packages may be omitted; the upgrade/rollback steps then
  reinstall the new package and log a warning that a distinct-version
  upgrade was NOT covered.
#>
[CmdletBinding()]
param(
    [string]$ClientSetupNew,
    [string]$ClientSetupOld,
    [string]$ServerSetupNew,
    [string]$ServerSetupOld,
    [ValidateSet('Service', 'Console')]
    [string]$ServerMode = 'Service',
    [int]$ConsolePort = 18730,
    [string]$WorkRoot,
    [switch]$SkipClient,
    [switch]$SkipServer,
    [switch]$PurgeData,
    [switch]$TestDefaultInstallDir,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'

# --- Chinese names from code points (file stays ASCII) ---
$QimuName = -join [char[]](0x542F, 0x5E55)                       # client product / folder
$ManualName = -join [char[]](0x4F7F, 0x7528, 0x8BF4, 0x660E)    # user manual
$ServerName = -join [char[]](0x542F, 0x5E55, 0x670D, 0x52A1, 0x7AEF)  # server product / folder

if (-not $WorkRoot) {
    $base = $env:RUNNER_TEMP
    if (-not $base) { $base = $env:TEMP }
    $WorkRoot = Join-Path $base 'qimu-install-smoke'
}
$script:LogFile = $null
$script:Failures = @()
$script:Token = [guid]::NewGuid().ToString('N')

function Log([string]$Msg) {
    $line = '[{0}] {1}' -f (Get-Date -Format 'HH:mm:ss'), $Msg
    Write-Host $line
    if ($script:LogFile) { Add-Content -LiteralPath $script:LogFile -Value $line -Encoding UTF8 }
}
function Assert-True([bool]$Cond, [string]$What) {
    if ($Cond) { Log "  PASS: $What" }
    else { throw "ASSERT FAILED: $What" }
}
function Assert-File([string]$Path, [string]$What) {
    Assert-True (Test-Path -LiteralPath $Path -PathType Leaf) "$What exists: $Path"
}
function Assert-NoFile([string]$Path, [string]$What) {
    Assert-True (-not (Test-Path -LiteralPath $Path)) "$What removed: $Path"
}

# NSIS is a 32-bit installer and neither .nsi calls SetRegView 64, so
# HKLM\Software\Qimu* lands in the WOW6432Node view. Check both views
# and report which one holds the value instead of assuming.
function Get-RegValue([string]$SubKey, [string]$Name) {
    foreach ($view in @([Microsoft.Win32.RegistryView]::Registry32,
                        [Microsoft.Win32.RegistryView]::Registry64)) {
        $base = [Microsoft.Win32.RegistryKey]::OpenBaseKey(
            [Microsoft.Win32.RegistryHive]::LocalMachine, $view)
        try {
            $key = $base.OpenSubKey($SubKey)
            if ($key) {
                $val = $key.GetValue($Name)
                $key.Close()
                if ($null -ne $val) { return @{ Value = [string]$val; View = "$view" } }
            }
        } finally { $base.Close() }
    }
    return $null
}

function Invoke-Setup([string]$Setup, [string]$Arguments, [string]$What) {
    Log "RUN: $What"
    Log "  $Setup $Arguments"
    $p = Start-Process -FilePath $Setup -ArgumentList $Arguments -Wait -PassThru
    Log "  exit code: $($p.ExitCode)"
    Assert-True ($p.ExitCode -eq 0) "$What exit code 0"
}

function Invoke-Uninstall([string]$InstallDir, [string]$What) {
    $un = Join-Path $InstallDir 'uninstall.exe'
    Assert-File $un "$What uninstaller"
    # _?= keeps the uninstaller in place so -Wait is meaningful (the
    # default NSIS self-copy to %TEMP% exits immediately). Known
    # trade-off: with _?= the uninstaller does not delete itself, so
    # uninstall.exe may remain; asserted/removed by the caller.
    Invoke-Setup $un ("/S _?=" + $InstallDir) "$What silent uninstall"
}

function Stop-ProcessesUnder([string]$Dir, [string]$What) {
    $procs = Get-Process -ErrorAction SilentlyContinue | Where-Object {
        $_.Path -and $_.Path.StartsWith($Dir, [StringComparison]::OrdinalIgnoreCase)
    }
    foreach ($proc in $procs) {
        Log "  stopping $($proc.ProcessName) (PID $($proc.Id)) under $Dir ($What)"
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    }
    if ($procs) { Start-Sleep -Seconds 2 }
}

function Get-SetupVersion([string]$Setup) {
    $vi = (Get-Item -LiteralPath $Setup).VersionInfo
    return @{ Product = $vi.ProductVersion; File = $vi.FileVersion }
}

function Assert-RegistryInstalled([string]$Key, [string]$InstallDir, [string]$Setup, [string]$What) {
    $dir = Get-RegValue "Software\$Key" 'InstallDir'
    Assert-True ($null -ne $dir) "$What registry Software\$Key\InstallDir present"
    Log "  registry view: $($dir.View)"
    Assert-True ($dir.Value -eq $InstallDir) "$What InstallDir = $InstallDir (got $($dir.Value))"
    $disp = Get-RegValue "Software\Microsoft\Windows\CurrentVersion\Uninstall\$Key" 'DisplayVersion'
    Assert-True ($null -ne $disp) "$What uninstall DisplayVersion present"
    $expect = (Get-SetupVersion $Setup).Product
    Log "  DisplayVersion=$($disp.Value) setup ProductVersion=$expect FileVersion=$((Get-SetupVersion $Setup).File)"
    Assert-True ($disp.Value -eq $expect) "$What DisplayVersion matches setup ProductVersion"
}

function Assert-RegistryRemoved([string]$Key, [string]$What) {
    Assert-True ($null -eq (Get-RegValue "Software\$Key" 'InstallDir')) "$What registry Software\$Key removed"
    Assert-True ($null -eq (Get-RegValue "Software\Microsoft\Windows\CurrentVersion\Uninstall\$Key" 'DisplayVersion')) `
        "$What uninstall registry entry removed"
}

function Write-Sentinel([string]$DataDir) {
    New-Item -ItemType Directory -Force -Path $DataDir | Out-Null
    Set-Content -LiteralPath (Join-Path $DataDir 'install-smoke-sentinel.txt') `
        -Value $script:Token -Encoding ASCII
}
function Assert-Sentinel([string]$DataDir, [string]$What) {
    $f = Join-Path $DataDir 'install-smoke-sentinel.txt'
    Assert-File $f "$What sentinel"
    $got = (Get-Content -LiteralPath $f -Raw).Trim()
    Assert-True ($got -eq $script:Token) "$What sentinel content retained"
}

function Snapshot-Data([string]$DataDir, [string]$SnapshotDir) {
    if (Test-Path -LiteralPath $SnapshotDir) { Remove-Item -LiteralPath $SnapshotDir -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $SnapshotDir | Out-Null
    Copy-Item -Path (Join-Path $DataDir '*') -Destination $SnapshotDir -Recurse -Force
    Log "  data snapshot: $DataDir -> $SnapshotDir"
}
function Restore-Data([string]$SnapshotDir, [string]$DataDir) {
    # Rollback per packaging README: never let the old build open a
    # database the new build may have migrated. Move the upgraded
    # data aside (kept for inspection) and restore the snapshot.
    if (Test-Path -LiteralPath $DataDir) {
        $aside = $DataDir + '.upgraded-' + (Get-Date -Format 'yyyyMMddHHmmss')
        Move-Item -LiteralPath $DataDir -Destination $aside
        Log "  upgraded data moved aside: $aside"
    }
    New-Item -ItemType Directory -Force -Path $DataDir | Out-Null
    Copy-Item -Path (Join-Path $SnapshotDir '*') -Destination $DataDir -Recurse -Force
    Log "  data restored: $SnapshotDir -> $DataDir"
}

function Wait-Health([int]$Port, [int]$TimeoutSec = 90) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        try {
            $r = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 2
            if ($r.service -eq 'qimu-server' -and $r.status -eq 'ok') {
                Log "  health ok on port $Port (version=$($r.version) build=$($r.build))"
                return $r
            }
        } catch { }
        Start-Sleep -Milliseconds 700
    }
    throw "ASSERT FAILED: server /health not ok on port $Port within ${TimeoutSec}s"
}

# ---------------------------------------------------------------- client
function Test-ClientInstalled([string]$Dir, [string]$Setup, [string]$Phase) {
    Assert-File (Join-Path $Dir 'qimu-client.exe') "client $Phase qimu-client.exe"
    Assert-File (Join-Path $Dir 'qimu.exe') "client $Phase qimu.exe (CLI)"
    Assert-File (Join-Path $Dir 'uninstall.exe') "client $Phase uninstall.exe"
    Assert-File (Join-Path $Dir ($ManualName + '.txt')) "client $Phase user manual"
    Assert-RegistryInstalled 'QimuClient' $Dir $Setup "client $Phase"
    $desktop = [Environment]::GetFolderPath('CommonDesktopDirectory')
    $programs = [Environment]::GetFolderPath('CommonPrograms')
    $lnk = Join-Path $desktop ($QimuName + '.lnk')
    Assert-File $lnk "client $Phase desktop shortcut (all users)"
    Assert-File (Join-Path $programs ($QimuName + '\' + $QimuName + '.lnk')) "client $Phase start-menu shortcut"
    $shell = New-Object -ComObject WScript.Shell
    $target = $shell.CreateShortcut($lnk).TargetPath
    Assert-True ($target -eq (Join-Path $Dir 'qimu-client.exe')) "client $Phase shortcut target = $target"
}

function Invoke-ClientProbe([string]$Dir, [string]$DataDir, [string]$Setup, [string]$Phase) {
    # CLI probe: clap --version must print the workspace version.
    $env:QIMU_INTRANET_ONLY = '1'
    $out = & (Join-Path $Dir 'qimu.exe') --version 2>&1
    Log "  qimu.exe --version -> $out (exit $LASTEXITCODE)"
    Assert-True ($LASTEXITCODE -eq 0) "client $Phase CLI --version exit 0"
    $expect = (Get-SetupVersion $Setup).Product
    Assert-True ("$out" -match [regex]::Escape($expect)) "client $Phase CLI version contains $expect"
    # GUI probe: process must come up and stay up (or exit 0); a
    # non-zero early exit is a failure and the startup log is dumped.
    Log "  launching qimu-client.exe ($Phase)"
    $proc = Start-Process -FilePath (Join-Path $Dir 'qimu-client.exe') `
        -WorkingDirectory $Dir -PassThru
    Start-Sleep -Seconds 15
    $proc.Refresh()
    if ($proc.HasExited) {
        $log = Join-Path $DataDir 'client-startup.log'
        if (Test-Path -LiteralPath $log) {
            Log "  client-startup.log tail:`n" + ((Get-Content -LiteralPath $log -Tail 20) -join "`n")
        }
        Assert-True ($proc.ExitCode -eq 0) "client $Phase GUI stayed running or exited 0 (exit $($proc.ExitCode))"
    } else {
        Log "  GUI running (PID $($proc.Id), MainWindowHandle=$($proc.MainWindowHandle))"
        if ($proc.MainWindowHandle -eq 0) { Log '  WARN: no main window handle yet (headless session?)' }
        [void]$proc.CloseMainWindow()
        if (-not $proc.WaitForExit(15000)) {
            Log '  WARN: GUI did not close on request; stopping it for the next phase'
            Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
            Start-Sleep -Seconds 2
        }
    }
    Assert-Sentinel $DataDir "client $Phase data root"
}

function Invoke-ClientSuite {
    $dir = Join-Path $WorkRoot 'client'
    $data = Join-Path $WorkRoot 'client-data'
    $snap = Join-Path $WorkRoot 'client-data-snapshot'
    $old = $ClientSetupOld; $new = $ClientSetupNew
    if (-not $old) { $old = $new; Log 'WARN: no -ClientSetupOld; upgrade/rollback reinstall the same package (distinct-version upgrade NOT covered)' }

    # Redirect the data root via the supported custom-root pointer.
    $pointer = Join-Path $env:USERPROFILE '.qimu-data-root.json'
    $pointerBackup = $null
    if (Test-Path -LiteralPath $pointer) { $pointerBackup = Get-Content -LiteralPath $pointer -Raw }
    try {
        Write-Sentinel $data
        @{ custom_root = $data } | ConvertTo-Json | Set-Content -LiteralPath $pointer -Encoding UTF8

        Log '== client: fresh silent install (old package) =='
        Invoke-Setup $old ("/S /D=" + $dir) 'client fresh install'
        Test-ClientInstalled $dir $old 'fresh'
        Invoke-ClientProbe $dir $data $old 'fresh'

        Snapshot-Data $data $snap
        Log '== client: in-place upgrade (new package, same /D) =='
        Invoke-Setup $new ("/S /D=" + $dir) 'client upgrade'
        Test-ClientInstalled $dir $new 'upgraded'
        Invoke-ClientProbe $dir $data $new 'upgraded'

        Log '== client: silent uninstall (data must be retained) =='
        Invoke-Uninstall $dir 'client'
        Assert-NoFile (Join-Path $dir 'qimu-client.exe') 'client exe'
        Assert-NoFile (Join-Path $dir 'qimu.exe') 'client CLI'
        Assert-RegistryRemoved 'QimuClient' 'client'
        $desktop = [Environment]::GetFolderPath('CommonDesktopDirectory')
        Assert-NoFile (Join-Path $desktop ($QimuName + '.lnk')) 'client desktop shortcut'
        Assert-Sentinel $data 'client after uninstall'
        # _?= trade-off leftover (see Invoke-Uninstall).
        Remove-Item -LiteralPath (Join-Path $dir 'uninstall.exe') -Force -ErrorAction SilentlyContinue

        Log '== client: rollback install (old package + pre-upgrade data) =='
        Restore-Data $snap $data
        Invoke-Setup $old ("/S /D=" + $dir) 'client rollback install'
        Test-ClientInstalled $dir $old 'rollback'
        Invoke-ClientProbe $dir $data $old 'rollback'

        Log '== client: final uninstall =='
        Invoke-Uninstall $dir 'client final'
        Assert-NoFile (Join-Path $dir 'qimu-client.exe') 'client exe (final)'
        Assert-RegistryRemoved 'QimuClient' 'client (final)'
        Assert-Sentinel $data 'client after final uninstall'
        Remove-Item -LiteralPath (Join-Path $dir 'uninstall.exe') -Force -ErrorAction SilentlyContinue
    } finally {
        if ($null -ne $pointerBackup) {
            Set-Content -LiteralPath $pointer -Value $pointerBackup -Encoding UTF8
            Log '  restored previous .qimu-data-root.json'
        } else {
            Remove-Item -LiteralPath $pointer -Force -ErrorAction SilentlyContinue
        }
    }
}


function Invoke-DefaultDirProbe {
    # Covers QimuChooseDirectory (install-common.nsh): fresh install
    # without /D must land in D:\Program Files\<product> when D: is a
    # fixed drive, else %ProgramFiles%\<product>. Client only: the
    # server default-dir path shares the same macro.
    Log '== client: default install directory (no /D) =='
    Invoke-Setup $ClientSetupNew '/S' 'client default-dir install'
    $reg = Get-RegValue 'Software\QimuClient' 'InstallDir'
    Assert-True ($null -ne $reg) 'client default-dir registry InstallDir present'
    $d = [IO.DriveInfo]::new('D')
    if ($d.IsReady -and $d.DriveType -eq [IO.DriveType]::Fixed) {
        $expect = 'D:\Program Files\' + $QimuName
    } else {
        $expect = Join-Path $env:ProgramFiles $QimuName
    }
    Log "  InstallDir=$($reg.Value) expected=$expect"
    Assert-True ($reg.Value -eq $expect) 'client default install directory policy'
    Assert-File (Join-Path $reg.Value 'qimu-client.exe') 'client default-dir exe'
    Invoke-Uninstall $reg.Value 'client default-dir'
    Assert-RegistryRemoved 'QimuClient' 'client default-dir'
    Remove-Item -LiteralPath (Join-Path $reg.Value 'uninstall.exe') -Force -ErrorAction SilentlyContinue
}

# ---------------------------------------------------------------- server
function Test-ServerInstalled([string]$Dir, [string]$Setup, [string]$Phase) {
    Assert-File (Join-Path $Dir 'qimu-server.exe') "server $Phase qimu-server.exe"
    Assert-File (Join-Path $Dir 'uninstall.exe') "server $Phase uninstall.exe"
    Assert-RegistryInstalled 'QimuServer' $Dir $Setup "server $Phase"
    if ($ServerMode -eq 'Service') {
        $svc = Get-Service -Name QimuServer -ErrorAction SilentlyContinue
        Assert-True ($null -ne $svc) "server $Phase Windows service QimuServer exists"
        Assert-True ($svc.Status -eq 'Running') "server $Phase service running (got $($svc.Status))"
        $rec = Get-CimInstance Win32_Service -Filter "Name='QimuServer'"
        Assert-True ($rec.PathName -eq ('"' + (Join-Path $Dir 'qimu-server.exe') + '" --service')) `
            "server $Phase service PathName = $($rec.PathName)"
        Assert-True ($rec.StartMode -eq 'Auto') "server $Phase service start mode Auto (got $($rec.StartMode))"
    } else {
        $run = Get-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' `
            -Name QimuServer -ErrorAction SilentlyContinue
        Assert-True ($null -ne $run) "server $Phase HKCU Run autostart registered"
        $programs = [Environment]::GetFolderPath('CommonPrograms')
        Assert-File (Join-Path $programs ($QimuName + '\' + $ServerName + '.lnk')) `
            "server $Phase start-menu shortcut"
    }
}

function Invoke-ServerSuite {
    $dir = Join-Path $WorkRoot 'server'
    $snap = Join-Path $WorkRoot 'server-data-snapshot'
    $old = $ServerSetupOld; $new = $ServerSetupNew
    if (-not $old) { $old = $new; Log 'WARN: no -ServerSetupOld; upgrade/rollback reinstall the same package (distinct-version upgrade NOT covered)' }

    if ($ServerMode -eq 'Service') {
        $root = Join-Path $env:ProgramData 'QimuServer'
        $data = Join-Path $root 'data'
        $port = 8730
        # Service mode requires machine defaults: the installer
        # refuses custom QIMU_* settings (server-host.ps1).
        foreach ($v in 'QIMU_SERVER_DATA_DIR', 'QIMU_PORT', 'QIMU_ADMIN_PASSWORD', 'QIMU_BACKUP_DIR') {
            Remove-Item -Path "Env:$v" -ErrorAction SilentlyContinue
        }
        $installArgs = '/S /SERVICE /D='
    } else {
        $root = Join-Path $WorkRoot 'server-root'
        $data = Join-Path $WorkRoot 'server-data'
        $port = $ConsolePort
        $env:QIMU_SERVER_DATA_DIR = $data
        $env:QIMU_BACKUP_DIR = Join-Path $WorkRoot 'server-backups'
        $env:QIMU_PORT = "$port"
        Remove-Item -Path 'Env:QIMU_ADMIN_PASSWORD' -ErrorAction SilentlyContinue
        $installArgs = '/S /D='
    }
    $env:QIMU_INTRANET_ONLY = '1'

    New-Item -ItemType Directory -Force -Path $root | Out-Null
    Set-Content -LiteralPath (Join-Path $root '.install-smoke-marker') -Value $script:Token -Encoding ASCII
    Write-Sentinel $data

    Log "== server ($ServerMode): fresh silent install (old package) =="
    Invoke-Setup $old ($installArgs + $dir) 'server fresh install'
    Test-ServerInstalled $dir $old 'fresh'
    [void](Wait-Health $port)
    Assert-File (Join-Path $data 'qimu.db') 'server fresh database'
    Assert-File (Join-Path $data '.server-build') 'server fresh .server-build stamp'
    Log "  .server-build = $(Get-Content -LiteralPath (Join-Path $data '.server-build') -Raw)"
    Assert-Sentinel $data 'server fresh data'

    # Snapshot while stopped: service mode is stopped by the upgrade
    # installer itself, but a file copy of a live SQLite DB (WAL) is
    # not a rollback snapshot. Stop first, snapshot, then upgrade.
    if ($ServerMode -eq 'Service') {
        Stop-Service QimuServer; (Get-Service QimuServer).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(90))
    } else {
        # Console mode: the silent installer aborts while the server
        # is running (QimuEnsureClosed), so stop it explicitly.
        Stop-ProcessesUnder $dir 'before upgrade'
    }
    Snapshot-Data $data $snap

    Log "== server ($ServerMode): in-place upgrade (new package, same /D) =="
    Invoke-Setup $new ($installArgs + $dir) 'server upgrade'
    Test-ServerInstalled $dir $new 'upgraded'
    [void](Wait-Health $port)
    Assert-Sentinel $data 'server upgraded data'
    Log "  .server-build = $(Get-Content -LiteralPath (Join-Path $data '.server-build') -Raw)"
    if ($old -ne $new) {
        $backupRoot = if ($ServerMode -eq 'Service') { Join-Path $root 'backups' } else { $env:QIMU_BACKUP_DIR }
        $snaps = @(Get-ChildItem -LiteralPath $backupRoot -Directory -Filter 'pre-upgrade-*' `
            -ErrorAction SilentlyContinue | Where-Object { $_.Name -notlike '*.partial' })
        Assert-True ($snaps.Count -ge 1) "server upgrade pre-upgrade snapshot under $backupRoot"
    }

    Log "== server ($ServerMode): silent uninstall (data must be retained) =="
    if ($ServerMode -eq 'Console') {
        # Known gap: the uninstaller only removes the Windows
        # service; a running console server is not stopped (exe is
        # deleted /REBOOTOK). Stop it here and log the workaround.
        Log '  WARN: stopping console server manually; uninstaller does not do this'
        Stop-ProcessesUnder $dir 'before uninstall'
    }
    Invoke-Uninstall $dir 'server'
    Assert-NoFile (Join-Path $dir 'qimu-server.exe') 'server exe'
    Assert-RegistryRemoved 'QimuServer' 'server'
    if ($ServerMode -eq 'Service') {
        Assert-True ($null -eq (Get-Service -Name QimuServer -ErrorAction SilentlyContinue)) `
            'server Windows service removed'
    } else {
        $run = Get-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' `
            -Name QimuServer -ErrorAction SilentlyContinue
        Assert-True ($null -eq $run) 'server HKCU Run autostart removed'
    }
    Assert-File (Join-Path $data 'qimu.db') 'server database retained after uninstall'
    Assert-Sentinel $data 'server after uninstall'
    Remove-Item -LiteralPath (Join-Path $dir 'uninstall.exe') -Force -ErrorAction SilentlyContinue

    Log "== server ($ServerMode): rollback install (old package + pre-upgrade data) =="
    Restore-Data $snap $data
    Invoke-Setup $old ($installArgs + $dir) 'server rollback install'
    Test-ServerInstalled $dir $old 'rollback'
    [void](Wait-Health $port)
    Assert-Sentinel $data 'server rollback data'

    Log "== server ($ServerMode): final uninstall =="
    if ($ServerMode -eq 'Console') { Stop-ProcessesUnder $dir 'before final uninstall' }
    Invoke-Uninstall $dir 'server final'
    Assert-NoFile (Join-Path $dir 'qimu-server.exe') 'server exe (final)'
    Assert-RegistryRemoved 'QimuServer' 'server (final)'
    Assert-File (Join-Path $data 'qimu.db') 'server database retained after final uninstall'
    Assert-Sentinel $data 'server after final uninstall'
    Remove-Item -LiteralPath (Join-Path $dir 'uninstall.exe') -Force -ErrorAction SilentlyContinue
    Log "  server data retained at: $data"
}

# ---------------------------------------------------------------- main
function Test-Preconditions {
    if (-not $SkipClient -and -not $ClientSetupNew) { throw 'USAGE: -ClientSetupNew required (or -SkipClient)' }
    if (-not $SkipServer -and -not $ServerSetupNew) { throw 'USAGE: -ServerSetupNew required (or -SkipServer)' }
    foreach ($s in @($ClientSetupNew, $ClientSetupOld, $ServerSetupNew, $ServerSetupOld)) {
        if ($s -and -not (Test-Path -LiteralPath $s -PathType Leaf)) { throw "USAGE: setup not found: $s" }
    }
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $admin = (New-Object Security.Principal.WindowsPrincipal($id)).IsInRole(
        [Security.Principal.WindowsBuiltInRole]::Administrator)
    if (-not $admin) { throw 'USAGE: run elevated; both installers RequestExecutionLevel admin' }
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'USAGE: 64-bit Windows required' }
    # Refuse to clobber a real installation outside -WorkRoot.
    if ($TestDefaultInstallDir -and (Get-RegValue 'Software\QimuClient' 'InstallDir')) {
        throw 'USAGE: -TestDefaultInstallDir requires no existing client install'
    }
    foreach ($key in 'QimuClient', 'QimuServer') {
        $existing = Get-RegValue "Software\$key" 'InstallDir'
        if ($existing -and -not $existing.Value.StartsWith($WorkRoot, [StringComparison]::OrdinalIgnoreCase)) {
            if (-not $Force) {
                throw "USAGE: existing $key install at $($existing.Value) is outside -WorkRoot; refusing (use -Force on a disposable machine)"
            }
            Log "WARN: -Force: existing $key install at $($existing.Value) will be uninstalled/replaced"
        }
    }
    if (-not $SkipServer -and $ServerMode -eq 'Service') {
        $listener = Get-NetTCPConnection -State Listen -LocalPort 8730 -ErrorAction SilentlyContinue
        $svc = Get-Service -Name QimuServer -ErrorAction SilentlyContinue
        if ($listener -and -not $svc) { throw 'USAGE: port 8730 already in use by a non-Qimu process' }
    }
}

function Invoke-PreClean {
    # Idempotency: remove leftovers of a previous run of this script.
    foreach ($sub in 'client', 'server') {
        $dir = Join-Path $WorkRoot $sub
        Stop-ProcessesUnder $dir 'pre-clean'
        if (Test-Path -LiteralPath (Join-Path $dir 'uninstall.exe')) {
            Log "pre-clean: uninstalling previous $sub under $dir"
            try { Invoke-Uninstall $dir "pre-clean $sub" } catch { Log "WARN: pre-clean uninstall $sub: $_" }
        }
    }
    $svc = Get-Service -Name QimuServer -ErrorAction SilentlyContinue
    if ($svc) {
        $rec = Get-CimInstance Win32_Service -Filter "Name='QimuServer'"
        if ($rec.PathName -like "*$WorkRoot*" -or $Force) {
            Log 'pre-clean: stopping/removing leftover QimuServer service'
            Stop-Service QimuServer -ErrorAction SilentlyContinue
            & "$env:WINDIR\System32\sc.exe" delete QimuServer | Out-Null
            Start-Sleep -Seconds 2
        }
    }
    # Service data root: purge only our own marked leftovers.
    $root = Join-Path $env:ProgramData 'QimuServer'
    if (Test-Path -LiteralPath (Join-Path $root '.install-smoke-marker')) {
        Log "pre-clean: removing marked smoke data root $root"
        Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
    }
    foreach ($sub in 'client', 'server', 'client-data', 'server-data', 'server-root',
                     'server-backups', 'client-data-snapshot', 'server-data-snapshot') {
        $p = Join-Path $WorkRoot $sub
        if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p -Recurse -Force -ErrorAction SilentlyContinue }
    }
}

try {
    New-Item -ItemType Directory -Force -Path $WorkRoot | Out-Null
    $script:LogFile = Join-Path $WorkRoot 'install-smoke.log'
    Log "qimu windows install smoke; WorkRoot=$WorkRoot ServerMode=$ServerMode token=$script:Token"
    Test-Preconditions
    Invoke-PreClean

    if ($TestDefaultInstallDir -and -not $SkipClient) {
        try { Invoke-DefaultDirProbe; Log 'DEFAULT-DIR PROBE: PASS' }
        catch { $script:Failures += "default-dir: $_"; Log "DEFAULT-DIR PROBE: FAIL: $_" }
    }
    if (-not $SkipClient) {
        try { Invoke-ClientSuite; Log 'CLIENT SUITE: PASS' }
        catch { $script:Failures += "client: $_"; Log "CLIENT SUITE: FAIL: $_" }
    }
    if (-not $SkipServer) {
        try { Invoke-ServerSuite; Log 'SERVER SUITE: PASS' }
        catch { $script:Failures += "server: $_"; Log "SERVER SUITE: FAIL: $_" }
    }

    if ($PurgeData) {
        Log 'purging smoke data (-PurgeData)'
        $root = Join-Path $env:ProgramData 'QimuServer'
        if (Test-Path -LiteralPath (Join-Path $root '.install-smoke-marker')) {
            Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
        }
        Get-ChildItem -LiteralPath $WorkRoot -Exclude 'install-smoke.log' |
            Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
    } else {
        Log "smoke data retained under $WorkRoot (and %ProgramData%\QimuServer in Service mode); pass -PurgeData to delete"
    }

    if ($script:Failures.Count -gt 0) {
        Log "RESULT: FAIL ($($script:Failures.Count)): $($script:Failures -join '; ')"
        exit 1
    }
    Log 'RESULT: PASS'
    exit 0
} catch {
    Log "RESULT: ERROR: $_"
    if ("$_" -like 'USAGE:*') { exit 2 }
    exit 1
}
