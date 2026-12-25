# Tests the installer's own logic on this PC with a test build that uses its
# own folder, uninstall entry, shortcuts and settings folder, so the real
# Twinkle Tray install is never touched. The app is only ever started with
# --dev --user-data-dir (no Run key, no usage ping, no real settings).
#
# packaging\test-local.ps1 -Root <repo> -Scratch <empty folder>, after
# packaging\build.ps1 has staged the app. Needs an Electron install to copy.
param([string]$Root, [string]$Scratch)
$ErrorActionPreference = 'Stop'
$id = 'twinkle-tray-install-test'
$inst = Join-Path $env:LOCALAPPDATA "Programs\$id"
$data = Join-Path $env:APPDATA $id
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
$installKey = "HKCU:\Software\$id"
$startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Twinkle Tray Install Test.lnk'
$desktopLink = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Twinkle Tray Install Test.lnk'
$report = Join-Path $Scratch 'local-test-report.txt'
$runDir = Join-Path $Scratch 'run-installed'
$script:failed = 0
Set-Content $report "== local installer test ($(Get-Date -Format s))"
function Step([string]$label, $ok, $detail = '') {
    $mark = if ($ok) { 'PASS' } else { $script:failed++; 'FAIL' }
    Add-Content $report ("$mark  $label" + $(if ("$detail" -ne '') { "  [$detail]" } else { '' }))
}
function Note([string]$t) { Add-Content $report "      $t" }
function Wait-Until([scriptblock]$test, [int]$seconds = 30) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) { if (& $test) { return $true }; Start-Sleep -Milliseconds 300 }
    [bool](& $test)
}
function Get-TestProcesses {
    @(Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith("$inst\", [StringComparison]::OrdinalIgnoreCase) })
}
function Start-InstalledApp {
    New-Item -ItemType Directory -Force $runDir | Out-Null
    $seed = Join-Path $runDir 'settings-dev.json'
    if (-not (Test-Path $seed)) { Set-Content $seed '{"userClosedIntro":true}' }
    Start-Process (Join-Path $inst 'Twinkle Tray.exe') -ArgumentList '--dev', "--user-data-dir=$runDir"
    Wait-Until { @(Get-TestProcesses).Count -ge 2 } 30 | Out-Null
    Start-Sleep 6
}

# Safety: nothing of the test's may exist yet, and the real install is left alone
$realBefore = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\5cfff8db-b587-542d-a90b-51d2e2742b09').DisplayVersion
foreach ($p in @($inst, $data, $uninstallKey, $installKey)) { if (Test-Path $p) { throw "Leftover from an earlier test: $p" } }

# Build the test installer
$installer = Join-Path $Scratch 'Twinkle Tray install test.exe'
$stage = Join-Path $Root 'dist\rust\stage-x64\app'
$makensis = @((Get-Command makensis -ErrorAction SilentlyContinue).Source,
    (Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe'),
    (Join-Path $env:LOCALAPPDATA 'electron-builder\Cache\nsis\nsis-3.0.4.1\makensis.exe')) |
    Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
$version = (Get-Content (Join-Path $Root 'package.json') -Raw | ConvertFrom-Json).version
& $makensis /V2 /INPUTCHARSET UTF8 "/DVERSION=$version" '/DVERSION_NUMERIC=1.18.0.0' '/DARCH=x64' "/DSTAGE_DIR=$stage" "/DOUT_FILE=$installer" "/DROOT=$Root" `
    "/DAPP_GUID=$id" "/DINSTALL_FOLDER=$id" '/DSHORTCUT_NAME=Twinkle Tray Install Test' '/DRUN_VALUE=electron.app.Twinkle Tray Install Test' "/DDATA_FOLDER=$id" '/DTEST_BUILD' `
    (Join-Path $Root 'packaging\nsis\installer.nsi')
if ($LASTEXITCODE -ne 0) { throw "makensis failed: $LASTEXITCODE" }

try {
    # 1. A pretend Electron install: its real files (from an Electron
    # installer's app package), its uninstall entry and a settings folder
    # (copied from the real Electron install, which is only read)
    New-Item -ItemType Directory -Force $inst | Out-Null
    Copy-Item (Join-Path $env:LOCALAPPDATA 'Programs\twinkle-tray\*') $inst -Recurse
    # Something running from the folder with no helper window, as an
    # Electron build is: ping, under the app's name
    Copy-Item (Join-Path $env:SystemRoot 'System32\PING.EXE') (Join-Path $inst 'Twinkle Tray.exe') -Force
    $fake = Start-Process (Join-Path $inst 'Twinkle Tray.exe') -ArgumentList '-t', '127.0.0.1' -WindowStyle Hidden -PassThru
    New-Item -Force $uninstallKey | Out-Null
    Set-ItemProperty $uninstallKey DisplayName 'Twinkle Tray 1.17.2'
    Set-ItemProperty $uninstallKey DisplayVersion '1.17.2'
    Set-ItemProperty $uninstallKey UninstallString "`"$inst\Uninstall Twinkle Tray.exe`" /currentuser"
    New-Item -Force $installKey | Out-Null
    Set-ItemProperty $installKey InstallLocation $inst
    New-Item -ItemType Directory -Force $data | Out-Null
    Set-Content (Join-Path $data 'settings.json') '{"uuid":"test-uuid"}'
    Set-Content (Join-Path $data 'marker.txt') 'kept'
    Note ("Electron files: " + ((Get-ChildItem $inst -Name) -join ', '))

    # 2. The Rust installer over it, silently
    $start = Get-Date
    $p = Start-Process $installer -ArgumentList '/S' -Wait -PassThru
    $took = [int]((Get-Date) - $start).TotalSeconds
    Step 'install over Electron' ($p.ExitCode -eq 0) "exit $($p.ExitCode), $took s"
    Step 'the process without a window was stopped' ($fake.HasExited)
    $left = @('resources', 'locales', 'v8_context_snapshot.bin', 'ffmpeg.dll', 'icudtl.dat', 'chrome_100_percent.pak', 'LICENSE.electron.txt') | Where-Object { Test-Path (Join-Path $inst $_) }
    Step 'Electron files removed' ($left.Count -eq 0) ($left -join ', ')
    Note ("files now: " + ((Get-ChildItem $inst -Name) -join ', '))
    $exe = Join-Path $inst 'Twinkle Tray.exe'
    Step 'Rust exe installed' ((Get-Item $exe).VersionInfo.OriginalFilename -eq 'Twinkle Tray.exe')
    Step 'language files' (@(Get-ChildItem (Join-Path $inst 'localization') -Filter *.json).Count -gt 10)
    Step 'uninstaller written' (Test-Path (Join-Path $inst 'Uninstall Twinkle Tray.exe'))
    Step 'settings folder untouched' ((Get-Content (Join-Path $data 'settings.json') -Raw).Trim() -eq '{"uuid":"test-uuid"}' -and (Test-Path (Join-Path $data 'marker.txt')))
    $k = Get-ItemProperty $uninstallKey
    Step 'uninstall entry taken over' ($k.DisplayVersion -eq $version -and $k.DisplayName -eq "Twinkle Tray $version") "$($k.DisplayName)"
    Step 'uninstall strings' ($k.UninstallString -eq "`"$inst\Uninstall Twinkle Tray.exe`" /currentuser" -and $k.QuietUninstallString -eq "`"$inst\Uninstall Twinkle Tray.exe`" /currentuser /S") $k.QuietUninstallString
    Step 'entry details' ($k.Publisher -eq 'Xander Frangos' -and $k.DisplayIcon -eq "$exe,0" -and $k.NoModify -eq 1 -and $k.EstimatedSize -gt 5000) "size $($k.EstimatedSize) KB, icon $($k.DisplayIcon)"
    $i = Get-ItemProperty $installKey
    Step 'install key' ($i.InstallLocation -eq $inst -and $i.KeepShortcuts -eq 'true')
    Step 'no desktop shortcut on an upgrade' (-not (Test-Path $desktopLink))
    Step 'Start menu shortcut added when missing' (Test-Path $startMenu)

    # 3. Reinstall with the app running: it is asked to quit through its window
    Start-InstalledApp
    $before = @(Get-TestProcesses)
    Step 'installed app runs' ($before.Count -ge 2) "$($before.Count) processes"
    $start = Get-Date
    $p = Start-Process $installer -ArgumentList '/S' -Wait -PassThru
    $took = [int]((Get-Date) - $start).TotalSeconds
    Step 'reinstall over the running app' ($p.ExitCode -eq 0) "exit $($p.ExitCode), $took s"
    Step 'the app was closed' (@(Get-TestProcesses).Count -eq 0)
    $log = Get-ChildItem (Join-Path $runDir 'logs') -Filter 'session-*.log' -ErrorAction SilentlyContinue | Sort-Object LastWriteTime | Select-Object -Last 1
    $quit = $log -and (Select-String -Path $log.FullName -Pattern 'Quitting' -Quiet)
    Step 'it quit on its own (settings saved), not stopped' $quit $(if ($log) { $log.Name })

    # 5. What an Electron installer does when going back: our uninstaller,
    # copied out, run with /S /KEEP_APP_DATA --updated --keep-shortcuts
    $copy = Join-Path $Scratch 'old-uninstaller.exe'
    Copy-Item (Join-Path $inst 'Uninstall Twinkle Tray.exe') $copy -Force
    $p = Start-Process $copy -ArgumentList '/S', '/KEEP_APP_DATA', '--updated', '--keep-shortcuts', "_?=$inst" -Wait -PassThru
    Step 'uninstall for an update' ($p.ExitCode -eq 0) "exit $($p.ExitCode)"
    Step 'files removed' (-not (Test-Path (Join-Path $inst 'Twinkle Tray.exe')) -and -not (Test-Path (Join-Path $inst 'localization'))) ((Get-ChildItem $inst -Name -ErrorAction SilentlyContinue) -join ', ')
    Step 'settings kept for the update' (Test-Path (Join-Path $data 'marker.txt'))
    Step 'shortcut kept for the update' (Test-Path $startMenu)
    Step 'entry removed (the new installer writes its own)' (-not (Test-Path $uninstallKey))

    # 6. A fresh install, then a real uninstall
    if (Test-Path $inst) { Remove-Item $inst -Recurse -Force }
    if (Test-Path $startMenu) { Remove-Item $startMenu }
    $p = Start-Process $installer -ArgumentList '/S' -Wait -PassThru
    Step 'fresh install' ($p.ExitCode -eq 0)
    Step 'shortcuts on a fresh install' ((Test-Path $startMenu) -and (Test-Path $desktopLink))
    $p = Start-Process (Join-Path $inst 'Uninstall Twinkle Tray.exe') -ArgumentList '/currentuser', '/S' -Wait -PassThru
    Start-Sleep 2
    Step 'uninstall' ($p.ExitCode -eq 0) "exit $($p.ExitCode)"
    Step 'install folder removed' (-not (Test-Path $inst)) ((Get-ChildItem $inst -Name -Recurse -ErrorAction SilentlyContinue) -join ', ')
    Step 'settings folder removed' (-not (Test-Path $data))
    Step 'keys removed' (-not (Test-Path $uninstallKey) -and -not (Test-Path $installKey))
    Step 'shortcuts removed' (-not (Test-Path $startMenu) -and -not (Test-Path $desktopLink))
} catch {
    Step "script error: $_ at $($_.InvocationInfo.ScriptLineNumber)" $false
} finally {
    Get-TestProcesses | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    foreach ($p in @($inst, $data)) { if (Test-Path $p) { Remove-Item $p -Recurse -Force -ErrorAction SilentlyContinue } }
    foreach ($p in @($uninstallKey, $installKey)) { if (Test-Path $p) { Remove-Item $p -Recurse -Force } }
    foreach ($p in @($startMenu, $desktopLink)) { if (Test-Path $p) { Remove-Item $p -Force } }
    $realAfter = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\5cfff8db-b587-542d-a90b-51d2e2742b09').DisplayVersion
    Step 'the real install''s entry is unchanged' ($realBefore -eq $realAfter) $realAfter
    Add-Content $report "== $script:failed failed"
}
