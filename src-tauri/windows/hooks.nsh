; Without /r, a folder goes only when it is empty. After a crash, `holding` may still have a
; person's own files, and the notes say where they belong.
!macro REMOVE_CLEARING FOLDER
  RMDir "${FOLDER}\holding"
  ${IfNot} ${FileExists} "${FOLDER}\holding\*.*"
    Delete "${FOLDER}\*.note"
    Delete "${FOLDER}\*.draft"
    Delete "${FOLDER}\cleared.jsonl"
    Delete "${FOLDER}\lock"
  ${EndIf}
  RMDir "${FOLDER}"
!macroend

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
      Delete "$LOCALAPPDATA\DiskPierData\settings-damaged.json"
      Delete "$LOCALAPPDATA\DiskPierData\told.json"
      Delete "$LOCALAPPDATA\DiskPierData\told.tmp"
      Delete "$LOCALAPPDATA\DiskPierData\icon.png"
      !insertmacro REMOVE_CLEARING "$LOCALAPPDATA\DiskPierData\clearing\practice"
      !insertmacro REMOVE_CLEARING "$LOCALAPPDATA\DiskPierData\clearing"
      RMDir "$LOCALAPPDATA\DiskPierData"
    ${EndIf}
  ${EndIf}
!macroend
