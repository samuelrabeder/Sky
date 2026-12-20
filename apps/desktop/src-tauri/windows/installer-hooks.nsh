; NSIS installer hooks for Sky (referenced from tauri.conf.json).
;
; Sky's autostart option writes a per-user "Run" value named after the app
; (see `tauri_plugin_autostart` in src/lib.rs). The installer does not create
; it, so the stock uninstaller would leave it behind and Windows would keep
; trying to start a program that no longer exists. Remove it here.

!macro NSIS_HOOK_POSTUNINSTALL
  ; Per-user installs run the uninstaller as that user; per-machine installs
  ; run elevated, where HKCU can belong to the administrator account. In that
  ; case the value of other users stays and Windows ignores a dead entry.
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Sky"
!macroend
