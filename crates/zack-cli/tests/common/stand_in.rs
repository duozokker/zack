//! The programs that the tests start on Windows, where nobody can count on a shell. `windows.rs`
//! builds this file once. Beside a copy with a part of its own is a file `<name>.part`.
use std::{
    env,
    ffi::c_void,
    fs,
    io::{self, Read, Write},
    path::Path,
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Command, exit},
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
    fn GetConsoleMode(console: *mut c_void, mode: *mut u32) -> i32;
    fn WriteConsoleInputW(console: *mut c_void, keys: *const Key, len: u32, done: *mut u32) -> i32;
    // The place is a pair of 16 bits each.
    fn ReadConsoleOutputCharacterW(
        console: *mut c_void,
        text: *mut u16,
        len: u32,
        from: u32,
        done: *mut u32,
    ) -> i32;
}
/// One key in the queue of a console, as `INPUT_RECORD` has it.
#[repr(C)]
struct Key {
    kind: u32,
    down: i32,
    times: u16,
    key: u16,
    scan: u16,
    unit: u16,
    held: u32,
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
            "app" => {
                let exe = env::current_exe().unwrap();
                fs::write(exe.with_extension("started"), "").unwrap();
                wait(5000);
            }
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
        "type" => type_to(&args[1], &args[2..]),
        "alone" => without_a_console(&args[1..]),
        "loud" => {
            let mut child = Command::new(env::current_exe().unwrap());
            let mut child = child.arg("run").spawn().unwrap();
            wait(1500);
            child.kill().unwrap();
        }
        "run" => wait(300_000),
        "end" => {}
        other => panic!("{other}"),
    }
}
/// Runs a program that has no console and gives none to what it starts. So every program for the
/// console that nobody told to be quiet opens a window.
fn without_a_console(program: &[String]) {
    const DETACHED_PROCESS: u32 = 8;
    let mut command = Command::new(&program[0]);
    command.args(&program[1..]).creation_flags(DETACHED_PROCESS);
    exit(command.status().unwrap().code().unwrap());
}
/// Runs a program in this console, types this once nothing is shown any more, and says what the
/// console shows at the end.
fn type_to(text: &str, program: &[String]) {
    let open = |name| fs::File::options().read(true).write(true).open(name);
    let (input, output) = (open("CONIN$").unwrap(), open("CONOUT$").unwrap());
    let mode = || {
        let mut mode = 0;
        // SAFETY: the handle is open, and `mode` is where the answer goes.
        assert!(unsafe { GetConsoleMode(input.as_raw_handle(), &mut mode) } != 0);
        mode
    };
    let before = mode();
    let mut child = Command::new(&program[0])
        .args(&program[1..])
        .stdin(open("CONIN$").unwrap())
        .stdout(open("CONOUT$").unwrap())
        .stderr(open("CONOUT$").unwrap())
        .spawn()
        .unwrap();
    // 4 is the echo.
    while mode() & 4 != 0 {
        assert!(child.try_wait().unwrap().is_none(), "it did not ask");
        wait(20);
    }
    let keys: Vec<Key> = text
        .encode_utf16()
        .flat_map(|unit| {
            [1, 0].map(|down| Key {
                kind: 1,
                down,
                times: 1,
                key: 0,
                scan: 0,
                unit,
                held: 0,
            })
        })
        .collect();
    let mut done = 0;
    let len = keys.len() as u32;
    // SAFETY: the handle is open, and there are as many keys as it says.
    let typed = unsafe { WriteConsoleInputW(input.as_raw_handle(), keys.as_ptr(), len, &mut done) };
    assert!(typed != 0 && done == len);
    let status = child.wait().unwrap();
    let mut shown = vec![0_u16; 2000];
    let (to, len) = (shown.as_mut_ptr(), shown.len() as u32);
    // SAFETY: the handle is open, and there is room for as much as it asks for.
    let read =
        unsafe { ReadConsoleOutputCharacterW(output.as_raw_handle(), to, len, 0, &mut done) };
    assert!(read != 0);
    let shown = String::from_utf16_lossy(&shown[..done as usize]);
    let words: Vec<&str> = shown.split_whitespace().collect();
    say(&format!("{status}, {}, {}\n", mode() == before, words.join(" ")));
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
