# What a picture of the window alone does not show: notifications and what a click on one does, a link
# that arrives while Zack runs, a screen at 150 %, a person whose name has a space and an umlaut and whose
# desktop is in OneDrive.
#   scripts/desktop/prove-windows.ps1 <Zack-windows-x64-setup.exe> <out>
# It adds an account and changes the screen, so only on a machine that is thrown away.
param([string]$Setup, [string]$Out, [switch]$Person)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = Resolve-Path $Out
$report = Join-Path $Out $(if ($Person) { 'person.txt' } else { 'more.txt' })
Set-Content $report ''
$script:bad = 0
function Note($text) { Write-Host $text; Add-Content $report $text }
function Check($what, $yes) { if ($yes) { Note "ok    $what" } else { Note "FAIL  $what"; $script:bad = 1 } }

Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Desk {
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
  // The window a person sees. The toolkit has a second one that is there for messages only, has no size,
  // and may be what Windows calls the main window.
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each f, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  public static IntPtr Of(int process) {
    var found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint pid; Rect r; GetWindowThreadProcessId(h, out pid); GetWindowRect(h, out r);
      if (pid != process || !IsWindowVisible(h) || r.R - r.L < 200) return true;
      found = h; return false;
    }, IntPtr.Zero);
    return found;
  }
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hh, bool paint);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int how);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern int GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int what);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint what, int x, int y, int data, IntPtr extra);
  [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
  [DllImport("user32.dll")] static extern int GetDisplayConfigBufferSizes(uint flags, out uint paths, out uint modes);
  [DllImport("user32.dll")] static extern int QueryDisplayConfig(uint flags, ref uint paths, byte[] path, ref uint modes, byte[] mode, IntPtr none);
  [DllImport("user32.dll")] static extern int DisplayConfigGetDeviceInfo(byte[] packet);
  [DllImport("user32.dll")] static extern int DisplayConfigSetDeviceInfo(byte[] packet);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool EnumDisplaySettingsW(string name, int which, byte[] mode);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int ChangeDisplaySettingsW(byte[] mode, uint flags);
  // Positions in real pixels, whatever the scale is.
  [DllImport("user32.dll")] static extern void keybd_event(byte key, byte scan, uint flags, IntPtr extra);
  public static void Keys(params int[] keys) {
    foreach (var k in keys) keybd_event((byte)k, 0, 0, IntPtr.Zero);
    Array.Reverse(keys);
    foreach (var k in keys) keybd_event((byte)k, 0, 2, IntPtr.Zero);
  }
  public static void Pixels() { SetThreadDpiAwarenessContext((IntPtr)(-4)); }
  public static int Size(int w, int h) {
    var mode = new byte[220]; BitConverter.GetBytes((ushort)220).CopyTo(mode, 68);
    if (!EnumDisplaySettingsW(null, -1, mode)) return -99;
    BitConverter.GetBytes(0x180000).CopyTo(mode, 72);
    BitConverter.GetBytes(w).CopyTo(mode, 172); BitConverter.GetBytes(h).CopyTo(mode, 176);
    return ChangeDisplaySettingsW(mode, 0);
  }
  // The scale of the first screen, one step is what the settings offer: 100, 125, 150 %.
  public static string Scale(int step) {
    uint paths, modes; GetDisplayConfigBufferSizes(2, out paths, out modes);
    var path = new byte[paths * 72]; var mode = new byte[modes * 64];
    int e = QueryDisplayConfig(2, ref paths, path, ref modes, mode, IntPtr.Zero);
    if (e != 0 || paths == 0) return "no screen: " + e;
    var get = new byte[32]; BitConverter.GetBytes(-3).CopyTo(get, 0); BitConverter.GetBytes(32).CopyTo(get, 4);
    Array.Copy(path, 0, get, 8, 12);
    e = DisplayConfigGetDeviceInfo(get);
    if (e != 0) return "no scale: " + e;
    int min = BitConverter.ToInt32(get, 20), max = BitConverter.ToInt32(get, 28);
    var set = new byte[24]; BitConverter.GetBytes(-4).CopyTo(set, 0); BitConverter.GetBytes(24).CopyTo(set, 4);
    Array.Copy(path, 0, set, 8, 12); BitConverter.GetBytes(min + step).CopyTo(set, 20);
    return "steps " + min + " to " + max + ", set: " + DisplayConfigSetDeviceInfo(set);
  }
}
'@
[Desk]::Pixels()
function Shot($name, $window) {
  [Desk]::Pixels()
  $r = New-Object Desk+Rect
  if ($window) { [void][Desk]::GetWindowRect($window, [ref]$r) }
  else { $r.R = [Desk]::GetSystemMetrics(0); $r.B = [Desk]::GetSystemMetrics(1) }
  $bmp = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
  [Drawing.Graphics]::FromImage($bmp).CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
  $bmp.Save("$Out\$name.png")
}
function Soon($what, $seconds = 15) {
  $until = (Get-Date).AddSeconds($seconds)
  while ((Get-Date) -lt $until) { $is = & $what; if ($is) { return $is }; Start-Sleep -Milliseconds 300 }
}
function Zacks { @(Get-Process zack-app -ErrorAction SilentlyContinue) }
function Window($process) {
  $h = Soon { $found = [Desk]::Of($process.Id); if ($found -ne 0) { $found } } 20
  Start-Sleep 1 # It takes its place before it shows anything.
  $h
}
function Whole($h) {
  [Desk]::Pixels()
  $r = New-Object Desk+Rect; [void][Desk]::GetWindowRect($h, [ref]$r)
  $free = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
  Note "      the window: $($r.L) $($r.T) $($r.R) $($r.B), free: $($free.Left) $($free.Top) $($free.Right) $($free.Bottom)"
  # The frame Windows draws around a window is a few invisible pixels wide.
  $r.L -ge -16 -and $r.T -ge -16 -and $r.R -le [Desk]::GetSystemMetrics(0) + 16 -and $r.B -le [Desk]::GetSystemMetrics(1)
}
function End { Zacks | Stop-Process -Force; [void](Soon { (Zacks).Count -eq 0 }) }
function Front($h) { [Desk]::GetForegroundWindow() -eq $h }
# What a screen reader finds below an element.
$scope = [Windows.Automation.TreeScope]
$every = [Windows.Automation.Condition]::TrueCondition
function Names($h) {
  try { [Windows.Automation.AutomationElement]::FromHandle($h).FindAll($scope::Descendants, $every) | ForEach-Object { $_.Current.Name } }
  catch { Note "      a screen reader gets: $_" }
}
function Says($h, $text) { [bool](Names $h | Where-Object { $_ -like "*$text*" }) }
# The bell has "Do not disturb" on this machine, so nothing comes up by itself.
function Undisturbed {
  [Desk]::Keys(0x5B, 0x4E) # Windows+N, the list of notifications
  # The list opens with the focus on the button for it. The clock in the taskbar says how it stands.
  [void](Soon { [Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq 'Do Not Disturb' })
  Shot 'bell'
  if (Banner 'Do not disturb on' 'Shell_TrayWnd') { [Desk]::Keys(0x20) }
  Start-Sleep 1; Shot 'bell-after'
  if (Banner 'Do not disturb on' 'Shell_TrayWnd') { Note '      it stays on, so there will be no banner' }
  [Desk]::Keys(0x1B); Start-Sleep 1
}
# What the system shows, never the window of Zack itself. To ask every window takes longer than a banner stays.
function Banner($text, $class = 'Windows.UI.Core.CoreWindow') {
  $of = New-Object Windows.Automation.PropertyCondition ([Windows.Automation.AutomationElement]::ClassNameProperty), $class
  foreach ($w in [Windows.Automation.AutomationElement]::RootElement.FindAll($scope::Children, $of)) {
    try {
      $hit = $w.FindAll($scope::Descendants, $every) | Where-Object { $_.Current.Name -like "*$text*" } | Select-Object -First 1
      if ($hit) { return $hit }
    } catch { }
  }
}
# The same in the list, the way somebody gets there with the keyboard: Tab to the header, then down.
function Listed($text) {
  [Desk]::Keys(0x5B, 0x4E); Start-Sleep 2
  foreach ($i in 1..8) {
    $at = [Windows.Automation.AutomationElement]::FocusedElement
    Note "      in the list: $($at.Current.ClassName): $($at.Current.Name)"
    if ($at.Current.Name -like "*$text*") { return $at }
    [Desk]::Keys($(if ($at.Current.ClassName -like 'ListView*') { 0x28 } else { 0x09 })); Start-Sleep -Milliseconds 400
  }
}
function Click($element) {
  [Desk]::Pixels()
  $r = $element.Current.BoundingRectangle
  [void][Desk]::SetCursorPos([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2)); Start-Sleep -Milliseconds 300
  [Desk]::mouse_event(2, 0, 0, 0, 0); [Desk]::mouse_event(4, 0, 0, 0, 0)
}
$links = 'HKCU:\Software\Classes\zack'
$apps = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\io.github.duozokker.zack'
function Apps { Get-ItemProperty $apps -ErrorAction SilentlyContinue }
function Install([string[]]$with) {
  $p = Start-Process $Setup -ArgumentList (@('--quiet', '--no-launch') + $with) -PassThru -Wait -RedirectStandardError "$Out\said.txt"
  if ($p.ExitCode -ne 0) { Note "      $($p.ExitCode): $(Get-Content "$Out\said.txt" -Raw)" }
  $p.ExitCode -eq 0
}
function Uninstall {
  cmd /c "$((Apps).UninstallString) --quiet"
  [void](Soon { -not (Apps) } 60); Start-Sleep 2
}
# A link while Zack is running, minimized behind something else.
function Link($h) {
  [void][Desk]::ShowWindow($h, 6); [void](Soon { [Desk]::IsIconic($h) })
  Start-Process 'zack://inbox'
  Check 'a link brings the window of the running Zack back, in front' ([bool](Soon { -not [Desk]::IsIconic($h) -and (Front $h) }))
  Check 'Zack says when the link opens' ([bool](Soon { Says $h 'The link opens once you are signed in' }))
  Check 'and is still one app' ([bool](Soon { (Zacks).Count -eq 1 }))
}

if ($Person) {
  # A process of another person gets the environment of the one who started it.
  $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
  $env:USERPROFILE = (Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$sid").ProfileImagePath
  $env:LOCALAPPDATA = "$env:USERPROFILE\AppData\Local"
  $env:APPDATA = "$env:USERPROFILE\AppData\Roaming"
  $env:TEMP = $env:TMP = "$env:LOCALAPPDATA\Temp"
  New-Item -ItemType Directory -Force $env:TEMP | Out-Null
  Note "      $env:LOCALAPPDATA"
  # What OneDrive does when it backs up the desktop.
  $desktop = "$env:USERPROFILE\OneDrive - Straße & Co\Desktop"
  New-Item -ItemType Directory -Force $desktop | Out-Null
  Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders' Desktop $desktop
  Set-Content "$desktop\mine.txt" 'mine'
  $root = "$env:LOCALAPPDATA\Programs\Zack\app"
  Check 'Zack installs' (Install '--desktop-shortcut')
  Check 'where this person has their programs' ((Test-Path "$root\zack-app.exe") -and (Apps).InstallLocation -eq $root)
  $menu = [Environment]::GetFolderPath('Programs')
  foreach ($link in "$menu\Zack.lnk", "$desktop\Zack.lnk") {
    Check "a shortcut in $(Split-Path $link)" ((Test-Path $link) -and (New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath -eq "$root\zack-app.exe")
  }
  $path = [Environment]::GetEnvironmentVariable('Path', 'User')
  Check 'the command zack answers' ("$(cmd /c "set PATH=$path&& zack --version")" -like 'zack *')
  Start-Process "$desktop\Zack.lnk"
  $p = Soon { Zacks | Select-Object -First 1 }
  $h = Window $p
  Check 'the shortcut on the desktop opens Zack' ([bool]$h)
  Start-Sleep 2; Shot 'person' $h
  Link $h
  Shot 'person-link'
  End
  Check 'Zack keeps its files with this person' (Test-Path "$env:APPDATA\zack-app")
  Check 'installing again works' (Install '--desktop-shortcut')
  Uninstall
  Check 'uninstalling leaves nothing' (-not (Test-Path "$env:LOCALAPPDATA\Programs\Zack") -and -not (Test-Path "$menu\Zack.lnk") -and
    -not (Test-Path "$desktop\Zack.lnk") -and -not (Test-Path $links) -and -not (Apps))
  Check 'but what is theirs' ((Get-Content "$desktop\mine.txt") -eq 'mine')
  exit $script:bad
}

# Another person first, while the screen is as it was.
$name = 'Jörg Müller'
$public = 'C:\Users\Public\zack-proof'
New-Item -ItemType Directory -Force $public | Out-Null
Copy-Item $Setup "$public\setup.exe"; Copy-Item $PSCommandPath "$public\prove.ps1"
# At most 14 letters, or `net` asks whether an old Windows matters.
$word = "Aa1!$("$([Guid]::NewGuid())".Substring(24, 10))"
net user $name $word /add | Out-Null
icacls $public /grant "${name}:(OI)(CI)M" | Out-Null
$who = New-Object Management.Automation.PSCredential "$env:COMPUTERNAME\$name", (ConvertTo-SecureString $word -AsPlainText -Force)
$p = Start-Process pwsh -Credential $who -LoadUserProfile -WorkingDirectory $public -PassThru -RedirectStandardError "$public\error.txt" -RedirectStandardOutput "$public\output.txt" `
  -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "$public\prove.ps1", "$public\setup.exe", "$public\out", '-Person'
$null = $p.Handle
if (-not $p.WaitForExit(180000)) { Note 'the other person never ended'; $p.Kill($true) }
Get-Content "$public\output.txt" | ForEach-Object { Note "      $_" }
Copy-Item "$public\out\*" $Out -ErrorAction SilentlyContinue
Check "Zack works for $name with a desktop in OneDrive" ($p.HasExited -and $p.ExitCode -eq 0)
if ($p.ExitCode -ne 0) { Note "$(Get-Content "$public\error.txt" -Raw)" }

# 150 %.
Note "      screen: $([Desk]::Size(1920, 1080)), $([Desk]::Scale(2))"
Start-Sleep 3
if (-not (Install @())) { exit 1 }
$root = (Apps).InstallLocation
$exe = "$root\zack-app.exe"
$data = "$env:APPDATA\zack-app"
New-Item -ItemType Directory -Force $data | Out-Null
foreach ($theme in 'dark', 'light') {
  Remove-Item "$data\window.json" -ErrorAction SilentlyContinue
  Set-Content "$data\theme" "$theme steel"
  $p = Start-Process $exe -ArgumentList '--mock' -PassThru
  $h = Window $p
  Check "at $([Desk]::GetDpiForWindow($h) / 96 * 100) % the $theme window is sharp" ([Desk]::GetDpiForWindow($h) -eq 144)
  Check "and all of it is on the screen" (Whole $h)
  Shot "scaled-$theme-new"
  [void][Desk]::MoveWindow($h, 40, 20, 1800, 980, $true); [void][Desk]::SetForegroundWindow($h)
  Start-Sleep 2; Shot "scaled-$theme" $h
  End
}

# What starts at login: the command behind Zack, and nobody sees a window.
function Windows { @(Get-Process | Where-Object MainWindowHandle -ne 0 | ForEach-Object { "$($_.Name) $($_.Id)" }) }
$before = Windows
$p = Start-Process $exe -ArgumentList '--listener', 'wait', '30' -PassThru
$null = $p.Handle
$seen = @(foreach ($i in 1..20) { Windows | Where-Object { $_ -notin $before }; Start-Sleep -Milliseconds 100 })
$behind = @(Get-Process zack -ErrorAction SilentlyContinue)
Check 'the start at login ends at once and leaves the command running' ($p.HasExited -and $p.ExitCode -eq 0 -and $behind.Count -eq 1 -and $behind[0].Path -eq "$root\zack.exe")
Check "and shows no window $seen" ($seen.Count -eq 0)
$behind | Stop-Process -Force

# A sign-in opens the browser. The app takes no link with a `?`, so `&` is for the other way below.
$asked = "$Out\asked.txt"; Set-Content $asked $null
$page = '/connect/AB%26CD%25%20J%C3%B6rg%25PATH%25'
$server = Start-Process python -ArgumentList "$PSScriptRoot\signin-server.py", '47822', $asked, $page -WindowStyle Hidden -PassThru
$p = Start-Process $exe -PassThru
$h = Window $p
[void][Desk]::SetForegroundWindow($h)
[void](Soon { Front $h })
[Windows.Forms.SendKeys]::SendWait('http://127.0.0.1:47822{ENTER}')
$came = Soon { @(Get-Content $asked) -ccontains $page } 60
Shot 'sign-in'
Check 'the sign-in page reaches the browser to the letter' ([bool]$came)
# The ways a command has.
$more = 'http://127.0.0.1:47822/connect?code=AB%26CD%25&next=%2Fa%20b&name=J%C3%B6rg&way='
Start-Process explorer.exe -ArgumentList "${more}plain"
Start-Process explorer.exe -ArgumentList "`"${more}quoted`""
Start-Process rundll32.exe -ArgumentList "url.dll,FileProtocolHandler ${more}rundll"
foreach ($way in 'plain', 'quoted', 'rundll') {
  $came = Soon { @(Get-Content $asked) -ccontains "$more$way".Substring(22) } 20
  Note "      a link with `&` by $($way): $([bool]$came)"
}
Shot 'links'
Note "      asked for: $(@(Get-Content $asked) -join ' ')"
$server | Stop-Process -Force
Get-Process msedge, firefox, chrome -ErrorAction SilentlyContinue | Stop-Process -Force
End

# Links and notifications. Zack without a workspace is one app, the sample another one.
$plain = Start-Process $exe -PassThru
$h = Window $plain
Link $h
Shot 'link'
function Ask {
  $env:ZACK_DEMO_ASK = '5'
  $script:sample = Start-Process $exe -ArgumentList '--mock' -PassThru -RedirectStandardOutput "$Out\sample.txt"
  $script:window = Window $sample
  $env:ZACK_DEMO_ASK = $null
  [void][Desk]::ShowWindow($window, 6)
  [void](Soon { [Desk]::IsIconic($window) })
  $script:other = Start-Process notepad -PassThru
  $n = Window $other
  if ($n) { [void][Desk]::SetForegroundWindow($n) }
  $hit = Soon { Banner 'Ship the importer today' } 12
  if (-not $hit) {
    # It is at least in the list, and a click there does the same.
    Note '      no banner, looking into the list'
    Shot "no-banner-$($args[0])"
    $hit = Listed 'Ship the importer today'
  }
  Shot "notification-$($args[0])"
  if (-not $hit) { [Desk]::Keys(0x1B) }
  $hit
}
Undisturbed
$hit = Ask 'link'
Check 'a new question shows a notification' ([bool]$hit)
if ($hit) {
  # The system opens our link, and the Zack that has no sample answers.
  Click $hit
  Check 'a click on it leads to Zack' ([bool](Soon { Front $h }))
  Start-Sleep 1; Shot 'notification-link-clicked'
}
Start-Sleep 5
$said = Get-Content "$Out\sample.txt" -Raw
Note "      $("$said".Trim() -replace '\r?\n', ' | ')"
Check 'Windows lets Zack notify and has it in its list' ($said -match 'notifications: Allowed' -and $said -match 'delivered: \S*rehearsal')
Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
End
# Another program has the links: the click comes back to the window that asked.
Remove-Item $links -Recurse
$hit = Ask 'own'
Check 'without the links a notification shows as well' ([bool]$hit)
if ($hit) {
  Click $hit
  Check 'and a click brings that window back, in front' ([bool](Soon { Front $window }))
  Check 'with the question it was about' ([bool](Soon { Says $window 'Ship the importer today' }))
  Shot 'notification-own-clicked'
}
Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
End
Uninstall
Check 'uninstalling leaves nothing' (-not (Test-Path "$env:LOCALAPPDATA\Programs\Zack") -and -not (Test-Path $links))
exit $script:bad
