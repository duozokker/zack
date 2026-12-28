# A real login of a person without rights on this machine, through its own remote desktop.
# login.ps1 <script that runs in that login> <how many logins>
param([string]$Inside, [int]$Rounds)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force C:\probe\out | Out-Null
Copy-Item $Inside C:\probe\inside.ps1
$name = 'Jörg Test'
$password = [guid]::NewGuid().ToString() + 'Aa1!'
New-LocalUser -Name $name -Password (ConvertTo-SecureString $password -AsPlainText -Force) | Out-Null
Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $name
Add-LocalGroupMember -SID 'S-1-5-32-555' -Member $name
icacls C:\probe /grant "${name}:(OI)(CI)F" /T /Q | Out-Null
$server = 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server'
Set-ItemProperty $server fDenyTSConnections 0
Set-ItemProperty "$server\WinStations\RDP-Tcp" UserAuthentication 0
Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run' 'Probe' 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\probe\inside.ps1'
New-Item -Force 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE' | Out-Null
Set-ItemProperty 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE' DisablePrivacyExperience 1
New-Item -Force 'HKCU:\Software\Microsoft\Terminal Server Client' | Out-Null
Set-ItemProperty 'HKCU:\Software\Microsoft\Terminal Server Client' AuthenticationLevelOverride 0
Start-Service TermService
cmdkey /generic:TERMSRV/127.0.0.2 "/user:$env:COMPUTERNAME\$name" "/pass:$password" | Out-Null
foreach ($round in 1..$Rounds) {
    $window = Start-Process mstsc.exe -ArgumentList '/v:127.0.0.2', '/w:1280', '/h:800' -PassThru
    $log = "C:\probe\out\inside-$round.log"
    $until = (Get-Date).AddMinutes(4)
    while (-not ((Test-Path $log) -and (Select-String -Quiet 'done' $log))) {
        if ((Get-Date) -gt $until) { "login $round did not finish"; query user; break }
        Start-Sleep 2
    }
    Start-Sleep 5
    if (-not $window.HasExited) { $window.Kill() }
    Start-Sleep 5
}
foreach ($file in Get-ChildItem C:\probe\out -File) { "######## $($file.Name)"; Get-Content $file }
