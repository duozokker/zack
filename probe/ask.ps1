$ErrorActionPreference = 'Continue'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force shots, C:\way | Out-Null
$log = "$PWD\shots\log.txt"
function Note($t) { $t | Out-String -Width 200 | Tee-Object -Append $log }
function Shot($name) {
  $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $p = New-Object Drawing.Bitmap $b.Width, $b.Height
  [Drawing.Graphics]::FromImage($p).CopyFromScreen(0, 0, 0, 0, $b.Size)
  $p.Save("$PWD\shots\$name.png")
}
function Windows { Get-Process | Where-Object { $_.MainWindowTitle -or $_.Name -match 'smartscreen|zack|consent|setup' } | Select-Object Id, Name, MainWindowTitle, Path }
$setup = (Get-ChildItem got -Recurse -Filter 'Zack-windows-x64-setup.exe')[0].FullName
Note (Get-CimInstance Win32_OperatingSystem | Select-Object Caption, BuildNumber)
Note (Get-ChildItem C:\Windows\System32\OpenSSH\ssh-keygen.exe | ForEach-Object VersionInfo | Select-Object FileVersion)
Note "SmartScreen before: $((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer').SmartScreenEnabled) / policy $((Get-ItemProperty 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\System' -ErrorAction SilentlyContinue).EnableSmartScreen)"
Note "Smart App Control: $((Get-MpComputerStatus).SmartAppControlState)"
# As on the computer of a person.
Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer' SmartScreenEnabled Warn
New-Item -Force 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\System' | Out-Null
Set-ItemProperty 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\System' EnableSmartScreen 1 -Type DWord
Set-ItemProperty 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\System' ShellSmartScreenLevel Warn

# 1. PowerShell fetches it: over HTTP from this computer, with both ways the script could.
Copy-Item $setup C:\way\served.exe
$web = Start-Process python -ArgumentList '-m', 'http.server', '8123', '--bind', '127.0.0.1', '--directory', 'C:\way' -PassThru -WindowStyle Hidden
Start-Sleep 4
foreach ($ps in 'powershell', 'pwsh') {
  & $ps -NoProfile -Command "`$ProgressPreference='SilentlyContinue'; Invoke-WebRequest http://127.0.0.1:8123/served.exe -OutFile C:\way\$ps.exe -UseBasicParsing"
  Note "$ps, streams: $((Get-Item C:\way\$ps.exe -Stream *).Stream -join ' ')"
}
# From the internet zone too, not only from this computer.
& powershell -NoProfile -Command "`$ProgressPreference='SilentlyContinue'; Invoke-WebRequest https://github.com/duozokker/zack/releases/download/desktop-v0.6.1/SHA256SUMS -OutFile C:\way\remote -UseBasicParsing; Invoke-WebRequest https://raw.githubusercontent.com/git/git/master/README.md -OutFile C:\way\remote2 -UseBasicParsing"
Get-ChildItem C:\way\remote* | ForEach-Object { Note "$($_.Name), streams: $((Get-Item $_.FullName -Stream *).Stream -join ' ')" }
$p = Start-Process C:\way\powershell.exe -PassThru
Start-Sleep 12; Note 'started without a mark:'; Note (Windows); Shot 'line'
Get-Process zack*, powershell -ErrorAction SilentlyContinue | Where-Object { $_.Path -like 'C:\way\*' -or $_.Name -like 'zack*' } | Stop-Process -Force
$root = "$env:LOCALAPPDATA\Programs\Zack\app"
Note "installed: $(Test-Path "$root\zack-app.exe")"
if (Test-Path "$root\zack-app.exe") { Note "mark on the installed app: $((Get-Item "$root\zack-app.exe" -Stream *).Stream -join ' ')"; & "$root\zack-app.exe" --uninstall --quiet; Start-Sleep 8 }

# 2. The same file as a browser leaves it.
Copy-Item $setup C:\way\Zack-windows-x64-setup.exe
Set-Content C:\way\Zack-windows-x64-setup.exe -Stream Zone.Identifier "[ZoneTransfer]`r`nZoneId=3`r`nReferrerUrl=https://github.com/`r`nHostUrl=https://github.com/duozokker/zack/releases/download/x/Zack-windows-x64-setup.exe"
Start-Process explorer.exe C:\way\Zack-windows-x64-setup.exe
Start-Sleep 15; Note 'started with a mark:'; Note (Windows); Shot 'button'
Note "installed: $(Test-Path "$root\zack-app.exe")"
# More info
[Windows.Forms.SendKeys]::SendWait('{TAB}{ENTER}'); Start-Sleep 2; Shot 'button-more'
Start-Sleep 3; Note (Windows); Shot 'button-later'
Stop-Process $web
exit 0
