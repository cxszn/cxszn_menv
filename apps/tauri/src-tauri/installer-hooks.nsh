; Shared by the installer and uninstaller after MUI has selected a language.
!macro MENV_ABORT ZH EN
  ${If} $LANGUAGE == ${LANG_SIMPCHINESE}
    Abort "${ZH}"
  ${Else}
    Abort "${EN}"
  ${EndIf}
!macroend

; Do not follow an existing junction when installing or removing packaged files.
!macro MENV_CHECK_FOLDER NAME
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\${NAME}") i.r0'
  ${If} $0 != -1
    IntOp $0 $0 & 0x410
    ${If} $0 != 16
      !insertmacro MENV_ABORT "请确保 $INSTDIR\${NAME} 是普通文件夹，不能使用文件或目录联接。" "MEnv requires a regular directory at $INSTDIR\${NAME}."
    ${EndIf}
  ${EndIf}
!macroend

!macro MENV_CHECK_CLI
  ${If} ${FileExists} "$INSTDIR\bin\cxszn-menv.exe"
    ; Fail before changing the installation if the helper is in use.
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\bin\cxszn-menv.exe", i 0x40010000, i 0, p 0, i 3, i 0x00200000, p 0) p.r0'
    ${If} $0 == -1
      !insertmacro MENV_ABORT "请关闭 MEnv 命令行程序后重试。" "Close the MEnv command-line program and retry."
    ${EndIf}
    System::Call 'kernel32::CloseHandle(p r0)'
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro MENV_CHECK_FOLDER "bin"
  !insertmacro MENV_CHECK_FOLDER "docs"
  !insertmacro MENV_CHECK_CLI
  ; Only migrate documentation from a previous MEnv installation in this folder.
  ReadRegStr $0 SHCTX "${MANUPRODUCTKEY}" ""
  ${If} $0 == "$INSTDIR"
  ${AndIf} ${FileExists} "$INSTDIR\uninstall.exe"
    StrCpy $MEnvPreviousInstall 1
  ${EndIf}
!macroend

Var MEnvPreviousInstall

!macro MENV_MOVE_OLD_GUIDE NAME
  ${If} ${FileExists} "$INSTDIR\${NAME}"
    ClearErrors
    FileOpen $0 "$INSTDIR\${NAME}" r
    ${IfNot} ${Errors}
      FileRead $0 $1 6
      FileClose $0
      ${If} $1 == "# MEnv"
        ; Preserve edits in older guides without overwriting an earlier copy.
        Rename "$INSTDIR\${NAME}" "$INSTDIR\docs\previous-${NAME}"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Tauri extracts all Cargo binaries at the root and may delete the old main
  ; binary (cxszn-menv.exe) during an upgrade. Publish the bundled CLI directly.
  !searchreplace MENV_CONSOLE_SRCPATH "${MAINBINARYSRCPATH}" "\MEnv.exe" "\cxszn-menv.exe"
  SetOutPath "$INSTDIR\bin"
  File "/oname=cxszn-menv.exe" "${MENV_CONSOLE_SRCPATH}"
  SetOutPath "$INSTDIR"
  Delete "$INSTDIR\cxszn-menv.exe"
  ${If} ${FileExists} "$INSTDIR\cxszn-menv.exe"
    !insertmacro MENV_ABORT "请关闭 MEnv 命令行程序后重新安装。" "Close the MEnv command-line program and retry installation."
  ${EndIf}
  ${If} $MEnvPreviousInstall == 1
    !insertmacro MENV_MOVE_OLD_GUIDE "README.zh-CN.md"
    !insertmacro MENV_MOVE_OLD_GUIDE "windows-preview.zh-CN.md"
    !insertmacro MENV_MOVE_OLD_GUIDE "THIRD-PARTY-NOTICES.md"
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro MENV_CHECK_FOLDER "bin"
  !insertmacro MENV_CHECK_FOLDER "docs"
  !insertmacro MENV_CHECK_CLI
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Delete "$INSTDIR\bin\cxszn-menv.exe"
  RMDir "$INSTDIR\bin"
  RMDir "$INSTDIR"
!macroend
