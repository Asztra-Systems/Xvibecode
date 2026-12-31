; The setup program. build.ps1 runs this and says what goes into it.
Unicode true
ManifestDPIAware true
ManifestSupportedOS all
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 32
AllowSkipFiles off

!include MUI2.nsh
!include LogicLib.nsh
!include WinVer.nsh
!include x64.nsh
!include FileFunc.nsh

; Another name installs beside this one, to try out setup itself.
!ifndef NAME
  !define NAME "Xvibecode"
!endif
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Asztra-Systems.${NAME}"

Name "${NAME}"
Caption "${NAME} ${VERSION} Setup"
BrandingText "${NAME} ${VERSION}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
InstallDirRegKey HKCU "${KEY}" "InstallLocation"

VIProductVersion "${NUMBERS}"
VIAddVersionKey ProductName "${NAME}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey FileDescription "${NAME} Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey CompanyName "Asztra Systems"
VIAddVersionKey LegalCopyright "Copyright 2026 Danny Phung"

!define MUI_ICON "..\..\assets\brand\xvibecode.ico"
!define MUI_UNICON "..\..\assets\brand\xvibecode.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${SIDE}"
!define MUI_WELCOMEPAGE_TITLE "Install ${NAME} ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "This installs ${NAME} for you alone, in$\r$\n$INSTDIR$\r$\n$\r$\nAn older version there is replaced. Your settings, workspaces, projects and text that was kept unsaved stay as they are.$\r$\n$\r$\nTo use Source Control, install Git for Windows as well."
!define MUI_FINISHPAGE_TITLE "${NAME} is installed"
!define MUI_FINISHPAGE_TEXT "Open it from the Start menu.$\r$\n$\r$\nTo remove it, go to Installed apps in the settings of Windows."
!define MUI_UNCONFIRMPAGE_TEXT_TOP "This removes the program and its shortcut. Your settings, workspaces, projects and text that was kept unsaved stay as they are."

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  SetRegView 64
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastBuild} 17763
    MessageBox MB_OK|MB_ICONSTOP "${NAME} needs 64-bit Windows, version 1809 or later." /SD IDOK
    Abort
  ${EndIf}
  ; With /D= it can be any folder. One with other things of these names is left alone.
  ${IfNot} ${FileExists} "$INSTDIR\xvibecode.exe"
    ${If} ${FileExists} "$INSTDIR\LICENSE"
    ${OrIf} ${FileExists} "$INSTDIR\uninstall.exe"
    ${OrIf} ${FileExists} "$INSTDIR\THIRD-PARTY-NOTICES.md"
    ${OrIf} ${FileExists} "$INSTDIR\NOTICE"
    ${OrIf} ${FileExists} "$INSTDIR\licenses\*.*"
      MessageBox MB_OK|MB_ICONSTOP "There is something else in$\r$\n$INSTDIR$\r$\n$\r$\nChoose another folder for ${NAME}." /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.onInit
  SetRegView 64
FunctionEnd

; Never ends the program. It may have unsaved work, or a shell that is busy.
!macro WAIT_UNTIL_CLOSED
  ${If} ${FileExists} "$INSTDIR\xvibecode.exe"
    ${Do}
      ; Nothing can write to a program that runs.
      ClearErrors
      FileOpen $0 "$INSTDIR\xvibecode.exe" a
      ${IfNot} ${Errors}
        FileClose $0
        ${ExitDo}
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${NAME} is open. Save your work and close it, then choose Retry." /SD IDCANCEL IDRETRY +2
        Abort
    ${Loop}
  ${EndIf}
!macroend

Section
  !insertmacro WAIT_UNTIL_CLOSED
  SetOutPath "$INSTDIR\licenses"
  File "${CORE}\assets\fonts\LICENSE-eXposition-Sans.txt"
  File "..\..\assets\icons\LICENSE-Lucide.txt"
  File "..\..\src\file_icons\LICENSE-Material.txt"
  File "..\..\src\file_icons\LICENSE-VSCode.txt"
  File "..\..\src\file_icons\NOTICE-Seti.txt"
  File "LICENSE-taffy.txt"
  File "LICENSE-accesskit-Chromium.txt"
  File "/oname=Rust-crates.txt" "${CRATES}"
  File "/oname=Rust-library.html" "${LIBRARY}"
  ; The shortcut starts the program in this folder.
  SetOutPath "$INSTDIR"
  File "..\..\LICENSE"
  File "..\..\NOTICE"
  File "..\..\THIRD-PARTY-NOTICES.md"
  File "/oname=xvibecode.exe" "${PROGRAM}"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\xvibecode.exe"

  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\xvibecode.exe"
  WriteRegStr HKCU "${KEY}" "Publisher" "Asztra Systems"
  WriteRegStr HKCU "${KEY}" "URLInfoAbout" "https://github.com/Asztra-Systems/Xvibecode"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" $0
SectionEnd

; Takes away what is above and nothing else. $LOCALAPPDATA\Xvibecode is the user's: settings, workspaces, which folders
; are trusted, and the unsaved text in its folders `unsaved` and `recovery`.
Section Uninstall
  !insertmacro WAIT_UNTIL_CLOSED
  Delete "$INSTDIR\xvibecode.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.md"
  Delete "$INSTDIR\licenses\LICENSE-eXposition-Sans.txt"
  Delete "$INSTDIR\licenses\LICENSE-Lucide.txt"
  Delete "$INSTDIR\licenses\LICENSE-Material.txt"
  Delete "$INSTDIR\licenses\LICENSE-VSCode.txt"
  Delete "$INSTDIR\licenses\NOTICE-Seti.txt"
  Delete "$INSTDIR\licenses\LICENSE-taffy.txt"
  Delete "$INSTDIR\licenses\LICENSE-accesskit-Chromium.txt"
  Delete "$INSTDIR\licenses\Rust-crates.txt"
  Delete "$INSTDIR\licenses\Rust-library.html"
  RMDir "$INSTDIR\licenses"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  ; These can be for another one by now, in another folder.
  ReadRegStr $0 HKCU "${KEY}" "InstallLocation"
  ${If} $0 == $INSTDIR
    Delete "$SMPROGRAMS\${NAME}.lnk"
    DeleteRegKey HKCU "${KEY}"
  ${EndIf}
SectionEnd
