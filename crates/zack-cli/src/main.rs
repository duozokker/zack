use clap::Parser;
use std::process::ExitCode;

/// Windows gives the first thread 1 MiB, and signing in needs more. Elsewhere it has 8.
fn main() -> ExitCode {
    if !cfg!(windows) {
        return work();
    }
    let large = std::thread::Builder::new().stack_size(8 * 1024 * 1024);
    let done = large.spawn(work).map(|work| work.join());
    done.ok().and_then(Result::ok).unwrap_or(ExitCode::FAILURE)
}
fn work() -> ExitCode {
    zack_i18n::follow(zack_i18n::Choice::System);
    #[cfg(windows)]
    {
        let help = || drop(<zack_cli::Cli as clap::CommandFactory>::command().print_help());
        match zack_cli::os::double_click(help) {
            Ok(false) => {}
            Ok(true) => return ExitCode::SUCCESS,
            Err(_) => return ExitCode::FAILURE,
        }
    }
    let cli = zack_cli::Cli::parse();
    // Before any other thread, see `zack_hands::stdio`.
    if let zack_cli::Command::Hands(hands) = &cli.command {
        // It returns only outside a visit, and `run` says why.
        let _ = hands.serve();
    }
    let done = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map(|runtime| runtime.block_on(zack_cli::run(cli)));
    match done.unwrap_or_else(|source| {
        Err(zack_cli::error::Error::Io {
            what: "runtime".into(),
            source,
        })
    }) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(error.exit_code())
        }
    }
}
