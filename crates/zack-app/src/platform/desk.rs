//! What Zack writes outside its folder on Windows: the handler of `zack:` links, its folder on the
//! search path for programs, its shortcuts. The same rule as for files in [`super::owned`]: what
//! somebody else has stays as it is, what Zack made is on the receipt first, and it goes again only
//! if it is still what Zack made.
//!
//! The keys that carry Zack's own id (Apps & features, the name on notifications) are Rune's work. It
//! removes them only if they lead into the folder.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// The part of the receipt about this.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Desk {
    /// What a `zack:` link starts, exactly as Zack wrote it.
    #[serde(default)]
    pub links: Option<String>,
    /// The folder Zack put on the search path.
    #[serde(default)]
    pub path: Option<String>,
    /// Shortcuts Zack made.
    #[serde(default)]
    pub shortcuts: BTreeSet<PathBuf>,
}
impl Desk {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A search path with this folder at its end. None if it is on it already, or cannot be.
#[cfg_attr(not(windows), allow(dead_code))]
fn with(path: &str, dir: &str) -> Option<String> {
    let plain = |p: &str| {
        p.trim()
            .trim_matches('"')
            .trim_end_matches('\\')
            .to_lowercase()
    };
    // These mean something else in there.
    if dir.contains([';', '%', '"']) || path.split(';').any(|p| plain(p) == plain(dir)) {
        return None;
    }
    let mut all: Vec<&str> = path.split(';').collect();
    // Before an empty end, so that taking it away gives back what was there to the letter.
    let end = all.len() - usize::from(all.last() == Some(&""));
    all.insert(end, dir);
    if path.is_empty() {
        all.pop();
    }
    Some(all.join(";"))
}
/// And without it. None if it is not there as Zack wrote it.
#[cfg_attr(not(windows), allow(dead_code))]
fn without(path: &str, dir: &str) -> Option<String> {
    let mut all: Vec<&str> = path.split(';').collect();
    let at = all.iter().rposition(|p| *p == dir)?;
    all.remove(at);
    Some(all.join(";"))
}

#[cfg(windows)]
pub use os::*;

#[cfg(windows)]
mod os {
    use super::super::{NAME, SCHEME, owned::Record};
    use super::*;
    use rune_core::win_reg::{CLASSES_ROOT, CURRENT_USER, RegKey, RegValue};
    use rune_update::win_install::{command_points_inside, folders, same_path, shortcut};
    use std::io;
    use std::path::Path;

    const COMMAND: &str = r"shell\open\command";
    const ICON: &str = "DefaultIcon";
    /// A text that may name variables, which is what a search path usually is.
    const REG_EXPAND_SZ: u32 = 2;
    const CHOICE: &str =
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\zack\UserChoice";

    /// Where in the registry of this person. Tests have a corner of their own.
    pub struct Hive {
        links: String,
        path: String,
        real: bool,
    }
    impl Default for Hive {
        fn default() -> Self {
            Self {
                links: format!(r"Software\Classes\{SCHEME}"),
                path: "Environment".into(),
                real: true,
            }
        }
    }

    fn text(key: &RegKey, name: &str) -> Option<String> {
        key.get_string(name).ok()
    }
    fn failed(e: rune_core::com::HResult) -> io::Error {
        io::Error::other(e.to_string())
    }
    fn empty(key: &RegKey) -> bool {
        key.is_empty().unwrap_or(false)
    }

    /// The command that answers `zack:` links on this computer, whoever wrote it, also for everybody.
    fn answers() -> Option<String> {
        let key = CLASSES_ROOT.open(SCHEME).ok()?;
        key.get_value("URL Protocol").ok()?;
        text(&key.open(COMMAND).ok()?, "")
    }
    /// Whether a `zack:` link leads into this folder.
    pub fn leads_to(root: &Path) -> bool {
        answers().is_some_and(|command| command_points_inside(&command, root))
    }

    impl Hive {
        fn command(&self) -> Option<String> {
            text(
                &CURRENT_USER.open(&self.links).ok()?.open(COMMAND).ok()?,
                "",
            )
        }
        /// Nobody answers those links, not even with half a key.
        fn free(&self) -> bool {
            let none = |key: rune_core::win_reg::RegResult<RegKey>| key.map_or(true, |k| empty(&k));
            none(CURRENT_USER.open(&self.links))
                && (!self.real
                    || none(CLASSES_ROOT.open(SCHEME)) && CURRENT_USER.open(CHOICE).is_err())
        }
        /// Everything about the handler: the key below it, the value, what is in it.
        fn words(command: &str) -> [(&'static str, &'static str, String); 4] {
            let exe = command.trim_end_matches(r#" "%1""#);
            [
                ("", "", format!("URL:{NAME}")),
                (ICON, "", format!("{exe},0")),
                (COMMAND, "", command.into()),
                // Last, because with it the key counts.
                ("", "URL Protocol", String::new()),
            ]
        }
        fn write_links(&self, command: &str) -> io::Result<()> {
            for (below, value, is) in Self::words(command) {
                let key = match below {
                    "" => self.links.clone(),
                    _ => format!(r"{}\{below}", self.links),
                };
                let key = CURRENT_USER.create(&key).map_err(failed)?;
                key.set_string(value, &is).map_err(failed)?;
            }
            Ok(())
        }
        /// Takes the handler away, value by value, unless somebody has it now.
        fn drop_links(&self, command: &str) {
            if self.command().is_some_and(|now| now != command) {
                return;
            }
            let Ok(top) = CURRENT_USER.open_rw(&self.links) else {
                return;
            };
            for (below, value, is) in Self::words(command) {
                let key = match below {
                    "" => CURRENT_USER.open_rw(&self.links),
                    _ => top.open_rw(below),
                };
                if let Ok(key) = key
                    && text(&key, value) == Some(is)
                {
                    let _ = key.remove_value(value);
                }
            }
            // The deeper ones first. One with something in it stays.
            for below in [COMMAND, r"shell\open", "shell", ICON] {
                if top.open(below).is_ok_and(|key| empty(&key)) {
                    let _ = top.remove_key(below);
                }
            }
            let gone = empty(&top);
            drop(top);
            if gone {
                let _ = CURRENT_USER.remove_key(&self.links);
            }
        }

        fn search(&self) -> io::Result<Option<(RegValue, String)>> {
            let Ok(key) = CURRENT_USER.open(&self.path) else {
                return Ok(None);
            };
            let Ok(value) = key.get_value("Path") else {
                return Ok(None);
            };
            // What is not clean text is not Zack's to write again.
            let units = value.bytes.chunks(2).map(|c| match c {
                [a, b] => Ok(u16::from_le_bytes([*a, *b])),
                _ => Err(io::ErrorKind::InvalidData),
            });
            let units = units.collect::<Result<Vec<_>, _>>()?;
            let end = units.iter().rposition(|u| *u != 0).map_or(0, |n| n + 1);
            let text = String::from_utf16(&units[..end]).map_err(io::Error::other)?;
            if text.contains('\0') || ![1, REG_EXPAND_SZ].contains(&value.ty) {
                return Err(io::Error::other("the search path is no text"));
            }
            Ok(Some((value, text)))
        }
        fn write_search(&self, ty: u32, text: &str) -> io::Result<()> {
            let key = CURRENT_USER.create(&self.path).map_err(failed)?;
            if text.is_empty() {
                key.remove_value("Path").map_err(failed)?;
            } else {
                let units = text.encode_utf16().chain([0]);
                let bytes: Vec<u8> = units.flat_map(u16::to_le_bytes).collect();
                key.set_bytes("Path", ty, &bytes).map_err(failed)?;
            }
            if self.real {
                tell();
            }
            Ok(())
        }
    }

    /// Programs that start from now on see the new search path, without a new sign-in.
    fn tell() {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SendMessageTimeoutW(
                window: isize,
                message: u32,
                w: usize,
                l: *const u16,
                flags: u32,
                timeout: u32,
                result: *mut usize,
            ) -> isize;
        }
        const EVERYBODY: isize = 0xffff;
        const SETTING_CHANGED: u32 = 0x1a;
        const SKIP_HUNG: u32 = 2;
        let what: Vec<u16> = "Environment\0".encode_utf16().collect();
        let mut answer = 0;
        // SAFETY: the text ends with a zero and, like the answer, outlives the call, which waits.
        unsafe {
            SendMessageTimeoutW(
                EVERYBODY,
                SETTING_CHANGED,
                0,
                what.as_ptr(),
                SKIP_HUNG,
                1000,
                &raw mut answer,
            );
        }
    }

    /// Links to Zack open Zack, and its folder is on the search path, unless somebody has the one or
    /// put there the other. What did not work is a sentence for the log, never a reason to stop.
    pub fn claim(hive: &Hive, root: &Path, exe: &str) -> io::Result<()> {
        let Some(mut r) = Record::of(root) else {
            return Ok(());
        };
        let command = format!("\"{}\" \"%1\"", plain(&root.join(exe)).display());
        let ours = r.desk.links.is_some() && hive.command() == r.desk.links;
        let take = ours || hive.free();
        let search = hive.search();
        let dir = plain(root).display().to_string();
        let new = match &search {
            Ok(now) => with(now.as_ref().map_or("", |(_, text)| text), &dir),
            Err(_) => None,
        };
        // The receipt first, as for files.
        r.desk.links = take.then(|| command.clone());
        if new.is_some() {
            r.desk.path = Some(dir);
        }
        r.write(root)?;
        if take {
            hive.write_links(&command)?;
        }
        if let Some(new) = new {
            let ty = search?.map_or(REG_EXPAND_SZ, |(value, _)| value.ty);
            hive.write_search(ty, &new)?;
        }
        Ok(())
    }
    /// The way back, after the files are gone.
    pub fn release(hive: &Hive, desk: &Desk, exe: &Path) {
        if let Some(command) = &desk.links {
            hive.drop_links(command);
        }
        if let (Some(dir), Ok(Some((value, now)))) = (&desk.path, hive.search())
            && let Some(text) = without(&now, dir)
            && let Err(e) = hive.write_search(value.ty, &text)
        {
            eprintln!("{dir} stays on the search path: {e}");
        }
        // The taskbar has copies that the system made of them.
        let pins = folders::taskbar_pins();
        let copy = |link: &PathBuf| Some(pins.as_ref()?.join(link.file_name()?));
        let pinned: Vec<_> = desk.shortcuts.iter().filter_map(copy).collect();
        for link in desk.shortcuts.iter().chain(&pinned) {
            if leads(link, exe) {
                let _ = std::fs::remove_file(link);
            }
        }
    }

    pub fn leads(link: &Path, exe: &Path) -> bool {
        shortcut::target_of(link).is_some_and(|to| same_path(&to, exe))
    }
    /// Without the prefix that Rust gives a resolved path. Other programs do not know it.
    pub fn plain(path: &Path) -> PathBuf {
        let text = path.to_string_lossy();
        match text.strip_prefix(r"\\?\") {
            Some(rest) if !rest.starts_with("UNC") => rest.into(),
            _ => path.into(),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        struct Lab(Hive, String);
        impl Lab {
            fn new() -> Self {
                let top = format!(r"Software\ZackTest\{}", uuid::Uuid::new_v4());
                let hive = Hive {
                    links: format!(r"{top}\zack"),
                    path: format!(r"{top}\Environment"),
                    real: false,
                };
                Self(hive, top)
            }
            fn all(&self) -> Vec<String> {
                fn walk(at: &str, out: &mut Vec<String>) {
                    let Ok(key) = CURRENT_USER.open(at) else {
                        return;
                    };
                    for name in key.value_names().unwrap() {
                        out.push(format!("{at}|{name}={:?}", key.get_value(&name).unwrap()));
                    }
                    let below = key.subkey_names().unwrap();
                    if below.is_empty() {
                        out.push(at.into());
                    }
                    for name in below {
                        walk(&format!(r"{at}\{name}"), out);
                    }
                }
                let mut out = vec![];
                walk(&self.1, &mut out);
                out.sort();
                out
            }
        }
        impl Drop for Lab {
            fn drop(&mut self) {
                let _ = CURRENT_USER.remove_tree(&self.1);
            }
        }
        const OURS: &str = r#""C:\Users\Jörg K\Zack\app\zack-app.exe" "%1""#;
        const THEIRS: &str = r#""C:\Other\other.exe" "%1""#;

        #[test]
        fn the_handler_is_whose_it_is() {
            let Lab(hive, _) = &Lab::new();
            assert!(hive.free());
            hive.write_links(OURS).unwrap();
            assert!(!hive.free() && hive.command().as_deref() == Some(OURS));
            hive.drop_links(OURS);
            assert!(hive.free() && CURRENT_USER.open(&hive.links).is_err());
        }
        #[test]
        fn whoever_took_it_over_keeps_every_value() {
            let lab = Lab::new();
            lab.0.write_links(OURS).unwrap();
            let command = format!(r"{}\{COMMAND}", lab.0.links);
            let key = CURRENT_USER.create(&command).unwrap();
            key.set_string("", THEIRS).unwrap();
            let before = lab.all();
            lab.0.drop_links(OURS);
            assert_eq!(lab.all(), before);
        }
        #[test]
        fn what_somebody_added_to_it_stays() {
            let lab = Lab::new();
            lab.0.write_links(OURS).unwrap();
            let edit = format!(r"{}\shell\edit\command", lab.0.links);
            let key = CURRENT_USER.create(&edit).unwrap();
            key.set_string("", "theirs").unwrap();
            lab.0.drop_links(OURS);
            let left = lab.all();
            assert!(
                left.len() == 1 && left[0].contains(r"shell\edit\command|="),
                "{left:?}"
            );
        }
        #[test]
        fn half_a_key_is_somebody_elses() {
            let Lab(hive, _) = &Lab::new();
            let key = CURRENT_USER.create(&hive.links).unwrap();
            key.set_string("", "theirs").unwrap();
            assert!(!hive.free());
        }
        #[test]
        fn the_search_path_keeps_its_kind_and_every_letter() {
            for (ty, was) in [(1, r"C:\a"), (REG_EXPAND_SZ, r"%USERPROFILE%\bin;;C:\ü b;")] {
                let lab = Lab::new();
                lab.0.write_search(ty, was).unwrap();
                let before = lab.all();
                let dir = r"C:\Users\Jörg K\Zack\app";
                lab.0.write_search(ty, &with(was, dir).unwrap()).unwrap();
                let (value, now) = lab.0.search().unwrap().unwrap();
                assert!(value.ty == ty && now.contains(dir));
                lab.0
                    .write_search(ty, &without(&now, dir).unwrap())
                    .unwrap();
                assert_eq!(lab.all(), before);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_goes_on_the_search_path_and_off_again() {
        let dir = r"C:\Users\Jörg K\AppData\Local\Programs\Zack\app";
        for was in ["", "C:\\a", "C:\\a;", "%HOME%\\bin;;C:\\b c;", ";"] {
            let now = with(was, dir).unwrap();
            assert!(now.split(';').any(|p| p == dir), "{now}");
            assert_eq!(without(&now, dir).unwrap(), was);
            // What came behind it later stays too.
            let more = format!("{now};D:\\later");
            assert!(without(&more, dir).unwrap().ends_with("D:\\later"));
        }
    }
    #[test]
    fn one_that_is_there_already_is_not_ours() {
        let dir = r"C:\Zack\app";
        for was in [
            r"C:\a;c:\zack\APP\;C:\b",
            "\"C:\\Zack\\app\"",
            r"C:\Zack\app",
        ] {
            assert_eq!(with(was, dir), None, "{was}");
        }
        assert_eq!(with("", r"C:\a;b"), None);
        assert_eq!(without(r"C:\zack\app;C:\b", dir), None);
    }
}
