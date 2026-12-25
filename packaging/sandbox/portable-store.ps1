# The portable zip (with an Electron portable folder to carry over) and the
# Store package.
param([string]$Zip, [string]$AppxFolder, [string]$Name)
. C:\sbx\scripts\common.ps1
Start-Report $Name
try {
    # Portable, unzipped over an Electron portable folder
    $dir = 'C:\Portable\Twinkle Tray'
    New-Item -ItemType Directory -Force (Join-Path $dir 'resources\config') | Out-Null
    $oldSettings = @{ uuid = 'portable-test-uuid'; userClosedIntro = $true; settingsVer = 'v1.17.2' } | ConvertTo-Json
    Set-Content (Join-Path $dir 'resources\config\settings.json') $oldSettings
    Expand-Archive $Zip -DestinationPath $dir -Force
    Note ("portable files: " + ((Get-ChildItem $dir -Name) -join ', '))
    $exe = Join-Path $dir 'Twinkle Tray.exe'
    Start-Process $exe
    $config = Join-Path $dir 'config\settings.json'
    $ok = Wait-Until { Test-Path $config } 45
    Start-Sleep 5
    Step 'portable settings beside the exe' $ok
    $uuid = if ($ok) { (Get-Content $config -Raw | ConvertFrom-Json).uuid } else { $null }
    Step 'Electron portable settings carried over' ($uuid -eq 'portable-test-uuid') $uuid
    Step 'nothing in the installed build''s folder' (-not (Test-Path $data))
    Note "twinkle-tray-portable folder: $((Get-ChildItem (Join-Path $env:APPDATA 'twinkle-tray-portable') -Name -ErrorAction SilentlyContinue) -join ', ')"
    $procs = @(Get-Process | Where-Object { $_.Path -eq $exe })
    Step 'portable app running' ($procs.Count -ge 1)
    $procs | ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
    Start-Sleep 2

    # Store package. Windows won't install an unsigned package with a
    # startup task or an alias, so register the staged folder (developer
    # mode, which run.ps1 turns on in the Sandbox)
    $stage = 'C:\appx-stage'
    Copy-Item $AppxFolder $stage -Recurse -Force
    Add-AppxPackage -Register (Join-Path $stage 'AppxManifest.xml')
    $pkg = Get-AppxPackage -Name '38002AlexanderFrangos.TwinkleTray'
    Step 'Store package installs' ($pkg -ne $null) "$($pkg.PackageFullName)"
    $alias = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\Twinkle-Tray.exe'
    Step 'Twinkle-Tray.exe alias' (Test-Path $alias)
    Start-Process 'explorer.exe' "shell:AppsFolder\$($pkg.PackageFamilyName)!TwinkleTray"
    # The app creates its folder as it starts (settings follow on a change)
    $cache = Join-Path $env:LOCALAPPDATA "Packages\$($pkg.PackageFamilyName)\LocalCache\Roaming\twinkle-tray-appx"
    $ok = Wait-Until { Test-Path $cache } 45
    Step 'Store folder is the package''s twinkle-tray-appx' $ok $cache
    $procs = @(Get-Process | Where-Object { $_.Path -like "$($pkg.InstallLocation)\*" })
    Step 'Store app running' ($procs.Count -ge 1) (($procs | ForEach-Object { $_.Path }) -join ' | ')
    Step 'no stray installed-build folder' (-not (Test-Path $data))
    $task = "HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData\$($pkg.PackageFamilyName)\SlackStartup"
    Note "startup task: $(if (Test-Path $task) { 'State ' + (Get-ItemProperty $task).State } else { 'no state yet' })"
    $procs | ForEach-Object { Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue }
    Start-Sleep 2
    Remove-AppxPackage $pkg.PackageFullName
    Step 'Store package removes' ($null -eq (Get-AppxPackage -Name '38002AlexanderFrangos.TwinkleTray'))
} catch {
    Step "script error: $_" $false
} finally {
    Finish-Report
}
