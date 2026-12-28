// A small `zack.exe` for proving the Windows package: it says its version, stays for a while like the
// helper in the background, or answers every line like the server of an open agent. Only tests build it.
use std::io::{BufRead as _, Write as _};

fn main() {
    let with: Vec<String> = std::env::args().skip(1).collect();
    match with.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["wait", seconds] => {
            let seconds = seconds.parse().expect("a number of seconds");
            std::thread::sleep(std::time::Duration::from_secs(seconds));
        }
        ["mcp"] => {
            for line in std::io::stdin().lock().lines() {
                println!("{}", line.expect("a line"));
                std::io::stdout().flush().expect("a reader");
            }
            return;
        }
        _ => {}
    }
    println!("zack {} stand-in", env!("ZACK_VERSION"));
}
