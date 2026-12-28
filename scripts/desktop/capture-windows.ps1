# Installs Zack from its installer, opens it from the Start menu, takes pictures and uninstalls it.
#   scripts/desktop/capture-windows.ps1 <Zack-windows-x64-setup.exe> <out>
param([string]$Setup, [string]$Out)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$report = Join-Path $Out 'report.txt'
Set-Content $report "$((Get-CimInstance Win32_OperatingSystem).Caption)"
$script:bad = 0
function Note($text) { Write-Host $text; Add-Content $report $text }
function Check($what, $yes) { if ($yes) { Note "ok    $what" } else { Note "FAIL  $what"; $script:bad = 1 } }

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Win {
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
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int how);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
'@
function Shot($name, $window) {
  $r = New-Object Win+Rect
  if ($window) { [void][Win]::GetWindowRect($window, [ref]$r) }
  else { $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $r.R = $b.Width; $r.B = $b.Height }
  $bmp = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
  $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
  $bmp.Save((Join-Path (Resolve-Path $Out) "$name.png"))
}
function Window {
  foreach ($i in 1..60) {
    foreach ($p in @(Get-Process zack-app -ErrorAction SilentlyContinue)) {
      $h = [Win]::Of($p.Id)
      if ($h -ne 0) { Start-Sleep 1; return $h }
    }
    Start-Sleep -Milliseconds 250
  }
}
# Runs a step of the installer without a word on screen. True if it ended well, else its error is noted.
function Run($program, [string[]]$with) {
  $said = Join-Path $env:TEMP 'zack-said.txt'
  $p = Start-Process $program -ArgumentList $with -PassThru -RedirectStandardError $said
  $null = $p.Handle # Or there is no exit code later.
  if (-not $p.WaitForExit(60000)) { Note '      it never ended'; $p.Kill(); return $false }
  if ($p.ExitCode -ne 0) { Note "      $($p.ExitCode): $("$(Get-Content $said -Raw)".Trim())" }
  $p.ExitCode -eq 0
}
function Entry {
  Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' -ErrorAction SilentlyContinue |
    Get-ItemProperty | Where-Object DisplayName -like 'Zack*' | Select-Object -First 1
}

# Everything Windows knows about zack: links and the search path, to the letter.
$links = 'HKCU:\Software\Classes\zack'
$handler = "$links\shell\open\command"
function Handler { (Get-ItemProperty $handler -ErrorAction SilentlyContinue).'(default)' }
function Links { "$(reg query 'HKCU\Software\Classes\zack' /s 2>$null)" }
function Search {
  $key = Get-Item HKCU:\Environment
  if ($key.Property -notcontains 'Path') { return 'none' }
  "$($key.GetValueKind('Path')) $($key.GetValue('Path', '', 'DoNotExpandEnvironmentNames'))"
}
function Shortcut($path) { (New-Object -ComObject WScript.Shell).CreateShortcut($path) }
function Leads($path) { (Shortcut $path).TargetPath }
function Point($path, $to) { $link = Shortcut $path; $link.TargetPath = $to; $link.Save() }
function Uninstall {
  cmd /c "$((Entry).UninstallString) --quiet"
  foreach ($i in 1..60) { if (-not (Entry)) { break }; Start-Sleep -Milliseconds 500 }
  Start-Sleep 2
}
$menu = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs"
$desktop = [Environment]::GetFolderPath('Desktop')
$programs = "$env:LOCALAPPDATA\Programs"
$home1 = "$programs\Zack\app"
$theirs = '"C:\Windows\notepad.exe" "%1"'
function Take {
  New-Item $handler -Force | Out-Null
  Set-ItemProperty $links '(default)' 'URL:Another program'
  Set-ItemProperty $links 'URL Protocol' ''
  Set-ItemProperty $handler '(default)' $theirs
}

# A download that was cut off says so, and does not open as if it were the app.
$short = Join-Path $env:TEMP 'Zack-short-setup.exe'
Copy-Item $Setup $short
$file = [IO.File]::OpenWrite($short); $file.SetLength($file.Length - 1); $file.Close()
Check 'a setup without its last byte installs nothing' (-not (Run $short '--quiet', '--no-launch') -and -not (Entry))
Check 'and says why' ((Get-Content "$env:TEMP\zack-said.txt" -Raw) -like '*Download it again*')
$p = Start-Process $short -PassThru; Start-Sleep 3; Shot 'short-setup'
Check 'a double click on it shows one small window' ($p.MainWindowTitle -eq 'Zack' -and -not $p.HasExited)
$p | Stop-Process -Force; $p.WaitForExit(); Remove-Item $short

# What another program or a person had here before Zack: a handler for zack: links, a shortcut with
# the same name, a search path of their own, a folder beside the installation whose name looks like a
# leftover.
Take
Point "$menu\Zack.lnk" 'C:\Windows\notepad.exe'
New-ItemProperty HKCU:\Environment Path -PropertyType ExpandString -Force -Value '%USERPROFILE%\my tools;;C:\Something;' | Out-Null
New-Item -ItemType Directory -Force "$programs\.Zack.old-notes" | Out-Null
Set-Content "$programs\.Zack.old-notes\notes.txt" 'mine'
$hadLinks = Links; $hadSearch = Search
Check 'Zack installs beside them' (Run $Setup '--quiet', '--no-launch')
if (-not (Entry)) { exit 1 }
Check 'their link handler stays' ((Handler) -eq $theirs -and (Links) -eq $hadLinks)
Check 'their shortcut stays' ((Leads "$menu\Zack.lnk") -like '*notepad.exe')
Check 'Zack has a shortcut of its own' ((Leads "$menu\Zack (app).lnk") -like '*zack-app.exe')
Check 'the folder of Zack is on the search path once, behind theirs' ((Search) -eq "ExpandString %USERPROFILE%\my tools;;C:\Something;$home1;")
Check 'a new window finds the command zack' ("$(cmd /c "set PATH=$([Environment]::GetEnvironmentVariable('Path', 'User'))&& zack --version")" -like 'zack *')
# Their own way to Zack is theirs as well.
Point "$desktop\Zack.lnk" "$home1\zack-app.exe"
Check 'installing again changes none of it' ((Run $Setup '--quiet', '--no-launch') -and (Links) -eq $hadLinks -and
  (Search) -eq "ExpandString %USERPROFILE%\my tools;;C:\Something;$home1;" -and -not (Test-Path "$menu\Zack (app 2).lnk"))
Uninstall
Check 'uninstalling leaves all of it' ((Links) -eq $hadLinks -and (Search) -eq $hadSearch -and (Test-Path "$menu\Zack.lnk") -and
  (Test-Path "$desktop\Zack.lnk") -and (Test-Path "$programs\.Zack.old-notes\notes.txt") -and -not (Test-Path "$menu\Zack (app).lnk"))
Check 'and nothing of Zack' (-not (Test-Path "$programs\Zack"))
Remove-Item $links -Recurse; Remove-Item "$menu\Zack.lnk", "$desktop\Zack.lnk"

# Somebody takes the links over after Zack had them, and puts Zack on the search path themselves.
Check 'Zack takes links nobody has' ((Run $Setup '--quiet', '--no-launch') -and (Handler) -like '*zack-app.exe*')
Uninstall
Check 'and gives them back' (-not (Test-Path $links))
Remove-ItemProperty HKCU:\Environment Path
$ok = Run $Setup '--quiet', '--no-launch'
Remove-Item $links -Recurse; Take
$hadLinks = Links
Uninstall
Check 'somebody who took the links over after Zack keeps them' ($ok -and (Links) -eq $hadLinks)
Check 'a search path that was not there is empty again' ((Search) -eq 'ExpandString ')
Remove-Item $links -Recurse
# A program for everybody on this computer has them.
New-Item 'HKLM:\Software\Classes\zack\shell\open\command' -Force | Out-Null
Set-ItemProperty 'HKLM:\Software\Classes\zack' 'URL Protocol' ''
Set-ItemProperty 'HKLM:\Software\Classes\zack\shell\open\command' '(default)' $theirs
Check 'nor from a program for all users' ((Run $Setup '--quiet', '--no-launch') -and -not (Test-Path $links))
Uninstall
Remove-Item 'HKLM:\Software\Classes\zack' -Recurse
New-ItemProperty HKCU:\Environment Path -PropertyType String -Force -Value '' | Out-Null
$ok = Run $Setup '--quiet', '--no-launch'
Uninstall
Check 'an empty search path is empty again, of its own kind' ($ok -and (Search) -eq 'String ')
New-ItemProperty HKCU:\Environment Path -PropertyType ExpandString -Force -Value "C:\Something;$home1" | Out-Null
$ok = Run $Setup '--quiet', '--no-launch'
Uninstall
Check 'a search path that named the folder already stays' ($ok -and (Search) -eq "ExpandString C:\Something;$home1")

$ok = Run $Setup '--quiet', '--no-launch'
Check 'the installer ends well' $ok
if (-not $ok) { exit 1 }
$entry = Entry
Check 'Zack is in Apps & features' ($null -ne $entry)
Note ($entry | Format-List DisplayName, DisplayVersion, Publisher, DisplayIcon, InstallLocation, UninstallString | Out-String).Trim()
$link = Get-ChildItem "$env:APPDATA\Microsoft\Windows\Start Menu\Programs" -Recurse -Filter 'Zack*.lnk' | Select-Object -First 1
Check 'Zack is in the Start menu' ($null -ne $link)
$target = (New-Object -ComObject WScript.Shell).CreateShortcut($link.FullName).TargetPath
Check "the Start menu entry leads to a program ($target)" (Test-Path $target)
Check 'zack:// belongs to Zack' ((Get-ItemProperty 'HKCU:\Software\Classes\zack\shell\open\command' -ErrorAction SilentlyContinue).'(default)' -like '*zack-app*')
# Files Zack did not bring survive a second install and the uninstall.
$root = Split-Path $target
Set-Content "$root\notes.txt" 'mine'
$own = Shortcut $link.FullName; $own.Arguments = '--mock'; $own.Hotkey = 'CTRL+ALT+Z'; $own.Save()
Check 'installing again keeps a foreign file' ((Run $Setup '--quiet', '--no-launch') -and (Test-Path "$root\notes.txt"))
$own = Shortcut $link.FullName
Check 'and what somebody changed on the shortcut' ($own.Arguments -eq '--mock' -and $own.Hotkey -like '*Ctrl*Z' -and (Leads $link.FullName) -eq $target)
# A folder of another program, with a receipt that would pass for ours.
$other = Join-Path $env:TEMP 'OtherApp'
New-Item -ItemType Directory -Force "$other\app" | Out-Null
Set-Content "$other\app\other.txt" 'theirs'
@{ app = 'zack'; app_id = 'io.github.duozokker.zack'; artifact = 'desktop'; channel = 'stable'; method = 'direct'; root = "$other\app" } |
  ConvertTo-Json | Set-Content "$other\app\install.json"
Check 'a folder of another program is refused' (-not (Run $Setup '--quiet', '--no-launch', '--root', $other) -and -not (Test-Path "$other\app\zack-app.exe"))
Check 'and not uninstalled' (-not (Run $target '--uninstall', '--quiet', '--root', "$other\app") -and (Get-Content "$other\app\other.txt") -eq 'theirs')
[Drawing.Icon]::ExtractAssociatedIcon($target).ToBitmap().Save((Join-Path (Resolve-Path $Out) 'icon.png'))

$screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$data = "$env:APPDATA\zack-app"
New-Item -ItemType Directory -Force $data | Out-Null
# A copy that was only unpacked, and a sample, register nothing.
Remove-Item 'HKCU:\Software\Classes\zack' -Recurse
$copy = Join-Path $env:TEMP 'zack-portable'
Copy-Item $root $copy -Recurse
foreach ($start in @("$copy\zack-app.exe", ''), @("$copy\zack-app.exe", '--mock'), @($target, '--mock')) {
  if ($start[1]) { Start-Process $start[0] -ArgumentList $start[1] } else { Start-Process $start[0] }
  [void](Window); Start-Sleep 2
  Get-Process zack-app -ErrorAction SilentlyContinue | Stop-Process -Force
}
Check 'an unpacked copy and a sample register nothing' ($null -eq (Handler))
Remove-Item $copy -Recurse -ErrorAction SilentlyContinue
foreach ($theme in 'dark', 'light', 'black', 'glass') {
  Set-Content "$data\theme" "$theme steel"
  Start-Process $target -ArgumentList '--mock'
  $h = Window
  Check "the $theme window opens" ($null -ne $h)
  if (-not $h) { continue }
  # The second one comes back maximized, as the first one was left.
  if ($theme -eq 'light') { Shot 'light-maximized' $h }
  [void][Win]::ShowWindow($h, 9)
  [void][Win]::MoveWindow($h, 20, 20, [Math]::Min(1440, $screen.Width - 40), [Math]::Min(900, $screen.Height - 80), $true)
  [void][Win]::SetForegroundWindow($h)
  Start-Sleep 2
  Shot $theme $h
  if ($theme -eq 'dark') {
    [void][Win]::MoveWindow($h, 20, 20, 960, 600, $true); Start-Sleep 1; Shot 'dark-small' $h
    [void][Win]::ShowWindow($h, 3); Start-Sleep 1; Shot 'desktop-maximized'
  }
  # WM_CLOSE, what the close button sends.
  [void][Win]::SendMessage($h, 0x10, 0, 0)
  foreach ($i in 1..20) { if (-not (Get-Process zack-app -ErrorAction SilentlyContinue)) { break }; Start-Sleep -Milliseconds 250 }
  Check "closing the $theme window ends Zack" ($null -eq (Get-Process zack-app -ErrorAction SilentlyContinue))
  Get-Process zack-app -ErrorAction SilentlyContinue | Stop-Process -Force
}

Remove-Item "$data\theme"
Start-Process $target; [void](Window)
Start-Process $target; Start-Sleep 3
Check 'a second start stays one app' (@(Get-Process zack-app -ErrorAction SilentlyContinue).Count -eq 1)
Get-Process zack-app -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep 1

# A picture somebody replaced is theirs from then on.
$picture = Get-ChildItem "$root\Assets" -File -Recurse | Select-Object -First 1
Set-Content $picture.FullName 'my own'
Uninstall
Check 'uninstalling removes the program' (-not (Test-Path $target))
Check 'and leaves a foreign file' ((Get-Content "$root\notes.txt") -eq 'mine')
Check 'and a picture somebody replaced' ((Get-Content $picture.FullName) -eq 'my own')
Check 'and the folder beside it' (Test-Path "$programs\.Zack.old-notes\notes.txt")
Check 'and the command' (-not (Test-Path "$root\zack.exe"))
Check 'and the Start menu entry' (-not (Test-Path $link.FullName))
Check 'and the entry in Apps & features' ($null -eq (Entry))
Check "and keeps a person's own files" (Test-Path $data)
exit $script:bad
