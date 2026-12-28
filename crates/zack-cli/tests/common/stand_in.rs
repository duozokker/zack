//! The programs that the tests start on Windows, where nobody can count on a shell. `windows.rs`
//! builds this file once. Beside a copy with a part of its own is a file `<name>.part`.
use std::{
    env, fs,
    io::{self, Read, Write},
    path::Path,
    process::exit,
    sync::atomic::{AtomicBool, Ordering},
    thread::sleep,
    time::Duration,
};

static ASKED: AtomicBool = AtomicBool::new(false);
extern "system" fn asked(_: u32) -> i32 {
    ASKED.store(true, Ordering::Relaxed);
    1
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetConsoleCtrlHandler(handler: extern "system" fn(u32) -> i32, add: i32) -> i32;
}

fn wait(ms: u64) {
    sleep(Duration::from_millis(ms));
}
fn append(path: &str, text: &str) {
    let file = fs::OpenOptions::new().create(true).append(true).open(path);
    file.unwrap().write_all(text.as_bytes()).unwrap();
}
fn of_zack() -> usize {
    env::vars_os()
        .filter(|(name, _)| name.to_string_lossy().starts_with("ZACK_"))
        .count()
}
fn say(text: &str) {
    print!("{text}");
    io::stdout().flush().unwrap();
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let part = env::current_exe().unwrap().with_extension("part");
    if let Ok(part) = fs::read_to_string(part) {
        let part: Vec<&str> = part.lines().collect();
        match part[0] {
            "hook" => hook(part[1], part.get(2).unwrap_or(&"")),
            "claude" => claude(part[1], part[2], &args),
            other => panic!("{other}"),
        }
        return;
    }
    match args[0].as_str() {
        "careless" => {
            let key = env::var("API_KEY").unwrap();
            say(&format!("len={} s3cr3t-can", key.len()));
            wait(100);
            say("ary-value.");
            eprint!("{key}\n");
            say(&format!("{}\n{}\n", of_zack(), args[1]));
            exit(7);
        }
        "pw" => say(&format!("{}\n", env::var("PW").unwrap())),
        "bye" => {
            // SAFETY: the function has the form that the system calls.
            assert!(unsafe { SetConsoleCtrlHandler(asked, 1) } != 0);
            fs::write(&args[1], "").unwrap();
            while !ASKED.load(Ordering::Relaxed) {
                wait(20);
            }
            say("bye\n");
            exit(3);
        }
        "deaf" => exit(args[1].parse().unwrap()),
        "copy" => {
            let mut text = vec![];
            io::stdin().read_to_end(&mut text).unwrap();
            fs::write(&args[1], text).unwrap();
        }
        "run" => wait(300_000),
        "end" => {}
        other => panic!("{other}"),
    }
}
fn hook(log: &str, gate: &str) {
    if !gate.is_empty() && !Path::new(gate).exists() {
        exit(1);
    }
    let mut text = String::new();
    io::stdin().read_to_string(&mut text).unwrap();
    append(log, &text);
    if !gate.is_empty() {
        let env = Path::new(log).with_extension("env");
        append(env.to_str().unwrap(), &format!("{}\n", of_zack()));
    }
}
fn claude(home: &str, record: &str, args: &[String]) {
    let text = args.last().unwrap().replace('"', "\\\"");
    let session = &args[2];
    append(&format!("{home}/starts"), &format!("{}\n", args.join(" ")));
    let own = env::var("CLAUDE_CONFIG_DIR").unwrap();
    let pid = std::process::id();
    let me = format!("{own}/sessions/{pid}.json");
    let open = format!("{{\"pid\":{pid},\"sessionId\":\"{session}\",\"cwd\":\"/\"}}\n");
    fs::write(&me, open).unwrap();
    let all: String = env::vars_os()
        .map(|(name, value)| format!("{}={}\n", name.display(), value.display()))
        .collect();
    append(&format!("{home}/env"), &all);
    wait(200);
    while Path::new(&format!("{home}/slow")).exists() {
        wait(100);
    }
    let line = record.replace("%s", &text) + "\n";
    append(&format!("{own}/projects/p/{session}.jsonl"), &line);
    while Path::new(&format!("{home}/busy")).exists() {
        wait(100);
    }
    let _ = fs::remove_file(me);
}
