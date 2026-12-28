# Installs Zack for this user and signs in. Running it again updates in place.
#   irm @ORIGIN@/install.ps1 | iex
#   & ([scriptblock]::Create((irm @ORIGIN@/install.ps1))) -Uninstall
# Nothing is installed unless the checksum list carries a valid signature of the pinned key.
# It needs no administrator and works in Windows PowerShell 5.1 and in PowerShell 7.
param([switch]$Uninstall)

# In a scope of its own, because `iex` runs this in the window of the person.
& {
  param([bool]$Remove)
  $ErrorActionPreference = 'Stop'
  # Windows PowerShell draws a bar that makes a download many times slower.
  $ProgressPreference = 'SilentlyContinue'
  $Base = '@BASE@'
  $SshKey = '@SSH_KEY@'
  $Origin = '@ORIGIN@'
  $Entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\io.github.duozokker.zack'
  $Setup = 'Zack-windows-x64-setup.exe'

  function Fetch($name) {
    try { Invoke-WebRequest "$Base/$name" -OutFile "$tmp\$name" -UseBasicParsing }
    catch { throw "$name could not be downloaded. Check your connection, then run this again" }
  }
  # Runs a program to its end. In the console of the person, or `-Quiet` and with what it said.
  function Invoke-Program($program, $arguments, [switch]$Quiet) {
    $start = New-Object Diagnostics.ProcessStartInfo $program, $arguments
    $start.WorkingDirectory = if ($Quiet) { $tmp } else { $env:USERPROFILE }
    $start.UseShellExecute = $false
    if ($Quiet) {
      $start.CreateNoWindow = $true
      $start.RedirectStandardInput = $start.RedirectStandardOutput = $start.RedirectStandardError = $true
    }
    try { $run = [Diagnostics.Process]::Start($start) }
    catch {
      $why = $_.Exception.GetBaseException()
      # Smart App Control, a rule of a company, the virus scanner.
      if ($why.NativeErrorCode -notin 4551, 1260, 225) { throw }
      throw "Windows does not let Zack run: $($why.Message.TrimEnd('.')). Zack has no certificate for Windows yet. Until then, use it in the browser: $Origin"
    }
    if ($Quiet) {
      $out, $err = $run.StandardOutput.ReadToEndAsync(), $run.StandardError.ReadToEndAsync()
      # A program that reads nothing may be gone already.
      try { $run.StandardInput.Close() } catch { }
    }
    $run.WaitForExit()
    # What it started may keep the pipes open.
    if ($Quiet) { [void][Threading.Tasks.Task]::WaitAll(@($out, $err), 2000) }
    $text = foreach ($said in $out, $err) { if ($said.IsCompleted) { $said.Result.Trim() } }
    @{ Failed = $run.ExitCode -ne 0; Said = (@($text) | Where-Object { $_ }) -join "`n" }
  }
  function Test-Signature {
    # Windows brings ssh-keygen. Whoever took that feature away may have the one of Git.
    $tools = @("$env:SystemRoot\System32", "$env:SystemRoot\Sysnative" | ForEach-Object { "$_\OpenSSH\ssh-keygen.exe" }) +
      "$env:ProgramFiles\Git\usr\bin\ssh-keygen.exe" | Where-Object { Test-Path -LiteralPath $_ }
    if (-not $tools) {
      throw 'ssh-keygen is missing, so the signature of this release cannot be checked and nothing was installed. Add "OpenSSH Client" in Settings, System, Optional features, then run this again'
    }
    [IO.File]::WriteAllText("$tmp\signers", "zack $SshKey`n")
    foreach ($tool in $tools) {
      # cmd hands over the file as it is. Windows PowerShell can put a byte order mark in front of it.
      $line = "`"$tool`" -Y verify -f signers -I zack -n file -s SHA256SUMS.sshsig < SHA256SUMS"
      $check = Invoke-Program "$env:SystemRoot\System32\cmd.exe" "/d /s /c `"$line`"" -Quiet
      if (-not $check.Failed) { return $true }
    }
    return $false
  }
  function Get-Release($name) {
    foreach ($file in 'SHA256SUMS', 'SHA256SUMS.sshsig', $name) { Fetch $file }
    if (-not (Test-Signature)) { throw 'the signature of this release could not be verified, so nothing was installed' }
    $want = foreach ($line in [IO.File]::ReadAllLines("$tmp\SHA256SUMS")) {
      if ($line -cmatch '^([0-9a-f]{64}) [ *](.+)$' -and $Matches[2] -ceq $name) { $Matches[1]; break }
    }
    if (-not $want -or $want -ne (Get-FileHash -LiteralPath "$tmp\$name" -Algorithm SHA256).Hash) {
      throw 'the download is damaged, so nothing was installed. Run this again'
    }
  }
  # Where the setup put the app. It wrote that down for "Apps", too.
  function Get-Place {
    $at = (Get-ItemProperty $Entry -ErrorAction SilentlyContinue).InstallLocation
    if ($at -and (Test-Path -LiteralPath "$at\zack-app.exe")) { return $at.TrimEnd('\') }
  }

  # The setup ends every program in its folder, and an agent does not start `zack mcp` a second time.
  function Get-Agent {
    $at = Get-Place
    if (-not $at) { return }
    Get-CimInstance Win32_Process -Filter "Name = 'zack.exe'" -ErrorAction SilentlyContinue |
      Where-Object { $_.ExecutablePath -eq "$at\zack.exe" -and $_.CommandLine -match ' mcp( |$)' }
  }

  function Install-Zack {
    if (-not ($Base -and $SshKey)) { throw "this server has no signed release yet. See $Origin/setup.md" }
    if ($env:OS -ne 'Windows_NT') { throw "this command is for Windows. See $Origin/download" }
    if (-not [Environment]::Is64BitOperatingSystem) { throw "there is no build for 32-bit Windows. See $Origin/download" }
    # An older Windows PowerShell asks for TLS 1.0 only.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072
    Get-Release $Setup
    $agents = @(Get-Agent).Count
    # The setup closes an open Zack, puts the new one in its place and keeps a list of it.
    $new = Invoke-Program "$tmp\$Setup" '--quiet --no-launch' -Quiet
    if ($new.Failed) { throw "the installer ended with an error, so nothing was installed. $($new.Said -replace '^zack-app: ')" }
    $at = Get-Place
    if (-not $at) { throw 'the installer ended, but the app is not there. Run this again' }
    if ((Invoke-Program "$at\zack.exe" "setup install `"$at`" --origin $Origin").Failed) {
      throw 'Zack is installed, but does not know its server yet. See above, then run this again'
    }
    # Only for people who install for somebody else, and for tests.
    if ($env:ZACK_NO_CONNECT) { return }
    $connected = Invoke-Program "$at\zack.exe" "connect --url $Origin"
    # Over SSH nobody sees a window.
    if (-not $env:SSH_CONNECTION) { Start-Process "$at\zack-app.exe" -WorkingDirectory $env:USERPROFILE }
    if ($connected.Failed) { throw 'Zack is installed, but this computer is not connected yet. See above, then run this again' }
    if ($agents) { Write-Host "`nThe agents that are open lost Zack while it was replaced. Restart them" }
  }

  function Uninstall-Zack {
    $at = Get-Place
    if (-not $at) { throw 'Zack is not installed for this user, so nothing was removed' }
    # The same as "Uninstall" in Settings, Apps. A program cannot delete itself, so a copy does it.
    Copy-Item -LiteralPath "$at\zack-app.exe" "$tmp\zack-uninstall.exe"
    $gone = Invoke-Program "$tmp\zack-uninstall.exe" '--uninstall --quiet' -Quiet
    if ($gone.Failed) {
      throw "Zack is not removed yet. $($gone.Said -replace '^zack-app: ')`nTo remove the app all the same, open Settings, Apps, Installed apps, and uninstall Zack there. It asks you first"
    }
    Write-Host $gone.Said
  }

  $tmp = Join-Path ([IO.Path]::GetTempPath()) "zack-$([guid]::NewGuid().ToString('N'))"
  [void](New-Item -ItemType Directory $tmp)
  try { if ($Remove) { Uninstall-Zack } else { Install-Zack } }
  catch {
    $Host.UI.WriteErrorLine("zack: $($_.Exception.Message)")
    # `exit` would close the window of a person. Whoever started PowerShell only for this gets a status.
    $started = [Environment]::GetCommandLineArgs() -join ' '
    if ($started -match 'install\.ps1| [-/](c|command|f|file|e|ec|enc\w*)( |$)' -and $started -notmatch ' [-/]noe') { exit 1 }
    $global:LASTEXITCODE = 1
  }
  finally { Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue }
} $Uninstall
