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
$dir = Join-Path $env:LOCALAPPDATA "Programs\torcho-app"
$arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
if ($arch -ne "AMD64") { Fail "no build for $arch Windows yet (x64 only)" }
$target = "windows-x86_64"
# Windows' own tar: Git Bash's, often first on PATH, takes C:\ for a remote host.
$tar = Join-Path $env:SystemRoot "System32\tar.exe"
if (-not (Get-Command curl.exe -ErrorAction SilentlyContinue) -or -not (Test-Path $tar)) {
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

    # Tells the release server's download counter a new install from a
    # reinstall; the file is the same either way. Only plain URLs on the
    # release server in use are marked: one with a query or fragment (a
    # mirror's signed URL) is fetched exactly as the manifest gives it.
    $src = if (Test-Path $dir) { "reinstall" } else { "install" }
    $plain = $t.url.StartsWith("$releases/", [StringComparison]::Ordinal) -and $t.url.IndexOfAny([char[]]"?#") -lt 0
    $download = if ($plain) { "$($t.url)?src=$src" } else { $t.url }

    Write-Host "Installing Torcho $($m.version) for $target..."
    curl.exe -fsSL $download -o "$tmp\app.tar.gz"
    if ($LASTEXITCODE) { Fail "download failed: $($t.url)" }
    # .NET, not Get-FileHash: that one fails when PowerShell 7 starts 5.1.
    $stream = [IO.File]::OpenRead("$tmp\app.tar.gz")
    try { $got = -join ([Security.Cryptography.SHA256]::Create().ComputeHash($stream) | ForEach-Object { $_.ToString("x2") }) } finally { $stream.Close() }
    if ($got -ne $t.sha256) { Fail "the download is damaged (checksum mismatch); try again" }
    $entries = @(& $tar -tzf "$tmp\app.tar.gz")
    if ($LASTEXITCODE) { Fail "cannot inspect the download" }
    foreach ($entry in $entries) {
        $relative = $entry -replace '\\', '/'
        if ($relative -match '^(?:/|[A-Za-z]:/)' -or
            ($relative -split '/' | Where-Object { $_ -eq '..' }) -or
            -not ($relative -eq "torcho-app" -or $relative.StartsWith("torcho-app/")) {
            Fail "the download contains an unsafe archive path"
        }
    }
    & $tar -xzf "$tmp\app.tar.gz" -C $tmp
    if ($LASTEXITCODE) { Fail "cannot unpack the download" }
    $staged = "$tmp\torcho-app"
    if (-not (Test-Path "$staged\torcho-app.exe") -or -not (Test-Path "$staged\uninstall.ps1")) {
        Fail "the download holds no complete app"
    }

    # Registration tools and the replacement name are prepared before the
    # current install can change. There is no rollback after promotion.
    $powershell = Join-Path $env:SystemRoot "System32\WindowsPowerShell\v1.0\powershell.exe"
    if (-not (Test-Path $powershell)) { Fail "Windows PowerShell is unavailable" }
    $menu = Join-Path ([Environment]::GetFolderPath("Programs")) "Torcho.lnk"
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($menu)
    $installId = [Guid]::NewGuid().ToString("N")
    $replaced = "$dir.replaced-$installId"
    $installRoot = [IO.Path]::GetFullPath($dir)
    $hadPrior = Test-Path -LiteralPath $dir
    if ($hadPrior) {
        $marker = Join-Path $dir ".torcho-owned-staging"
        "product=torcho-app`ninstall_root=$installRoot`nstaging_id=$installId" |
            Set-Content -LiteralPath $marker -NoNewline -Encoding ASCII
        Rename-Item -LiteralPath $dir -NewName (Split-Path $replaced -Leaf)
    }
    try {
        Move-Item -LiteralPath $staged -Destination $dir
    } catch {
        if ($hadPrior) { Fail "cannot replace installation; previous files remain at $replaced: $_" }
        Fail "cannot replace installation: $_"
    }
    $uninstaller = Join-Path $dir "uninstall.ps1"
    & $powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $uninstaller -RegisterVersion $m.version
    if ($LASTEXITCODE) {
        # A failed first install returns to Absent. An existing install keeps
        # its retry entry: there is no rollback and no backup.
        if (-not $hadPrior -and (Test-Path -LiteralPath $dir)) {
            if (Test-Path -LiteralPath $uninstaller) {
                & $powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $uninstaller -Quiet
            }
            Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
        }
        if ($hadPrior) { Fail "could not register the installation (exit $LASTEXITCODE); previous files remain at $replaced" }
        Fail "could not register the installation (exit $LASTEXITCODE)"
    }
    if ($hadPrior) {
        # A still-running app keeps this renamed folder alive. It is not a
        # rollback source; uninstall cleanup is the only owner of the marker.
        Write-Warning "Previous install files remain at $replaced until the old app quits or uninstall removes them."
    }

    $exe = Join-Path $dir "torcho-app.exe"

    $shortcut.TargetPath = $exe
    $shortcut.WorkingDirectory = $env:USERPROFILE
    $shortcut.Description = "Terminals and coding agents that keep running"
    $shortcut.Save()

    # The raw user PATH, so %VARIABLES% in it stay unexpanded and keep their type.
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Environment", $true)
    $raw = [string]$key.GetValue("Path", "", [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    $listed = $raw -split ";" | Where-Object { $_.Trim().TrimEnd("\") -ieq $dir.TrimEnd("\") }
    if (-not $listed) {
        $kind = if ($key.GetValueNames() -contains "Path") { $key.GetValueKind("Path") } else { [Microsoft.Win32.RegistryValueKind]::ExpandString }
        $key.SetValue("Path", $(if ($raw) { "$($raw.TrimEnd(';'));$dir" } else { $dir }), $kind)
        # Setting any user variable tells running programs the environment changed.
        [Environment]::SetEnvironmentVariable("HERDR_INSTALLING", "1", "User")
        [Environment]::SetEnvironmentVariable("HERDR_INSTALLING", $null, "User")
    }
    $key.Close()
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
