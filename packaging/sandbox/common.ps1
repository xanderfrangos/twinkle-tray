# Shared by the Sandbox test scripts (run.ps1). Runs inside Windows Sandbox
# only: the scripts install and uninstall the real Twinkle Tray identity.
$ErrorActionPreference = 'Stop'
$script:inst = Join-Path $env:LOCALAPPDATA 'Programs\twinkle-tray'
$script:data = Join-Path $env:APPDATA 'twinkle-tray'
$script:uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\5cfff8db-b587-542d-a90b-51d2e2742b09'
$script:installKey = 'HKCU:\Software\5cfff8db-b587-542d-a90b-51d2e2742b09'
$script:runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$script:startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Twinkle Tray.lnk'
$script:desktopLink = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Twinkle Tray.lnk'
$script:results = [System.Collections.ArrayList]::new()
$script:reportPath = $null

function Start-Report([string]$name) {
    $script:reportPath = "C:\sbx\results\$name.txt"
    Set-Content $script:reportPath "== $name ($(Get-Date -Format s))"
}

function Step([string]$label, $ok, $detail = '') {
    $mark = if ($ok) { 'PASS' } else { 'FAIL' }
    $line = "$mark  $label" + $(if ($detail -ne '') { "  [$detail]" } else { '' })
    Add-Content $script:reportPath $line
    [void]$script:results.Add($ok)
}

function Note([string]$text) { Add-Content $script:reportPath "      $text" }

function Wait-Until([scriptblock]$test, [int]$seconds = 60) {
    $end = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $end) {
        if (& $test) { return $true }
        Start-Sleep -Milliseconds 500
    }
    return [bool](& $test)
}

# (Get-Process, not WMI: commands run through "wsb exec" may not use WMI)
function Get-AppProcesses {
    @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
            $_.Path -and $_.Path.StartsWith("$script:inst\", [StringComparison]::OrdinalIgnoreCase)
        })
}

function Stop-AppProcesses {
    Get-AppProcesses | ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
    Wait-Until { (Get-AppProcesses).Count -eq 0 } 15 | Out-Null
}

function Get-Setting([string]$name) {
    $file = Join-Path $script:data 'settings.json'
    if (-not (Test-Path $file)) { return $null }
    try { (Get-Content $file -Raw | ConvertFrom-Json).$name } catch { "unreadable: $_" }
}

# Set one setting in the settings file (with the app stopped)
function Set-Setting([string]$name, $value) {
    $file = Join-Path $script:data 'settings.json'
    $settings = Get-Content $file -Raw | ConvertFrom-Json
    $settings | Add-Member -NotePropertyName $name -NotePropertyValue $value -Force
    [IO.File]::WriteAllText($file, ($settings | ConvertTo-Json -Depth 50), [Text.UTF8Encoding]::new($false))
}


function Test-RustInstall([string]$version) {
    $exe = Join-Path $script:inst 'Twinkle Tray.exe'
    Step 'Rust exe installed' ((Test-Path $exe) -and (Get-Item $exe).VersionInfo.OriginalFilename -eq 'Twinkle Tray.exe')
    Step 'language files installed' (@(Get-ChildItem (Join-Path $script:inst 'localization') -Filter *.json -ErrorAction SilentlyContinue).Count -gt 10)
    Step 'uninstaller installed' (Test-Path (Join-Path $script:inst 'Uninstall Twinkle Tray.exe'))
    $electron = @('resources', 'locales', 'v8_context_snapshot.bin', 'ffmpeg.dll', 'icudtl.dat') |
        Where-Object { Test-Path (Join-Path $script:inst $_) }
    Step 'no Electron files left' ($electron.Count -eq 0) ($electron -join ', ')
    $k = Get-ItemProperty $script:uninstallKey -ErrorAction SilentlyContinue
    Step 'uninstall entry is the Rust one' ($k -and $k.DisplayVersion -eq $version -and $k.DisplayName -eq "Twinkle Tray $version" -and $k.QuietUninstallString -like '*Uninstall Twinkle Tray.exe" /currentuser /S') "$($k.DisplayName) / $($k.UninstallString)"
    $i = Get-ItemProperty $script:installKey -ErrorAction SilentlyContinue
    Step 'install location recorded' ($i -and $i.InstallLocation -eq $script:inst) $i.InstallLocation
    Step 'Start menu shortcut' (Test-Path $script:startMenu)
    Note ("files: " + ((Get-ChildItem $script:inst -Name) -join ', '))
}

# The Rust app is running: its main process and the monitor worker. (The
# installer replaced the exe, so no Electron process can be running from it.)
function Wait-RustApp {
    $ok = Wait-Until { (Get-AppProcesses).Count -ge 2 } 30
    Start-Sleep 5
    Step 'the app is running' $ok "$((Get-AppProcesses).Count) processes"
}

# Run an installer and wait for it alone. (Start-Process -Wait also waits
# for what it starts, and the installer starts the app.)
function Invoke-Installer([string]$path, [string[]]$arguments = @()) {
    $p = if ($arguments.Count) { Start-Process $path -ArgumentList $arguments -PassThru } else { Start-Process $path -PassThru }
    $null = $p.Handle # keeps the exit code readable in Windows PowerShell
    $p.WaitForExit()
    $p.ExitCode
}

# An Electron installer, silently. The first one run in a new Sandbox has
# crashed (0xC0000005, whatever its version), so a crash gets one retry.
function Install-Electron([string]$path) {
    $p = Start-Process $path -ArgumentList '/S' -Wait -PassThru
    if ($p.ExitCode -eq -1073741819) {
        Note "the Electron installer crashed; running it again"
        Start-Sleep 5
        $p = Start-Process $path -ArgumentList '/S' -Wait -PassThru
    }
    $p.ExitCode
}

function Finish-Report {
    $failed = @($script:results | Where-Object { -not $_ }).Count
    Add-Content $script:reportPath "== $failed failed of $($script:results.Count)"
    Add-Content $script:reportPath 'DONE'
}
