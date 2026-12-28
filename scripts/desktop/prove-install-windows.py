#!/usr/bin/env python3
"""prove-install.py for Windows: the line from the download page, in both PowerShells, and the way out.

  scripts/desktop/prove-install-windows.py <packages> <zack-server.exe> <zack.exe> <pictures>

<packages> holds Zack-windows-x64-setup.exe. Works in the real home of this user, with the real registry, and
trusts a certificate of its own for as long as it runs. So it only runs on a computer made for it (CI=true).
"""
import base64
import html
import importlib.util
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import time
import urllib.request
import winreg

HERE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("prove_install", HERE / "prove-install.py")
base = importlib.util.module_from_spec(spec)
spec.loader.exec_module(base)
check, fail, soon, run, sh = base.check, base.fail, base.soon, base.run, base.sh

HOME = pathlib.Path.home()
ROAMING, LOCAL = pathlib.Path(os.environ["APPDATA"]), pathlib.Path(os.environ["LOCALAPPDATA"])
ROOT, APP = ROAMING / "zack", LOCAL / "Programs/Zack/app"
base.DATA = DATA = ROAMING / "zack-app"
base.ROOT = ROOT
MINE = base.MINE
# Everywhere that Zack or its app put something.
base.PLACES = [ROOT, LOCAL / "Programs/Zack", ROAMING / "Microsoft/Windows/Start Menu/Programs", HOME / "Desktop",
               ROAMING / "opencode"] + [HOME / p for p in (
                   ".config", ".codex", ".cursor", ".claude", ".claude.json", ".gemini", ".hermes", ".agents", ".local")]
# These belong to Windows and to everybody, also when they are empty.
SHARED = [r"Environment", r"Software\Microsoft\Windows\CurrentVersion\Run",
          r"Software\Microsoft\Windows\CurrentVersion\Uninstall"]
KEYS = SHARED + [r"Software\Classes\zack", rf"Software\Classes\AppUserModelId\{base.ID}"]
ENTRY = rf"Software\Microsoft\Windows\CurrentVersion\Uninstall\{base.ID}"
SHELLS = ("powershell", "pwsh")


def registry():
    """Every value below KEYS of this user."""
    found = {}

    def look(path):
        try:
            key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, path)
        except FileNotFoundError:
            return
        with key:
            if path not in SHARED:
                found[path] = "key"
            subkeys, values, _ = winreg.QueryInfoKey(key)
            for n in range(values):
                name, value, kind = winreg.EnumValue(key, n)
                found[f"{path} : {name}"] = f"{kind} {value}"
            names = [winreg.EnumKey(key, n) for n in range(subkeys)]
        for name in names:
            look(f"{path}\\{name}")

    for path in KEYS:
        look(path)
    return found


def tasks():
    """Scheduled tasks that start Zack."""
    text = sh("schtasks", "/query", "/fo", "csv", "/v")
    return {row: "task" for row in text.splitlines() if "zack" in row.lower()}


def shortcuts():
    """Where each one in the Start menu leads. The file itself holds times, too."""
    menu = ROAMING / "Microsoft/Windows/Start Menu/Programs"
    text = sh("powershell", "-NoProfile", "-Command", "$s = New-Object -ComObject WScript.Shell;"
              f"Get-ChildItem '{menu}' -Recurse -Filter *.lnk | ForEach-Object {{ \"$($_.FullName)|$($s.CreateShortcut($_.FullName).TargetPath)\" }}")
    return {row.split("|")[0]: f"leads to {row.split('|')[1]}" for row in text.splitlines() if "|" in row}


def everything():
    return {**base.tree(), **shortcuts(), **registry(), **{t.split(",")[1]: "task" for t in tasks()}}


def processes(name):
    """Running programs of that name with their files."""
    text = sh("powershell", "-NoProfile", "-Command",
              f"Get-Process {name} -ErrorAction SilentlyContinue | ForEach-Object {{ \"$($_.Id) $($_.Path)\" }}; exit 0")
    return {int(row.split(" ", 1)[0]): pathlib.Path(row.split(" ", 1)[1]) for row in text.splitlines() if row.strip()}


def app():
    found = [pid for pid, path in processes("zack-app").items() if path.parent == APP]
    return found[0] if len(found) == 1 else None


def picture(to, name):
    """The whole screen. Nothing on it is anybody's."""
    # The console of the build machine lies over everything else.
    away = ("Add-Type -Name Win -Namespace Proof -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool ShowWindow(IntPtr w, int how);';"
            "Get-Process WindowsTerminal, conhost, cmd -ErrorAction SilentlyContinue | Where-Object MainWindowHandle |"
            " ForEach-Object { [void][Proof.Win]::ShowWindow($_.MainWindowHandle, 6) }; Start-Sleep 1;")
    script = (away + "Add-Type -AssemblyName System.Windows.Forms, System.Drawing; $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds;"
              "$p = New-Object Drawing.Bitmap $b.Width, $b.Height;"
              "[Drawing.Graphics]::FromImage($p).CopyFromScreen(0, 0, 0, 0, $b.Size);" f"$p.Save('{to / name}.png')")
    run("powershell", "-NoProfile", "-Command", script)


def person(**more):
    """Without what Git Bash and a build machine add."""
    without = ("HOME", "CI", "ZACK_HOME", "XDG_CONFIG_HOME")
    return {**{n: v for n, v in os.environ.items() if n.upper() not in without and not n.startswith("GITHUB_")}, **more}


def lines(site):
    """The lines that the download page shows to somebody on Windows, and the page itself."""
    ask = urllib.request.Request(f"{site.origin}/download", headers={"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"})
    page = urllib.request.urlopen(ask).read().decode()
    return re.findall(r'<pre class="line">(irm [^<]*)</pre>', page), page


def line(site, work, shell, *, good=True, says="", command=None, **env):
    if command is None:
        found, _ = lines(site)
        check(len(found) == 1, f"the download page shows one line: {found}")
        command = html.unescape(found[0])
    print(f"\n{shell}> {command}", flush=True)
    status, text, asked = base.attended(site, work, [shell, "-NoProfile", "-Command", command], person(**env))
    check((status == 0) == good and says in text,
          f"the line ends {'well' if good else 'with an error'}{f', and says: {says}' if says else ''} (status {status})")
    left = [p.name for p in pathlib.Path(tempfile.gettempdir()).glob("zack-*") if p.is_dir()]
    check(not left, f"nothing stays in the folder for temporary files: {left}")
    return text, asked


def refusals(site, work, before):
    """A release that is not whole installs nothing."""
    release = work / "release"
    setup, sums, signature = (release / n for n in ("Zack-windows-x64-setup.exe", "SHA256SUMS", "SHA256SUMS.sshsig"))
    keep = {p: p.read_bytes() for p in (setup, sums, signature)}

    def broken(what, path, data, says):
        path.unlink() if data is None else path.write_bytes(data)
        for shell in SHELLS:
            print(f"\n{what}")
            line(site, work, shell, good=False, says=says)
        path.write_bytes(keep[path])

    broken("A list somebody changed", sums, keep[sums].replace(b"zack-", b"zack_"), "signature of this release could not be verified")
    lines_ = signature.read_text().splitlines(True)
    broken("No signature at all", signature, "".join(lines_[:1] + lines_[-1:]).encode(), "signature of this release could not be verified")
    broken("A setup that is not the one on the list", setup, keep[setup][:-1] + b"!", "the download is damaged")
    broken("A setup that is not there", setup, None, "Zack-windows-x64-setup.exe could not be downloaded")
    changed = base.differ(before, everything())
    check(not changed, f"after all of these nothing is different{changed}")


def half_a_script(site, before):
    """`irm | iex` could hand on what came until the connection broke. Only the last sign starts anything."""
    loop = f"""$text = (irm {site.release}/install.ps1).TrimEnd()
$ends = @(0..($text.Length - 1) | Where-Object {{ $text[$_] -eq "`n" }}) + (($text.Length - 60)..($text.Length - 1))
$parsed = 0
foreach ($end in $ends) {{
  try {{ Invoke-Expression $text.Substring(0, $end); $parsed++ }} catch [Management.Automation.ParseException] {{ }}
}}
"$($ends.Count) cuts, $parsed without a syntax error" """
    for shell in SHELLS:
        done = run(shell, "-NoProfile", "-Command", loop, env=person())
        changed = base.differ(before, everything())
        check(done.returncode == 0 and " cuts, " in done.stdout and "zack:" not in done.stdout and not changed,
              f"{shell}: {done.stdout.strip()[-200:]}, and nothing happened{changed}")


def without_a_server(site, work, before, shots):
    """The line from the front page of the project. The app asks for a server on its first screen."""
    for shell in SHELLS:
        _, asked = line(site, work, shell, command=f"irm {site.release}/install.ps1 | iex")
        soon("the app runs, opened by the line without a server", app)
        check(not asked and not (ROOT / "server").exists(), "nobody is signed in anywhere")
    time.sleep(5)
    picture(shots, "without-a-server")
    line(site, work, "powershell", command=f"& ([scriptblock]::Create((irm {site.release}/install.ps1))) -Uninstall", says="Zack is removed")
    left = soon_nothing(before)
    check(not left, f"everything is as it was before{left}")


def somebody_else(site, work):
    """An account without administrator rights, with a space and an umlaut in its name. The app stays closed:
    this screen belongs to the first user."""
    name, word = "J\u00f6rg Test", base64.b64encode(os.urandom(15)).decode() + "aA1!"
    quoted = f"'{name}'"
    said = pathlib.Path(os.environ["PUBLIC"]) / "zack-said.txt"
    command = html.unescape(lines(site)[0][0])
    # Its own profile, and no rights of the first user. The line gets a file for what it says.
    inner = (f"$env:ZACK_NO_CONNECT = '1'; whoami /groups | findstr S-1-5-32-544; {command}; \"status $LASTEXITCODE\"; "
             "$at = \"$env:LOCALAPPDATA\\Programs\\Zack\\app\"; \"there $(Test-Path $at\\zack-app.exe) $(Test-Path $at\\zack.exe)\"; "
             f"& ([scriptblock]::Create((irm {site.origin}/install.ps1))) -Uninstall; \"left $(Test-Path $at)\"")
    # A program for another account starts with at most 1024 characters.
    steps = said.with_name("zack-steps.ps1")
    steps.write_text(f"& {{ {inner} }} *> '{said}'", encoding="utf-8-sig")
    script = (f"$word = ConvertTo-SecureString $env:WORD -AsPlainText -Force; New-LocalUser {quoted} -Password $word | Out-Null;"
              f"Add-LocalGroupMember -SID S-1-5-32-545 -Member {quoted};"
              f"$who = New-Object Management.Automation.PSCredential {quoted}, $word;"
              f"Start-Process powershell -Credential $who -LoadUserProfile -WorkingDirectory C:\\ -Wait -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','{steps}';"
              f"Remove-LocalUser {quoted}")
    print(sh("powershell", "-NoProfile", "-Command", script, env={**person(), "WORD": word}, timeout=240))
    data = said.read_bytes()
    text = data.decode("utf-16") if data[:2] == b"\xff\xfe" else data.decode("utf-8", "replace")
    said.unlink()
    steps.unlink()
    print(text)
    check("S-1-5-32-544" not in text, "this account is no administrator")
    check("there True True" in text, "the line installs Zack for an ordinary user with a space and an umlaut in the name")
    check("Zack is removed" in text and "left False" in text, "and takes it away again")


def from_a_new_terminal(*words):
    """With the search path that a terminal opened now would get."""
    def path(hive, key):
        with winreg.OpenKey(hive, key) as k:
            return os.path.expandvars(winreg.QueryValueEx(k, "Path")[0])
    machine = path(winreg.HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment")
    try:
        mine = path(winreg.HKEY_CURRENT_USER, "Environment")
    except FileNotFoundError:
        mine = ""
    return run("cmd", "/c", *words, env=person(PATH=f"{machine};{mine}"))


def marks(path):
    """Whether Windows thinks that this file came from the internet."""
    return pathlib.Path(f"{path}:Zone.Identifier").exists()


def prove(work, packages, server, cli, shots):
    for name, text in MINE.items():
        path = HOME / name
        path.parent.mkdir(exist_ok=True)
        path.write_text(text)
    before = everything()
    if DATA.exists() or ROOT.exists() or APP.exists():
        fail("Zack is on this computer already")
    address, key = base.publish(work, packages, cli)
    sh("certutil", "-addstore", "Root", work / "tls.pem")
    site = base.Website(work, server, address, key)
    try:
        half_a_script(site, before)
        refusals(site, work, before)

        text, asked = line(site, work, "powershell")
        check(asked and f"Connected to {site.origin}" in text, "the first run signs in")
        soon("the app runs", app)
        time.sleep(5)
        check(app(), "the app runs, opened by the install line")
        base.app_shows_the_workspace()
        picture(shots, "signed-in")
        check((ROOT / "server").read_text().strip() == site.origin, "it is written down which server Zack came from")
        check(not marks(APP / "zack-app.exe") and not marks(APP / "zack.exe"), "Windows has no reason to ask about these programs")
        done = from_a_new_terminal("where", "zack")
        check(done.stdout.splitlines()[:1] == [str(APP / "zack.exe")], f"a new terminal knows zack: {done.stdout.strip()}")
        done = from_a_new_terminal("zack", "doctor")
        print(done.stdout)
        check(done.returncode == 0, "zack doctor finds no fault")
        # In JSON a backslash is written twice.
        entry = json.loads((HOME / ".cursor/mcp.json").read_text())["mcpServers"]["zack"]
        check(pathlib.Path(entry["command"]) == APP / "zack.exe", f"agents start the command beside the app: {entry}")

        # An agent keeps the command open all the time, and Windows writes over no running program.
        def an_agent():
            mine = json.loads((HOME / ".cursor/mcp.json").read_text())["mcpServers"]["zack"]
            opened = subprocess.Popen([mine["command"], *mine["args"]], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, env=person())
            time.sleep(2)
            check(opened.poll() is None, "an agent has the command open")
            return opened

        agent = an_agent()

        once = base.installed(everything())
        _, asked = line(site, work, "pwsh")
        # The command that the agent started lies beside the app until it ends.
        now = {name: what for name, what in base.installed(everything()).items() if "zack-old-" not in name}
        changed = base.differ(once, now)
        check(not asked and not changed, f"the second run, in PowerShell 7, changes nothing and asks nothing{changed}")
        soon("the app runs again", app)
        check(agent.poll() is None, "the agent goes on with the command it started")

        # A list that nobody can read. Nothing may be gone, and the person hears of the other way.
        remove = f"& ([scriptblock]::Create((irm {site.origin}/install.ps1))) -Uninstall"
        receipt = ROOT / "receipt.json"
        kept = receipt.read_bytes()
        receipt.write_text("{}")
        line(site, work, "powershell", command=remove, good=False, says="Installed apps, and uninstall Zack there")
        check((APP / "zack-app.exe").exists() and (APP / "zack.exe").exists(), "the app and the command are there for a second try")
        receipt.write_bytes(kept)

        # What "Apps" in Settings starts.
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, ENTRY) as listed:
            apps = winreg.QueryValueEx(listed, "QuietUninstallString")[0]
        for way in ("the line", "Apps"):
            if way == "Apps":
                line(site, work, "powershell")
                agent = an_agent()
                subprocess.run(apps, env=person(), check=True)
                soon("Apps removes the app", lambda: not APP.exists(), 60)
            else:
                line(site, work, "powershell", command=remove, says="Zack is removed")
            check(agent.poll() is None, "the command that an agent has open is not ended")
            agent.stdin.close()
            agent.wait(30)
            soon("no program of Zack runs", lambda: not processes("zack") and not processes("zack-app"))
            left = soon_nothing(before)
            check(not left, f"after {way}, everything is as it was before{left}")
        line(site, work, "pwsh", command=remove, good=False, says="Zack is not installed for this user, so nothing was removed")
        without_a_server(site, work, before, shots)
        somebody_else(site, work)
    except BaseException:
        picture(shots, "at-the-end")
        print(f"\nThe server said last:\n{base.quiet(site.log.read_text())[-3000:]}")
        raise
    finally:
        site.process.terminate()
        run("certutil", "-delstore", "Root", "localhost")


def soon_nothing(before):
    """The copy that removes the program ends a moment after it."""
    for _ in range(20):
        left = base.differ(before, everything())
        if not left:
            break
        time.sleep(1)
    return left


if __name__ == "__main__":
    if os.environ.get("CI") != "true":
        raise SystemExit("This changes the real home of this user, so it only runs on a computer made for it (CI=true).")
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    pictures = pathlib.Path(sys.argv[4])
    pictures.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="prove-install-", ignore_cleanup_errors=True) as made:
        prove(pathlib.Path(made).resolve(), *(pathlib.Path(p).resolve() for p in sys.argv[1:4]), pictures.resolve())
    print("\nok")
