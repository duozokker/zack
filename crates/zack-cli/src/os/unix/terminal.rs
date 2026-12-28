//! A terminal that does not show what is typed.
use crate::error::{Context, Error, Result};
use std::io::Read;

/// Shows it again when it is dropped.
pub struct Terminal {
    tty: std::fs::File,
    saved: String,
}
impl Terminal {
    fn stty(tty: &std::fs::File, args: &[&str]) -> Result<String> {
        let output = std::process::Command::new("stty")
            .args(args)
            .stdin(tty.try_clone().at("terminal")?)
            .output()
            .at("stty")?;
        if !output.status.success() {
            return Err(Error::invalid(
                "Cannot hide terminal input. Pipe the value in instead.",
            ));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().into())
    }
    /// Character mode, because line mode cuts pasted input at 4,095 bytes.
    pub fn hide() -> Result<Self> {
        let tty = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .at("terminal")?;
        let saved = Self::stty(&tty, &["-g"])?;
        let hidden = Self { tty, saved };
        Self::stty(&hidden.tty, &["-echo", "-icanon", "min", "1", "time", "0"])?;
        Ok(hidden)
    }
    /// The bytes that are typed, without waiting for the end of a line.
    pub fn typed(&self) -> Result<impl Read + Send + use<>> {
        self.tty.try_clone().at("terminal")
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = Self::stty(&self.tty, &[&self.saved]);
        eprintln!();
    }
}
