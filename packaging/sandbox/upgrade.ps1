# Electron -> Rust upgrade, as the Electron updater does it, then a Rust ->
# Rust reinstall with the app running, then a silent uninstall.
param([string]$Electron, [string]$Rust, [string]$Version, [string]$Name)
. C:\sbx\scripts\common.ps1
Start-Report $Name
try {
    # 1. The old version, run once so it writes its settings
    $code = Install-Electron $Electron
    Step 'Electron installed' (Test-Path (Join-Path $inst 'resources\app.asar')) "exit $code"
    $exe = Join-Path $inst 'Twinkle Tray.exe'
    Start-Process $exe
    $ok = Wait-Until { Test-Path (Join-Path $data 'settings.json') } 90
    Start-Sleep 8
    Step 'Electron wrote its settings' $ok
    # A setting to follow through the upgrade: the theme, set while the app
    # is stopped, then the app started again. (Older versions have no uuid.)
    Stop-AppProcesses
    Set-Setting 'theme' 'dark'
    $uuid = Get-Setting 'uuid'
    Set-Content (Join-Path $data 'marker.txt') 'kept'
    Start-Process $exe
    Start-Sleep 12
    Step 'Electron kept the test setting' ((Get-Setting 'theme') -eq 'dark') "uuid: $uuid"
    $settingsBefore = Get-Item (Join-Path $data 'settings.json')
    Note "Electron processes: $((Get-AppProcesses).Count)"

    # 2. The Electron updater: the installer downloaded as update.exe and
    # started with no switches while the app is still running
    Copy-Item $Rust (Join-Path $data 'update.exe')
    $start = Get-Date
    $code = Invoke-Installer (Join-Path $data 'update.exe')
    Step 'Rust installer over Electron' ($code -eq 0) "exit $code, $([int]((Get-Date) - $start).TotalSeconds) s"
    Test-RustInstall $Version
    Step 'settings kept' ((Get-Setting 'theme') -eq 'dark' -and (Get-Setting 'uuid') -eq $uuid)
    Step 'other files in the settings folder kept' (Test-Path (Join-Path $data 'marker.txt'))
    Wait-RustApp
    Start-Sleep 5
    Step 'the Rust app kept the settings' ((Get-Setting 'theme') -eq 'dark' -and (Get-Setting 'uuid') -eq $uuid) "theme $(Get-Setting 'theme'), uuid $(Get-Setting 'uuid'), settingsVer $(Get-Setting 'settingsVer')"
    $settingsAfter = Get-Item (Join-Path $data 'settings.json')
    Note "settings.json written by the Rust app: $($settingsAfter.LastWriteTime -gt $settingsBefore.LastWriteTime)"
    $run = (Get-ItemProperty $runKey -ErrorAction SilentlyContinue).'electron.app.Twinkle Tray'
    Note "Run value: $run"

    # 3. Reinstall over the running Rust app, silently, as winget does
    $start = Get-Date
    $code = Invoke-Installer $Rust @('/S', '--force-run')
    Step 'Rust installer over the running Rust app' ($code -eq 0) "exit $code, $([int]((Get-Date) - $start).TotalSeconds) s"
    $logs = @(Get-ChildItem (Join-Path $data 'logs') -Filter 'session-*.log' -ErrorAction SilentlyContinue | Sort-Object LastWriteTime)
    if ($logs.Count -gt 0) {
        $quit = Select-String -Path $logs[-1].FullName -Pattern 'Quitting' -Quiet
        Note "last log said Quitting: $quit"
    }
    Test-RustInstall $Version
    Wait-RustApp
    Step 'settings kept after the reinstall' ((Get-Setting 'theme') -eq 'dark')

    # 4. Silent uninstall
    $p = Start-Process (Join-Path $inst 'Uninstall Twinkle Tray.exe') -ArgumentList '/currentuser', '/S' -Wait -PassThru
    Start-Sleep 3
    Step 'uninstaller ran' ($p.ExitCode -eq 0) "exit $($p.ExitCode)"
    Step 'app stopped' ((Get-AppProcesses).Count -eq 0)
    $left = if (Test-Path $inst) { (Get-ChildItem $inst -Recurse -Name) -join ', ' } else { '' }
    Step 'install folder removed' (-not (Test-Path $inst)) $left
    Step 'settings folder removed (as Electron''s uninstaller does)' (-not (Test-Path $data))
    Step 'uninstall entry removed' (-not (Test-Path $uninstallKey))
    Step 'install key removed' (-not (Test-Path $installKey))
    Step 'shortcuts removed' (-not (Test-Path $startMenu) -and -not (Test-Path $desktopLink))
    Step 'Run value removed' (-not (Get-ItemProperty $runKey -ErrorAction SilentlyContinue).'electron.app.Twinkle Tray')
} catch {
    Step "script error: $_" $false
} finally {
    Stop-AppProcesses
    Finish-Report
}
