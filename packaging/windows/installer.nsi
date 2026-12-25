; The Windows installer. Called by package.ps1 and cross-package.sh with
; VERSION, SOURCE (folder with the files) and OUT (the installer to create).
;
; Ferrum is installed for the current user only, so no administrator rights
; are needed.

Unicode true
!include "MUI2.nsh"

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Ferrum"

Name "Ferrum"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Ferrum"
InstallDirRegKey HKCU "${KEY}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Ferrum"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "Ferrum setup"
VIAddVersionKey "LegalCopyright" ""

!define MUI_ICON "..\..\crates\app\assets\icon.ico"
!define MUI_UNICON "..\..\crates\app\assets\icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\ferrum.exe"

!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Ferrum" SectionProgram
    SectionIn RO
    SetOutPath "$INSTDIR"
    ; Fails while Ferrum is running; NSIS then offers to try again.
    File "${SOURCE}\ferrum.exe"
    File "${SOURCE}\ferrum-uci.exe"
    File "${SOURCE}\GUIDE.md"
    File "${SOURCE}\THIRD-PARTY-LICENSES.txt"
    CreateShortcut "$SMPROGRAMS\Ferrum.lnk" "$INSTDIR\ferrum.exe"

    WriteUninstaller "$INSTDIR\uninstall.exe"
    WriteRegStr HKCU "${KEY}" "DisplayName" "Ferrum"
    WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\ferrum.exe"
    WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
    SectionGetSize ${SectionProgram} $0
    WriteRegDWORD HKCU "${KEY}" "EstimatedSize" $0
SectionEnd

; Ferrum then appears under "Open with". It does not take over the file type.
Section "Offer Ferrum for PGN files" SectionFiles
    WriteRegStr HKCU "Software\Classes\Ferrum.pgn" "" "Chess game"
    WriteRegStr HKCU "Software\Classes\Ferrum.pgn\shell\open\command" "" '"$INSTDIR\ferrum.exe" "%1"'
    WriteRegStr HKCU "Software\Classes\.pgn\OpenWithProgids" "Ferrum.pgn" ""
SectionEnd

Section /o "Desktop shortcut" SectionDesktop
    CreateShortcut "$DESKTOP\Ferrum.lnk" "$INSTDIR\ferrum.exe"
SectionEnd

; Settings and the last game in %APPDATA%\Ferrum are kept.
Section "Uninstall"
    Delete "$INSTDIR\ferrum.exe"
    Delete "$INSTDIR\ferrum-uci.exe"
    Delete "$INSTDIR\GUIDE.md"
    Delete "$INSTDIR\THIRD-PARTY-LICENSES.txt"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    Delete "$SMPROGRAMS\Ferrum.lnk"
    Delete "$DESKTOP\Ferrum.lnk"
    DeleteRegValue HKCU "Software\Classes\.pgn\OpenWithProgids" "Ferrum.pgn"
    DeleteRegKey HKCU "Software\Classes\Ferrum.pgn"
    DeleteRegKey HKCU "${KEY}"
SectionEnd
