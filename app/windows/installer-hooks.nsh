; Wenlan NSIS installer hooks (tauri.windows.conf.json, bundle.windows.nsis.installerHooks).
;
; Tauri's per-user default install directory is %LOCALAPPDATA%\Wenlan. The CLI
; data root is %LOCALAPPDATA%\wenlan, and Windows paths are case-insensitive,
; so the app was installed inside its own data (first-run gauntlet finding F6):
; the uninstaller could never remove its directory, and a future "delete my
; data" flow could take the app with it. Move only that default under
; Programs; a directory the user picked in the installer is kept.
;
; Not on an in-app update (`/UPDATE`, the Tauri updater): that run skips the
; previous uninstaller and leaves existing shortcuts alone, so moving $INSTDIR
; there would leave two copies with the shortcuts on the old one. An install
; that predates the move stays where it is until the user runs the full
; installer.
!macro NSIS_HOOK_PREINSTALL
  ${If} $UpdateMode <> 1
  ${AndIf} $INSTDIR == "$LOCALAPPDATA\${PRODUCTNAME}"
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${PRODUCTNAME}"
    SetOutPath $INSTDIR
  ${EndIf}
!macroend

; Remove only the per-user tray task whose action points at the helper being
; uninstalled. The cleanup command verifies its ownership receipt and leaves
; the user's icon preference intact. If cleanup fails, leave the installation
; intact so the user can resolve the registration and retry.
!macro NSIS_HOOK_PREUNINSTALL
  IfFileExists "$INSTDIR\wenlan.exe" 0 wenlan_tray_cli_missing
  ExecWait '"$INSTDIR\wenlan.exe" icon cleanup --executable "$INSTDIR\wenlan-tray.exe"' $0
  ${If} $0 != 0
    MessageBox MB_ICONSTOP|MB_OK "Wenlan could not safely remove its tray login task (exit code $0). The app was not uninstalled. Close Wenlan and try again."
    Abort
  ${EndIf}
  Goto wenlan_tray_cleanup_done

  wenlan_tray_cli_missing:
  MessageBox MB_ICONSTOP|MB_OK "Wenlan could not check and remove its tray login task because the CLI is missing. The app was not uninstalled."
  Abort

  wenlan_tray_cleanup_done:
!macroend
