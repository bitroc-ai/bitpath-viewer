Unicode true
Name "BitPath Viewer"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\BitPath Viewer"
InstallDirRegKey HKCU "Software\BitPath Viewer" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUninstDetails show

!define MUI_ICON "${PAYLOAD}\bitpath.ico"
!define MUI_UNICON "${MUI_ICON}"
!include "MUI2.nsh"
!include "x64.nsh"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "BitPath Viewer requires Windows x64."
    Abort
  ${EndIf}
FunctionEnd

Section "BitPath Viewer"
  SetOutPath "$INSTDIR"
  File "${PAYLOAD}\bitpath-viewer.exe"
  File "${PAYLOAD}\libopenslide-1.dll"
  SetOutPath "$INSTDIR\Licenses"
  File /r "${PAYLOAD}\Licenses\*"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\BitPath Viewer" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\BitPathViewer" "DisplayName" "BitPath Viewer"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\BitPathViewer" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\BitPathViewer" "DisplayIcon" "$INSTDIR\bitpath-viewer.exe,0"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\BitPathViewer" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  CreateDirectory "$SMPROGRAMS\BitPath Viewer"
  CreateShortcut "$SMPROGRAMS\BitPath Viewer\BitPath Viewer.lnk" "$INSTDIR\bitpath-viewer.exe"
  CreateShortcut "$SMPROGRAMS\BitPath Viewer\Uninstall.lnk" "$INSTDIR\Uninstall.exe"
SectionEnd

Section "Uninstall"
  Delete "$SMPROGRAMS\BitPath Viewer\BitPath Viewer.lnk"
  Delete "$SMPROGRAMS\BitPath Viewer\Uninstall.lnk"
  RMDir "$SMPROGRAMS\BitPath Viewer"
  Delete "$INSTDIR\bitpath-viewer.exe"
  Delete "$INSTDIR\libopenslide-1.dll"
  RMDir /r "$INSTDIR\Licenses"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "Software\BitPath Viewer"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\BitPathViewer"
SectionEnd
