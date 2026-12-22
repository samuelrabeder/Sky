; NSIS installer hooks for Sky (referenced from tauri.conf.json).
;
; The uninstaller also runs during an update ($UpdateMode is 1 then); nothing
; may be removed in that case.
;
; * Sky's autostart option writes a per-user "Run" value named after the app
;   (see `tauri_plugin_autostart` in src/lib.rs). The installer does not create
;   it; Windows would keep trying to start a program that no longer exists.
; * The stock uninstaller keeps the install folder in the registry unless the
;   user also deletes the app data. The MSI looks there first, so a later
;   per-machine install would run elevated and put its program files into the
;   user's profile, where any program of that user can replace them.

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    ; Per-user installs run the uninstaller as that user; per-machine installs
    ; run elevated, where HKCU can belong to the administrator account. In that
    ; case the value of other users stays and Windows ignores a dead entry.
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Sky"
    DeleteRegValue HKCU "${MANUPRODUCTKEY}" ""
    DeleteRegKey /ifempty HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"
  ${EndIf}
!macroend
