# A fresh Rust install (interactive one-click), then going back to an
# Electron installer, which runs the Rust uninstaller with --updated.
param([string]$Electron, [string]$Rust, [string]$Version, [string]$Name)
. C:\sbx\scripts\common.ps1
Start-Report $Name
try {
    # Settings from before (a fresh app only writes them once one changes,
    # as Electron's did)
    New-Item -ItemType Directory -Force $data | Out-Null
    Set-Content (Join-Path $data 'settings.json') '{"theme":"dark","userClosedIntro":true}'
    $code = Invoke-Installer $Rust
    Step 'fresh install' ($code -eq 0) "exit $code"
    Test-RustInstall $Version
    Step 'desktop shortcut on a new install' (Test-Path $desktopLink)
    Wait-RustApp
    Step 'the settings are still there' ((Get-Setting 'theme') -eq 'dark')
    Set-Content (Join-Path $data 'marker.txt') 'kept'
    $tray = Get-ChildItem 'HKCU:\Control Panel\NotifyIconSettings' -ErrorAction SilentlyContinue |
        ForEach-Object { Get-ItemProperty $_.PSPath } |
        Where-Object { $_.ExecutablePath -like "$inst\*" }
    Step 'tray icon known to Windows with the Electron icon number' (@($tray | Where-Object { $_.UID -eq 3 }).Count -ge 1) (($tray | ForEach-Object { "uid $($_.UID)" }) -join ', ')

    # Back to Electron, silently, with the Rust app running
    $code = Install-Electron $Electron
    Step 'Electron installer over the Rust app' ($code -eq 0) "exit $code"
    Step 'Electron files installed' (Test-Path (Join-Path $inst 'resources\app.asar'))
    Step 'Rust language folder removed' (-not (Test-Path (Join-Path $inst 'localization')))
    Step 'settings kept going back' ((Get-Setting 'theme') -eq 'dark')
    Step 'other files kept going back' (Test-Path (Join-Path $data 'marker.txt'))
    $k = Get-ItemProperty $uninstallKey -ErrorAction SilentlyContinue
    Step 'uninstall entry is Electron''s' ($k -and $k.DisplayVersion -ne $Version) $k.DisplayName
    Step 'shortcut kept' (Test-Path $startMenu)
    Note ("files: " + ((Get-ChildItem $inst -Name) -join ', '))
} catch {
    Step "script error: $_" $false
} finally {
    Stop-AppProcesses
    Finish-Report
}
