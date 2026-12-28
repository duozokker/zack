// Stands in for zack.exe until it builds: remembers the server and does nothing else.
use std::{env, fs, path::PathBuf};
fn main() {
    let a: Vec<String> = env::args().skip(1).collect();
    let words: Vec<&str> = a.iter().map(String::as_str).collect();
    let root = PathBuf::from(env::var("APPDATA").unwrap()).join("zack");
    println!("stand-in: {}", words.join(" "));
    match words[..] {
        ["setup", "install", folder, "--origin", origin] => {
            assert!(PathBuf::from(folder).join("zack-app.exe").is_file(), "{folder}");
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("server"), format!("{origin}\n")).unwrap();
        }
        ["setup", "uninstall", ..] => { let _ = fs::remove_file(root.join("server")); let _ = fs::remove_dir(&root); }
        _ => {}
    }
}
