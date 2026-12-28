use std::{fs, path::Path, process::Command};

/// Writes a program that the test starts. The shell writes it: a file that this process had open
/// for writing could be inherited by a program that another test starts at that moment, and as long
/// as that one holds it, Linux refuses to run the file ("text file busy").
pub fn program(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let line = r#"printf '%s' "$2" >"$1" && chmod 755 "$1""#;
    let wrote = Command::new("sh")
        .args(["-c", line, "sh"])
        .arg(path)
        .arg(text)
        .status();
    assert!(wrote.unwrap().success());
}
