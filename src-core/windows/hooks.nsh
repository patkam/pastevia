; Pastevia installer hooks (Tauri NSIS, per-machine install).
; Inbound firewall rules for the app's own ports, Private networks only:
; TCP 47321 sync, TCP 47322 pairing, UDP 5353 mDNS. A delete runs before
; each add so a reinstall keeps one copy of each rule. Every nsExec result
; is popped; a failed add warns and the install continues (/SD: silent).
; Keep `${If} $0 != 0` a string compare: nsExec also returns "error" or
; "timeout", which the integer compare `<>` reads as 0, i.e. success.

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia Sync (TCP)"'
  Pop $0
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="Pastevia Sync (TCP)" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" protocol=TCP localport=47321 profile=private'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION|MB_OK "เพิ่มกฎ Windows Firewall ไม่สำเร็จ: TCP 47321 (ซิงก์) ให้อนุญาต Pastevia บนเครือข่าย Private เอง" /SD IDOK
  ${EndIf}
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia Pairing (TCP)"'
  Pop $0
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="Pastevia Pairing (TCP)" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" protocol=TCP localport=47322 profile=private'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION|MB_OK "เพิ่มกฎ Windows Firewall ไม่สำเร็จ: TCP 47322 (จับคู่) ให้อนุญาต Pastevia บนเครือข่าย Private เอง" /SD IDOK
  ${EndIf}
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia mDNS (UDP)"'
  Pop $0
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="Pastevia mDNS (UDP)" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" protocol=UDP localport=5353 profile=private'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION|MB_OK "เพิ่มกฎ Windows Firewall ไม่สำเร็จ: UDP 5353 (ค้นหาอุปกรณ์) ให้อนุญาต Pastevia บนเครือข่าย Private เอง" /SD IDOK
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia Sync (TCP)"'
  Pop $0
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia Pairing (TCP)"'
  Pop $0
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia mDNS (UDP)"'
  Pop $0
!macroend
