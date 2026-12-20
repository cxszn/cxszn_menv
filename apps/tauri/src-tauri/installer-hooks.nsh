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

!macro MENV_CHECK_FILE_AVAILABLE NAME ZH EN
  ; Probe exclusive write and delete access before changing packaged files.
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\${NAME}", i 0x40010000, i 0, p 0, i 3, i 0x00200000, p 0) p.r0'
  ${If} $0 == -1
    !insertmacro MENV_ABORT "${ZH}" "${EN}"
  ${EndIf}
  System::Call 'kernel32::CloseHandle(p r0)'
!macroend

!macro MENV_CHECK_CLI
  ${If} ${FileExists} "$INSTDIR\bin\cxszn-menv.exe"
    !insertmacro MENV_CHECK_FILE_AVAILABLE "bin\cxszn-menv.exe" "请关闭 MEnv 命令行程序后重试。" "Close the MEnv command-line program and retry."
  ${EndIf}
!macroend

!define MENV_COMPOSER_SRCPATH "${__FILEDIR__}\..\..\..\runtime-cache\composer\composer.phar"
Var MEnvOwnsComposer

!macro MENV_CHECK_COMPOSER
  StrCpy $MEnvOwnsComposer 0
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\bin\composer.phar") i.r0 ?e'
  Pop $1
  ${If} $0 != -1
    IntOp $0 $0 & 0x410
    ${If} $0 != 0
      !insertmacro MENV_ABORT "请确保 bin\composer.phar 是普通文件。" "MEnv requires bin\composer.phar to be a regular file."
    ${EndIf}
    ReadRegStr $1 SHCTX "${UNINSTKEY}" "MEnvComposerDirectory"
    ${If} $1 != "$INSTDIR"
      !insertmacro MENV_ABORT "bin\composer.phar 已存在，无法确认由 MEnv 安装。请检查该文件后重试。" "bin\composer.phar already exists and its MEnv installation could not be verified. Check the file and retry."
    ${EndIf}
    !insertmacro MENV_CHECK_FILE_AVAILABLE "bin\composer.phar" "无法修改 Composer 组件。请关闭正在运行的 Composer 命令并检查文件权限后重试。" "The Composer component cannot be modified. Close running Composer commands, check file permissions and retry."
    StrCpy $MEnvOwnsComposer 1
  ${ElseIf} $1 != 2
  ${AndIf} $1 != 3
    !insertmacro MENV_ABORT "无法检查 bin\composer.phar。请检查文件夹权限后重试。" "Cannot inspect bin\composer.phar. Check directory permissions and retry."
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro MENV_CHECK_FOLDER "bin"
  !insertmacro MENV_CHECK_FOLDER "docs"
  !insertmacro MENV_CHECK_CLI
  !insertmacro MENV_CHECK_COMPOSER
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
  ClearErrors
  SetOverwrite try
  File "/oname=composer.phar" "${MENV_COMPOSER_SRCPATH}"
  SetOverwrite on
  ${If} ${Errors}
    !insertmacro MENV_ABORT "无法安装 Composer 组件。请关闭正在运行的 Composer 命令并检查文件权限后重试。" "Could not install the Composer component. Close running Composer commands, check file permissions and retry."
  ${EndIf}
  WriteRegStr SHCTX "${UNINSTKEY}" "MEnvComposerDirectory" "$INSTDIR"
  ${If} ${Errors}
    !insertmacro MENV_ABORT "无法记录 Composer 组件的安装位置。请检查安装权限后重试。" "Could not record the Composer component's installation path. Check installation permissions and retry."
  ${EndIf}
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
  !insertmacro MENV_CHECK_COMPOSER
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $MEnvOwnsComposer == 1
    ClearErrors
    Delete "$INSTDIR\bin\composer.phar"
    ${If} ${Errors}
    ${OrIf} ${FileExists} "$INSTDIR\bin\composer.phar"
      !insertmacro MENV_ABORT "无法删除 Composer 组件。请关闭正在运行的 Composer 命令并检查文件权限。" "Could not remove the Composer component. Close running Composer commands and check file permissions."
    ${EndIf}
  ${EndIf}
  Delete "$INSTDIR\bin\cxszn-menv.exe"
  RMDir "$INSTDIR\bin"
  RMDir "$INSTDIR"
!macroend
