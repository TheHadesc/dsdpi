Unicode true
Name "ZDPİ"
OutFile "..\dist\dsdpi-0.4.2-windows-x64-setup.exe"
InstallDir "$PROGRAMFILES64\dsdpi"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
AllowSkipFiles off
VIProductVersion "0.4.2.0"
VIAddVersionKey /LANG=1055 "ProductName" "ZDPİ"
VIAddVersionKey /LANG=1055 "FileDescription" "ZDPİ Kurulum Programı"
VIAddVersionKey /LANG=1055 "FileVersion" "0.4.2"
VIAddVersionKey /LANG=1055 "LegalCopyright" "ZDPİ"

!ifndef APP_EXE
    !define APP_EXE "..\target\x86_64-pc-windows-gnullvm\release\dsdpi.exe"
!endif

!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"
!include "FileFunc.nsh"

!define MUI_ICON "dsdpi.ico"
!define MUI_UNICON "dsdpi.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\dsdpi.exe"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Turkish"

Var ApplicationGuard

; Hold the same named mutex as the application until file/registry changes finish.
; Checking only in .onInit would leave a race while the welcome page is open.
!macro AcquireApplicationGuard
    System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Global\dsdpi.Application") p .r0 ?e'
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
    StrCpy $INSTDIR "$PROGRAMFILES64\dsdpi"
    !insertmacro AcquireApplicationGuard
FunctionEnd

Function un.onInit
    !insertmacro AcquireApplicationGuard
FunctionEnd

Section "ZDPİ"
    SetRegView 64
    SetShellVarContext all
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
    File /oname=LICENSE-dsdpi.txt "..\LICENSE"
    File /oname=LICENSE-zapret.txt "..\.build\zapret2-v1.0.9\zapret2-v1.0.9\docs\LICENSE.txt"
    File "licenses\*"
    File "..\.build\RUST-DEPENDENCIES.txt"

    SetOutPath "$INSTDIR"
    ; Publish the new app only after all required engine files were extracted.
    File /oname=dsdpi.exe "${APP_EXE}"
    Delete "$SMPROGRAMS\dsdpi\dsdpi.lnk"
    RMDir "$SMPROGRAMS\dsdpi"
    Delete "$SMPROGRAMS\DSDPİ\DSDPİ.lnk"
    RMDir "$SMPROGRAMS\DSDPİ"
    CreateDirectory "$SMPROGRAMS\ZDPİ"
    CreateShortcut "$SMPROGRAMS\ZDPİ\ZDPİ.lnk" "$INSTDIR\dsdpi.exe"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\dsdpi" "DisplayName" "ZDPİ"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\dsdpi" "DisplayVersion" "0.4.2"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\dsdpi" "DisplayIcon" "$INSTDIR\dsdpi.exe"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\dsdpi" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\dsdpi" "NoModify" 1
    WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\dsdpi" "NoRepair" 1
    ; The finish-page Run checkbox may now launch ZDPİ.
    !insertmacro ReleaseApplicationGuard
SectionEnd

Section "Uninstall"
    SetRegView 64
    SetShellVarContext all
    ${DisableX64FSRedirection}
    nsExec::Exec '"$SYSDIR\schtasks.exe" /Delete /F /TN dsdpi'
    Pop $0
    ${EnableX64FSRedirection}
    Delete "$SMPROGRAMS\ZDPİ\ZDPİ.lnk"
    RMDir "$SMPROGRAMS\ZDPİ"
    Delete "$INSTDIR\dsdpi.exe"
    Delete "$INSTDIR\dsdpi-update.exe"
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
    Delete "$INSTDIR\licenses\LICENSE-dsdpi.txt"
    Delete "$INSTDIR\licenses\LICENSE-zapret.txt"
    Delete "$INSTDIR\licenses\LICENSE-cygwin-exception.txt"
    Delete "$INSTDIR\licenses\LICENSE-cygwin-gpl.txt"
    Delete "$INSTDIR\licenses\LICENSE-luajit.txt"
    Delete "$INSTDIR\licenses\RUST-DEPENDENCIES.txt"
    Delete "$INSTDIR\licenses\RUST-NOTICE-SUPPLEMENT.txt"
    RMDir "$INSTDIR\licenses"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir /REBOOTOK "$INSTDIR"
    DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\dsdpi"
    !insertmacro ReleaseApplicationGuard
SectionEnd
