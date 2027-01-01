# Installs the Torcho app on Windows, and herdr-core if there's none yet:
#
#   powershell -c "irm https://github.com/gongshangzheng/torcho-app/raw/master/distribution/install.ps1 | iex"
#
# The app into %LOCALAPPDATA%\Programs\torcho-app (added to your PATH for
# `torcho-app`), Torcho in the Start menu. The core, with its own installer,
# only if none is there yet; the app keeps it current after that. Running it
# again updates the app (an open one keeps running until it quits). No admin
# needed. HERDR_RELEASES_URL and TORCHO_RELEASES_URL point elsewhere (tests).

# Its own scope: under `irm | iex` it would otherwise set the caller's variables.
& {
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

# throw, not exit: under `irm | iex`, exit would close the person's window.
function Fail($why) { throw "torcho: $why" }

$releases = if ($env:HERDR_RELEASES_URL) { $env:HERDR_RELEASES_URL.TrimEnd("/") } else { "https://github.com/gongshangzheng/torcho-app" }
$coreReleases = if ($env:TORCHO_RELEASES_URL) { $env:TORCHO_RELEASES_URL.TrimEnd("/") } else { "https://github.com/gongshangzheng/torcho-core/releases" }
$arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
if ($arch -ne "AMD64") { Fail "no build for $arch Windows yet (x64 only)" }
if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) { Fail "LOCALAPPDATA is unavailable" }
if ([string]::IsNullOrWhiteSpace($env:SystemRoot)) { Fail "SystemRoot is unavailable" }
$dir = Join-Path $env:LOCALAPPDATA "Programs\torcho-app"
$target = "windows-x86_64"
# Windows' own tar: Git Bash's, often first on PATH, takes C:\ for a remote host.
$tar = Join-Path $env:SystemRoot "System32\tar.exe"
if (-not (Get-Command curl.exe -ErrorAction SilentlyContinue) -or -not (Test-Path -LiteralPath $tar -PathType Leaf)) {
    Fail "needs curl.exe and tar.exe (Windows 10 1803 or newer)"
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) "torcho-install-$PID"
New-Item -ItemType Directory -Force $tmp | Out-Null
try {
    curl.exe -fsSL "$releases/app/latest.json" -o "$tmp\latest.json"
    if ($LASTEXITCODE) { Fail "cannot reach $releases" }
    $m = Get-Content -Raw "$tmp\latest.json" | ConvertFrom-Json
    $t = $m.targets.$target
    if (-not $t.url -or -not $t.sha256) { Fail "no build for $target yet" }
    if ([string]::IsNullOrWhiteSpace($m.version)) { Fail "manifest is missing version" }
    if ($t.sha256 -notmatch '^[0-9a-fA-F]{64}$') { Fail "manifest checksum is invalid" }

    # Tells the release server's download counter a new install from a
    # reinstall; the file is the same either way. Only plain URLs on the
    # release server in use are marked: one with a query or fragment (a
    # mirror's signed URL) is fetched exactly as the manifest gives it.
    $src = if (Test-Path -LiteralPath $dir) { "reinstall" } else { "install" }
    $plain = $t.url.StartsWith("$releases/", [StringComparison]::Ordinal) -and $t.url.IndexOfAny([char[]]"?#") -lt 0
    $download = if ($plain) { "$($t.url)?src=$src" } else { $t.url }

    Write-Host "Installing Torcho $($m.version) for $target..."
    curl.exe -fsSL $download -o "$tmp\app.tar.gz"
    if ($LASTEXITCODE) { Fail "download failed: $($t.url)" }
    # .NET, not Get-FileHash: that one fails when PowerShell 7 starts 5.1.
    $stream = [IO.File]::OpenRead("$tmp\app.tar.gz")
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $got = -join ($sha.ComputeHash($stream) | ForEach-Object { $_.ToString("x2") }) } finally { $sha.Dispose(); $stream.Close() }
    if ($got -ne $t.sha256) { Fail "the download is damaged (checksum mismatch); try again" }
    $entries = @(& $tar -tzf "$tmp\app.tar.gz")
    if ($LASTEXITCODE) { Fail "cannot inspect the download" }
    foreach ($entry in $entries) {
        $relative = $entry -replace '\\', '/'
        if ($relative -match '^(?:/|[A-Za-z]:/)' -or
            $relative.Contains(':') -or
            ($relative -split '/' | Where-Object { $_ -eq '..' }) -or
            -not ($relative -eq "torcho-app" -or $relative.StartsWith("torcho-app/"))) {
            Fail "the download contains an unsafe archive path"
        }
    }
    & $tar -xzf "$tmp\app.tar.gz" -C $tmp
    if ($LASTEXITCODE) { Fail "cannot unpack the download" }
    $staged = "$tmp\torcho-app"
    if (-not (Test-Path -LiteralPath $staged -PathType Container)) {
        Fail "the download holds no complete app"
    }
    if ((Get-Item -LiteralPath $staged -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        Fail "the download contains a link or reparse point"
    }
    if (-not (Test-Path -LiteralPath "$staged\torcho-app.exe" -PathType Leaf) -or -not (Test-Path -LiteralPath "$staged\uninstall.ps1" -PathType Leaf)) {
        Fail "the download holds no complete app"
    }
    $stagedRoot = [IO.Path]::GetFullPath($staged).TrimEnd('\', '/')
    foreach ($item in Get-ChildItem -LiteralPath $staged -Recurse -Force) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            Fail "the download contains a link or reparse point"
        }
        $itemPath = [IO.Path]::GetFullPath($item.FullName).TrimEnd('\', '/')
        if ($itemPath -ne $stagedRoot -and -not $itemPath.StartsWith("$stagedRoot\", [StringComparison]::OrdinalIgnoreCase)) {
            Fail "the download contains an unsafe extracted path"
        }
    }

    # Registration tools, registry access, and the replacement name are prepared
    # before the current install can change. There is no rollback after promotion.
    $powershell = Join-Path $env:SystemRoot "System32\WindowsPowerShell\v1.0\powershell.exe"
    if (-not (Test-Path -LiteralPath $powershell -PathType Leaf)) { Fail "Windows PowerShell is unavailable" }
    $uninstallParent = "Software\Microsoft\Windows\CurrentVersion\Uninstall"
    $shortcut = $null
    $menu = $null
    $envCheck = $null
    $uninstallCheck = $null
    try {
        $programs = [Environment]::GetFolderPath("Programs")
        if ([string]::IsNullOrWhiteSpace($programs) -or -not (Test-Path -LiteralPath $programs -PathType Container)) { throw "Start menu folder is unavailable" }
        if ([string]::IsNullOrWhiteSpace($env:USERPROFILE)) { throw "USERPROFILE is unavailable" }
        $menu = Join-Path $programs "Torcho.lnk"
        $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($menu)
        $envCheck = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment", $true)
        if (-not $envCheck) { throw "user Environment registry key is unavailable" }
        $uninstallCheck = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($uninstallParent, $true)
        if (-not $uninstallCheck) {
            $uninstallCheck = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\Microsoft\Windows\CurrentVersion", $true)
            if (-not $uninstallCheck) { throw "user Uninstall registry key is unavailable" }
        }
    } catch {
        Fail "cannot prepare registration: $_"
    } finally {
        if ($envCheck) { $envCheck.Close() }
        if ($uninstallCheck) { $uninstallCheck.Close() }
    }
    $installId = [Guid]::NewGuid().ToString("N")
    $replaced = "$dir.replaced-$installId"
    $installRoot = [IO.Path]::GetFullPath($dir).TrimEnd('\', '/')
    $pathRoot = [IO.Path]::GetPathRoot($installRoot).TrimEnd('\', '/')
    if (-not $installRoot -or $installRoot -eq $pathRoot) { Fail "invalid install destination: $dir" }
    $installParent = Split-Path -Path $installRoot -Parent
    if (-not $installParent -or $installParent.TrimEnd('\', '/') -eq $pathRoot) { Fail "invalid install destination parent: $dir" }
    $hadPrior = Test-Path -LiteralPath $dir
    if ($hadPrior) {
        if (-not (Test-Path -LiteralPath $dir -PathType Container)) {
            Fail "cannot prepare replacement: $dir is not a directory"
        }
        $marker = Join-Path $installRoot ".torcho-owned-staging"
        $wroteMarker = $false
        try {
            [IO.File]::WriteAllText(
                $marker,
                "product=torcho-app`ninstall_root=$installRoot`nstaging_id=$installId",
                (New-Object Text.UTF8Encoding($false))
            )
            $wroteMarker = $true
            Rename-Item -LiteralPath $dir -NewName (Split-Path $replaced -Leaf)
        } catch {
            if ($wroteMarker -and (Test-Path -LiteralPath $dir) -and (Test-Path -LiteralPath $marker)) {
                Remove-Item -LiteralPath $marker -Force -ErrorAction SilentlyContinue
            }
            Fail "cannot prepare replacement: $_"
        }
    } elseif (-not (Test-Path -LiteralPath $installParent -PathType Container)) {
        try {
            New-Item -ItemType Directory -Path $installParent -Force | Out-Null
        } catch {
            Fail "cannot prepare install directory: $_"
        }
    }
    $uninstaller = Join-Path $dir "uninstall.ps1"
    $cleanupFirstInstall = {
        if (-not $hadPrior -and (Test-Path -LiteralPath $dir)) {
            if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
                & $powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $uninstaller -Quiet | Out-Null
                if ($LASTEXITCODE) {
                    return $LASTEXITCODE
                }
            }
            Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
        }
        return 0
    }
    try {
        Move-Item -LiteralPath $staged -Destination $dir
    } catch {
        $moveErr = $_
        if ($hadPrior) { Fail "cannot replace installation; previous files remain at ${replaced}: $moveErr" }
        $cleanupExit = & $cleanupFirstInstall
        if ($cleanupExit) { Fail "cannot replace installation; cleanup failed (exit $cleanupExit); residual files remain at ${dir}: $moveErr" }
        if (Test-Path -LiteralPath $dir) { Fail "cannot replace installation; residual files remain at ${dir}: $moveErr" }
        Fail "cannot replace installation: $moveErr"
    }
    & $powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $uninstaller -RegisterVersion $m.version
    if ($LASTEXITCODE) {
        $registerExit = $LASTEXITCODE
        # A failed first install returns to Absent. An existing install keeps
        # its retry entry: there is no rollback and no backup.
        $cleanupExit = & $cleanupFirstInstall
        if ($hadPrior) { Fail "could not register the installation (exit $registerExit); previous files remain at $replaced" }
        if ($cleanupExit) { Fail "could not register the installation (exit $registerExit); cleanup failed (exit $cleanupExit); residual files remain at $dir" }
        if (Test-Path -LiteralPath $dir) { Fail "could not register the installation (exit $registerExit); residual files remain at $dir" }
        Fail "could not register the installation (exit $registerExit)"
    }
    if ($hadPrior) {
        # A still-running app keeps this renamed folder alive. It is not a
        # rollback source; uninstall cleanup is the only owner of the marker.
        Write-Warning "Previous install files remain at $replaced until the old app quits or uninstall removes them."
    }

    $exe = Join-Path $dir "torcho-app.exe"

    $key = $null
    try {
        $shortcut.TargetPath = $exe
        $shortcut.WorkingDirectory = $env:USERPROFILE
        $shortcut.Description = "Terminals and coding agents that keep running"
        $shortcut.Save()

        # The raw user PATH, so %VARIABLES% in it stay unexpanded and keep their type.
        $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment", $true)
        if (-not $key) { throw "user Environment registry key is unavailable" }
        $raw = [string]$key.GetValue("Path", "", [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $listed = $raw -split ";" | Where-Object { $_.Trim().TrimEnd('\', '/') -ieq $dir.TrimEnd('\', '/') }
        if (-not $listed) {
            $kind = if ($key.GetValueNames() -contains "Path") { $key.GetValueKind("Path") } else { [Microsoft.Win32.RegistryValueKind]::ExpandString }
            $key.SetValue("Path", $(if ($raw) { "$($raw.TrimEnd(';'));$dir" } else { $dir }), $kind)
            # Setting any user variable tells running programs the environment changed.
            [Environment]::SetEnvironmentVariable("HERDR_INSTALLING", "1", "User")
            [Environment]::SetEnvironmentVariable("HERDR_INSTALLING", $null, "User")
        }
    } catch {
        $finishErr = $_
        $cleanupExit = & $cleanupFirstInstall
        if ($hadPrior) { Fail "could not finish registration; previous files remain at ${replaced}: $finishErr" }
        if ($cleanupExit) { Fail "could not finish registration; cleanup failed (exit $cleanupExit); residual files remain at ${dir}: $finishErr" }
        if (Test-Path -LiteralPath $dir) { Fail "could not finish registration; residual files remain at ${dir}: $finishErr" }
        Fail "could not finish registration: $finishErr"
    } finally {
        if ($key) { $key.Close() }
    }
    if (($env:Path -split ";") -notcontains $dir) { $env:Path += ";$dir" }

    # The core: installed only if there's none yet. One that's already there
    # is left alone; the app updates it.
    $core = Join-Path $env:LOCALAPPDATA "Programs\herdr-core\herdr-core.exe"
    if (-not (Test-Path $core) -and -not (Get-Command herdr-core -ErrorAction SilentlyContinue)) {
        $previousCoreReleases = $env:TORCHO_RELEASES_URL
        try {
            $env:TORCHO_RELEASES_URL = $coreReleases
            Invoke-RestMethod "$coreReleases/latest/download/install.ps1" | Invoke-Expression
        } catch {
            Write-Host "herdr-core didn't install; Torcho will offer it when it opens."
        } finally {
            if ($null -eq $previousCoreReleases) {
                Remove-Item Env:TORCHO_RELEASES_URL -ErrorAction SilentlyContinue
            } else {
                $env:TORCHO_RELEASES_URL = $previousCoreReleases
            }
        }
    }

    Write-Host "Torcho is installed. Open it from the Start menu, or run: torcho-app"
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
}
