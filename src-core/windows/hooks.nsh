; Pastevia installer hooks (Tauri NSIS, per-machine install).
; Inbound firewall rules for the app's own ports, Private networks only:
; TCP 47321 sync, TCP 47322 pairing, UDP 5353 mDNS. A delete runs before
; each add so a reinstall keeps one copy of each rule.

!macro NSIS_HOOK_POSTINSTALL
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia Sync (TCP)"'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="Pastevia Sync (TCP)" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" protocol=TCP localport=47321 profile=private'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia Pairing (TCP)"'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="Pastevia Pairing (TCP)" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" protocol=TCP localport=47322 profile=private'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia mDNS (UDP)"'
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="Pastevia mDNS (UDP)" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" protocol=UDP localport=5353 profile=private'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia Sync (TCP)"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia Pairing (TCP)"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="Pastevia mDNS (UDP)"'
!macroend
