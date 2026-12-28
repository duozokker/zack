# Runs at every login of the person on the test machine, without an administrator.
$out = 'C:\probe\out'
$round = @(Get-ChildItem $out -Filter 'inside-*.log').Count + 1
$log = "$out\inside-$round.log"
function say($text) { "$(Get-Date -Format HH:mm:ss) $text" | Out-File $log -Append -Encoding utf8 }
function run($name, $command) {
    $said = cmd /c "$command 2>&1"
    say "$name -> $LASTEXITCODE $said"
}
$me = [System.Security.Principal.WindowsIdentity]::GetCurrent()
$admin = ([System.Security.Principal.WindowsPrincipal]$me).IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
say "I am $($me.Name) $($me.User.Value), administrator: $admin, session $((Get-Process -Id $PID).SessionId), home $env:USERPROFILE"
if ($round -eq 1) {
    $id = $me.User.Value
    $triggers = @{
        logon  = "<LogonTrigger><Enabled>true</Enabled><UserId>$id</UserId></LogonTrigger>"
        none   = ''
        time   = '<TimeTrigger><Repetition><Interval>PT5M</Interval></Repetition><StartBoundary>2026-01-01T00:00:00</StartBoundary><Enabled>true</Enabled></TimeTrigger>'
    }
    foreach ($way in $triggers.Keys) {
        $beat = "/c echo %time% &gt;&gt; C:\probe\out\beat-$way.txt &amp; ping -n 8 127.0.0.1"
        $xml = @"
<?xml version="1.0"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<Triggers>$($triggers[$way])</Triggers>
<Principals><Principal id="Author"><UserId>$id</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit></Settings>
<Actions Context="Author"><Exec><Command>C:\Windows\System32\conhost.exe</Command><Arguments>--headless cmd.exe $beat</Arguments></Exec></Actions>
</Task>
"@
        [IO.File]::WriteAllText("$env:TEMP\$way.xml", $xml, [Text.Encoding]::ASCII)
        run "create $way" "schtasks /create /f /tn `"probe $way`" /xml `"$env:TEMP\$way.xml`""
        run "run $way" "schtasks /run /tn `"probe $way`""
    }
    $line = 'C:\Windows\System32\conhost.exe --headless cmd.exe /c echo %time% >> C:\probe\out\beat-key.txt'
    New-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'Probe key' -Value $line -Force | Out-Null
    say 'run key written'
    try {
        $made = Invoke-CimMethod Win32_Process Create -Arguments @{ CommandLine = 'C:\Windows\System32\conhost.exe --headless cmd.exe /c echo %time% >> C:\probe\out\beat-wmi.txt' }
        say "wmi -> $($made.ReturnValue) process $($made.ProcessId)"
    } catch { say "wmi -> $_" }
}
Start-Sleep 12
foreach ($file in Get-ChildItem $out -Filter 'beat-*.txt') { say "$($file.Name): $(@(Get-Content $file).Count) times" }
say 'done'
logoff
