<#
.SYNOPSIS
Runs the installer tests in Windows Sandbox: upgrades from real Electron
installers, going back to one, the portable zip and the Store package.

.DESCRIPTION
The tests install the real Twinkle Tray identity, so they only run in a
throwaway Windows. Networking is off in the Sandbox, so no test install
sends a usage ping or checks for updates.

Needs Windows Sandbox (and so a running hypervisor), the packages from
packaging\build.ps1 in dist\rust, and a folder of Electron installers as
GitHub names them (Twinkle.Tray.v1.17.2.exe). Writes one report per test to
-Results.


.EXAMPLE
packaging\sandbox\run.ps1 -Installers C:\Temp\tt-installers -Results C:\Temp\tt-results
#>
param(
    [Parameter(Mandatory)] [string]$Installers,
    [Parameter(Mandatory)] [string]$Results,
    # 1.14.8 last: its installer crashed when it was the first thing run
    [string[]]$Versions = @('v1.16.7', 'v1.17.2', 'v1.18.0-beta2', 'v1.14.8'),
    # Only the tests whose names match one of these (upgrade-*, portable-store, fresh-and-back-*)
    [string[]]$Only = @('*'),
    [string]$GoBackTo = 'v1.17.2',
    [int]$TimeoutMinutes = 10
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$dist = Join-Path $root 'dist\rust'
$version = (Get-Content (Join-Path $root 'package.json') -Raw | ConvertFrom-Json).version
$rust = "C:\dist\Twinkle Tray v$version.exe"
New-Item -ItemType Directory -Force $Results | Out-Null

$config = @"
<Configuration>
  <Networking>Disable</Networking>
  <MappedFolders>
    <MappedFolder><HostFolder>$Installers</HostFolder><SandboxFolder>C:\installers</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>$dist</HostFolder><SandboxFolder>C:\dist</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>$PSScriptRoot</HostFolder><SandboxFolder>C:\sbx\scripts</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>$Results</HostFolder><SandboxFolder>C:\sbx\results</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
  </MappedFolders>
</Configuration>
"@
$started = (wsb start -c $config --raw) -join ''
if ($LASTEXITCODE -ne 0) { throw "Couldn't start Windows Sandbox: $started" }
$id = [regex]::Match($started, '[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}').Value
if (-not $id) { throw "No Sandbox id in: $started" }
Write-Host "Sandbox $id"

function Invoke-InSandbox([string]$command, [string]$as = 'ExistingLogin') {
    wsb exec --id $id -r $as -c $command 2>&1 | Out-Null
    $LASTEXITCODE
}

try {
    # The Sandbox's user only signs in once its window is open
    Start-Process wsb -ArgumentList 'connect', '--id', $id
    $deadline = (Get-Date).AddMinutes(3)
    while ((Invoke-InSandbox 'cmd /c exit 0') -ne 0) {
        if ((Get-Date) -gt $deadline) { throw 'The Sandbox user never signed in.' }
        Start-Sleep 5
    }
    # Let the desktop finish starting (an installer started at once crashed)
    Start-Sleep 20
    # Developer mode, for registering the Store package's folder
    Invoke-InSandbox 'reg add HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock /v AllowDevelopmentWithoutDevLicense /t REG_DWORD /d 1 /f' 'System' | Out-Null

    $tests = @()
    foreach ($v in $Versions) {
        $tests += @{ Name = "upgrade-$v"; Script = 'upgrade.ps1'; Args = "-Electron C:\installers\Twinkle.Tray.$v.exe -Rust '$rust' -Version $version -Name upgrade-$v" }
    }
    $tests += @{ Name = 'portable-store'; Script = 'portable-store.ps1'; Args = "-Zip 'C:\dist\Twinkle Tray v$version-portable.zip' -AppxFolder C:\dist\stage-x64\appx -Name portable-store" }
    # Last: it leaves an Electron install behind
    $tests += @{ Name = "fresh-and-back-$GoBackTo"; Script = 'fresh-and-back.ps1'; Args = "-Electron C:\installers\Twinkle.Tray.$GoBackTo.exe -Rust '$rust' -Version $version -Name fresh-and-back-$GoBackTo" }

    $tests = @($tests | Where-Object { $name = $_.Name; @($Only | Where-Object { $name -like $_ }).Count -gt 0 })
    foreach ($test in $tests) {
        $report = Join-Path $Results "$($test.Name).txt"
        if (Test-Path $report) { Remove-Item $report }
        Write-Host "Running $($test.Name)..."
        Invoke-InSandbox "powershell -NoProfile -ExecutionPolicy Bypass -Command `"& C:\sbx\scripts\$($test.Script) $($test.Args)`"" | Out-Null
        # The script may still be running when exec returns: wait for its report
        $deadline = (Get-Date).AddMinutes($TimeoutMinutes)
        while (-not ((Test-Path $report) -and (Select-String -Path $report -Pattern '^DONE$' -Quiet))) {
            if ((Get-Date) -gt $deadline) { Write-Warning "$($test.Name) timed out"; break }
            Start-Sleep 3
        }
        if (Test-Path $report) { Get-Content $report | Select-Object -Last 3 | ForEach-Object { Write-Host "  $_" } }
    }
} finally {
    wsb stop --id $id | Out-Null
}
Write-Host "Reports in $Results"
