$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\..\distribution\uninstall.ps1"

function Assert($Condition, $Message) {
    if (-not $Condition) { throw $Message }
}

$id = [guid]::NewGuid().ToString('N')
$tmp = Join-Path ([IO.Path]::GetTempPath()) "herdr uninstall test-$id"
$registry = "Software\TorchoTest-$id"
$envKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("$registry\Environment")
try {
    $destination = Join-Path $tmp 'Programs\torcho-app'
    foreach ($kind in 'ExpandString', 'String') {
        $menu = if ($kind -eq 'ExpandString') { Join-Path $tmp 'Torcho.lnk' }
        $kept = '%USERPROFILE%\bin;;C:\other;'
        $envKey.SetValue('Path', "$kept;$destination\;C:\other\torcho-app;$destination", $kind)
        New-Item -ItemType Directory -Path $destination -Force | Out-Null
        $stagingId = [guid]::NewGuid().ToString('N')
        $owned = "$destination.replaced-$stagingId"
        New-Item -ItemType Directory -Path $owned -Force | Out-Null
        $installRoot = [IO.Path]::GetFullPath($destination).TrimEnd('\')
        Set-Content -LiteralPath (Join-Path $owned '.torcho-owned-staging') -Value "product=torcho-app`ninstall_root=$installRoot`nstaging_id=$stagingId" -NoNewline -Encoding ASCII
        $decoys = @('.old', '.old-backup', '.new', '.install-stage', '-other')
        foreach ($suffix in $decoys) {
            New-Item -ItemType Directory -Path "$destination$suffix" -Force | Out-Null
        }
        if ($menu) { New-Item -ItemType File -Path $menu -Force | Out-Null }
        New-Item -ItemType File -Path "$destination.new.json" -Force | Out-Null
        New-Item -ItemType File -Path "$destination.download" -Force | Out-Null
        $unowned = "$destination.replaced-$([guid]::NewGuid().ToString('N'))"
        New-Item -ItemType Directory -Path $unowned -Force | Out-Null
        Register-TorchoUninstall $destination '1.2.3' "$registry\Uninstall"
        $entry = Get-ItemProperty "HKCU:\$registry\Uninstall"
        Assert ($entry.DisplayName -eq 'Torcho') 'Display name missing'
        Assert ($entry.DisplayVersion -eq '1.2.3') 'Display version missing'
        Assert ($entry.InstallLocation -eq $destination) 'Install location missing'
        Assert ($entry.DisplayIcon.Contains("$destination\torcho-app.exe")) 'Display icon missing'
        Assert ($entry.UninstallString.EndsWith('"' + "$destination\uninstall.ps1" + '"')) 'Bad uninstall command'
        Assert ($entry.QuietUninstallString -eq ($entry.UninstallString + ' -Quiet')) 'Quiet command missing'
        Assert ($entry.NoModify -eq 1 -and $entry.NoRepair -eq 1) 'Uninstall flags missing'

        Remove-TorchoApp $destination $menu "$registry\Uninstall" "$registry\Environment"
        $raw = $envKey.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        Assert ($raw -ceq "$kept;C:\other\torcho-app") "Unrelated PATH entries changed: $raw"
        Assert ($envKey.GetValueKind('Path') -eq $kind) 'PATH registry type changed'
        Assert (-not (Test-Path "HKCU:\$registry\Uninstall")) 'Installed Apps entry remains'
        if ($menu) { Assert (-not (Test-Path $menu)) 'Start menu shortcut remains' }
        Assert (-not (Test-Path -LiteralPath $owned)) 'Current owned staging remains'
        Assert (Test-Path -LiteralPath $unowned) 'Unowned replaced directory was removed'
        foreach ($suffix in $decoys) {
            Assert (Test-Path -LiteralPath "$destination$suffix") "Legacy or neighbor directory was removed: $suffix"
        }
        Assert (Test-Path -LiteralPath "$destination.new.json") 'Legacy .new file was removed'
        Assert (Test-Path -LiteralPath "$destination.download") 'Legacy .download file was removed'
        Assert (-not (Test-Path -LiteralPath $destination)) 'Install root remains'
    }
    Remove-Item -LiteralPath (Split-Path $destination) -Recurse -Force
    $envKey.SetValue('Path', "$kept;$destination", 'ExpandString')
    Register-TorchoUninstall $destination '1.2.3' "$registry\Uninstall"
    Remove-TorchoApp $destination $null "$registry\Uninstall" "$registry\Environment"
    Assert (-not (Test-Path "HKCU:\$registry\Uninstall")) 'Orphaned Installed Apps entry remains'
    $raw = $envKey.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    Assert ($raw -ceq $kept) 'Orphaned PATH entry remains'
    Write-Host 'Uninstall registration, folder cleanup, missing install parent, and raw PATH checks passed.'
} finally {
    $envKey.Close()
    [Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree($registry, $false)
    if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Recurse -Force }
}
