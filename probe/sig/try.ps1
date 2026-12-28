$ErrorActionPreference = 'Continue'
Set-Location $PSScriptRoot
$k = "$env:SystemRoot\System32\OpenSSH\ssh-keygen.exe"
(Get-Item $k).VersionInfo.FileVersion
'-- cmd, from a file'
cmd /c "`"$k`" -Y verify -f signers -I zack -n file -s SHA256SUMS.sshsig < SHA256SUMS 2>&1"; "status $LASTEXITCODE"
'-- as install.ps1 does'
$text = [IO.File]::ReadAllText("$PSScriptRoot\..\..\crates\zack-server\src\install.ps1")
$from = $text.IndexOf('  # Runs a program to its end'); $to = $text.IndexOf('  function Test-Signature')
$tmp = $PSScriptRoot; $Origin = 'x'
Invoke-Expression $text.Substring($from, $to - $from)
foreach ($tool in $k, "$env:ProgramFiles\Git\usr\bin\ssh-keygen.exe") {
  $r = Invoke-Program $tool '-Y verify -f signers -I zack -n file -s SHA256SUMS.sshsig' ([IO.File]::ReadAllBytes("$tmp\SHA256SUMS")) -Quiet
  "$tool failed=$($r.Failed) said=$($r.Said)"
}
'-- signed here'
$env:PATH += ";$env:ProgramFiles\Git\usr\bin"
Copy-Item SHA256SUMS here; (Get-Command openssl -All).Source
& "$env:ProgramFiles\Git\bin\bash.exe" -c 'sh ../../scripts/sshsig.sh k.pem here; cmp here.sshsig SHA256SUMS.sshsig; od -c here.sshsig | head -4; which openssl'
$r = Invoke-Program $k '-Y verify -f signers -I zack -n file -s here.sshsig' ([IO.File]::ReadAllBytes("$tmp\here")) -Quiet
"signed here: failed=$($r.Failed) said=$($r.Said)"
exit 0
