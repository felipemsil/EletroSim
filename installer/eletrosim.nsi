; Instalador do EletroSim para Windows, feito com NSIS 3.
; Instala só para o usuário atual, sem pedir administrador:
;   %LOCALAPPDATA%\Programs\EletroSim
; Cria atalhos no Menu Iniciar e na Área de Trabalho, associa os arquivos .esim (esquemas)
; e registra o desinstalador em "Aplicativos instalados".
;
; Montagem (veja build.sh):  makensis -DVERSION=0.1.0 -DEXE=caminho\eletrosim.exe eletrosim.nsi
; Modo silencioso: EletroSim-setup-x64.exe /S [/RELAUNCH]
;   /RELAUNCH abre o EletroSim no fim (usado pela atualização automática).

Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!ifndef VERSION
  !error "Informe -DVERSION=x.y.z"
!endif
!ifndef EXE
  !define EXE "..\target\x86_64-pc-windows-gnu\release\eletrosim.exe"
!endif
!ifndef ICONS
  !define ICONS "..\assets"
!endif
!ifndef EXAMPLES
  !define EXAMPLES "..\exemplos"
!endif
!ifndef OUTFILE
  !define OUTFILE "EletroSim-setup-x64.exe"
!endif

!define APP "EletroSim"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\EletroSim"
!define PROGID "EletroSim.Projeto"

Name "${APP} ${VERSION}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\EletroSim"
InstallDirRegKey HKCU "Software\EletroSim" "InstallDir"
BrandingText "EletroSim ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1046 "ProductName" "EletroSim"
VIAddVersionKey /LANG=1046 "FileDescription" "Instalador do EletroSim"
VIAddVersionKey /LANG=1046 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1046 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1046 "LegalCopyright" "Felipe Messerschmidt"

!include "MUI2.nsh"
!include "FileFunc.nsh"

!define MUI_ICON "${ICONS}\eletrosim.ico"
!define MUI_UNICON "${ICONS}\eletrosim.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\EletroSim.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Abrir o EletroSim"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "PortugueseBR"

; Tira o EletroSim.exe do caminho antes de gravar o novo.
; O Windows deixa renomear um .exe em uso (não deixa apagar nem sobrescrever), então o atual vira
; "EletroSim.exe.old-<n>" e o novo entra no lugar mesmo que o app ainda esteja fechando. Cada
; atualização usa um nome novo: um .old de uma atualização anterior, ainda preso, não bloqueia
; mais a seguinte (era o que fazia a atualização silenciosa abortar sem instalar nada).
!macro WaitForUnlock
  ; Restos de atualizações anteriores (os que não estão mais em uso saem aqui).
  Delete "$INSTDIR\EletroSim.exe.old"
  Delete "$INSTDIR\EletroSim.exe.old-*"
  StrCpy $R9 0
  wait_loop:
    IfFileExists "$INSTDIR\EletroSim.exe" 0 wait_done
    System::Call 'kernel32::GetTickCount() i .R8'
    ClearErrors
    Rename "$INSTDIR\EletroSim.exe" "$INSTDIR\EletroSim.exe.old-$R8"
    IfErrors 0 wait_moved
    IntOp $R9 $R9 + 1
    IntCmp $R9 120 wait_ask 0 wait_ask
    Sleep 250
    Goto wait_loop
  wait_ask:
    IfSilent wait_fail
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Não foi possível substituir o EletroSim.exe. Feche o EletroSim e clique em Repetir." IDRETRY wait_retry
  wait_fail:
    Abort "O EletroSim.exe está em uso e não pôde ser atualizado."
  wait_retry:
    StrCpy $R9 0
    Goto wait_loop
  wait_moved:
    ; Sai agora se o app já fechou; senão fica para a próxima atualização.
    Delete "$INSTDIR\EletroSim.exe.old-$R8"
  wait_done:
!macroend

Section "EletroSim (obrigatório)" SecApp
  SectionIn RO
  SetOutPath "$INSTDIR"
  !insertmacro WaitForUnlock
  File "/oname=EletroSim.exe" "${EXE}"
  File "/oname=eletrosim.ico" "${ICONS}\eletrosim.ico"
  File "/oname=eletrosim-arquivo.ico" "${ICONS}\eletrosim-arquivo.ico"
  ; Exemplos (a Página Inicial lista a pasta "exemplos" ao lado do programa).
  RMDir /r "$INSTDIR\exemplos"
  SetOutPath "$INSTDIR\exemplos"
  File /r "${EXAMPLES}\*.*"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Desinstalar.exe"

  CreateDirectory "$SMPROGRAMS\EletroSim"
  CreateShortcut "$SMPROGRAMS\EletroSim\EletroSim.lnk" "$INSTDIR\EletroSim.exe" "" "$INSTDIR\eletrosim.ico"
  CreateShortcut "$SMPROGRAMS\EletroSim\Desinstalar o EletroSim.lnk" "$INSTDIR\Desinstalar.exe"

  WriteRegStr HKCU "Software\EletroSim" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "EletroSim"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "Felipe Messerschmidt"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\eletrosim.ico"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Desinstalar.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Desinstalar.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "Atalho na Área de Trabalho" SecDesktop
  CreateShortcut "$DESKTOP\EletroSim.lnk" "$INSTDIR\EletroSim.exe" "" "$INSTDIR\eletrosim.ico"
SectionEnd

Section "Abrir arquivos .esim com o EletroSim" SecAssoc
  WriteRegStr HKCU "Software\Classes\.esim" "" "${PROGID}"
  WriteRegStr HKCU "Software\Classes\${PROGID}" "" "Esquema EletroSim"
  WriteRegStr HKCU "Software\Classes\${PROGID}\DefaultIcon" "" "$INSTDIR\eletrosim-arquivo.ico"
  WriteRegStr HKCU "Software\Classes\${PROGID}\shell\open\command" "" '"$INSTDIR\EletroSim.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\Applications\EletroSim.exe\shell\open\command" "" '"$INSTDIR\EletroSim.exe" "%1"'
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

LangString DESC_App ${LANG_PORTUGUESEBR} "O programa, os exemplos, o desinstalador e o atalho no Menu Iniciar."
LangString DESC_Desktop ${LANG_PORTUGUESEBR} "Um atalho do EletroSim na Área de Trabalho."
LangString DESC_Assoc ${LANG_PORTUGUESEBR} "Dois cliques num .esim abrem o esquema no EletroSim."
!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecApp} $(DESC_App)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} $(DESC_Desktop)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecAssoc} $(DESC_Assoc)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function .onInit
  ; Atualização silenciosa: mantém a pasta já instalada.
  ReadRegStr $0 HKCU "Software\EletroSim" "InstallDir"
  StrCmp $0 "" +2 0
  StrCpy $INSTDIR $0
FunctionEnd

; Se a atualização silenciosa falhar, abre o EletroSim que já estava instalado, para a pessoa
; não ficar sem o programa; ele avisa que a versão nova não entrou.
Function .onInstFailed
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/RELAUNCH" $1
  IfErrors failed_done
  IfFileExists "$INSTDIR\EletroSim.exe" 0 failed_done
  Exec '"$INSTDIR\EletroSim.exe"'
  failed_done:
FunctionEnd

Function .onInstSuccess
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/RELAUNCH" $1
  IfErrors done
  Exec '"$INSTDIR\EletroSim.exe"'
  done:
FunctionEnd

Section "Uninstall"
  Delete "$INSTDIR\EletroSim.exe"
  Delete "$INSTDIR\EletroSim.exe.old"
  Delete "$INSTDIR\EletroSim.exe.old-*"
  Delete "$INSTDIR\eletrosim.ico"
  Delete "$INSTDIR\eletrosim-arquivo.ico"
  Delete "$INSTDIR\Desinstalar.exe"
  RMDir /r "$INSTDIR\exemplos"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\EletroSim\EletroSim.lnk"
  Delete "$SMPROGRAMS\EletroSim\Desinstalar o EletroSim.lnk"
  RMDir "$SMPROGRAMS\EletroSim"
  Delete "$DESKTOP\EletroSim.lnk"
  ReadRegStr $0 HKCU "Software\Classes\.esim" ""
  StrCmp $0 "${PROGID}" 0 +2
  DeleteRegKey HKCU "Software\Classes\.esim"
  DeleteRegKey HKCU "Software\Classes\${PROGID}"
  DeleteRegKey HKCU "Software\Classes\Applications\EletroSim.exe"
  DeleteRegKey HKCU "${UNINST_KEY}"
  DeleteRegKey HKCU "Software\EletroSim"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ; Esquemas, componentes, registros e preferências do usuário ficam onde estão.
SectionEnd
