param([Parameter(Mandatory=$true)][string]$InstallDir, [ValidateSet('Install','Stop','Remove')][string]$Action = 'Install', [switch]$ServiceMode)
$ErrorActionPreference = 'Stop'
$exe = Join-Path $InstallDir 'qimu-server.exe'
$service = Get-Service -Name QimuServer -ErrorAction SilentlyContinue
if ($service) {
    $record = Get-CimInstance Win32_Service -Filter "Name='QimuServer'"
    if ($record.PathName -ne ('"' + $exe + '" --service')) { throw "QimuServer belongs to another installation." }
}
$root = Join-Path $env:ProgramData 'QimuServer'
if ($Action -ne 'Remove') {
    if (!$service -and $ServiceMode) {
        if ($env:QIMU_SERVER_DATA_DIR -or $env:QIMU_PORT -or $env:QIMU_ADMIN_PASSWORD) {
            throw 'Service mode requires machine defaults. Use console mode for custom settings.'
        }
        # First service creation must not silently open an empty
        # database when console-mode data already exists elsewhere:
        # refuse and name the old location instead of migrating
        # automatically. (This file stays pure ASCII for Windows
        # PowerShell 5.1, so the Chinese folder name below is built
        # from code points.)
        if (!(Test-Path -LiteralPath (Join-Path $root 'data\qimu.db'))) {
            $legacyData = @(
                (Join-Path $InstallDir 'qimu-data\qimu.db'),
                (Join-Path $env:ProgramData ((-join [char[]](0x542F, 0x5E55)) + '\data\qimu.db')),
                (Join-Path $env:USERPROFILE '.qimu\server-data\qimu.db')
            ) | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
            if ($legacyData) {
                throw "Existing Qimu data found at $legacyData, but service mode would start with an empty database under $root\data. Refusing to create the service; migrate the old data first or keep using console mode."
            }
        }
        if ((Test-Path -LiteralPath $root) -and
            ((Get-Item -LiteralPath $root).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Invalid data directory'
        }
    } elseif (!$service -and !$env:QIMU_SERVER_DATA_DIR -and
        (Test-Path -LiteralPath (Join-Path $root 'data\qimu.db'))) {
        throw "Existing service database found under $root\data. Reinstall with /SERVICE or explicitly configure QIMU_SERVER_DATA_DIR."
    }

    # Use the port seen by the server process, even when the installer
    # account has a different per-user environment.
    $configuredPort = $env:QIMU_PORT
    if ($service) {
        $configuredPort = [Environment]::GetEnvironmentVariable('QIMU_PORT', 'Machine')
        $settings = Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\QimuServer'
        foreach ($setting in $settings.Environment) {
            if ($setting -match '^QIMU_PORT=(.+)$') { $configuredPort = $Matches[1] }
        }
    }
    if ($configuredPort -and $configuredPort -notmatch '^[0-9]+$') {
        throw 'QIMU_PORT must be a decimal integer.'
    }
    $port = if ($configuredPort) { [int]$configuredPort } else { 8730 }
    if ($port -lt 1 -or $port -gt 65535) { throw 'QIMU_PORT must be between 1 and 65535.' }
}
if ($Action -ne 'Install') {
    if ($Action -eq 'Stop') {
        # Upgrade prechecks, before stopping anything or replacing
        # files: a disabled service or a third-party listener on
        # the target port would otherwise surface only after the
        # new binaries are in place, with no rollback. Remove is
        # exempt: uninstall must never be blocked by either.
        if ($service -and $record.StartMode -eq 'Disabled') {
            throw 'QimuServer service is disabled. Set its startup type to Automatic or Manual, or uninstall it, then retry.'
        }
        $servicePid = if ($service) { $record.ProcessId } else { 0 }
        $listeners = @(Get-NetTCPConnection -State Listen -LocalPort $port -ErrorAction SilentlyContinue)
        foreach ($ownerPid in @($listeners | Select-Object -ExpandProperty OwningProcess -Unique)) {
            if ($servicePid -gt 0 -and $ownerPid -eq $servicePid) { continue }
            $owner = Get-Process -Id $ownerPid -ErrorAction SilentlyContinue
            $ownerPath = $null
            if ($owner) { try { $ownerPath = $owner.Path } catch {} }
            # The old console instance of this installation may
            # still hold the port here; the installer asks the user
            # to close it before replacing files, so it is not a
            # third-party conflict.
            if ($ownerPath -and $ownerPath -eq $exe) { continue }
            $ownerName = if ($owner) { $owner.ProcessName } else { 'unknown' }
            throw "Port $port is already in use by $ownerName (PID $ownerPid), not by QimuServer. Free the port or change QIMU_PORT, then retry."
        }
    }
    if ($service) {
        if ($service.Status -ne "Stopped") { Stop-Service QimuServer -ErrorAction Stop }
        $service.WaitForStatus('Stopped', [TimeSpan]::FromSeconds(90))
        if ($Action -eq 'Remove') {
            & "$env:WINDIR\System32\sc.exe" delete QimuServer
            if ($LASTEXITCODE -ne 0) { throw 'Cannot remove QimuServer' }
        }
    }
    return
}
if ($service -or $ServiceMode) {
    if (!$service) {
        if (Test-Path -LiteralPath $root) {
            if ((Get-Item -LiteralPath $root).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Invalid data directory' }
        } else {
            New-Item -ItemType Directory -Path $root | Out-Null
        }
        & "$env:WINDIR\System32\icacls.exe" $root /inheritance:r /grant:r '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-18:(OI)(CI)F' '*S-1-5-19:(OI)(CI)M'
        if ($LASTEXITCODE -ne 0) { throw 'Cannot restrict service directory access' }
        $bin = '"' + $exe + '" --service'
        & "$env:WINDIR\System32\sc.exe" create QimuServer binPath= $bin.Replace('"','\"') start= auto obj= 'NT AUTHORITY\LocalService'
        if ($LASTEXITCODE -ne 0) { throw 'Cannot create QimuServer' }
        New-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Services\QimuServer' -Name Environment -PropertyType MultiString -Value @("QIMU_SERVER_DATA_DIR=$root\data","QIMU_BACKUP_DIR=$root\backups") -Force | Out-Null
    }
    # Remove the console autostart as soon as the service exists,
    # not after the health check. Once the service is created its
    # database lives under $root\data, which a console start does
    # not know about: a leftover Run entry would open a second,
    # empty database at the next logon (split-brain), so it is
    # never a usable fallback. The genuine fallback case --
    # creation refused because console data exists elsewhere --
    # throws during validation above, before this point, and
    # keeps the Run entry. A health-check failure from here is
    # reported to the installer instead.
    Remove-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name QimuServer -ErrorAction SilentlyContinue
    Start-Service QimuServer
    $serverPid = (Get-CimInstance Win32_Service -Filter "Name='QimuServer'").ProcessId
} else {
    $proc = Start-Process -FilePath $exe -WorkingDirectory $InstallDir -PassThru
    $serverPid = $proc.Id
}
$deadline = (Get-Date).AddSeconds(90)
while ((Get-Date) -lt $deadline) {
    if (!(Get-Process -Id $serverPid -ErrorAction SilentlyContinue)) { throw 'QimuServer exited during startup' }
    try {
        $reply = Invoke-RestMethod -Uri "http://127.0.0.1:$port/health" -TimeoutSec 2
        if ($reply.service -eq 'qimu-server' -and $reply.status -eq 'ok' -and
            (Get-NetTCPConnection -State Listen -LocalPort $port -OwningProcess $serverPid -ErrorAction SilentlyContinue)) {
            exit 0
        }
    } catch {}
    Start-Sleep -Milliseconds 700
}
throw "Server failed health check on port $port. Check startup-error.txt or the console."
