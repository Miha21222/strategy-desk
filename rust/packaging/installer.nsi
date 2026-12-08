; Strategy Desk (Rust) — per-user Windows installer. Stage 7, docs/rust/TZ.md.
;
; Built by scripts/rust/build-installer.ps1 (owner's PC) and by
; .github/workflows/rust-release.yml (demo template, artifacts only):
;
;   makensis /DVERSION=0.3.0 /DVI_VERSION=0.3.0.0 /DSRC_EXE=<strategy-desk.exe>
;            /DSRC_TVMCP=<staged tvmcp payload dir> /DOUT_FILE=<setup.exe>
;            [/DICON=<icon.ico>] [/DSD_DIRNAME="Strategy Desk RS"] rust/packaging/installer.nsi
;
; What it does, and what it promises the updater (desk_app::update):
;   * per user, no UAC: %LOCALAPPDATA%\Programs\<SD_DIRNAME>, a Start-menu
;     shortcut, an entry in «Apps» (HKCU Uninstall key), uninstall.exe beside
;     the exe (the desk reads «installed» from that file);
;   * layout: strategy-desk.exe, tvmcp\ (pyproject + uv.lock + sources, see
;     desk_app::runtime::find_payload), uninstall.exe. No uv: the app
;     downloads the pinned one (rust/packaging/pins.toml) when it provisions;
;   * /S = silent (the updater), /D=<dir> = another folder (the CI smoke),
;     /RELAUNCH = start the desk when done (the updater; the desk has exited);
;   * a «Компоненты» page with «Ярлык на рабочем столе» (on by default). The
;     choice is remembered (HKCU uninstall key, DesktopShortcut): a silent
;     update keeps it, a silent install that never chose makes none;
;     /DESKTOP=1|0 decides it on the command line (the CI smoke);
;   * an install over a running desk waits up to 60 s for the exe to be free
;     (the updater's own exit, or a scheduled `strategy-desk run` finishing),
;     then asks (silent: exit code 2, nothing replaced);
;   * the uninstaller asks whether to remove the Python runtime the app built
;     (%APPDATA%\strategy-desk-rs\py, ~600 MB; silent = keep, /REMOVERUNTIME =
;     remove), removes the app's own Task Scheduler jobs that point at THIS
;     exe, and never touches settings, chats, logs or the vault.
;
; SD_DIRNAME stays «Strategy Desk RS» in 0.3.0: the Electron desk (0.2.x) is
; installed in %LOCALAPPDATA%\Programs\Strategy Desk and stays there during
; the 0.3.0 switchover; sharing the folder would let either
; uninstaller delete the other app. An update installs over the folder in
; InstallDirRegKey, so renaming it later is a migration, not a define.
;
; Saved as UTF-8 with BOM, so makensis (Unicode) reads the Russian strings.

Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh
!include x64.nsh
!include Sections.nsh

!ifndef VERSION
  !error "VERSION is required (makensis /DVERSION=0.3.0 ...)"
!endif
!ifndef SRC_EXE
  !error "SRC_EXE is required (the release strategy-desk.exe)"
!endif
!ifndef SRC_SKILLS
  !error "SRC_SKILLS is required (the repo's skills folder)"
!endif
!ifndef SRC_TVMCP
  !error "SRC_TVMCP is required (the staged tvmcp payload folder)"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "strategy-desk-${VERSION}-x64-setup.exe"
!endif
!ifndef VI_VERSION
  !define VI_VERSION "0.0.0.0"
!endif
!ifndef SD_DIRNAME
  !define SD_DIRNAME "Strategy Desk RS"
!endif

!define EXE "strategy-desk.exe"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\StrategyDeskRs"
!define DATA_DIR "$APPDATA\strategy-desk-rs"
!define WAIT_TRIES 120 ; × 500 ms

Name "${SD_DIRNAME}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${SD_DIRNAME}"
InstallDirRegKey HKCU "${UNINST_KEY}" "InstallLocation"
BrandingText "${SD_DIRNAME} ${VERSION}"

VIProductVersion "${VI_VERSION}"
VIAddVersionKey /LANG=1049 "ProductName" "${SD_DIRNAME}"
VIAddVersionKey /LANG=1049 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1049 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1049 "FileDescription" "Установщик ${SD_DIRNAME}"
VIAddVersionKey /LANG=1049 "LegalCopyright" "Strategy Desk"

!ifdef ICON
  !define MUI_ICON "${ICON}"
  !define MUI_UNICON "${ICON}"
!endif
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Запустить ${SD_DIRNAME}"

!define MUI_COMPONENTSPAGE_NODESC
!define MUI_COMPONENTSPAGE_TEXT_TOP "Что сделать при установке. Снятую галочку установщик запомнит."
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"

; Wait until nothing runs strategy-desk.exe: a running exe cannot be opened
; for writing. Defined twice (installer and uninstaller need their own copy).
!macro SD_WAIT_EXE_FREE un
  Function ${un}sdWaitExeFree
    IfFileExists "$INSTDIR\${EXE}" 0 sdFree
    StrCpy $R9 0
    sdTry:
      ClearErrors
      FileOpen $R8 "$INSTDIR\${EXE}" a
      IfErrors sdBusy
      FileClose $R8
      Goto sdFree
    sdBusy:
      IntOp $R9 $R9 + 1
      IntCmp $R9 ${WAIT_TRIES} sdTimeout 0 sdTimeout
      Sleep 500
      Goto sdTry
    sdTimeout:
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${SD_DIRNAME} ещё работает (окно или запланированный обзор).$\r$\n$\r$\nЗакройте окно или дождитесь конца обзора и нажмите «Повтор»." /SD IDCANCEL IDRETRY sdRetry
      SetErrorLevel 2
      Quit
    sdRetry:
      StrCpy $R9 0
      Goto sdTry
    sdFree:
  FunctionEnd
!macroend
!insertmacro SD_WAIT_EXE_FREE ""
!insertmacro SD_WAIT_EXE_FREE "un."

Function un.onInit
  SetShellVarContext current
FunctionEnd

Section "!${SD_DIRNAME}" SecMain
  SectionIn RO
  SetOutPath "$INSTDIR"
  Call sdWaitExeFree

  ; The payload is replaced as a whole: a file dropped by a newer tvmcp
  ; must not linger from the old one.
  RMDir /r "$INSTDIR\tvmcp"
  File "/oname=${EXE}" "${SRC_EXE}"
  SetOutPath "$INSTDIR\tvmcp"
  File /r "${SRC_TVMCP}\*"
  ; 0.5: the daily-trading-plan skill. strategy-desk.exe copies it into
  ; %USERPROFILE%\.tvmcp\skill_restore on a plan run, keeping LESSONS.md.
  RMDir /r "$INSTDIR\skills"
  SetOutPath "$INSTDIR\skills\daily-trading-plan"
  File /r "${SRC_SKILLS}\daily-trading-plan\*"
  SetOutPath "$INSTDIR"

  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${SD_DIRNAME}.lnk" "$INSTDIR\${EXE}" "" "$INSTDIR\${EXE}" 0

  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${SD_DIRNAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "Strategy Desk"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"

  ; The updater's install: the desk exited before we started, start it again.
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/RELAUNCH" $R1
  ${IfNot} ${Errors}
    Exec '"$INSTDIR\${EXE}"'
  ${EndIf}
SectionEnd

Section "Ярлык на рабочем столе" SecDesktop
  CreateShortcut "$DESKTOP\${SD_DIRNAME}.lnk" "$INSTDIR\${EXE}" "" "$INSTDIR\${EXE}" 0
SectionEnd

; Remember the choice; an unticked box also takes away a shortcut made before.
Section "-desktopChoice"
  ${If} ${SectionIsSelected} ${SecDesktop}
    WriteRegDWORD HKCU "${UNINST_KEY}" "DesktopShortcut" 1
  ${Else}
    Delete "$DESKTOP\${SD_DIRNAME}.lnk"
    WriteRegDWORD HKCU "${UNINST_KEY}" "DesktopShortcut" 0
  ${EndIf}
SectionEnd

Function .onInit
  SetShellVarContext current
  ; The desktop shortcut: /DESKTOP=1|0, else the remembered choice, else on
  ; when someone sees the page and off for a silent install that never chose.
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/DESKTOP=" $R1
  ${If} ${Errors}
    ClearErrors
    ReadRegDWORD $R1 HKCU "${UNINST_KEY}" "DesktopShortcut"
    ${If} ${Errors}
      ${If} ${Silent}
        StrCpy $R1 0
      ${Else}
        StrCpy $R1 1
      ${EndIf}
    ${EndIf}
  ${EndIf}
  ${If} $R1 == 0
    !insertmacro UnselectSection ${SecDesktop}
  ${EndIf}
FunctionEnd

Section "Uninstall"
  Call un.sdWaitExeFree

  ; The Python runtime the app built for itself: asked, silent = keep.
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/REMOVERUNTIME" $R1
  ${IfNot} ${Errors}
    RMDir /r "${DATA_DIR}\py"
  ${ElseIf} ${FileExists} "${DATA_DIR}\py\*.*"
    MessageBox MB_YESNO|MB_ICONQUESTION "Удалить также окружение Python, которое приложение собрало для себя (около 600 МБ в AppData)?$\r$\n$\r$\nНастройки, чаты и папка с обзорами не удаляются никогда. Окружение соберётся заново при следующей установке." /SD IDNO IDNO sdKeepRuntime
    RMDir /r "${DATA_DIR}\py"
    sdKeepRuntime:
  ${EndIf}

  ; The desk's own scheduled reviews, only those that run THIS exe (a 32-bit
  ; installer would otherwise get SysWOW64's PowerShell).
  ${If} ${RunningX64}
    ${DisableX64FSRedirection}
  ${EndIf}
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "Get-ScheduledTask -TaskName 'Strategy Desk *' -ErrorAction SilentlyContinue | Where-Object { @($$_.Actions | Where-Object { $$_.Execute.Trim([char]34) -eq '$INSTDIR\${EXE}' }).Count -gt 0 } | Unregister-ScheduledTask -Confirm:$$false"`
  Pop $0
  ${If} ${RunningX64}
    ${EnableX64FSRedirection}
  ${EndIf}

  Delete "$INSTDIR\${EXE}"
  RMDir /r "$INSTDIR\tvmcp"
  RMDir /r "$INSTDIR\skills"
  Delete "$INSTDIR\uninstall.exe"
  ; Not /r: whatever the owner put here himself stays, and so does the folder.
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${SD_DIRNAME}.lnk"
  Delete "$DESKTOP\${SD_DIRNAME}.lnk"
  DeleteRegKey HKCU "${UNINST_KEY}"
SectionEnd
