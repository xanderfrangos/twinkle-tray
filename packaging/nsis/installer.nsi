; Twinkle Tray's installer (plan phase 6).
;
; A one-click, per-user installer that takes the Electron build's place:
; the same folder (%LOCALAPPDATA%\Programs\twinkle-tray), executable name,
; uninstall entry and switches, so the Electron updater, winget, Chocolatey
; and Scoop can run it as they run the Electron installer.
;
; Upgrading from Electron never runs the Electron uninstaller, which deletes
; the settings folder unless it is told the uninstall is part of an update.
; This installer removes the Electron files itself and takes over the
; uninstall entry. The settings in %APPDATA%\twinkle-tray stay as they are.
;
; Switches:
;   /S                  silent
;   /D=<folder>         install folder (must come last; NSIS's own)
;   --force-run         start the app after a silent install
;   --updated           accepted (the Electron updater's); starts the app
;   /currentuser, /allusers  accepted and ignored: the install is per-user
;
; The uninstaller takes /S, --updated or /KEEP_APP_DATA (keep the settings),
; --delete-app-data and --keep-shortcuts, as the Electron uninstaller does,
; so going back to an Electron installer leaves the settings in place.
;
; Built by packaging/build.ps1, which defines VERSION, VERSION_NUMERIC,
; ARCH (x64 or arm64), STAGE_DIR, OUT_FILE and ROOT.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include LogicLib.nsh
!include FileFunc.nsh
!include WinMessages.nsh
!include WinVer.nsh
!include x64.nsh
!include MUI2.nsh

!define PRODUCT_NAME "Twinkle Tray"
!define PUBLISHER "Xander Frangos"
!define APP_EXE "Twinkle Tray.exe"
!define UNINSTALLER "Uninstall Twinkle Tray.exe"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
; The Rust app's hidden helper window, which quits the app on WM_CLOSE
!define HELPER_CLASS "TwinkleTrayShellHelper"

; What an install is known by. A test build (TEST_BUILD, packaging\README.md)
; gives each of these another value, so it can run beside a real install.
!ifndef APP_GUID
  ; electron-builder's id: the v5 UUID it made from the app id,
  ; com.xanderfrangos.twinkle-tray. winget finds the install by it.
  !define APP_GUID "5cfff8db-b587-542d-a90b-51d2e2742b09"
!endif
!ifndef INSTALL_FOLDER
  !define INSTALL_FOLDER "twinkle-tray"
!endif
!ifndef SHORTCUT_NAME
  !define SHORTCUT_NAME "${PRODUCT_NAME}"
!endif
!ifndef RUN_VALUE
  !define RUN_VALUE "electron.app.Twinkle Tray"
!endif
!ifndef DATA_FOLDER
  !if ${ARCH} == "arm64"
    !define DATA_FOLDER "twinkle-tray-arm64"
  !else
    !define DATA_FOLDER "twinkle-tray"
  !endif
!endif
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_GUID}"
!define INSTALL_KEY "Software\${APP_GUID}"

Name "${PRODUCT_NAME}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${INSTALL_FOLDER}"
InstallDirRegKey HKCU "${INSTALL_KEY}" InstallLocation
BrandingText "${PRODUCT_NAME} ${VERSION}"
ShowInstDetails nevershow
ShowUninstDetails nevershow
AutoCloseWindow true

VIProductVersion "${VERSION_NUMERIC}"
VIFileVersion "${VERSION_NUMERIC}"
VIAddVersionKey /LANG=1033 "ProductName" "${PRODUCT_NAME}"
VIAddVersionKey /LANG=1033 "CompanyName" "${PUBLISHER}"
VIAddVersionKey /LANG=1033 "FileDescription" "${PRODUCT_NAME} Setup"
VIAddVersionKey /LANG=1033 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "LegalCopyright" "${PUBLISHER}"

!define MUI_ICON "${ROOT}\src\assets\logo.ico"
!define MUI_UNICON "${ROOT}\src\assets\logo.ico"
!define MUI_INSTFILESPAGE_COLORS "/windows"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var forceRun
Var keepAppData
Var deleteAppData
Var keepShortcuts
Var hadInstall

; ---------------------------------------------------------------------------
; Shared by the installer and the uninstaller

; Ends every copy of the app that runs from $INSTDIR: the Rust app is asked
; to quit through its helper window, so it saves its settings; what is
; still running after that (or an Electron build, which has no such window)
; is stopped. Leaves $0 at 0 when the executable is free, else 1.
!macro CloseAppFunction UN
Function ${UN}CloseApp
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  StrCpy $R5 0 ; whether a Rust app was asked to quit

  ; Ask each helper window whose process runs from $INSTDIR to close
  StrCpy $R0 0
  ${Do}
    FindWindow $R0 "${HELPER_CLASS}" "" 0 $R0
    ${If} $R0 == 0
      ${Break}
    ${EndIf}
    System::Call 'user32::GetWindowThreadProcessId(p R0, *i .R1)'
    ; PROCESS_QUERY_LIMITED_INFORMATION
    System::Call 'kernel32::OpenProcess(i 0x1000, i 0, i R1) p .R2'
    ${If} $R2 <> 0
      StrCpy $R4 1024
      System::Call 'kernel32::QueryFullProcessImageNameW(p R2, i 0, w .R3, *i R4)'
      System::Call 'kernel32::CloseHandle(p R2)'
      Push $R3
      Call ${UN}IsInInstallFolder
      Pop $R3
      ${If} $R3 == 1
        SendMessage $R0 ${WM_CLOSE} 0 0 /TIMEOUT=3000
        StrCpy $R5 1
      ${EndIf}
    ${EndIf}
  ${Loop}

  ; Wait for it to end: a running executable can't be opened for writing.
  ; 10 s for a Rust app that was asked; 3 s otherwise (the Electron updater
  ; quits its app right after it starts this installer).
  ${If} $R5 == 1
    StrCpy $R1 20
  ${Else}
    StrCpy $R1 6
  ${EndIf}
  Call ${UN}WaitForExe
  ${If} $0 != 0
    Call ${UN}StopProcesses
    StrCpy $R1 10
    Call ${UN}WaitForExe
  ${EndIf}
  ${If} $0 != 0
    ${Do}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${PRODUCT_NAME} is still running and can't be closed. Close it, then select Retry." /SD IDCANCEL IDRETRY retry
      ${Break}
      retry:
      Call ${UN}StopProcesses
      StrCpy $R1 10
      Call ${UN}WaitForExe
    ${LoopUntil} $0 == 0
  ${EndIf}

  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

; Whether the path on the stack is inside $INSTDIR (1 or 0). StrCmp
; ignores case, as Windows paths do.
Function ${UN}IsInInstallFolder
  Exch $R0
  Push $R1
  Push $R2
  StrLen $R1 "$INSTDIR\"
  StrCpy $R2 $R0 $R1
  ${If} $R2 == "$INSTDIR\"
    StrCpy $R0 1
  ${Else}
    StrCpy $R0 0
  ${EndIf}
  Pop $R2
  Pop $R1
  Exch $R0
FunctionEnd

; Wait up to $R1 half-seconds for the executable to be free. $0: 0 when it
; is (or doesn't exist), else 1.
Function ${UN}WaitForExe
  ${Do}
    ${IfNot} ${FileExists} "$INSTDIR\${APP_EXE}"
      StrCpy $0 0
      Return
    ${EndIf}
    ClearErrors
    FileOpen $0 "$INSTDIR\${APP_EXE}" a
    ${IfNot} ${Errors}
      FileClose $0
      StrCpy $0 0
      Return
    ${EndIf}
    IntOp $R1 $R1 - 1
    ${If} $R1 < 0
      StrCpy $0 1
      Return
    ${EndIf}
    Sleep 500
  ${Loop}
FunctionEnd

; Stop every process named ${APP_EXE} whose executable is in $INSTDIR.
; Plain Windows calls: WMI and PowerShell aren't always there or allowed.
Function ${UN}StopProcesses
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  Push $R6
  Push $R7
  ; TH32CS_SNAPPROCESS
  System::Call 'kernel32::CreateToolhelp32Snapshot(i 2, i 0) p .R0'
  ${If} $R0 <> -1
    ; PROCESSENTRY32W as a 32-bit process sees it: nine 4-byte fields, then
    ; the 260-character exe name (556 bytes)
    System::Call '*(i 556, i 0, i 0, i 0, i 0, i 0, i 0, i 0, i 0, &w260 "") p .R1'
    System::Call 'kernel32::Process32FirstW(p R0, p R1) i .R2'
    ${DoWhile} $R2 <> 0
      System::Call '*$R1(i, i, i .R3, i, i, i, i, i, i, &w260 .R4)'
      ${If} $R4 == "${APP_EXE}"
        ; PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION
        System::Call 'kernel32::OpenProcess(i 0x1001, i 0, i R3) p .R5'
        ${If} $R5 <> 0
          StrCpy $R7 1024
          System::Call 'kernel32::QueryFullProcessImageNameW(p R5, i 0, w .R6, *i R7)'
          Push $R6
          Call ${UN}IsInInstallFolder
          Pop $R6
          ${If} $R6 == 1
            System::Call 'kernel32::TerminateProcess(p R5, i 1)'
          ${EndIf}
          System::Call 'kernel32::CloseHandle(p R5)'
        ${EndIf}
      ${EndIf}
      System::Call 'kernel32::Process32NextW(p R0, p R1) i .R2'
    ${Loop}
    System::Free $R1
    System::Call 'kernel32::CloseHandle(p R0)'
  ${EndIf}
  Pop $R7
  Pop $R6
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

; The files an Electron build leaves in $INSTDIR. None of them are settings:
; those live in %APPDATA%.
Function ${UN}RemoveElectronFiles
  RMDir /r "$INSTDIR\locales"
  RMDir /r "$INSTDIR\resources"
  RMDir /r "$INSTDIR\swiftshader"
  Delete "$INSTDIR\*.pak"
  Delete "$INSTDIR\*.bin"
  Delete "$INSTDIR\*.dat"
  Delete "$INSTDIR\*.dll"
  Delete "$INSTDIR\vk_swiftshader_icd.json"
  Delete "$INSTDIR\LICENSE.electron.txt"
  Delete "$INSTDIR\LICENSES.chromium.html"
  Delete "$INSTDIR\uninstallerIcon.ico"
FunctionEnd
!macroend

!insertmacro CloseAppFunction ""
!insertmacro CloseAppFunction "un."

!macro SingleInstance NAME
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "${NAME}") p .r1 ?e'
  Pop $0
  ${If} $0 == 183 ; ERROR_ALREADY_EXISTS
    MessageBox MB_OK|MB_ICONEXCLAMATION "${PRODUCT_NAME} Setup is already running." /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
!macroend

; ---------------------------------------------------------------------------
; Installer

Function .onInit
  SetShellVarContext current
  !insertmacro SingleInstance "TwinkleTraySetup"

  ${IfNot} ${AtLeastWin10}
  ${OrIfNot} ${AtLeastBuild} 17763
    MessageBox MB_OK|MB_ICONSTOP "${PRODUCT_NAME} needs Windows 10 version 1809 or later." /SD IDOK
    SetErrorLevel 3
    Quit
  ${EndIf}
  !if ${ARCH} == "arm64"
    ${IfNot} ${IsNativeARM64}
      MessageBox MB_OK|MB_ICONSTOP "This copy of ${PRODUCT_NAME} is for ARM64 PCs. Download the x64 installer instead." /SD IDOK
      SetErrorLevel 3
      Quit
    ${EndIf}
  !else
    ${IfNot} ${RunningX64}
      MessageBox MB_OK|MB_ICONSTOP "${PRODUCT_NAME} needs 64-bit Windows." /SD IDOK
      SetErrorLevel 3
      Quit
    ${EndIf}
  !endif

  ${GetParameters} $R0
  StrCpy $forceRun 0
  ClearErrors
  ${GetOptions} $R0 "--force-run" $R1
  ${IfNot} ${Errors}
    StrCpy $forceRun 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "--updated" $R1
  ${IfNot} ${Errors}
    StrCpy $forceRun 1
  ${EndIf}
FunctionEnd

Section "Install"
  SetShellVarContext current
  StrCpy $hadInstall 0
  ${If} ${FileExists} "$INSTDIR\${APP_EXE}"
    StrCpy $hadInstall 1
  ${EndIf}

  DetailPrint "Closing ${PRODUCT_NAME}..."
  Call CloseApp
  ${If} $0 != 0
    SetErrorLevel 4
    Abort "${PRODUCT_NAME} is still running."
  ${EndIf}

  ; An Electron build: remove its files. Its uninstaller isn't run, so the
  ; settings stay; this installer takes over its uninstall entry below.
  ${If} ${FileExists} "$INSTDIR\resources\app.asar"
  ${OrIf} ${FileExists} "$INSTDIR\v8_context_snapshot.bin"
    DetailPrint "Removing the previous version..."
    Call RemoveElectronFiles
  ${EndIf}

  SetOutPath "$INSTDIR"
  ; Language files a newer version no longer has
  RMDir /r "$INSTDIR\localization"
  File "${STAGE_DIR}\${APP_EXE}"
  File "${STAGE_DIR}\LICENSE"
  SetOutPath "$INSTDIR\localization"
  File "${STAGE_DIR}\localization\*.json"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\${UNINSTALLER}"

  ; The uninstall entry, as electron-builder wrote it
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${PRODUCT_NAME} ${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\${UNINSTALLER}" /currentuser'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\${UNINSTALLER}" /currentuser /S'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE},0"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Comments" "Manage the brightness of monitors from your system tray"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" $0
  ; Where an Electron installer looks for an install to replace, so going
  ; back to one finds this install and runs its uninstaller with --updated
  WriteRegStr HKCU "${INSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${INSTALL_KEY}" "KeepShortcuts" "true"
  WriteRegStr HKCU "${INSTALL_KEY}" "ShortcutName" "${SHORTCUT_NAME}"

  ; Shortcuts on a new install only. An upgrade keeps the user's (the path
  ; they point to is the same).
  ${If} $hadInstall == 0
    CreateShortCut "$SMPROGRAMS\${SHORTCUT_NAME}.lnk" "$INSTDIR\${APP_EXE}"
    CreateShortCut "$DESKTOP\${SHORTCUT_NAME}.lnk" "$INSTDIR\${APP_EXE}"
  ${ElseIfNot} ${FileExists} "$SMPROGRAMS\${SHORTCUT_NAME}.lnk"
    CreateShortCut "$SMPROGRAMS\${SHORTCUT_NAME}.lnk" "$INSTDIR\${APP_EXE}"
  ${EndIf}
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

Function .onInstSuccess
  ${If} ${Silent}
  ${AndIf} $forceRun != 1
    Return
  ${EndIf}
  !ifndef TEST_BUILD
    SetOutPath "$INSTDIR"
    Exec '"$INSTDIR\${APP_EXE}"'
  !endif
FunctionEnd

; ---------------------------------------------------------------------------
; Uninstaller

Function un.onInit
  SetShellVarContext current
  ${GetParameters} $R0
  StrCpy $keepAppData 0
  StrCpy $deleteAppData 0
  StrCpy $keepShortcuts 0
  ClearErrors
  ${GetOptions} $R0 "--updated" $R1
  ${IfNot} ${Errors}
    StrCpy $keepAppData 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/KEEP_APP_DATA" $R1
  ${IfNot} ${Errors}
    StrCpy $keepAppData 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "--delete-app-data" $R1
  ${IfNot} ${Errors}
    StrCpy $deleteAppData 1
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "--keep-shortcuts" $R1
  ${IfNot} ${Errors}
    StrCpy $keepShortcuts 1
  ${EndIf}

  ${IfNot} ${Silent}
    MessageBox MB_OKCANCEL|MB_ICONQUESTION "Are you sure you want to uninstall ${PRODUCT_NAME}?" IDOK +2
    Quit
  ${EndIf}
FunctionEnd

Section "Uninstall"
  SetShellVarContext current
  Call un.CloseApp
  ${If} $0 != 0
    SetErrorLevel 4
    Abort "${PRODUCT_NAME} is still running."
  ${EndIf}

  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\LICENSE"
  RMDir /r "$INSTDIR\localization"
  ; Electron files left by a failed upgrade (only when they are Electron's:
  ; /D may have put the app in a folder shared with others)
  ${If} ${FileExists} "$INSTDIR\resources\app.asar"
  ${OrIf} ${FileExists} "$INSTDIR\v8_context_snapshot.bin"
    Call un.RemoveElectronFiles
  ${EndIf}
  Delete "$INSTDIR\${UNINSTALLER}"
  RMDir "$INSTDIR"

  ${If} $keepShortcuts == 0
  ${AndIf} $keepAppData == 0
    Delete "$SMPROGRAMS\${SHORTCUT_NAME}.lnk"
    Delete "$DESKTOP\${SHORTCUT_NAME}.lnk"
  ${EndIf}

  ; Settings go unless this is part of an update (as with Electron's)
  ${If} $deleteAppData == 1
  ${OrIf} $keepAppData == 0
    DeleteRegValue HKCU "${RUN_KEY}" "${RUN_VALUE}"
    RMDir /r "$APPDATA\${DATA_FOLDER}"
  ${EndIf}

  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${INSTALL_KEY}"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd
