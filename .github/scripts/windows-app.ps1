param(
  [Parameter(Mandatory)] [string] $Old,
  [Parameter(Mandatory)] [string] $New,
  [Parameter(Mandatory)] [string] $Deb,
  [Parameter(Mandatory)] [string] $Announcement
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$exe = 'C:\Program Files\Pastevia\pastevia.exe'
$distro = 'Ubuntu-24.04'

function Assert($ok, $what) { if (-not $ok) { throw "failed: $what" } }

function Setup($file, $what) {
  $p = Start-Process $file '/S' -PassThru
  Assert ($p.WaitForExit(180000)) "$what ends"
  Assert ($p.ExitCode -eq 0) "$what exit $($p.ExitCode)"
}

function Check-Kept($when) {
  $file = "$env:APPDATA\com.pastevia.app\settings.json"
  Assert ((Test-Path $file) -and (Get-Content $file -Raw | ConvertFrom-Json).name -eq 'PC-kept') "the settings are kept $when, files: $(Get-ChildItem "$env:APPDATA\com.pastevia.app" -ErrorAction SilentlyContinue)"
}

function Installed {
  Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue |
    Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'Pastevia' }
}

function Check-Rules {
  $rules = @(Get-NetFirewallRule -DisplayName 'Pastevia*')
  $got = $rules | ForEach-Object {
    $port = $_ | Get-NetFirewallPortFilter
    $app = $_ | Get-NetFirewallApplicationFilter
    "$($port.Protocol) $($port.LocalPort) $($_.Profile) $($_.Direction) $($_.Action) $($_.Enabled) $($app.Program)"
  } | Sort-Object
  $want = 'TCP 47321', 'TCP 47322', 'UDP 5353' | ForEach-Object { "$_ Private Inbound Allow True $exe" }
  Assert (($got -join "`n") -eq ($want -join "`n")) "firewall rules are:`n$($got -join "`n")"
}

function In-Linux([string] $command) {
  wsl -d $distro -u root -- bash -c $command
  Assert ($LASTEXITCODE -eq 0) "linux: $command"
}

function Linux-Path($file) {
  $full = (Resolve-Path $file).Path
  '/mnt/' + $full.Substring(0, 1).ToLower() + $full.Substring(2).Replace('\', '/')
}

$policy = 'HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments'
New-Item $policy -Force | Out-Null
Set-ItemProperty $policy 'pastevia.exe' '--remote-debugging-port=9222'

$oldVersion = (Split-Path $Old -Leaf).Split('_')[1]
$newVersion = (Split-Path $New -Leaf).Split('_')[1]

Setup $Old 'first install'
Assert ((Installed).DisplayVersion -eq $oldVersion) "version $oldVersion is installed"
Check-Rules
node "$here\windows-app.mjs" first $exe
Assert ($LASTEXITCODE -eq 0) 'first start'
Assert (Get-Process pastevia -ErrorAction SilentlyContinue) 'the old app still runs'
Check-Kept 'before the upgrade'
"ok install $oldVersion"

Setup $New 'upgrade'
Check-Kept 'by the upgrade'
Assert ((Installed).DisplayVersion -eq $newVersion) "version $newVersion is installed"
Assert (-not (Get-Process pastevia -ErrorAction SilentlyContinue)) 'the upgrade closed the old app'
Check-Rules
node "$here\windows-app.mjs" upgraded $exe
Assert ($LASTEXITCODE -eq 0) 'start after the upgrade'
"ok upgrade to $newVersion"

Add-Type -Namespace Win -Name Api -MemberDefinition @'
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string kind, string title);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr w, IntPtr l);
'@
function App { Get-Process pastevia -ErrorAction SilentlyContinue }
function Main-Window { [Win.Api]::FindWindow([NullString]::Value, 'Pastevia') }
function Wait-Window($shown, $what) {
  for ($i = 0; [Win.Api]::IsWindowVisible((Main-Window)) -ne $shown; $i++) {
    Assert ($i -lt 40) $what
    Start-Sleep -Milliseconds 500
  }
}
Start-Process $exe
Wait-Window $true 'the window opens'
$first = (App).Id
Start-Sleep 2
$closeMessage = 0x10
Assert ([Win.Api]::PostMessage((Main-Window), $closeMessage, 0, 0)) 'the close message is sent'
Wait-Window $false 'closing hides the window'
Start-Sleep 2
Assert ((App).Id -eq $first) 'the app stays in the tray'
Start-Process $exe
Wait-Window $true 'a second start shows the window again'
Start-Sleep 2
Assert (@(App).Count -eq 1 -and (App).Id -eq $first) 'only one app runs'
Stop-Process -Id $first -Force
'ok tray and single instance'

Setup $Old 'going back'
Assert ((Installed).DisplayVersion -eq $oldVersion) "version $oldVersion is back"
node "$here\windows-app.mjs" update $exe $New $Announcement $newVersion
Assert ($LASTEXITCODE -eq 0) 'update from inside the app'
Assert ((Installed).DisplayVersion -eq $newVersion) "version $newVersion is installed by the app"
Check-Kept 'by the update inside the app'
Check-Rules
"ok update inside the app to $newVersion"

Set-Content "$env:USERPROFILE\.wslconfig" "[wsl2]`nguiApplications=false"
wsl --install -d $distro --no-launch --web-download
Assert ($LASTEXITCODE -eq 0) 'wsl install'
$deb = Linux-Path $Deb
In-Linux "export DEBIAN_FRONTEND=noninteractive; apt-get update -qq && apt-get install -y -qq '$deb' xvfb xclip gnome-keyring dbus-x11 webkit2gtk-driver tcpdump >/tmp/apt.log 2>&1 || { tail -n 20 /tmp/apt.log; exit 1; }"
wsl --shutdown
New-VMSwitch -Name pvlan -SwitchType Internal | Out-Null
New-NetIPAddress -InterfaceAlias 'vEthernet (pvlan)' -IPAddress 10.47.0.1 -PrefixLength 24 | Out-Null
Set-Content "$env:USERPROFILE\.wslconfig" "[wsl2]`nguiApplications=false`nfirewall=false`nnetworkingMode=bridged`nvmSwitch=pvlan`ndhcp=false`nipv6=false"
In-Linux 'ip addr add 10.47.0.2/24 dev eth0 && ip link set eth0 up && ip route add default via 10.47.0.1'
for ($i = 0; -not (Get-NetConnectionProfile -InterfaceAlias 'vEthernet (pvlan)' -ErrorAction SilentlyContinue); $i++) {
  Assert ($i -lt 60) 'the switch has a network category'
  Start-Sleep 1
}
Set-NetConnectionProfile -InterfaceAlias 'vEthernet (pvlan)' -NetworkCategory Private

node "$here\windows-app.mjs" pair $exe $distro (Linux-Path $here)
Assert ($LASTEXITCODE -eq 0) 'pair and sync'

$dir = Split-Path $exe
Start-Process $exe
Start-Sleep 3
$uninstall = Start-Process "$dir\uninstall.exe" '/S' -PassThru
Assert ($uninstall.WaitForExit(120000)) 'uninstall ends'
for ($i = 0; (Test-Path $dir) -or (Installed); $i++) {
  Assert ($i -lt 60) 'the app is removed'
  Start-Sleep 1
}
Assert (-not (Get-Process pastevia -ErrorAction SilentlyContinue)) 'the app is closed'
Assert (-not (Get-NetFirewallRule -DisplayName 'Pastevia*' -ErrorAction SilentlyContinue)) 'the firewall rules are removed'
Assert (-not (Get-ChildItem "$env:ProgramData\Microsoft\Windows\Start Menu", "$env:APPDATA\Microsoft\Windows\Start Menu", "$env:PUBLIC\Desktop", "$env:USERPROFILE\Desktop" -Recurse -Filter 'Pastevia*.lnk')) 'the shortcuts are removed'
'ok uninstall'
