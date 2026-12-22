; Both packages register per machine and write their own uninstall.exe.
!include "x64.nsh"
!ifndef WIN_VERSION
  !error "Build via tools/release.sh to supply VERSION and WIN_VERSION"
!endif
VIProductVersion "${WIN_VERSION}"

!macro QimuChooseDirectory Key Folder
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP|MB_OK "此版本需要 64 位 Windows。" /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  ReadRegStr $0 HKLM "Software\${Key}" "InstallDir"
  ${If} $0 != ""
    StrCpy $INSTDIR $0
  ${ElseIf} $INSTDIR == "$PROGRAMFILES64\${Folder}"
    ; Respect a custom /D path. Never select removable or mapped drives by default.
    System::Call 'kernel32::GetDriveTypeW(w "D:\") i.r1'
    ${If} $1 == 3
      StrCpy $INSTDIR "D:\Program Files\${Folder}"
    ${EndIf}
  ${EndIf}
!macroend

!macro QimuValidateDirectory Key OtherKey OtherExe
  GetFullPathName $0 "$INSTDIR"
  ReadRegStr $1 HKLM "Software\${Key}" "InstallDir"
  ${If} $1 != ""
    GetFullPathName $1 "$1"
    ${If} $0 != $1
      MessageBox MB_ICONSTOP|MB_OK "升级须使用原安装目录 $1。若需迁移，请先备份数据并卸载旧版。" /SD IDOK
      SetErrorLevel 1
      Abort
    ${EndIf}
  ${EndIf}
  ReadRegStr $1 HKLM "Software\${OtherKey}" "InstallDir"
  ${If} $1 != ""
    GetFullPathName $1 "$1"
  ${EndIf}
  ${If} $0 == $1
  ${OrIf} ${FileExists} "$INSTDIR\${OtherExe}"
    MessageBox MB_ICONSTOP|MB_OK "客户端与服务端必须安装到不同目录，请重新选择。" /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
!macroend
