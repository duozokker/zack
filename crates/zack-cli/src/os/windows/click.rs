//! A double click on `zack.exe`, which lies beside the app that the person meant.
use super::Terminal;
use crate::error::{Context, Result};
use std::{
    io::{IsTerminal, Read, stderr, stdin, stdout},
    path::Path,
    process::{Command, Stdio},
};
use windows_sys::Win32::{
    System::Console::{GetConsoleProcessList, GetConsoleWindow},
    UI::WindowsAndMessaging::{SW_HIDE, SW_SHOW, ShowWindow},
};

/// A console that was made for this process alone goes with it, so nobody could read an answer
/// there. An agent that gives a console of its own does not look at one: it has pipes.
fn alone(arguments: usize, in_console: u32, terminal: bool) -> bool {
    arguments == 0 && in_console == 1 && terminal
}
fn show(how: i32) {
    // SAFETY: this only takes numbers. Without a window it does nothing.
    unsafe { ShowWindow(GetConsoleWindow(), how) };
}
fn open(app: &Path) -> bool {
    let mut command = Command::new(app);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    app.is_file() && command.spawn().is_ok()
}
/// Opens the app after a double click. Where there is none, `help` can be read until somebody
/// presses a key. `false`: this is no double click, and nothing has happened.
pub fn double_click(help: impl FnOnce()) -> Result<bool> {
    let mut ids = [0_u32; 2];
    // SAFETY: there is room for as many numbers as it says.
    let in_console = unsafe { GetConsoleProcessList(ids.as_mut_ptr(), 2) };
    let terminal = stdin().is_terminal() && stdout().is_terminal() && stderr().is_terminal();
    if !alone(std::env::args_os().skip(1).count(), in_console, terminal) {
        return Ok(false);
    }
    show(SW_HIDE);
    let exe = std::env::current_exe().at("zack binary")?;
    if open(&exe.with_file_name("zack-app.exe")) {
        return Ok(true);
    }
    show(SW_SHOW);
    help();
    eprint!("\nzack is for a terminal. Press a key to close this window.");
    let terminal = Terminal::hide()?;
    terminal.typed()?.read_exact(&mut [0]).at("terminal")?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::alone;
    #[test]
    fn only_a_console_of_its_own_without_arguments_is_a_double_click() {
        assert!(alone(0, 1, true));
        // In a terminal the shell is there too. 0 says that there is no console at all.
        for (arguments, in_console, terminal) in
            [(1, 1, true), (0, 2, true), (0, 0, true), (0, 1, false)]
        {
            assert!(!alone(arguments, in_console, terminal));
        }
    }
}
