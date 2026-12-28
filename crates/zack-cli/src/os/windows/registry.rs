//! What starts when this user signs in.
use std::{io, os::windows::ffi::OsStrExt, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::ERROR_FILE_NOT_FOUND,
    System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
    },
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn wide(text: &str) -> Vec<u16> {
    let text = std::ffi::OsStr::new(text).encode_wide();
    text.chain([0]).collect()
}
fn done(error: u32) -> io::Result<()> {
    match error {
        0 => Ok(()),
        error => Err(io::Error::from_raw_os_error(error as i32)),
    }
}
/// The line of this name.
pub fn at_login(name: &str) -> Option<String> {
    let (key, name) = (wide(RUN), wide(name));
    let mut text = vec![0_u16; 32 * 1024];
    let mut size = size_of_val(&text[..]) as u32;
    // SAFETY: both names end with a zero, and the size is that of the place.
    let error = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            text.as_mut_ptr().cast(),
            &mut size,
        )
    };
    done(error).ok()?;
    let end = text.iter().position(|unit| *unit == 0)?;
    String::from_utf16(&text[..end]).ok()
}
pub fn set_at_login(name: &str, line: &str) -> io::Result<()> {
    let (key, name, line) = (wide(RUN), wide(name), wide(line));
    // SAFETY: all three end with a zero, and the size is that of the line with its zero.
    done(unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            line.as_ptr().cast(),
            size_of_val(&line[..]) as u32,
        )
    })
}
/// One that is gone already is no error.
pub fn remove_at_login(name: &str) -> io::Result<()> {
    let (key, name) = (wide(RUN), wide(name));
    // SAFETY: both names end with a zero.
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        error => done(error),
    }
}
