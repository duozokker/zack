use clap::Parser;
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    #[cfg(windows)]
    {
        let help = || drop(<zack_cli::Cli as clap::CommandFactory>::command().print_help());
        match zack_cli::os::double_click(help) {
            Ok(false) => {}
            Ok(true) => return ExitCode::SUCCESS,
            Err(_) => return ExitCode::FAILURE,
        }
    }
    match zack_cli::run(zack_cli::Cli::parse()).await {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(error.exit_code())
        }
    }
}
