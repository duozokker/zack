//! Runs the real install.sh against a signed release in a folder: what it checks, and what it
//! starts then. The programs of the release only write down how they were called. What the real
//! command puts in its place and takes away is in `zack-cli/tests/way_out/home.rs`.
#![cfg(unix)]
#[path = "../../zack-cli/tests/common/script.rs"]
mod script;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

struct Lab {
    dir: PathBuf,
    script: PathBuf,
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
fn program(path: &Path, text: &str) {
    script::program(path, &format!("#!/bin/sh\n{text}\n"));
}
fn sh(dir: &Path, line: &str) -> String {
    let out = Command::new("sh")
        .arg("-ec")
        .arg(line)
        .current_dir(dir)
        .output();
    let out = out.unwrap();
    assert!(
        out.status.success(),
        "{line}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
impl Lab {
    fn new(system: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("zack-install-{}", uuid::Uuid::new_v4()));
        for d in ["home", "bin", "release", "apps"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        let log = dir.join("log");
        let note = |name: &str| format!("echo \"{name} $*\" >>'{}'", log.display());
        // As much of `zack setup install` as the script needs afterwards.
        let zack = note("zack")
            + r#"
if [ "$1 $2" = "setup install" ]; then
  mkdir -p "$5"
  case $3 in *.app) cp -R "$3" "$7"; ln -sf "$7/Zack.app/Contents/Resources/bin/zack" "$5/zack";; esac
  [ -h "$5/zack" ] || cp "$0" "$5/zack"
fi"#;
        let app = note("zack-app");
        let release = dir.join("release");
        program(&release.join("zack-x86_64-unknown-linux-gnu"), &zack);
        program(&release.join("zack-aarch64-unknown-linux-gnu"), &zack);
        program(&release.join("Zack/bin/zack"), &zack);
        program(&release.join("Zack/bin/zack-app"), &app);
        let bundle = release.join("mac/Zack.app/Contents");
        program(&bundle.join("MacOS/zack-app"), &app);
        program(&bundle.join("Resources/bin/zack"), &zack);
        sh(
            &release,
            "tar -czf Zack-linux-x64.tar.gz Zack; tar -cf Zack-macos.zip -C mac Zack.app",
        );
        sh(
            &release,
            "openssl genpkey -algorithm ed25519 -out ../key.pem 2>/dev/null",
        );
        let lab = Self {
            script: dir.join("install.sh"),
            dir,
        };
        lab.sign();

        let bin = lab.dir.join("bin");
        program(
            &bin.join("curl"),
            &format!(
                "while [ $# -gt 0 ]; do case $1 in -o) out=$2; shift;; https://*) url=$1;; esac; shift; done\ncp '{}'/\"${{url##*/}}\" \"$out\"",
                release.display()
            ),
        );
        program(
            &bin.join("uname"),
            &format!("case $1 in -s) echo {system};; *) echo x86_64;; esac"),
        );
        program(
            &bin.join("ditto"),
            "mkdir -p \"$4\"; tar -xf \"$3\" -C \"$4\"",
        );
        program(&bin.join("open"), &note("open"));
        program(&bin.join("nohup"), &note("nohup"));
        program(&bin.join("sysctl"), "exit 1");
        program(&bin.join("pgrep"), "exit 1");
        let pem = sh(&lab.dir, "openssl pkey -in key.pem -pubout");
        let ssh = sh(
            &lab.dir,
            r"{ printf '\0\0\0\013ssh-ed25519\0\0\0\040'; openssl pkey -in key.pem -pubout -outform DER | tail -c 32; } | base64 -w0",
        );
        let text = include_str!("../src/install.sh")
            .replace("@BASE@", "https://release.example")
            .replace("@KEY@", pem.trim_end())
            .replace("@SSH_KEY@", &format!("ssh-ed25519 {ssh}"))
            .replace("@FROM@", "https://zack.example")
            .replace("@ORIGIN@", "https://zack.example");
        fs::write(&lab.script, text).unwrap();
        lab
    }
    fn sign(&self) {
        let script = format!("{ROOT}/scripts/sshsig.sh");
        sh(
            &self.dir.join("release"),
            &format!(
                "sha256sum zack-* Zack-* >SHA256SUMS
                 openssl pkeyutl -sign -inkey ../key.pem -rawin -in SHA256SUMS -out SHA256SUMS.sig
                 '{script}' ../key.pem SHA256SUMS"
            ),
        );
    }
    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let path = format!("{}:/usr/bin:/bin", self.dir.join("bin").display());
        Command::new("sh")
            .arg(&self.script)
            .args(args)
            .current_dir(&self.dir)
            .env_clear()
            .env("HOME", self.dir.join("home"))
            .env("PATH", path)
            .env("ZACK_APPS_DIR", self.dir.join("apps"))
            .envs(env.iter().copied())
            .output()
            .unwrap()
    }
    fn run_from_a_pipe(&self) {
        let path = format!("{}:/usr/bin:/bin", self.dir.join("bin").display());
        let out = Command::new("sh")
            .stdin(fs::File::open(&self.script).unwrap())
            .current_dir(&self.dir)
            .env_clear()
            .env("HOME", self.dir.join("home"))
            .env("PATH", path)
            .output();
        out.unwrap();
    }
    fn ok(&self, args: &[&str], env: &[(&str, &str)]) -> String {
        let out = self.run(args, env);
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            out.status.success(),
            "{text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        text
    }
    fn log(&self) -> Vec<String> {
        let log = self.dir.join("log");
        // The app starts in the background.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let text = fs::read_to_string(&log).unwrap_or_default();
        let _ = fs::remove_file(log);
        text.lines().map(str::to_owned).collect()
    }
    /// Every file and link below the home and the apps folder.
    fn left(&self) -> String {
        sh(&self.dir, "find home apps ! -type d | sort")
    }
}
const SCREEN: [(&str, &str); 1] = [("DISPLAY", ":0")];
const CONNECT: &str = "zack connect --url https://zack.example";

/// The new command puts everything in its place, so it gets every place the script knows.
fn setup(lab: &Lab, from: &str, shell: &str) -> String {
    let home = lab.dir.join("home");
    let home = home.display();
    let apps = lab.dir.join("apps");
    format!(
        "zack setup install {from} --bin {home}/.local/bin --apps {} --shell {home}/{shell} --origin https://zack.example",
        apps.display()
    )
}
/// Without the temporary folder, whose name is new every time.
fn calls(lab: &Lab) -> Vec<String> {
    let log = lab.log();
    let short = |line: &String| match line.split_once("install /") {
        Some((start, rest)) => {
            let (from, rest) = rest.split_once(' ').unwrap();
            let from = from.split('/').skip_while(|p| !p.starts_with("tmp."));
            let from: Vec<&str> = from.skip(1).collect();
            format!("{start}install {} {rest}", from.join("/"))
        }
        None => line.clone(),
    };
    log.iter().map(short).collect()
}
#[test]
fn the_new_command_installs_and_connects_and_the_app_opens() {
    let lab = Lab::new("Linux");
    lab.ok(&[], &SCREEN);
    let app = format!("nohup {}/home/.local/bin/zack-app", lab.dir.display());
    let install = setup(&lab, "Zack", ".profile");
    assert_eq!(calls(&lab), ["zack --version", &install, CONNECT, &app]);

    // A server without a screen gets only the command.
    let ssh = [("DISPLAY", ":0"), ("SSH_CONNECTION", "1 2 3 4")];
    lab.ok(&[], &ssh);
    let install = setup(&lab, "zack-x86_64-unknown-linux-gnu", ".profile");
    assert_eq!(calls(&lab), ["zack --version", &install, CONNECT]);

    // A stock Mac: its openssl cannot check Ed25519, ssh-keygen can.
    let lab = Lab::new("Darwin");
    program(&lab.dir.join("bin/openssl"), "exit 1");
    lab.ok(&[], &[]);
    let install = setup(&lab, "new/Zack.app", ".zprofile");
    let open = format!("open -a {}/apps/Zack.app", lab.dir.display());
    assert_eq!(calls(&lab), ["zack --version", &install, CONNECT, &open]);
}
/// The scripts beside the files of a release know no server, so the app asks for one.
#[test]
fn without_a_server_the_app_opens_and_nobody_signs_in() {
    let lab = Lab::new("Linux");
    let fill = format!("'{ROOT}/scripts/desktop/release-scripts.py'");
    sh(
        &lab.dir,
        &format!(
            "openssl pkey -in key.pem -pubout >key.pub
             python3 {fill} https://release.example https://newest.example key.pub ."
        ),
    );
    let install = |from| {
        let all = setup(&lab, from, ".profile");
        all.replace(" --origin https://zack.example", "")
    };
    lab.ok(&[], &SCREEN);
    let app = format!("nohup {}/home/.local/bin/zack-app", lab.dir.display());
    assert_eq!(calls(&lab), ["zack --version", &install("Zack"), &app]);

    let said = lab.ok(&[], &[("SSH_CONNECTION", "1 2 3 4")]);
    assert!(said.contains("zack connect --url"), "{said}");
    let command = install("zack-x86_64-unknown-linux-gnu");
    assert_eq!(calls(&lab), ["zack --version", &command]);

    for name in ["install.sh", "install.ps1"] {
        let text = fs::read_to_string(lab.dir.join(name)).unwrap();
        assert!(text.contains(&format!("https://newest.example/{name} |")));
        let marks = ["@BASE@", "@FROM@", "@KEY@", "@SSH_KEY@", "@ORIGIN@"];
        assert!(!marks.iter().any(|mark| text.contains(mark)), "{name}");
    }
}
/// `curl | sh` and `irm | iex` hand on what came until the connection broke.
#[test]
fn half_a_script_does_nothing() {
    let lab = Lab::new("Linux");
    let text = fs::read_to_string(&lab.script).unwrap();
    let whole = text.trim_end();
    let lines = whole.match_indices('\n').map(|(at, _)| at + 1);
    for cut in lines.chain(whole.len() - 40..whole.len()) {
        fs::write(&lab.script, &whole[..cut]).unwrap();
        lab.run_from_a_pipe();
        assert!(!lab.dir.join("log").exists(), "ran after {cut} bytes");
    }
    assert_eq!(lab.left(), "");
    fs::write(&lab.script, whole).unwrap();
    lab.run_from_a_pipe();
    assert!(lab.dir.join("log").exists());

    // Anywhere but on Windows, the whole script only says that it is for Windows.
    let all = r#"$text = [IO.File]::ReadAllText($env:SCRIPT).TrimEnd()
$ends = @(0..($text.Length - 1) | Where-Object { $text[$_] -eq "`n" }) + (($text.Length - 60)..$text.Length)
foreach ($end in $ends) {
  $global:LASTEXITCODE = 0
  try { Invoke-Expression $text.Substring(0, $end) 2>$null } catch [Management.Automation.ParseException] { } catch { "$end $_" }
  if ($LASTEXITCODE) { "ran $($text.Length - $end)" }
}"#;
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/src/install.ps1");
    let done = Command::new("pwsh")
        .args(["-NoProfile", "-NoExit", "-Command", all])
        .stdin(std::process::Stdio::null())
        .env("SCRIPT", script)
        .output();
    match done {
        Ok(done) => {
            let said = String::from_utf8_lossy(&done.stdout);
            // Behind it stands the prompt of `-NoExit`.
            assert_eq!(said.split("\nPS ").next(), Some("ran 0"), "{said}");
        }
        // The machines at GitHub have it.
        Err(e) => assert!(std::env::var_os("CI").is_none(), "pwsh: {e}"),
    }
}
#[test]
fn linux_on_arm_gets_the_command_also_with_a_screen() {
    let lab = Lab::new("Linux");
    program(
        &lab.dir.join("bin/uname"),
        "case $1 in -s) echo Linux;; *) echo aarch64;; esac",
    );
    lab.ok(&[], &SCREEN);
    let install = setup(&lab, "zack-aarch64-unknown-linux-gnu", ".profile");
    assert_eq!(calls(&lab), ["zack --version", &install, CONNECT]);
}
#[test]
fn nothing_is_installed_without_a_valid_signature_and_checksum() {
    for (system, no_openssl) in [("Linux", false), ("Linux", true), ("Darwin", true)] {
        for (damage, why) in [
            ("echo x >>SHA256SUMS", "signature"),
            (
                "echo x >>Zack-linux-x64.tar.gz; echo x >>Zack-macos.zip",
                "damaged",
            ),
            ("rm SHA256SUMS.sig", "could not be downloaded"),
        ] {
            let lab = Lab::new(system);
            if no_openssl {
                program(&lab.dir.join("bin/openssl"), "exit 1");
            }
            sh(&lab.dir.join("release"), damage);
            let out = lab.run(&[], &SCREEN);
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(
                !out.status.success() && err.contains(why),
                "{system} {damage}: {err}"
            );
            assert_eq!(lab.left(), "");
            assert!(lab.log().is_empty());
        }
    }
}
/// Without its list nobody can tell what is from Zack. The script starts no unknown program.
#[test]
fn uninstall_without_the_list_names_what_is_there_and_touches_nothing() {
    for (system, shell) in [("Linux", ".profile"), ("Darwin", ".zprofile")] {
        let lab = Lab::new(system);
        assert_eq!(lab.ok(&["--uninstall"], &[]), "Zack is removed\n");
        let home = lab.dir.join("home");
        program(
            &home.join(".local/bin/zack"),
            "echo started >>\"$HOME/started\"",
        );
        fs::create_dir_all(lab.dir.join("apps/Zack.app/Contents")).unwrap();
        fs::create_dir_all(home.join(".config/zack")).unwrap();
        fs::write(home.join(".config/zack/default-profile"), "x").unwrap();
        let line = "export PATH=\"/x:$PATH\" # added by the Zack installer\n";
        fs::write(home.join(shell), line).unwrap();
        for list in [false, true] {
            if list {
                // This command is not on it.
                fs::write(home.join(".config/zack/receipt.json"), "{}").unwrap();
            }
            let before = lab.left();
            let out = lab.run(&["--uninstall"], &[]);
            let said = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
            assert!(!out.status.success(), "{said}");
            let places = [".local/bin/zack\n", "Zack.app\n", ".config/zack\n", shell];
            let named = places.iter().all(|place| said.contains(place));
            assert!(named, "{said}");
            assert_eq!(said.contains("is not the command on the list"), list);
            assert_eq!(lab.left(), before);
        }
    }
}
#[test]
fn a_folder_where_no_program_may_run_is_named() {
    let lab = Lab::new("Linux");
    fs::write(
        lab.dir.join("release/zack-x86_64-unknown-linux-gnu"),
        "#!/nowhere\n",
    )
    .unwrap();
    lab.sign();
    let out = lab.run(&[], &[]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && said.contains("Set TMPDIR"),
        "{said}"
    );
    assert_eq!(lab.left(), "");
}
