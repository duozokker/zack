# Runs at every login of the person on the test machine, without an administrator.
$ErrorActionPreference = 'Continue'
$out = 'C:\probe\out'
$round = @(Get-ChildItem $out -Filter 'inside-*.log').Count + 1
$log = "$out\inside-$round.log"
function say($text) { "$(Get-Date -Format HH:mm:ss) $text" | Out-File $log -Append -Encoding utf8 }
function check($what, $good) { say "$(if ($good) {'ok  '} else {'FAIL'}) $what" }
$env:ZACK_PROOF_ORIGIN = 'http://127.0.0.1:47812'
$env:ZACK_PROOF_EXE = 'C:\probe\zack.exe'
$zack = $env:ZACK_PROOF_EXE
$id = 'test-0a1b2c3d'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$approved = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
function helpers { @(Get-CimInstance Win32_Process -Filter "Name='zack.exe'" | Where-Object { $_.CommandLine -match 'daemon --foreground$' }) }
function status { & $zack --profile $id daemon | ConvertFrom-Json }

$me = [System.Security.Principal.WindowsIdentity]::GetCurrent()
$admin = ([System.Security.Principal.WindowsPrincipal]$me).IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
say "I am $($me.Name), administrator: $admin, session $((Get-Process -Id $PID).SessionId), home $env:USERPROFILE"

if ($round -eq 1) {
    say (& C:\probe\cli_flows.exe windows_has_the_listener stores_need profile_files a_long_and_odd the_command_notes | Out-String)
    check 'the tests pass for a person without rights' ($LASTEXITCODE -eq 0)
    say (& C:\probe\cli_flows.exe --ignored a_person_who_exists_only | Out-String)
    check 'signed in, and the listener runs' ((helpers).Count -eq 1)
    # The documentation says that a line at login may have 260 characters.
    $long = "conhost.exe --headless powershell.exe -NoProfile -Command Set-Content '$env:USERPROFILE\long.txt' '$('0' * 300)'"
    New-ItemProperty $run -Name 'Long line' -Value $long -Force | Out-Null
    # The runner itself holds this pipe, made by another user.
    try {
        $pipe = New-Object IO.Pipes.NamedPipeClientStream '.', (Get-Content C:\probe\foreign.txt), 'InOut'
        $pipe.Connect(2000)
        check 'the pipe of another user is closed' $false
    } catch { check "the pipe of another user is closed: $($_.Exception.InnerException.Message)" ($_.Exception.InnerException -is [UnauthorizedAccessException]) }
}
if ($round -ge 2) {
    # Every window that a person could see, as soon as it is there.
    Add-Type @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;
public class Seen {
  delegate bool Each(IntPtr w, IntPtr p);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr p);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr w, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr w, StringBuilder s, int n);
  public static string[] For(int ms) {
    var seen = new HashSet<string>(); var end = DateTime.Now.AddMilliseconds(ms);
    while (DateTime.Now < end) {
      EnumWindows((w, p) => { if (IsWindowVisible(w)) { var c = new StringBuilder(200); var t = new StringBuilder(200);
        GetClassName(w, c, 200); GetWindowText(w, t, 200); seen.Add(c + " | " + t); } return true; }, IntPtr.Zero);
      System.Threading.Thread.Sleep(10); }
    var all = new string[seen.Count]; seen.CopyTo(all); return all; }
}
'@
    $before = (helpers).Count
    $windows = [Seen]::For(25000)
    say "helpers when this began: $before. Windows seen: $($windows -join '; ')"
    # The one console is the one of this script.
    $consoles = @($windows | Where-Object { $_ -match '^(ConsoleWindowClass|PseudoConsoleWindow|CASCADIA)' })
    check "no window of Zack: $($consoles -join '; ')" (-not ($consoles | Where-Object { $_ -match 'zack|conhost' }) -and $consoles.Count -le 1)
}
if ($round -eq 2) {
    say "a line of more than 260 characters runs at login: $(Test-Path "$env:USERPROFILE\long.txt")"
    Remove-ItemProperty $run -Name 'Long line'
    $first = helpers
    check "one listener came with the login: $($first.ProcessId)" ($first.Count -eq 1)
    check 'it answers, and a second start is harmless' ((status).pid -eq $first.ProcessId -and (helpers).Count -eq 1)
    # What the Task Manager writes when somebody switches it off.
    New-Item -Force $approved | Out-Null
    New-ItemProperty $approved -Name "Zack listener $id" -PropertyType Binary -Value ([byte[]](3,0,0,0,1,2,3,4,5,6,7,8)) -Force | Out-Null
}
if ($round -eq 3) {
    check 'switched off, nothing came with the login' ((helpers).Count -eq 0)
    $now = status
    check "the next agent brings it: $($now.pid)" ($now.pid -and (helpers).Count -eq 1)
    & $zack doctor *>&1 | Out-String | ForEach-Object { say $_ }
    $switch = (Get-ItemProperty $approved)."Zack listener $id"
    check "it stays switched off: $switch" ($switch[0] -eq 3)
    say (& $zack setup uninstall --data C:\probe\none 2>&1 | Out-String)
    check 'uninstall went well' ($LASTEXITCODE -eq 0)
    Start-Sleep 3
    check 'no process is left' (@(Get-Process zack -ErrorAction SilentlyContinue).Count -eq 0)
    check 'nothing starts at login' (-not (Get-ItemProperty $run)."Zack listener $id")
    check 'the folder is gone' (-not (Test-Path "$env:APPDATA\zack"))
}
Get-ScheduledTask -TaskName '*zack*' -ErrorAction SilentlyContinue | ForEach-Object { say "FAIL a task is left: $($_.TaskName)" }
say 'done'
logoff
