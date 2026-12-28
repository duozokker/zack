//! A console that does not show what is typed.
use crate::error::{Context, Error, Result};
use std::{
    fs::File,
    io::{self, Read},
    os::windows::io::AsRawHandle,
    ptr::null,
};
use windows_sys::Win32::System::Console::{
    ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, GetConsoleMode, ReadConsoleW, SetConsoleMode,
};
use zeroize::Zeroizing;

/// Shows it again when it is dropped.
pub struct Terminal {
    input: File,
    saved: u32,
}
impl Terminal {
    /// Character mode, because line mode cuts pasted input.
    pub fn hide() -> Result<Self> {
        let refused = || Error::invalid("Cannot hide terminal input. Pipe the value in instead.");
        let input = File::options().read(true).write(true).open("CONIN$");
        let input = input.at("terminal")?;
        let mut saved = 0;
        // SAFETY: the handle is open, and `saved` is where the answer goes.
        if unsafe { GetConsoleMode(input.as_raw_handle(), &mut saved) } == 0 {
            return Err(refused());
        }
        let hidden = saved & !(ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT);
        // SAFETY: the handle is open.
        if unsafe { SetConsoleMode(input.as_raw_handle(), hidden) } == 0 {
            return Err(refused());
        }
        Ok(Self { input, saved })
    }
    /// What is typed as UTF-8, without waiting for the end of a line.
    pub fn typed(&self) -> Result<impl Read + Send + use<>> {
        let input = self.input.try_clone().at("terminal")?;
        Ok(Typed {
            input,
            half: None,
            ready: Zeroizing::new([0; 4]),
            left: 0..0,
        })
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        // SAFETY: the handle is open.
        unsafe { SetConsoleMode(self.input.as_raw_handle(), self.saved) };
        eprintln!();
    }
}
struct Typed {
    input: File,
    /// The first half of a character that this system hands over in two.
    half: Option<u16>,
    ready: Zeroizing<[u8; 4]>,
    left: std::ops::Range<usize>,
}
impl Read for Typed {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        while self.left.is_empty() {
            let (mut unit, mut count) = (Zeroizing::new([0_u16; 1]), 0);
            // SAFETY: the handle is open, and there is room for the one character it asks for.
            let done = unsafe {
                ReadConsoleW(
                    self.input.as_raw_handle(),
                    unit.as_mut_ptr().cast(),
                    1,
                    &mut count,
                    null(),
                )
            };
            if done == 0 {
                return Err(io::Error::last_os_error());
            }
            if count == 0 {
                return Ok(0);
            }
            let units = self.half.take().into_iter().chain([unit[0]]);
            for typed in char::decode_utf16(units) {
                match typed {
                    Ok(c) => self.left = 0..c.encode_utf8(&mut *self.ready).len(),
                    Err(e) => self.half = Some(e.unpaired_surrogate()),
                }
            }
        }
        let n = to.len().min(self.left.len());
        let from = self.left.start;
        to[..n].copy_from_slice(&self.ready[from..from + n]);
        self.left.start += n;
        Ok(n)
    }
}
