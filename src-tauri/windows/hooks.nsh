; Runs with the uninstaller. An update keeps everything.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegKey HKCU "Software\Classes\AppUserModelId\${BUNDLEID}"
    ${If} $DeleteAppDataCheckboxState = 1
      SetShellVarContext current
      Delete "$LOCALAPPDATA\DiskPierData\history\*.dph"
      Delete "$LOCALAPPDATA\DiskPierData\history\*.tmp"
      RMDir "$LOCALAPPDATA\DiskPierData\history"
      Delete "$LOCALAPPDATA\DiskPierData\last-scan-*.json"
      Delete "$LOCALAPPDATA\DiskPierData\last-scan-*.tmp"
      Delete "$LOCALAPPDATA\DiskPierData\cleared.jsonl"
      Delete "$LOCALAPPDATA\DiskPierData\settings.json"
      Delete "$LOCALAPPDATA\DiskPierData\settings.tmp"
      Delete "$LOCALAPPDATA\DiskPierData\told.json"
      Delete "$LOCALAPPDATA\DiskPierData\icon.png"
      ; Without /r, a folder goes only when it is empty. After a crash, `holding` may
      ; still have a person's own files, and the notes say where they belong.
      RMDir "$LOCALAPPDATA\DiskPierData\clearing\holding"
      ${IfNot} ${FileExists} "$LOCALAPPDATA\DiskPierData\clearing\holding\*.*"
        Delete "$LOCALAPPDATA\DiskPierData\clearing\*.note"
        Delete "$LOCALAPPDATA\DiskPierData\clearing\*.draft"
        Delete "$LOCALAPPDATA\DiskPierData\clearing\lock"
      ${EndIf}
      RMDir "$LOCALAPPDATA\DiskPierData\clearing"
      RMDir "$LOCALAPPDATA\DiskPierData"
    ${EndIf}
  ${EndIf}
!macroend
