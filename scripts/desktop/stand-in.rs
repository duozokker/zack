// A small `zack.exe` for proving the Windows package: it says its version, or stays for a while like
// the helper in the background does. Only tests build it.
fn main() {
    let with: Vec<String> = std::env::args().skip(1).collect();
    if let [what, seconds] = &with[..]
        && what == "wait"
    {
        let seconds = seconds.parse().expect("a number of seconds");
        std::thread::sleep(std::time::Duration::from_secs(seconds));
    }
    println!("zack {} stand-in", env!("ZACK_VERSION"));
}
