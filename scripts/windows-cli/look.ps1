# What a person sees: a double click on zack.exe, and every window while tests sign in, connect, start the listener and wake sessions.
# look.ps1 <folder with zack.exe, cli_flows.exe, stand_in.exe and app.exe> <folder for pictures and logs>
param([string]$Programs, [string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
New-Item -ItemType Directory -Force $Out | Out-Null
Add-Type -TypeDefinition (Get-Content -Raw "$PSScriptRoot\Seen.cs")
$script:bad = 0
function say($text) { $text; $text | Out-File "$Out\look.log" -Append -Encoding utf8 }
function check($what, $good) { if (-not $good) { $script:bad++ }; say "$(if ($good) {'ok  '} else {'FAIL'}) $what" }
function Shot($name) {
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object Drawing.Bitmap $b.Width, $b.Height
    [Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
    $bmp.Save("$Out\$name.png")
}
function Consoles($windows) { @($windows | Where-Object { $_ -match '^(ConsoleWindowClass|PseudoConsoleWindow|CASCADIA)' }) }
function Zacks($folder) { @(Get-Process zack -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$folder\*" }) }

# The app here only notes that it was started.
$beside = "$Out\beside the app"; $alone = "$Out\alone"
New-Item -ItemType Directory -Force $beside, $alone | Out-Null
Copy-Item "$Programs\zack.exe" $beside; Copy-Item "$Programs\zack.exe" $alone
Copy-Item "$Programs\app.exe" "$beside\zack-app.exe"; Set-Content "$beside\zack-app.part" app

$seen = New-Object Seen $true
Start-Process explorer.exe -ArgumentList "`"$beside\zack.exe`""
$windows = $seen.For(6000)
Shot 'double-click'
say "windows after the double click: $($windows -join '; ')"
check 'a double click opens the app' (Test-Path "$beside\zack-app.started")
check 'zack.exe is gone again' ((Zacks $beside).Count -eq 0)
$long = @($seen.Longer(1500) | Where-Object { $_ -match '^(ConsoleWindowClass|PseudoConsoleWindow|CASCADIA)' })
check "no console stays: $($long -join '; ')" ($long.Count -eq 0)
Get-Process zack-app -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$beside\*" } | Stop-Process

$seen = New-Object Seen $true
Start-Process explorer.exe -ArgumentList "`"$alone\zack.exe`""
$windows = $seen.For(5000)
Shot 'double-click-without-the-app'
say "windows without the app: $($windows -join '; ')"
$zack = Zacks $alone
check 'without the app the help stays open' ($zack.Count -eq 1 -and (Consoles $windows).Count -ge 1)
[Windows.Forms.SendKeys]::SendWait(' ')
Start-Sleep 2
check 'a key closes it' ((Zacks $alone).Count -eq 0)

# Nothing here has a console, so whatever forgets to be quiet opens a window.
$env:STAND_IN = "$Programs\stand_in.exe"
$tests = 'windows_has_the_listener', 'connect_reports_as_json', 'a_version_one_home', 'answers_wake', 'the_next_answer_waits', 'many_answers_are_one'
$seen = New-Object Seen $true
$run = Start-Process "$Programs\stand_in.exe" -ArgumentList (@('alone', "$Programs\cli_flows.exe") + $tests) -PassThru -WindowStyle Hidden -RedirectStandardOutput "$Out\quiet.txt" -RedirectStandardError "$Out\quiet-errors.txt"
$null = $run.Handle
$until = (Get-Date).AddMinutes(4)
while (-not $run.HasExited -and (Get-Date) -lt $until) { $windows = $seen.For(1000) }
Get-Content "$Out\quiet.txt", "$Out\quiet-errors.txt"
say "windows while the tests ran: $($windows -join '; ')"
check 'the tests pass without a console' ($run.HasExited -and $run.ExitCode -eq 0)
$passed = @(Select-String -Path "$Out\quiet.txt" -Pattern '^test .* ok$').Count
check "all $($tests.Count) ran: $passed" ($passed -eq $tests.Count)
$consoles = Consoles $windows
check "sign-in, connect, the listener and wake-ups open no console window: $($consoles -join '; ')" ($consoles.Count -eq 0)

# The same look does find one.
$seen = New-Object Seen $true
Start-Process "$Programs\stand_in.exe" -ArgumentList 'alone', "$Programs\stand_in.exe", 'loud' -WindowStyle Hidden
$consoles = Consoles $seen.For(3000)
check "the look does find a console: $($consoles -join '; ')" ($consoles.Count -ge 1)
Remove-Item -Recurse -Force $beside, $alone
if ($script:bad) { throw "$($script:bad) of these are not as they should be" }
