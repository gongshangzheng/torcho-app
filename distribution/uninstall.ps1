param([switch]$Quiet, [string]$RegisterVersion)

$herdrUninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\Torcho'

function Register-TorchoUninstall($Destination, $Version, $RegistryPath = $herdrUninstallKey) {
    $shell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    $uninstall = '"' + $shell + '" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $Destination 'uninstall.ps1') + '"'
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey($RegistryPath)
    try {
        $key.SetValue('DisplayName', 'Torcho')
        $key.SetValue('DisplayVersion', $Version)
        $key.SetValue('Publisher', 'Torcho, Inc.')
        $key.SetValue('InstallLocation', $Destination)
        $key.SetValue('DisplayIcon', '"' + (Join-Path $Destination 'torcho-app.exe') + '",0')
        $key.SetValue('UninstallString', $uninstall)
        $key.SetValue('QuietUninstallString', $uninstall + ' -Quiet')
        $key.SetValue('NoModify', 1)
        $key.SetValue('NoRepair', 1)
    } finally {
        $key.Close()
    }
}

function Get-TorchoInstallArtifacts($Destination) {
    if ([string]::IsNullOrWhiteSpace($Destination)) { return }
    $destinationPath = [IO.Path]::GetFullPath($Destination).TrimEnd('\', '/')
    if (-not $destinationPath -or $destinationPath -eq [IO.Path]::GetPathRoot($destinationPath).TrimEnd('\', '/')) { return }
    $parent = Split-Path -Path $destinationPath -Parent
    if (-not $parent -or -not (Test-Path -LiteralPath $parent)) { return }
    $artifacts = @()
    if (Test-Path -LiteralPath $destinationPath) { $artifacts += Get-Item -LiteralPath $destinationPath -Force }
    $artifacts += Get-ChildItem -LiteralPath $parent -Force -Directory | Where-Object {
        Test-TorchoOwnedStaging $_ $destinationPath
    }
    $artifacts
}

function Test-TorchoOwnedStaging($Directory, $DestinationPath) {
    $directoryPath = [IO.Path]::GetFullPath($Directory.FullName).TrimEnd('\', '/')
    if ($directoryPath -eq $DestinationPath) { return $false }
    if ((Split-Path -Path $directoryPath -Parent) -ne (Split-Path -Path $DestinationPath -Parent)) { return $false }
    if ($Directory.Name -notmatch '^torcho-app\.replaced-[0-9a-f]{32}$') { return $false }

    $marker = Join-Path $Directory.FullName '.torcho-owned-staging'
    if (-not (Test-Path -LiteralPath $marker -PathType Leaf)) { return $false }
    $values = @{}
    foreach ($line in Get-Content -LiteralPath $marker -Encoding UTF8) {
        $separator = $line.IndexOf('=')
        if ($separator -lt 1) { return $false }
        $values[$line.Substring(0, $separator)] = $line.Substring($separator + 1)
    }
    if ($values['product'] -ne 'torcho-app' -or -not $values['install_root'] -or -not $values['staging_id']) { return $false }
    $values['install_root'].TrimEnd('\', '/') -eq $DestinationPath -and
        $values['staging_id'] -match '^[0-9a-f]{32}$' -and
        $Directory.Name -eq "torcho-app.replaced-$($values['staging_id'])"
}

function Remove-TorchoUserPath($Destination, $RegistryPath) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($RegistryPath, $true)
    if (-not $key) { return }
    try {
        $raw = $key.GetValue('Path', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        if ($raw -isnot [string]) { return }
        $kept = ($raw -split ';' | Where-Object { $_.Trim().TrimEnd('\') -ine $Destination.TrimEnd('\') }) -join ';'
        if ($kept -cne $raw) {
            $key.SetValue('Path', $kept, $key.GetValueKind('Path'))
            # Notify Explorer and other applications without rewriting their PATH.
            [Environment]::SetEnvironmentVariable('HERDR_INSTALLING', '1', 'User')
            [Environment]::SetEnvironmentVariable('HERDR_INSTALLING', $null, 'User')
        }
    } finally {
        $key.Close()
    }
}

function Remove-TorchoApp($Destination, $Menu, $RegistryPath, $EnvironmentPath) {
    if ([string]::IsNullOrWhiteSpace($Destination)) { throw "Invalid install destination." }
    $destinationPath = [IO.Path]::GetFullPath($Destination).TrimEnd('\', '/')
    if (-not $destinationPath -or $destinationPath -eq [IO.Path]::GetPathRoot($destinationPath).TrimEnd('\', '/')) {
        throw "Invalid install destination: $Destination"
    }
    $dirs = @($destinationPath) + @(Get-TorchoInstallArtifacts $destinationPath | Where-Object PSIsContainer | ForEach-Object { $_.FullName.TrimEnd('\', '/') })
    foreach ($process in Get-Process -Name 'torcho-app' -ErrorAction SilentlyContinue) {
        $path = $process.Path
        if (-not $path) { continue }
        $processDir = Split-Path -Path $path -Parent
        if (-not $processDir -or $processDir.TrimEnd('\', '/') -notin $dirs) { continue }
        if ($process.CloseMainWindow() -and $process.WaitForExit(3000)) { continue }
        if (-not $process.HasExited) {
            try { $process.Kill() }
            catch { if (-not $process.HasExited) { throw } }
            if (-not $process.WaitForExit(5000)) { throw "Torcho did not quit (PID $($process.Id))." }
        }
    }

    # Closing the app can apply an update. Enumerate again after it exits.
    # Remove the app binary and staging folders before unregistering so a failed
    # uninstall keeps its Installed Apps entry and uninstall.ps1 for retry.
    foreach ($artifact in Get-TorchoInstallArtifacts $destinationPath | Where-Object { $_.FullName.TrimEnd('\', '/') -ne $destinationPath }) {
        Remove-Item -LiteralPath $artifact.FullName -Recurse -Force
    }
    if (Test-Path -LiteralPath $destinationPath) {
        foreach ($item in Get-ChildItem -LiteralPath $destinationPath -Force | Where-Object Name -ne 'uninstall.ps1') {
            Remove-Item -LiteralPath $item.FullName -Recurse -Force
        }
    }

    if ($Menu -and (Test-Path -LiteralPath $Menu)) {
        Remove-Item -LiteralPath $Menu -Force
    }
    Remove-TorchoUserPath $destinationPath $EnvironmentPath
    [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($RegistryPath, $false)

    if (Test-Path -LiteralPath $destinationPath) {
        Remove-Item -LiteralPath $destinationPath -Recurse -Force
    }
}

# The source installer and tests use these functions without running removal.
if ($MyInvocation.InvocationName -eq '.') { return }
$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\torcho-app'
if ($RegisterVersion) {
    Register-TorchoUninstall $dir $RegisterVersion
    return
}

# Windows won't remove a directory while it's a process's working directory.
Set-Location -LiteralPath ([IO.Path]::GetTempPath())
[IO.Directory]::SetCurrentDirectory((Get-Location).ProviderPath)
$programs = [Environment]::GetFolderPath('Programs')
$menu = if ($programs) { Join-Path $programs 'Torcho.lnk' }
try {
    Remove-TorchoApp $dir $menu $herdrUninstallKey 'Environment'
    if (-not $Quiet) {
        Write-Host 'Torcho was uninstalled. herdr-core is still installed so your terminals can keep running. To remove it too, close your terminals and delete %LOCALAPPDATA%\Programs\herdr-core.'
    }
} catch {
    if (-not $Quiet) {
        Write-Host "Could not uninstall Torcho: $_"
        if ([Environment]::UserInteractive) {
            try { Read-Host 'Press Enter to close' | Out-Null } catch {}
        }
    }
    throw
}
