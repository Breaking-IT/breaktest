; Installer hooks of the BreakTest Studio setup (Tauri's NSIS bundle). build-windows.ps1 passes
; this file as bundle.windows.nsis.installerHooks in its installer-only config overlay.
;
; Tauri's installer.nsi includes this file at the top, after MUI2, FileFunc, x64, WordFunc and
; LogicLib are in, and before its pages: so the defines below apply to its first page, the
; Welcome page, and the NSIS_HOOK_* macros run inside its Install and Uninstall sections.
;
; What it adds:
;   - the browser choices, as two checkboxes on the Welcome page (Tauri's hooks have no place
;     for a page of their own: a page declared here would come before the Welcome page);
;   - after the files are copied: the install folder on the machine PATH, and
;     `bt.exe browser install --system [--headless-only]` with its output in the details pane;
;   - on uninstall: the PATH entry and the runtime removed, and the machine-wide browsers on
;     request.
;
; Command line (also for /S, the silent mode, and /P, the passive mode, which skip the pages):
;   /BROWSER=headless   Browser support: Chromium's headless shell (the default)
;   /BROWSER=full       also full Chromium, for a visible browser
;   /BROWSER=none       no browser download now
;   uninstall.exe /REMOVEBROWSERS   also removes %ProgramData%\BreakTest\browser (a silent or
;                       passive uninstall keeps it otherwise; an interactive one asks)
;
; A failed download never fails the installation: it ends in a note in
; %ProgramData%\BreakTest\installer.log and in the details, and Studio offers "Install browser
; support" later.
;
; The PATH and the download go through setup.ps1 (next to this file), run with Windows
; PowerShell from the installer's temporary folder.

!include WinMessages.nsh

!define BT_WINDOWS_DIR "${__FILEDIR__}"

Var BtBrowser        ; none, headless or full: the choice; empty until made
Var BtSupportBox     ; the checkboxes on the Welcome page
Var BtFullBox
Var BtData           ; %ProgramData%\BreakTest
Var BtLog            ; its installer.log
Var BtResult

; The Welcome page: Tauri's text is replaced by one that leaves room for the choices.
!define MUI_WELCOMEPAGE_TEXT "Setup will install $(^NameDA) and bt, the BreakTest command line, with the Node.js and Playwright runtime that bt runs browsers with.$\r$\n$\r$\nBrowser flows need Chromium. It is downloaded during installation from Playwright's servers into %ProgramData%\BreakTest\browser, for all users of this computer. It can also be added later, from Studio or with bt browser install.$\r$\n$\r$\n$_CLICK"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW BtWelcomeShow
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE BtWelcomeLeave

; The choice from the command line, else Browser support (headless) as on the page.
Function BtChoiceFromCommandLine
  ${GetOptions} $CMDLINE "/BROWSER=" $R9
  ${If} ${Errors}
    StrCpy $R9 "headless"
  ${EndIf}
  ${If} $R9 != "none"
  ${AndIf} $R9 != "full"
    StrCpy $R9 "headless"
  ${EndIf}
FunctionEnd

Function BtWelcomeShow
  ; Back on the page: the choice made; else the command line's.
  ${If} $BtBrowser != ""
    StrCpy $R9 $BtBrowser
  ${Else}
    Call BtChoiceFromCommandLine
  ${EndIf}
  ; MUI2's text is 195u wide and 130u tall from 45u, down to 175u of the page's 193u: cut to
  ; 120u, so the checkboxes below it have the band from 165u to themselves. The label is found
  ; by its text (MUI2's own variable for it is declared only after this file).
  FindWindow $R0 "#32770" "" $HWNDPARENT
  StrCpy $R1 0
  bt_find_text:
    FindWindow $R1 "Static" "" $R0 $R1
    StrCmp $R1 0 bt_text_done
    System::Call "user32::GetWindowTextW(p $R1, w .R2, i ${NSIS_MAX_STRLEN})"
    StrCpy $R2 $R2 18
    StrCmp $R2 "Setup will install" 0 bt_find_text
    System::Call "*(i 0, i 0, i 195, i 120) p .R3"
    System::Call "user32::MapDialogRect(p $R0, p $R3)"
    System::Call "*$R3(i .R6, i .R7, i .R4, i .R5)"
    System::Free $R3
    ; SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
    System::Call "user32::SetWindowPos(p $R1, p 0, i 0, i 0, i $R4, i $R5, i 0x16)"
  bt_text_done:
  ${NSD_CreateCheckbox} 120u 170u 195u 10u "Browser support (headless, downloaded now, about 190 MB)"
  Pop $BtSupportBox
  ${NSD_CreateCheckbox} 132u 181u 183u 10u "Full Chromium (visible browser, about 330 MB more)"
  Pop $BtFullBox
  ; The page's own colours (MUI2's defaults; its defines are not set yet where this file is).
  SetCtlColors $BtSupportBox "000000" "FFFFFF"
  SetCtlColors $BtFullBox "000000" "FFFFFF"
  ${If} $R9 != "none"
    ${NSD_Check} $BtSupportBox
  ${EndIf}
  ${If} $R9 == "full"
    ${NSD_Check} $BtFullBox
  ${EndIf}
  ${NSD_OnClick} $BtSupportBox BtSupportClicked
  Push $BtSupportBox
  Call BtSupportClicked
FunctionEnd

; Full Chromium only with Browser support. nsDialogs passes the clicked control on the stack.
Function BtSupportClicked
  Pop $R8
  ${NSD_GetState} $BtSupportBox $R8
  ${If} $R8 == ${BST_CHECKED}
    EnableWindow $BtFullBox 1
  ${Else}
    ${NSD_Uncheck} $BtFullBox
    EnableWindow $BtFullBox 0
  ${EndIf}
FunctionEnd

Function BtWelcomeLeave
  ${NSD_GetState} $BtSupportBox $R8
  ${NSD_GetState} $BtFullBox $R7
  ${If} $R8 != ${BST_CHECKED}
    StrCpy $BtBrowser "none"
  ${ElseIf} $R7 == ${BST_CHECKED}
    StrCpy $BtBrowser "full"
  ${Else}
    StrCpy $BtBrowser "headless"
  ${EndIf}
FunctionEnd

; Appends a line to installer.log: !insertmacro BtNote "text"
!macro BtNote text
  Push "${text}"
  Call BtWriteNote
!macroend

Function BtWriteNote
  Exch $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  Push $R6
  Push $R7
  ${GetTime} "" "L" $R1 $R2 $R3 $R4 $R5 $R6 $R7
  ClearErrors
  FileOpen $R4 "$BtLog" a
  ${IfNot} ${Errors}
    FileSeek $R4 0 END
    FileWrite $R4 "$R3-$R2-$R1 $R5:$R6:$R7 $R0$\r$\n"
    FileClose $R4
  ${EndIf}
  DetailPrint "$R0"
  Pop $R7
  Pop $R6
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

; Runs setup.ps1 with the arguments on the stack top, its output in the details pane; leaves
; its exit code (or "error" when PowerShell cannot be started) in $BtResult.
Function BtSetupScript
  Exch $R0
  ${DisableX64FSRedirection}
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\bt-setup.ps1" $R0'
  Pop $BtResult
  ${EnableX64FSRedirection}
  Pop $R0
FunctionEnd

; Called by NSIS_HOOK_POSTINSTALL with the version on the stack (Tauri's defines and variables
; come after this file, so the macros pass what the functions need).
Function BtPostInstall
  Exch $R0
  StrCpy $R5 $R0
  Pop $R0
  ReadEnvStr $BtData "ProgramData"
  ${If} $BtData == ""
    StrCpy $BtData "C:\ProgramData"
  ${EndIf}
  StrCpy $BtData "$BtData\BreakTest"
  StrCpy $BtLog "$BtData\installer.log"
  CreateDirectory "$BtData"
  InitPluginsDir
  File "/oname=$PLUGINSDIR\bt-setup.ps1" "${BT_WINDOWS_DIR}\setup.ps1"
  !insertmacro BtNote "BreakTest Studio $R5 installed in $INSTDIR"

  ; bt on the machine PATH, for new terminals.
  Push 'path-add "$INSTDIR"'
  Call BtSetupScript
  ${If} $BtResult == 0
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
    !insertmacro BtNote "$INSTDIR is on the PATH of all users (new terminals)"
  ${Else}
    !insertmacro BtNote "NOTE: could not add $INSTDIR to the PATH ($BtResult); run bt as $INSTDIR\bt.exe"
  ${EndIf}

  ; The choice: from the Welcome page, else (silent, passive) from the command line.
  ${If} $BtBrowser == ""
    Call BtChoiceFromCommandLine
    StrCpy $BtBrowser $R9
  ${EndIf}
  ${If} $BtBrowser == "none"
    !insertmacro BtNote "Browser support not chosen: Studio offers it when a project needs it, or run bt browser install --system as administrator"
    Return
  ${EndIf}
  ${If} $BtBrowser == "full"
    StrCpy $R1 "Browser support with full Chromium (about 520 MB)"
    StrCpy $R2 "full"
    StrCpy $R3 ""
  ${Else}
    StrCpy $R1 "Browser support (Chromium headless shell, about 190 MB)"
    StrCpy $R2 "headless"
    StrCpy $R3 " --headless-only"
  ${EndIf}
  !insertmacro BtNote "$R1: downloading into $BtData\browser (details in $BtLog)"
  SetDetailsPrint both
  Push 'browser-install "$INSTDIR\bt.exe" "$BtLog" $R2'
  Call BtSetupScript
  ${If} $BtResult == "error"
    ; No PowerShell (or a policy blocks it): bt itself, without its output in the log.
    nsExec::ExecToLog '"$INSTDIR\bt.exe" browser install --system$R3'
    Pop $BtResult
  ${EndIf}
  ${If} $BtResult == 0
    !insertmacro BtNote "$R1: installed in $BtData\browser"
  ${Else}
    !insertmacro BtNote "NOTE: $R1 could not be installed now (exit status $BtResult; the output is in $BtLog)."
    !insertmacro BtNote "NOTE: BreakTest Studio and bt are installed and work; browser flows need this download."
    !insertmacro BtNote "NOTE: Studio offers $\"Install browser support$\" when a project needs it, or run as administrator: bt browser install --system$R3"
    ${IfNot} ${Silent}
      MessageBox MB_OK|MB_ICONINFORMATION "Browser support could not be downloaded now. BreakTest Studio and bt are installed and work.$\r$\n$\r$\nStudio offers $\"Install browser support$\" when a project needs it. Details are in $BtLog."
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.BtSetupScript
  Exch $R0
  ${DisableX64FSRedirection}
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\bt-setup.ps1" $R0'
  Pop $BtResult
  ${EnableX64FSRedirection}
  Pop $R0
FunctionEnd

Function un.BtPreUninstall
  InitPluginsDir
  File "/oname=$PLUGINSDIR\bt-setup.ps1" "${BT_WINDOWS_DIR}\setup.ps1"
  Push 'path-remove "$INSTDIR"'
  Call un.BtSetupScript
  ${If} $BtResult == 0
    SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
  ${Else}
    DetailPrint "Could not remove $INSTDIR from the PATH ($BtResult)"
  ${EndIf}
FunctionEnd

; Called by NSIS_HOOK_POSTUNINSTALL with Tauri's $PassiveMode and $UpdateMode on the stack.
Function un.BtPostUninstall
  Pop $R2 ; update mode
  Pop $R3 ; passive mode
  ; Tauri deletes each file it installed and the folders it knows; what bt or Node may have
  ; left in them goes too. Only these folders: never the install folder recursively.
  RMDir /r "$INSTDIR\runtime"
  RMDir /r "$INSTDIR\licenses"
  RMDir "$INSTDIR"

  ; An update keeps everything else.
  ${If} $R2 = 1
    Return
  ${EndIf}
  ReadEnvStr $BtData "ProgramData"
  ${If} $BtData == ""
    StrCpy $BtData "C:\ProgramData"
  ${EndIf}
  StrCpy $BtData "$BtData\BreakTest"
  ${If} ${FileExists} "$BtData\browser\*.*"
    StrCpy $R0 "keep"
    ${GetOptions} $CMDLINE "/REMOVEBROWSERS" $R1
    ${IfNot} ${Errors}
      StrCpy $R0 "remove"
    ${ElseIfNot} ${Silent}
    ${AndIf} $R3 <> 1
      MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also remove the browsers for browser flows in $BtData\browser?$\r$\n$\r$\nThey are shared by all users of this computer; a new installation downloads them again." IDNO +2
      StrCpy $R0 "remove"
    ${EndIf}
    ${If} $R0 == "remove"
      RMDir /r "$BtData\browser"
      DetailPrint "Removed $BtData\browser"
    ${Else}
      DetailPrint "Kept the browsers in $BtData\browser (uninstall.exe /REMOVEBROWSERS removes them)"
    ${EndIf}
  ${EndIf}
  Delete "$BtData\installer.log"
  RMDir "$BtData"
FunctionEnd

!macro NSIS_HOOK_POSTINSTALL
  Push "${VERSION}"
  Call BtPostInstall
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  Call un.BtPreUninstall
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Push $PassiveMode
  Push $UpdateMode
  Call un.BtPostUninstall
!macroend
