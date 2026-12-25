# Packaging the Rust app

`packaging\build.ps1` builds the release packages into `dist\rust` (plan phase 6):

| Package | File | What it is |
|---|---|---|
| Installer | `Twinkle Tray v<version>.exe` | Per-user NSIS installer, `nsis\installer.nsi`. Must be the release's first file: the update check downloads the first one. |
| Portable | `Twinkle Tray v<version>-portable.zip` | The exe built with the `portable` feature, which keeps its settings in `config\` beside it. |
| Store | `Twinkle Tray v<version>-store.appx` | The Microsoft Store package, `appx\AppxManifest.xml`. Unsigned: the Store signs it. |

arm64 builds (`-Arch arm64`) add `-arm64` to each name. Nothing is code-signed: the GitHub builds stay unsigned, and the app checks a downloaded update against the SHA-256 checksum GitHub publishes for it.

```powershell
packaging\build.ps1
```

```powershell
packaging\build.ps1 -Arch arm64 -Package installer,store
```

Needs Rust, NSIS 3 (`makensis` on the path, in Program Files, or electron-builder's cached copy) and the Windows SDK (`makeappx`, `makepri`).

## What the installer keeps from the Electron one

Existing installs, the Electron updater, winget and Chocolatey depend on these, so they don't change:

- The folder, `%LOCALAPPDATA%\Programs\twinkle-tray`, and the exe name, `Twinkle Tray.exe`.
- The uninstall entry `HKCU\...\Uninstall\5cfff8db-b587-542d-a90b-51d2e2742b09` (winget's ProductCode): its display name `Twinkle Tray <version>` and its uninstall strings, `"…\Uninstall Twinkle Tray.exe" /currentuser` and the same with `/S`.
- `HKCU\Software\5cfff8db-…` (`InstallLocation`, `KeepShortcuts`, `ShortcutName`), where an Electron installer looks for an install to replace.
- The switches: `/S`, `/D=`, `--force-run`, `--updated`; for the uninstaller also `/KEEP_APP_DATA`, `--delete-app-data` and `--keep-shortcuts`.
- The settings folder, `%APPDATA%\twinkle-tray`, which the uninstaller deletes (as Electron's does) unless the uninstall is part of an update.

Upgrading from Electron never runs the Electron uninstaller, which would delete the settings folder. The installer closes the app, deletes the Electron files itself and takes over the uninstall entry. Going back to an Electron installer also works: it runs this uninstaller with `--updated`, which keeps the settings.

Closing the app: a Rust app is asked to quit through its helper window, so it saves its settings, and gets 10 seconds. Anything still running from the install folder after that, or an Electron build, which has no such window, is stopped after 3 seconds.

## Testing an installer beside a real install

A test build gives the installer other identifiers, so it never touches a real install:

```powershell
makensis /DVERSION=1.18.0 /DVERSION_NUMERIC=1.18.0.0 /DARCH=x64 /DSTAGE_DIR=dist\rust\stage-x64\app /DOUT_FILE=test.exe /DROOT=. /DAPP_GUID=twinkle-tray-install-test /DINSTALL_FOLDER=twinkle-tray-install-test "/DSHORTCUT_NAME=Twinkle Tray Install Test" "/DRUN_VALUE=electron.app.Twinkle Tray Install Test" /DDATA_FOLDER=twinkle-tray-install-test /DTEST_BUILD packaging\nsis\installer.nsi
```

`TEST_BUILD` also stops it starting the app after installing. The installed exe still uses the real settings folder, so start it only with `--dev --user-data-dir=<folder>`.

`test-local.ps1` runs these checks with a test build: installing over Electron files (copied from a real Electron install, which is only read), closing a running app, the uninstall an Electron installer runs when going back, and a fresh install and uninstall.

## Testing with real Electron installers

An Electron installer always writes the real install's entry, so these tests run in Windows Sandbox (which needs the hypervisor on). Download the old installers from the GitHub releases into a folder, then:

```powershell
packaging\sandbox\run.ps1 -Installers <folder> -Results <folder>
```

It upgrades from each version in `-Versions` (the way the Electron updater runs the installer, then silently over the running Rust app, as winget does) and uninstalls. It also tries the portable zip and the Store package, and goes back to an Electron installer after a fresh install. Networking is off in the Sandbox, so no test install sends a usage ping. The first Electron installer run in a new Sandbox has crashed whatever its version; the scripts retry it once.

## Store package

Windows only installs an unsigned package if it has a startup task or alias when it is in developer mode and the package is registered from its folder. This one has both, so to try it on a PC with developer mode on, register the staged folder:

```powershell
Add-AppxPackage -Register "dist\rust\stage-x64\appx\AppxManifest.xml"
```

## Package managers

- **winget** (`xanderfrangos.twinkletray`): runs the installer with `/S` and finds the install by the uninstall entry's id. No change needed.
- **Chocolatey** (`twinkle-tray`, maintained in `brogers5/chocolatey-package-twinkle-tray`): runs the installer with `/S`, and the uninstaller from the uninstall entry with `/currentuser /S`. No change needed.
- **Scoop** (`extras/twinkle-tray`): unpacks the installer with 7-Zip and then electron-builder's inner `$PLUGINSDIR\app-64.7z`, which this installer doesn't have. Its manifest needs that `Expand-7zipArchive` step removed before the first Rust release reaches it. 7-Zip should then find the app's files at the top level of this installer (not checked: no 7-Zip on the test PC).
