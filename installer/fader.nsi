; Fader installer for Windows.
;
; Installs for the current user only (no admin prompt) into
; %LOCALAPPDATA%\Programs\Fader, adds a Start menu entry and an entry in
; Settings > Apps so it can be uninstalled. Running a newer installer over an
; old one upgrades in place. Settings live in %APPDATA%\Fader and are kept on
; upgrade; uninstalling keeps them unless you tick the box to remove them.
;
; Build:  makensis -DVERSION=0.1.0 -DEXE=..\target\release\fader.exe installer\fader.nsi

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma

!ifndef VERSION
  !define VERSION "0.1.0"
!endif
!ifndef EXE
  !define EXE "..\target\x86_64-pc-windows-gnu\release\fader.exe"
!endif
!ifndef OUTFILE
  !define OUTFILE "Fader-${VERSION}-setup.exe"
!endif

!define APP "Fader"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Fader"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\Fader"
InstallDirRegKey HKCU "${UNINST_KEY}" "InstallLocation"
RequestExecutionLevel user
BrandingText "Fader ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Fader"
VIAddVersionKey "FileDescription" "Fader installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" ""

!include "MUI2.nsh"
!include "LogicLib.nsh"

!define MUI_ICON "fader.ico"
!define MUI_UNICON "fader.ico"
!define MUI_ABORTWARNING

!define MUI_WELCOMEPAGE_TITLE "Install Fader ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "Fader sets the volume of your game, Discord and everything else on their own, with hotkeys that work in game, and can play to your headphones and speakers at once.$\r$\n$\r$\nIt installs just for you and doesn't need administrator rights. If Fader is already installed, this updates it and keeps your settings."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\fader.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start Fader now"
!define MUI_FINISHPAGE_TEXT "Fader runs in the tray, next to the clock. Double-click its icon to open it. You can turn on Start with Windows in its Settings."
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!define MUI_COMPONENTSPAGE_TEXT_TOP "Your settings are kept unless you choose to remove them too."
!insertmacro MUI_UNPAGE_COMPONENTS
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Closes a running Fader so its files can be replaced or removed.
!macro CloseFader DIR
  ${If} ${FileExists} "${DIR}\fader.exe"
    nsExec::Exec '"${DIR}\fader.exe" --quit'
    Pop $0
    ; Wait up to 5 s for it to let go of the exe.
    StrCpy $1 0
    ${Do}
      ClearErrors
      FileOpen $2 "${DIR}\fader.exe" a
      ${IfNot} ${Errors}
        FileClose $2
        ${Break}
      ${EndIf}
      Sleep 250
      IntOp $1 $1 + 1
    ${LoopUntil} $1 >= 20
  ${EndIf}
!macroend

Section "Fader" SecMain
  SectionIn RO
  SetOutPath "$INSTDIR"
  !insertmacro CloseFader "$INSTDIR"

  ClearErrors
  File "${EXE}"
  ${If} ${Errors}
    MessageBox MB_OK|MB_ICONEXCLAMATION "Fader is still running and couldn't be replaced. Quit it from its tray icon, then run this installer again."
    Abort
  ${EndIf}
  File "fader.ico"
  File /oname=README.md "..\README.md"

  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Fader.lnk" "$INSTDIR\fader.exe" "" "$INSTDIR\fader.ico" 0

  ; Settings > Apps entry.
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "Fader"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "Fader"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\fader.ico"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" 1200

  ; If Start with Windows was on for a copy elsewhere, point it here now.
  ReadRegStr $0 HKCU "${RUN_KEY}" "Fader"
  ${If} $0 != ""
    WriteRegStr HKCU "${RUN_KEY}" "Fader" '"$INSTDIR\fader.exe" --background'
  ${EndIf}
SectionEnd

Section "un.Fader" UnSecMain
  SectionIn RO
  !insertmacro CloseFader "$INSTDIR"
  Delete "$INSTDIR\fader.exe"
  Delete "$INSTDIR\fader.old.exe"
  Delete "$INSTDIR\fader.new.exe"
  Delete "$INSTDIR\fader.ico"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Fader.lnk"
  DeleteRegKey HKCU "${UNINST_KEY}"
  ; Stop it starting with Windows, if it was set to.
  DeleteRegValue HKCU "${RUN_KEY}" "Fader"
SectionEnd

Section /o "un.Also remove my settings" UnSecSettings
  Delete "$APPDATA\Fader\fader.toml"
  Delete "$APPDATA\Fader\fader.backup.toml"
  Delete "$APPDATA\Fader\fader.log"
  Delete "$APPDATA\Fader\fader.old.log"
  Delete "$APPDATA\Fader\update-token"
  Delete "$APPDATA\Fader\update-token.txt"
  Delete "$APPDATA\Fader\routed-apps.txt"
  RMDir "$APPDATA\Fader"
SectionEnd

LangString DESC_UnSecSettings ${LANG_ENGLISH} "Your groups, hotkeys and devices in $APPDATA\Fader."
!insertmacro MUI_UNFUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${UnSecSettings} $(DESC_UnSecSettings)
!insertmacro MUI_UNFUNCTION_DESCRIPTION_END
