# The rules of Smart App Control, which Windows brings as an example, in force on this throwaway machine.
$ErrorActionPreference = 'Continue'
New-Item -ItemType Directory -Force shots, C:\way | Out-Null
Start-Transcript shots\sac.txt | Out-Null
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Shot($name) {
  $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
  $p = New-Object Drawing.Bitmap $b.Width, $b.Height
  [Drawing.Graphics]::FromImage($p).CopyFromScreen(0, 0, 0, 0, $b.Size)
  $p.Save("$PWD\shots\$name.png")
}
$setup = (Get-ChildItem got -Recurse -Filter 'Zack-windows-x64-setup.exe')[0].FullName
Copy-Item $setup C:\way\line.exe; Copy-Item $setup C:\way\Zack-windows-x64-setup.exe
Set-Content C:\way\Zack-windows-x64-setup.exe -Stream Zone.Identifier "[ZoneTransfer]`r`nZoneId=3`r`nHostUrl=https://github.com/x"
$from = 'C:\Windows\schemas\CodeIntegrity\ExamplePolicies'
Get-ChildItem $from | ForEach-Object Name
Copy-Item "$from\SmartAppControl.xml" C:\way\p.xml
Set-CIPolicyIdInfo -FilePath C:\way\p.xml -ResetPolicyID -PolicyName 'probe'
Set-RuleOption -FilePath C:\way\p.xml -Option 3 -Delete   # audit only
[xml]$x = Get-Content C:\way\p.xml
foreach ($r in @($x.SiPolicy.Rules.Rule)) { if ($r.Option -match 'Conditional Windows Lockdown') { [void]$r.ParentNode.RemoveChild($r) } }
$x.Save('C:\way\p.xml'); $x.SiPolicy.Rules.Rule.Option
[void](ConvertFrom-CIPolicy C:\way\p.xml C:\way\p.cip)
CiTool --update-policy C:\way\p.cip -json
Start-Sleep 8
foreach ($file in 'line.exe', 'Zack-windows-x64-setup.exe') {
  "== $file, started as install.ps1 does"
  try {
    $s = New-Object Diagnostics.ProcessStartInfo "C:\way\$file", '--quiet --no-launch'; $s.UseShellExecute = $false
    $r = [Diagnostics.Process]::Start($s); $r.WaitForExit(); "ran, status $($r.ExitCode)"
  } catch { $w = $_.Exception.GetBaseException(); "refused: $($w.GetType().Name) $($w.NativeErrorCode) $($w.Message)" }
}
'== a double click on both'
Start-Process explorer.exe C:\way\line.exe; Start-Sleep 10; Shot 'sac-line'
Start-Process explorer.exe C:\way\Zack-windows-x64-setup.exe; Start-Sleep 10; Shot 'sac-button'
Get-WinEvent -LogName 'Microsoft-Windows-CodeIntegrity/Operational' -MaxEvents 12 | Where-Object Id -in 3077, 3076, 3090, 3091, 3092 | Format-List Id, Message
Stop-Transcript | Out-Null
exit 0
