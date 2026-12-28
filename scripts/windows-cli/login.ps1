# A real login of a person without rights on this machine, through its own remote desktop.
# login.ps1 <folder with zack.exe and cli_flows.exe>: a login, one that starts the listener, and one where that is off.
param([string]$Programs)
$Rounds = 3
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
New-Item -ItemType Directory -Force C:\probe\out | Out-Null
Copy-Item "$PSScriptRoot\inside.ps1", "$PSScriptRoot\Seen.cs", "$Programs\zack.exe", "$Programs\cli_flows.exe" C:\probe
# Stands for the server. It takes every token back and knows nothing else.
@'
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
class All(BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers.get("content-length", 0)))
        self.send_response(200 if self.path == "/oauth/revoke" else 503)
        self.send_header("content-length", "2")
        self.end_headers()
        self.wfile.write(b"{}")
    do_GET = do_POST
    def log_message(self, *_): pass
ThreadingHTTPServer(("127.0.0.1", 47812), All).serve_forever()
'@ | Set-Content C:\probe\server.py
Start-Process python -ArgumentList 'C:\probe\server.py' -WindowStyle Hidden
# A pipe of this user, for the other one to try.
Start-Process C:\probe\cli_flows.exe -ArgumentList '--ignored', 'holds_a_pipe' -WindowStyle Hidden
foreach ($try in 1..50) {
    $pipe = [IO.Directory]::GetFiles('\\.\pipe\') | Where-Object { $_ -match 'zack-' } | Select-Object -First 1
    if ($pipe) { Set-Content C:\probe\foreign.txt (Split-Path -Leaf $pipe); break }
    Start-Sleep -Milliseconds 200
}
# Lets the tests make links without an administrator.
New-Item -Force 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock' | Out-Null
Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock' AllowDevelopmentWithoutDevLicense 1
function Shot($name) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object Drawing.Bitmap $b.Width, $b.Height
    [Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
    $bmp.Save("C:\probe\out\$name.png")
}
Add-Type @'
using System; using System.Runtime.InteropServices;
public class Press { [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w, uint m, IntPtr a, IntPtr b); }
'@
# An unsigned file asks whether to connect, and the first time what such files are. Says yes.
function Agree($window) {
    $ui = [Windows.Automation.AutomationElement]
    $of = New-Object Windows.Automation.PropertyCondition $ui::ProcessIdProperty, $window.Id
    foreach ($top in $ui::RootElement.FindAll('Children', $of)) {
        $parts = @($top.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition))
        foreach ($part in $parts) {
            $toggle = $null
            if ($part.Current.Name -like 'I understand*' -and $part.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$toggle) -and $toggle.Current.ToggleState -eq 'Off') { $toggle.Toggle() }
        }
        foreach ($part in $parts) {
            $now = $part.Current
            if ("$($now.Name)".Replace('&', '') -notin 'OK', 'Connect', 'Yes' -or -not $now.IsEnabled) { continue }
            $press = $null
            $way = 'enter'
            if ($part.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$press)) {
                $way = 'invoke'
                $press.Invoke()
            } elseif ($now.NativeWindowHandle) {
                $way = 'click'
                # BM_CLICK, for a button that says nothing about itself.
                [void][Press]::PostMessage([IntPtr]$now.NativeWindowHandle, 0xF5, [IntPtr]::Zero, [IntPtr]::Zero)
            } else {
                $part.SetFocus()
                [Windows.Forms.SendKeys]::SendWait('{ENTER}')
            }
            Write-Host "pressed $($now.Name) in $($top.Current.Name) by $way"
            return
        }
        # The desktop of the person is there, so nothing asks any more.
        if ($parts | Where-Object { $_.Current.ClassName -eq 'TscShellAxHostClass' }) { continue }
        Write-Host "nothing to press in '$($top.Current.Name)': $(@($parts | ForEach-Object { "$($_.Current.ClassName)/$($_.Current.Name)/$($_.Current.IsEnabled)" }) -join '; ')"
    }
}
$name = 'Jörg Test'
$secret = ConvertTo-SecureString ([guid]::NewGuid().ToString() + 'Aa1!') -AsPlainText -Force
New-LocalUser -Name $name -Password $secret | Out-Null
Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $name
Add-LocalGroupMember -SID 'S-1-5-32-555' -Member $name
icacls C:\probe /grant "${name}:(OI)(CI)F" /T /Q | Out-Null
$server = 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server'
Set-ItemProperty $server fDenyTSConnections 0
Set-ItemProperty "$server\WinStations\RDP-Tcp" fPromptForPassword 0
Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run' 'Probe' 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\probe\inside.ps1'
New-Item -Force 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE' | Out-Null
Set-ItemProperty 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE' DisablePrivacyExperience 1
New-Item -Force 'HKCU:\Software\Microsoft\Terminal Server Client' | Out-Null
Set-ItemProperty 'HKCU:\Software\Microsoft\Terminal Server Client' AuthenticationLevelOverride 0
Set-ItemProperty 'HKCU:\Software\Microsoft\Terminal Server Client' RdpLaunchConsentAccepted 1
Start-Service TermService
# The password in the form that only this user on this machine can read.
@"
full address:s:127.0.0.2
username:s:$env:COMPUTERNAME\$name
password 51:b:$(ConvertFrom-SecureString $secret)
prompt for credentials:i:0
authentication level:i:0
screen mode id:i:1
desktopwidth:i:1024
desktopheight:i:700
"@ | Set-Content -Encoding unicode C:\probe\person.rdp
foreach ($round in 1..$Rounds) {
    $window = Start-Process mstsc.exe -ArgumentList 'C:\probe\person.rdp' -PassThru
    $log = "C:\probe\out\inside-$round.log"
    # The first login makes the profile of the person and runs the tests.
    $until = (Get-Date).AddSeconds($(if ($round -eq 1) { 300 } else { 150 }))
    $shots = 0
    while (-not ((Test-Path $log) -and (Select-String -Quiet 'done' $log))) {
        if ((Get-Date) -gt $until) { Shot "login-$round-end"; query user; Get-Content C:\probe\out\*.log -ErrorAction SilentlyContinue; throw "login $round did not finish" }
        Start-Sleep 3
        $shots += 1
        if ($shots -in 1, 2, 4, 8, 16) { Shot "login-$round-$shots" }
        # A dialog can close while somebody looks at it.
        if (-not (Test-Path $log)) { try { Agree $window } catch { "$_" } }
    }
    Start-Sleep 5
    if (-not $window.HasExited) { $window.Kill() }
    Start-Sleep 5
}
foreach ($file in Get-ChildItem C:\probe\out -Filter *.log) { "######## $($file.Name)"; Get-Content $file }
$all = Get-Content C:\probe\out\*.log
if (($all -match ' FAIL ') -or @($all -match ' done$').Count -ne $Rounds) { throw 'not everything is as it should be' }
