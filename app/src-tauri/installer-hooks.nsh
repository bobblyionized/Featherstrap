; Hand roblox.com's Play button back to the normal Roblox launcher before our exe is removed.
!macro NSIS_HOOK_PREUNINSTALL
  ExecWait '"$INSTDIR\Featherstrap.exe" --unregister'
!macroend
