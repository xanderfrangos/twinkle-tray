<#
.SYNOPSIS
Builds the Rust app's release packages into dist\rust.

.DESCRIPTION
- installer: "Twinkle Tray v<version>.exe", the per-user NSIS installer
  (packaging\nsis\installer.nsi). Needs NSIS 3.
- portable: "Twinkle Tray v<version>-portable.zip", built with the `portable`
  feature, which keeps its settings in a config folder beside the exe.
- store: "Twinkle Tray v<version>-store.appx", the Microsoft Store package
  (packaging\appx). Left unsigned: the Store signs it. To try it, register
  the staged folder (packaging\README.md).

arm64 names end in -arm64, as the Electron builds' did.

.EXAMPLE
packaging\build.ps1
packaging\build.ps1 -Arch arm64 -Package installer,store
#>
param(
    [ValidateSet('x64', 'arm64')]
    [string]$Arch = 'x64',
    [ValidateSet('installer', 'portable', 'store')]
    [string[]]$Package = @('installer', 'portable', 'store'),
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $root 'dist\rust'
$work = Join-Path $out "stage-$Arch"
$info = Get-Content (Join-Path $root 'package.json') -Raw | ConvertFrom-Json
$version = $info.version
# 1.18.0-beta2 -> 1.18.0.0: Windows' four numbers (the Store needs the last at 0)
$parts = @(($version -split '[-+]')[0] -split '\.' | ForEach-Object { [int]($_ -replace '\D.*$', '') })
while ($parts.Count -lt 3) { $parts += 0 }
$numeric = '{0}.{1}.{2}.0' -f $parts[0], $parts[1], $parts[2]
$triple = @{ x64 = 'x86_64-pc-windows-msvc'; arm64 = 'aarch64-pc-windows-msvc' }[$Arch]
$archSuffix = if ($Arch -eq 'arm64') { '-arm64' } else { '' }

function Invoke-Checked([string]$exe, [string[]]$arguments) {
    & $exe @arguments
    if ($LASTEXITCODE -ne 0) { throw "$(Split-Path -Leaf $exe) failed with exit code $LASTEXITCODE" }
}

function Find-Tool([string]$name, [string[]]$candidates) {
    $found = Get-Command $name -ErrorAction SilentlyContinue
    if ($found) { return $found.Source }
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path $candidate)) { return $candidate }
    }
    throw "Couldn't find $name."
}

function Find-SdkTool([string]$name) {
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    $versions = Get-ChildItem $kits -Directory -Filter '10.*' -ErrorAction SilentlyContinue |
        Sort-Object { [version]$_.Name } -Descending
    foreach ($v in $versions) {
        $tool = Join-Path $v.FullName "x64\$name"
        if (Test-Path $tool) { return $tool }
    }
    throw "Couldn't find $name in the Windows SDK."
}

# Build the exe (with the given cargo features) and return its path. Each
# variant's exe is kept in the stage folder, because cargo leaves only the
# last one built: -SkipBuild reuses the kept copy.
function Build-App([string[]]$features) {
    $variant = if ($features) { $features -join '-' } else { 'installed' }
    $kept = Join-Path $work "twinkle-tray-$variant.exe"
    if (-not $SkipBuild) {
        $cargoArgs = @('build', '--release', '--locked', '-p', 'tt-app', '--target', $triple)
        if ($features) { $cargoArgs += @('--features', ($features -join ',')) }
        Write-Host "cargo $($cargoArgs -join ' ')"
        Invoke-Checked 'cargo' $cargoArgs
        New-Item -ItemType Directory -Force $work | Out-Null
        Copy-Item (Join-Path $root "target\$triple\release\twinkle-tray.exe") $kept -Force
    }
    if (-not (Test-Path $kept)) { throw "No ${variant} build at ${kept}. Run without -SkipBuild first." }
    return $kept
}

# The app's files: the exe, the language files, the licence
function New-Stage([string]$dir, [string]$exe) {
    if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
    New-Item -ItemType Directory -Force (Join-Path $dir 'localization') | Out-Null
    Copy-Item $exe (Join-Path $dir 'Twinkle Tray.exe')
    Copy-Item (Join-Path $root 'src\localization\*.json') (Join-Path $dir 'localization')
    Copy-Item (Join-Path $root 'LICENSE') $dir
}

New-Item -ItemType Directory -Force $out | Out-Null
$built = @()

if ($Package -contains 'installer' -or $Package -contains 'store') {
    $exe = Build-App @()
    $stage = Join-Path $work 'app'
    New-Stage $stage $exe

    if ($Package -contains 'installer') {
        $makensis = Find-Tool 'makensis' @(
            (Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe'),
            (Join-Path $env:ProgramFiles 'NSIS\makensis.exe'),
            (Join-Path $env:LOCALAPPDATA 'electron-builder\Cache\nsis\nsis-3.0.4.1\makensis.exe')
        )
        $installer = Join-Path $out "Twinkle Tray v$version$archSuffix.exe"
        Invoke-Checked $makensis @(
            '/V2', '/INPUTCHARSET', 'UTF8',
            "/DVERSION=$version", "/DVERSION_NUMERIC=$numeric", "/DARCH=$Arch",
            "/DSTAGE_DIR=$stage", "/DOUT_FILE=$installer", "/DROOT=$root",
            (Join-Path $PSScriptRoot 'nsis\installer.nsi')
        )
        $built += $installer
    }

    if ($Package -contains 'store') {
        $appx = Join-Path $work 'appx'
        if (Test-Path $appx) { Remove-Item $appx -Recurse -Force }
        New-Item -ItemType Directory -Force $appx | Out-Null
        # Electron's package kept the app in app\; the startup task and the
        # Twinkle-Tray.exe alias point there
        Copy-Item $stage (Join-Path $appx 'app') -Recurse
        $publisher = 'CN=B8E9A58B-32A7-4C6C-A474-D4BE2A3CEAD8'
        $manifest = (Get-Content (Join-Path $PSScriptRoot 'appx\AppxManifest.xml') -Raw).
            Replace('${VERSION}', $numeric).
            Replace('${ARCH}', $Arch).
            Replace('${PUBLISHER}', $publisher)
        $manifestPath = Join-Path $appx 'AppxManifest.xml'
        [IO.File]::WriteAllText($manifestPath, $manifest, [Text.UTF8Encoding]::new($false))

        # The tile images, with their scale and size variants, and the
        # resource index that picks between them
        $pri = Join-Path $work 'pri'
        if (Test-Path $pri) { Remove-Item $pri -Recurse -Force }
        New-Item -ItemType Directory -Force (Join-Path $pri 'assets') | Out-Null
        Copy-Item (Join-Path $root 'resources\appx\*.png') (Join-Path $pri 'assets')
        Copy-Item (Join-Path $pri 'assets') (Join-Path $appx 'assets') -Recurse
        Invoke-Checked (Find-SdkTool 'makepri.exe') @(
            'new', '/Overwrite', '/Manifest', $manifestPath, '/ProjectRoot', $pri,
            '/ConfigXml', (Join-Path $PSScriptRoot 'appx\priconfig.xml'),
            '/OutputFile', (Join-Path $appx 'resources.pri')
        )

        $appxFile = Join-Path $out "Twinkle Tray v$version-store$archSuffix.appx"
        Invoke-Checked (Find-SdkTool 'makeappx.exe') @('pack', '/o', '/h', 'SHA256', '/d', $appx, '/p', $appxFile)
        $built += $appxFile
    }
}

if ($Package -contains 'portable') {
    $exe = Build-App @('portable')
    $stage = Join-Path $work 'portable'
    New-Stage $stage $exe
    $zip = Join-Path $out "Twinkle Tray v$version-portable$archSuffix.zip"
    if (Test-Path $zip) { Remove-Item $zip -Force }
    Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -CompressionLevel Optimal
    $built += $zip
}

Write-Host ''
foreach ($file in $built) {
    $size = (Get-Item $file).Length / 1MB
    Write-Host ('{0}  ({1:N1} MB)' -f $file, $size)
}
