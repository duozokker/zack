$ErrorActionPreference = 'Stop'
$text = [IO.File]::ReadAllText("$PSScriptRoot\..\..\crates\zack-server\src\install.ps1")
$from = $text.IndexOf('  # Runs a program to its end'); $to = $text.IndexOf('  function Get-Release')
# A folder whose name cmd could stumble over.
$tmp = "$env:TEMP\a & b (%x%) J$([char]0xf6)rg"; New-Item -ItemType Directory -Force $tmp | Out-Null
Copy-Item "$PSScriptRoot\SHA256SUMS*" $tmp
$SshKey = ([IO.File]::ReadAllText("$PSScriptRoot\signers")).Trim() -replace '^zack ', ''
Invoke-Expression $text.Substring($from, $to - $from)
'-- cmd, from a file'
foreach ($page in 437, 65001) {
  try { [Console]::InputEncoding = [Text.Encoding]::GetEncoding($page) } catch { "page $page not set" }
  Copy-Item "$PSScriptRoot\SHA256SUMS" $tmp -Force
  "page $([Console]::InputEncoding.CodePage) whole: $(Test-Signature)"
  Add-Content "$tmp\SHA256SUMS" x
  "page $([Console]::InputEncoding.CodePage) changed: $(Test-Signature)"
}
'signed here'
exit 0
