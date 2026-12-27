Unicode true
Name "ZDPİ"
OutFile "..\dist\zdpi-0.4.3-windows-x64-setup.exe"
InstallDir "$PROGRAMFILES64\zdpi"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
AllowSkipFiles off
VIProductVersion "0.4.3.0"
VIAddVersionKey /LANG=1055 "ProductName" "ZDPİ"
VIAddVersionKey /LANG=1055 "FileDescription" "ZDPİ Kurulum Programı"
VIAddVersionKey /LANG=1055 "FileVersion" "0.4.3"
VIAddVersionKey /LANG=1055 "LegalCopyright" "ZDPİ"

!ifndef APP_EXE
    !define APP_EXE "..\target\x86_64-pc-windows-gnullvm\release\zdpi.exe"
!endif

!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"
!include "FileFunc.nsh"

!define MUI_ICON "zdpi.ico"
!define MUI_UNICON "zdpi.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\zdpi.exe"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Turkish"

Var ApplicationGuard

; Only transition builds need the previous package ID.
!ifdef PreviousId
    !macro CopySettings ROOT SUFFIX
        nsExec::Exec '"$SYSDIR\reg.exe" query "${ROOT}\Software\${PreviousId}${SUFFIX}" /reg:64'
        Pop $0
        ${If} $0 == 0
            nsExec::Exec '"$SYSDIR\reg.exe" query "${ROOT}\Software\ZDPI${SUFFIX}" /reg:64'
            Pop $0
            ${If} $0 == 1
                nsExec::Exec '"$SYSDIR\reg.exe" copy "${ROOT}\Software\${PreviousId}${SUFFIX}" "${ROOT}\Software\ZDPI${SUFFIX}" /f /reg:64'
                Pop $0
                ${If} $0 != 0
                    MessageBox MB_OK|MB_ICONSTOP "Önceki ayarlar aktarılamadı. Kurulumu tekrar deneyin."
                    Abort
                ${EndIf}
            ${EndIf}
        ${EndIf}
    !macroend
!endif

; Hold the same named mutex as the application until file/registry changes finish.
; Checking only in .onInit would leave a race while the welcome page is open.
!macro AcquireApplicationGuard
    System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Global\zdpi.Application") p .r0 ?e'
    Pop $1
    ${If} $0 == 0
        MessageBox MB_OK|MB_ICONEXCLAMATION "ZDPİ'nin kapalı olduğu doğrulanamadı. Kurulumu yeniden deneyin."
        Abort
    ${EndIf}
    ${If} $1 == 183
        System::Call 'kernel32::CloseHandle(p r0)'
        MessageBox MB_OK|MB_ICONEXCLAMATION "Devam etmek için ZDPİ sistem tepsisi menüsünden Çıkış’ı seçin."
        Abort
    ${EndIf}
    StrCpy $ApplicationGuard $0
!macroend

!macro ReleaseApplicationGuard
    System::Call 'kernel32::CloseHandle(p $ApplicationGuard)'
    StrCpy $ApplicationGuard 0
!macroend

Function .onInit
    ${IfNot} ${IsNativeAMD64}
    ${OrIfNot} ${AtLeastWin10}
        MessageBox MB_OK|MB_ICONSTOP "ZDPİ, 64 bit Windows 10 veya Windows 11 gerektirir."
        Abort
    ${EndIf}
    ; Updater waits for the old app process to exit and release its executable.
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "/UPDATEPID=" $0
    ${IfNot} ${Errors}
        System::Call 'kernel32::OpenProcess(i 0x100000, i 0, i r0) p .r1'
        ${If} $1 != 0
            System::Call 'kernel32::WaitForSingleObject(p r1, i 15000) i .r2'
            System::Call 'kernel32::CloseHandle(p r1)'
            ${If} $2 != 0
                MessageBox MB_OK|MB_ICONEXCLAMATION "ZDPİ henüz kapanmadı. Güncellemeyi tekrar deneyin."
                Abort
            ${EndIf}
        ${EndIf}
    ${EndIf}
    StrCpy $INSTDIR "$PROGRAMFILES64\zdpi"
    !insertmacro AcquireApplicationGuard
FunctionEnd

Function un.onInit
    !insertmacro AcquireApplicationGuard
FunctionEnd

Section "ZDPİ"
    SetRegView 64
    SetShellVarContext all
    !ifdef PreviousId
        IfFileExists "$PROGRAMFILES64\${PreviousId}\${PreviousId}.exe" 0 +3
            MessageBox MB_OK|MB_ICONSTOP "Önceki sürümü Windows ayarlarından kaldırıp kurulumu tekrar başlatın."
            Abort
        !insertmacro CopySettings HKLM "\DnsSession"
        !insertmacro CopySettings HKCU ""
    !endif
    SetOutPath "$INSTDIR\engine"
    File "..\.build\goodbyedpi-0.2.3rc3\goodbyedpi-0.2.3rc3-2\x86_64\goodbyedpi.exe"
    File "..\.build\goodbyedpi-0.2.3rc3\goodbyedpi-0.2.3rc3-2\x86_64\WinDivert.dll"
    File "..\.build\goodbyedpi-0.2.3rc3\goodbyedpi-0.2.3rc3-2\x86_64\WinDivert64.sys"
    SetOutPath "$INSTDIR\zapret"
    File "..\.build\zapret2-v1.0.9\zapret2-v1.0.9\binaries\windows-x86_64\winws2.exe"
    File "..\.build\zapret2-v1.0.9\zapret2-v1.0.9\binaries\windows-x86_64\cygwin1.dll"
    File "..\.build\zapret2-v1.0.9\zapret2-v1.0.9\binaries\windows-x86_64\WinDivert.dll"
    File "..\.build\zapret2-v1.0.9\zapret2-v1.0.9\binaries\windows-x86_64\WinDivert64.sys"
    File "..\.build\zapret2-v1.0.9\zapret2-v1.0.9\lua\zapret-lib.lua"
    File "..\.build\zapret2-v1.0.9\zapret2-v1.0.9\lua\zapret-antidpi.lua"
    SetOutPath "$INSTDIR\licenses"
    File "..\.build\goodbyedpi-0.2.3rc3\goodbyedpi-0.2.3rc3-2\licenses\*"
    File "THIRD-PARTY.txt"
    File /oname=LICENSE-zdpi.txt "..\LICENSE"
    File /oname=LICENSE-zapret.txt "..\.build\zapret2-v1.0.9\zapret2-v1.0.9\docs\LICENSE.txt"
    File "licenses\*"
    File "..\.build\RUST-DEPENDENCIES.txt"

    SetOutPath "$INSTDIR"
    ; Publish the new app only after all required engine files were extracted.
    File /oname=zdpi.exe "${APP_EXE}"
    CreateDirectory "$SMPROGRAMS\ZDPİ"
    CreateShortcut "$SMPROGRAMS\ZDPİ\ZDPİ.lnk" "$INSTDIR\zdpi.exe"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\zdpi" "DisplayName" "ZDPİ"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\zdpi" "DisplayVersion" "0.4.3"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\zdpi" "DisplayIcon" "$INSTDIR\zdpi.exe"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\zdpi" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\zdpi" "NoModify" 1
    WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\zdpi" "NoRepair" 1
    ; The finish-page Run checkbox may now launch ZDPİ.
    !insertmacro ReleaseApplicationGuard
SectionEnd

Section "Uninstall"
    SetRegView 64
    SetShellVarContext all
    ${DisableX64FSRedirection}
    nsExec::Exec '"$SYSDIR\schtasks.exe" /Delete /F /TN zdpi'
    Pop $0
    ${EnableX64FSRedirection}
    Delete "$SMPROGRAMS\ZDPİ\ZDPİ.lnk"
    RMDir "$SMPROGRAMS\ZDPİ"
    Delete "$INSTDIR\zdpi.exe"
    Delete "$INSTDIR\zdpi-update.exe"
    Delete "$INSTDIR\engine\goodbyedpi.exe"
    Delete "$INSTDIR\engine\WinDivert.dll"
    Delete /REBOOTOK "$INSTDIR\engine\WinDivert64.sys"
    RMDir /REBOOTOK "$INSTDIR\engine"
    Delete "$INSTDIR\zapret\winws2.exe"
    Delete "$INSTDIR\zapret\cygwin1.dll"
    Delete "$INSTDIR\zapret\WinDivert.dll"
    Delete /REBOOTOK "$INSTDIR\zapret\WinDivert64.sys"
    Delete "$INSTDIR\zapret\zapret-lib.lua"
    Delete "$INSTDIR\zapret\zapret-antidpi.lua"
    RMDir /REBOOTOK "$INSTDIR\zapret"
    Delete "$INSTDIR\licenses\LICENSE-getline.txt"
    Delete "$INSTDIR\licenses\LICENSE-goodbyedpi.txt"
    Delete "$INSTDIR\licenses\LICENSE-uthash.txt"
    Delete "$INSTDIR\licenses\LICENSE-windivert.txt"
    Delete "$INSTDIR\licenses\THIRD-PARTY.txt"
    Delete "$INSTDIR\licenses\LICENSE-zdpi.txt"
    Delete "$INSTDIR\licenses\LICENSE-zapret.txt"
    Delete "$INSTDIR\licenses\LICENSE-cygwin-exception.txt"
    Delete "$INSTDIR\licenses\LICENSE-cygwin-gpl.txt"
    Delete "$INSTDIR\licenses\LICENSE-luajit.txt"
    Delete "$INSTDIR\licenses\RUST-DEPENDENCIES.txt"
    Delete "$INSTDIR\licenses\RUST-NOTICE-SUPPLEMENT.txt"
    RMDir "$INSTDIR\licenses"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir /REBOOTOK "$INSTDIR"
    DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\zdpi"
    !insertmacro ReleaseApplicationGuard
SectionEnd
