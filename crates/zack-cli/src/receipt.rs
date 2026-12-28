//! One list of everything that Zack put on this computer. `install.sh`, `zack connect` and every
//! way back share it. A thing is on the list before it is in its place, and what is not on the list
//! is never changed or removed. What is on it but no longer as Zack left it stays, and is named.
use crate::{
    adapters::{Installed, Launch, Outcome},
    dir::Dir,
    door::{Ours, may_replace, own, put, take, tree_digest},
    error::{Context, Error, Result},
    os,
    profile::Store,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    cell::{Cell, Ref, RefCell},
    collections::{BTreeMap, BTreeSet},
    fmt, fs, io,
    path::{Path, PathBuf},
};

pub const RECEIPT: &str = "receipt.json";
const VERSION: u64 = 1;
const COPIES: &str = "config-backup";
/// Lists of version 0.1.0, which knew two kinds of things.
pub const EARLIER: [&str; 2] = ["installed-clients.json", "installed-skills.json"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum What {
    Skill,
    Listener,
    Command,
    Server,
    /// `Zack.app`, or the program that looks after its own files on Linux.
    App,
}
impl fmt::Display for What {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Skill => "Zack skill",
            Self::Listener => "listener",
            Self::Command => "zack command",
            Self::Server => "server address",
            Self::App => "app",
        })
    }
}
/// A whole file or app with the digests of what Zack put there: one, or two while it changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placed {
    pub what: What,
    digests: BTreeSet<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub text: String,
    /// The file came with the line.
    pub created: bool,
}
/// The copy of a file from before the first change, by its name in `COPIES`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Copy {
    pub name: String,
    digest: String,
}
/// Every field is required and no other is known, so that no list is taken for half of one.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct List {
    version: u64,
    /// Entries in the files of clients.
    pub clients: BTreeMap<PathBuf, Installed>,
    pub copies: BTreeMap<PathBuf, Copy>,
    pub files: BTreeMap<PathBuf, Placed>,
    pub links: BTreeMap<PathBuf, PathBuf>,
    /// Folders that were not there before.
    pub folders: BTreeSet<PathBuf>,
    pub lines: BTreeMap<PathBuf, Line>,
    /// What is made ready beside its place, under a name that nothing else has.
    pub unfinished: BTreeSet<PathBuf>,
}
impl Default for List {
    fn default() -> Self {
        Self {
            version: VERSION,
            clients: BTreeMap::new(),
            copies: BTreeMap::new(),
            files: BTreeMap::new(),
            links: BTreeMap::new(),
            folders: BTreeSet::new(),
            lines: BTreeMap::new(),
            unfinished: BTreeSet::new(),
        }
    }
}
/// How something on the list is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Gone,
    Ours,
    /// Not on the list, or not as Zack left it.
    Theirs,
}
/// What became of one thing that Zack put here.
#[derive(Debug)]
pub struct Gone {
    /// One sentence for the person.
    pub text: String,
    /// It is still there, and a second try may take it away.
    pub stays: bool,
}

pub fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub struct Receipt<'a> {
    home: &'a Dir,
    list: RefCell<List>,
    /// The person made something of theirs out of a thing of Zack, so it stays.
    pub kept: Cell<bool>,
}
impl<'a> Receipt<'a> {
    /// Callers hold the `lock_clients` lock. A list that cannot be read is no empty list.
    pub fn of(store: &'a Store) -> Result<Self> {
        let home = store.home();
        let known = read_list(home)?;
        let fresh = known.is_none();
        let receipt = Self {
            home,
            list: RefCell::new(known.unwrap_or_default()),
            kept: Cell::new(false),
        };
        let mut earlier = vec![];
        if fresh {
            let mut list = receipt.list.borrow_mut();
            // One that is not from 0.1.0 is not ours, so it stays. `leave` names it.
            if let Some((bytes, old)) = read::<BTreeMap<PathBuf, Launch>>(home, EARLIER[0]) {
                let old = old.into_iter().map(|(p, l)| (p, Installed::earlier(l)));
                list.clients.extend(old);
                earlier.push((EARLIER[0], bytes));
            }
            let hex = |d: &String| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit());
            if let Some((bytes, old)) = read::<BTreeMap<PathBuf, String>>(home, EARLIER[1])
                && old.values().all(hex)
            {
                let old = old.into_iter().map(|(p, d)| (p, placed(What::Skill, [d])));
                list.files.extend(old);
                earlier.push((EARLIER[1], bytes));
            }
        }
        receipt.note(|list| list.folders.extend(store.made().iter().cloned()))?;
        if !earlier.is_empty() {
            // From now on the list above counts.
            receipt.save()?;
        }
        for (name, bytes) in earlier {
            let place = home.path().join(name);
            take(&place, Ours::File(&|now| now == bytes)).at(place.display())?;
        }
        Ok(receipt)
    }
    /// Zack's own folder.
    pub fn home(&self) -> &Dir {
        self.home
    }
    pub fn list(&self) -> Ref<'_, List> {
        self.list.borrow()
    }
    /// Changes the list and has it on the disk before anything else happens.
    pub fn note<T>(&self, change: impl FnOnce(&mut List) -> T) -> Result<()> {
        let before = self.list.borrow().clone();
        change(&mut self.list.borrow_mut());
        if *self.list.borrow() == before {
            return Ok(());
        }
        self.save().inspect_err(|_| {
            self.list.replace(before);
        })
    }
    fn save(&self) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&*self.list.borrow())
            .map_err(|_| Error::invalid("The path is not valid UTF-8."))?;
        own::write(self.home, RECEIPT, &bytes)
    }

    pub fn state(&self, path: &Path) -> State {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return State::Gone;
        };
        let list = self.list();
        let ours = if meta.is_symlink() {
            fs::read_link(path).is_ok_and(|to| list.links.get(path) == Some(&to))
        } else {
            of(path).is_ok_and(|now| self.wrote(path, &now))
        };
        if ours { State::Ours } else { State::Theirs }
    }
    /// Whether Zack put exactly this into the place.
    pub fn wrote(&self, path: &Path, digest: &str) -> bool {
        let list = self.list();
        let known = list.files.get(path);
        known.is_some_and(|k| k.digests.contains(digest))
    }
    /// Creates what is missing of a folder.
    pub fn folder(&self, path: &Path) -> Result<()> {
        let missing = |p: &&Path| fs::symlink_metadata(p).is_err();
        let new: Vec<&Path> = path.ancestors().take_while(missing).collect();
        for dir in new.into_iter().rev() {
            self.note(|list| list.folders.insert(dir.into()))?;
            if let Err(e) = fs::create_dir(dir) {
                self.note(|list| list.folders.remove(dir))?;
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e).at(dir.display());
                }
            }
        }
        Ok(())
    }
    /// Puts a whole file in its place, or a newer one there. A file of somebody else stays.
    pub fn place(&self, what: What, path: &Path, bytes: &[u8], mode: u32) -> Result<Outcome> {
        may_replace(path)?;
        let new = digest(bytes);
        let outcome = match self.state(path) {
            State::Gone => Outcome::Installed,
            State::Ours if fs::read(path).is_ok_and(|old| old == bytes) => {
                return Ok(Outcome::Unchanged);
            }
            State::Ours => Outcome::Updated,
            State::Theirs => return Ok(Outcome::Collision(what.to_string())),
        };
        if let Some(dir) = path.parent() {
            self.folder(dir)?;
        }
        self.expect(what, path, &new)?;
        put(self, path, bytes, mode, || match self.state(path) {
            State::Theirs => Err(Error::invalid(format!(
                "somebody else changed {} just now",
                path.display()
            ))),
            _ => Ok(()),
        })?;
        self.note(|list| {
            list.links.remove(path);
            list.files.insert(path.into(), placed(what, [new]))
        })?;
        Ok(outcome)
    }
    /// Another part of Zack is about to write this into the file.
    pub fn expect(&self, what: What, path: &Path, digest: &str) -> Result<()> {
        self.note(|list| {
            let file = list.files.entry(path.into());
            let file = file.or_insert_with(|| placed(what, []));
            file.digests.insert(digest.into());
        })
    }
    /// Whoever writes the file is done with it.
    pub fn settled(&self, path: &Path) -> Result<()> {
        let now = of(path).ok();
        self.note(|list| match now {
            Some(now) => {
                let file = list.files.get_mut(path);
                if let Some(file) = file.filter(|f| f.digests.contains(&now)) {
                    file.digests = [now].into();
                }
            }
            None => drop(list.files.remove(path)),
        })
    }
    /// The link on the list that leads to this file. It stays when the file gets another place.
    pub fn link_to(&self, file: &Path) -> Option<PathBuf> {
        let leads = |link: &&PathBuf| os::canonicalize(link).is_ok_and(|to| to == file);
        self.list().links.keys().find(leads).cloned()
    }
    /// Puts a link in its place. The caller has asked for the `state` of the place.
    pub fn link(&self, path: &Path, target: &Path) -> Result<()> {
        if fs::read_link(path).is_ok_and(|to| to == target) {
            return Ok(());
        }
        let gone = self.remove(path).at(path.display())?;
        if !gone {
            return Err(Error::invalid(format!(
                "{} is not from this installer",
                path.display()
            )));
        }
        self.note(|list| {
            list.files.remove(path);
            list.links.insert(path.into(), target.into());
        })?;
        os::symlink(target, path).at(path.display())
    }
    /// Takes away the files of one kind. What the person made of them is theirs from now on.
    pub fn take(&self, what: What, say: &mut dyn FnMut(bool, String)) -> Result<()> {
        let files = self.list().files.clone();
        for path in files.iter().filter(|(_, f)| f.what == what).map(|f| f.0) {
            self.take_one(path, &what.to_string(), say)?;
        }
        Ok(())
    }
    pub fn take_one(
        &self,
        path: &Path,
        what: &str,
        say: &mut dyn FnMut(bool, String),
    ) -> Result<()> {
        let at = path.display();
        match self.remove(path) {
            Ok(true) => {}
            Ok(false) => {
                self.kept.set(true);
                say(
                    false,
                    format!("Your own version of the {what} stays in {at}"),
                );
            }
            Err(e) => {
                say(true, format!("The {what} is still in {at}: {e}"));
                return Ok(());
            }
        }
        self.note(|list| {
            list.files.remove(path);
            list.links.remove(path);
        })
    }
    /// `false`: it is not on the list like that, so it is still there.
    fn remove(&self, path: &Path) -> io::Result<bool> {
        let ours = |now: &str| self.wrote(path, now);
        match self.list().links.get(path) {
            Some(to) if path.is_symlink() => take(path, Ours::Link(to)),
            _ => take(path, Ours::File(&|bytes| ours(&digest(bytes)))),
        }
    }
    /// Takes away what an earlier run did not finish. Nothing else ever had one of these names.
    pub fn clear(&self) -> Result<()> {
        let left = self.list().unfinished.clone();
        for path in left {
            if let Ok(true) = take(&path, Ours::File(&|_| true)) {
                self.note(|list| list.unfinished.remove(&path))?;
            }
        }
        Ok(())
    }

    /// Keeps a file as it is now, unless there is a copy of it from earlier. It may hold
    /// credentials of other tools, so the copy is in Zack's own private folder.
    pub fn copy(&self, place: &Path, bytes: &[u8]) -> Result<()> {
        self.folder(&self.home.path().join(COPIES))?;
        let dir = self.home.private_child(COPIES)?;
        let known = self.list().copies.get(place).cloned();
        if known.is_some_and(|copy| dir.entry(copy.name).is_ok()) {
            return Ok(());
        }
        let name = place.file_name().unwrap_or_default().to_string_lossy();
        dir.keep(&name, bytes, |free| {
            let copy = Copy {
                name: free.into(),
                digest: digest(bytes),
            };
            self.note(|list| list.copies.insert(place.into(), copy))
        })
        .map(drop)
    }
    /// A copy goes once its file has the same bytes again. Every other one stays and is named,
    /// and those of files that still have an entry are still needed.
    pub fn settle(&self, say: &mut dyn FnMut(bool, String)) -> Result<()> {
        let mut stay = String::new();
        let list = self.list().clone();
        let done = list.copies.iter();
        for (place, copy) in done.filter(|(place, _)| !list.clients.contains_key(*place)) {
            let at = self.home.path().join(COPIES).join(&copy.name);
            let back = of(place).is_ok_and(|now| now == copy.digest);
            let same = |bytes: &[u8]| back && digest(bytes) == copy.digest;
            match take(&at, Ours::File(&same)) {
                Ok(true) => {}
                Ok(false) => stay += &format!("\n  {} of {}", copy.name, place.display()),
                Err(e) => {
                    say(true, format!("{} is still there: {e}", at.display()));
                    continue;
                }
            }
            self.note(|list| list.copies.remove(place))?;
        }
        if !stay.is_empty() {
            let dir = self.home.path().join(COPIES);
            let dir = dir.display();
            let text = format!("Copies of your files from before Zack stay in {dir}:{stay}");
            say(false, text);
        }
        Ok(())
    }
    /// The last step. Folders go when they are empty, and the list goes when nothing is on it.
    pub fn close(self) -> Result<()> {
        // What is inside comes first. A folder with something in it is the person's now.
        let empty = |list: &List| -> Result<()> {
            for dir in list.folders.iter().rev() {
                take(dir, Ours::Empty).at(dir.display())?;
            }
            Ok(())
        };
        let list = self.list().clone();
        empty(&list)?;
        let rest = List {
            folders: BTreeSet::new(),
            ..list.clone()
        };
        if rest != List::default() {
            return self.note(|now| now.folders.retain(|dir| dir.is_dir()));
        }
        let place = self.home.path().join(RECEIPT);
        take(&place, Ours::File(&|_| true)).at(place.display())?;
        // Its own folder was not empty as long as the list was there.
        empty(&list)
    }
}
fn placed(what: What, digests: impl IntoIterator<Item = String>) -> Placed {
    Placed {
        what,
        digests: digests.into_iter().collect(),
    }
}
/// The digest of a file, or of everything in a folder.
fn of(path: &Path) -> io::Result<String> {
    if fs::symlink_metadata(path)?.is_dir() {
        return tree_digest(path);
    }
    Ok(digest(&fs::read(path)?))
}
/// A list that cannot be read is no empty list.
fn read_list(home: &Dir) -> Result<Option<List>> {
    let place = home.path().join(RECEIPT);
    let refused = |why: String| {
        Error::invalid(format!(
            "Nobody can tell what Zack put on this computer, so nothing was changed. {}: {why}",
            place.display()
        ))
    };
    let bytes = match home.read_private(RECEIPT) {
        Err(e) if e.is_not_found() => return Ok(None),
        bytes => bytes.map_err(|e| refused(e.to_string()))?,
    };
    let list: Value = serde_json::from_slice(&bytes).map_err(|e| refused(e.to_string()))?;
    if list["version"].as_u64().is_some_and(|v| v > VERSION) {
        return Err(refused("a newer Zack wrote it. Update Zack first".into()));
    }
    let list: List = serde_json::from_slice(&bytes).map_err(|e| refused(e.to_string()))?;
    if list.version != VERSION {
        return Err(refused("it has no known version".into()));
    }
    Ok(Some(list))
}
/// A list of 0.1.0 with its bytes, if it is one.
fn read<T: DeserializeOwned>(home: &Dir, name: &str) -> Option<(Vec<u8>, T)> {
    let bytes = home.read_private(name).ok()?.to_vec();
    let list = serde_json::from_slice(&bytes).ok()?;
    Some((bytes, list))
}
