# windows.ps1 administrator|person: the day test on Windows with the three clients side by side, as whoever runs this or as
# a new user without rights. C:\day has the clients in `tools`, pywinpty in `lib`, zack.exe in `bin` and the two scripts.
param([string]$Who)
$ErrorActionPreference = 'Stop'
$python = (Get-Command python).Source
$out = 'C:\day\out'
New-Item -ItemType Directory -Force $out | Out-Null
$more = @{}
$name = $env:USERNAME
if ($Who -eq 'person') {
    $name = 'day'
    $password = [guid]::NewGuid().ToString() + 'Aa1!'
    $secret = ConvertTo-SecureString $password -AsPlainText -Force
    New-LocalUser -Name $name -Password $secret | Out-Null
    Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $name
    $more = @{ Credential = New-Object pscredential $name, $secret; LoadUserProfile = $true }
}
# As in the folder of a person: the system, administrators and nobody else. Zack refuses any other place.
icacls C:\day /inheritance:r /grant '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' "${name}:(OI)(CI)F" /Q | Out-Null
icacls C:\day\* /reset /T /Q | Out-Null
$running = foreach ($client in 'claude', 'codex', 'opencode') {
    # Another user does not get the variables of this step, or gets those of this user.
    $file = "C:\day\$client.cmd"
    Set-Content $file (@("@set PYTHONPATH=C:\day\lib", '@set PYTHONUTF8=1', "@set PATH=$env:PATH", "@set USERNAME=$name",
        "@`"$python`" C:\day\windows.py $client $out C:\day\tools C:\day\bin\zack.exe") -join "`r`n")
    $one = Start-Process cmd.exe -ArgumentList '/c', $file -WorkingDirectory C:\day -PassThru `
        -RedirectStandardOutput "$out\$client.log" -RedirectStandardError "$out\$client-errors.log" @more
    # Without this its exit code is lost.
    $null = $one.Handle
    $one
}
$until = (Get-Date).AddMinutes(12)
$bad = 0
foreach ($one in $running) {
    $left = [int][math]::Max(1, ($until - (Get-Date)).TotalMilliseconds)
    if (-not $one.WaitForExit($left)) { "still running: $($one.Id)"; taskkill /T /F /PID $one.Id; $bad++ }
    elseif ($one.ExitCode -ne 0) { $bad++ }
}
foreach ($client in 'claude', 'codex', 'opencode') {
    "######## $client"
    Get-Content "$out\$client.log", "$out\$client-errors.log"
}
exit $bad
