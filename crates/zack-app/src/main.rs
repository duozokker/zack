//! `zack-app [--mock] [--profile <file>] [--url <origin> --token <token>]`. Without flags it opens the
//! workspace `zack connect` saved on this device. `zack-app --unsent <file>` prints the edits an older
//! cache file still holds.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    if let Some(done) = zack_app::platform::listener() {
        return done;
    }
    zack_app::platform::boot();
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("{}", zack_app::platform::update::version());
        return std::process::ExitCode::SUCCESS;
    }
    let run = zack_app::app::Args::parse(std::env::args().skip(1)).and_then(zack_app::app::run);
    match run {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("zack-app: {e}");
            std::process::ExitCode::from(2)
        }
    }
}
