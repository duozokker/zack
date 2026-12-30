//! The files of an issue on their way from one computer to another, through the repository's own
//! `origin`. Nothing here changes a file, the index or a branch of the folder they come from, and
//! nothing is written into a folder that holds something of its own.
use crate::{
    door::{dir::Dir, own},
    error::{Context, Error, Result},
    git::{git, git_with, names, raw},
    os,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use zack_proto::{runner::Handed, secrets};

pub struct Snapshot {
    pub commit: String,
    /// What stays because it looks like a key.
    pub held: Vec<String>,
    /// What a commit cannot say, each with its name.
    pub lost: Vec<String>,
}
fn no<T>(why: impl Into<String>) -> Result<T> {
    Err(Error::invalid(why))
}
const OTHERS: &str = "this repository uses submodules, Git LFS or another filter";

// ---- the folder they come from ----

/// Where the branches of this folder are. All worktrees of one clone have the same place.
pub async fn clone_of(dir: &Path) -> Option<String> {
    let ask = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    git(dir, &ask).await.ok()
}
/// The folder is one of the repository that a person allowed, and it has no settings of its own that
/// could run something or read files from elsewhere.
pub async fn belongs(dir: &Path, repo: &Path) -> Result<()> {
    const FINE: &[&str] = &[
        "core.bare",
        "core.sparsecheckout",
        "core.sparsecheckoutcone",
        "index.sparse",
    ];
    let clone = clone_of(dir).await;
    if clone.is_none() || clone != clone_of(repo).await {
        return no("it is not the folder you allowed");
    }
    // Scope, then the name and the value of a setting.
    let all = raw(dir, &[], &["config", "--list", "--show-scope", "-z"], b"").await?;
    let all: Vec<&[u8]> = all.split(|b| *b == 0).collect();
    for set in all
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|set| set[0] == b"worktree")
    {
        let name = set[1].split(|b| *b == b'\n').next().unwrap_or_default();
        let name = String::from_utf8_lossy(name);
        if !FINE.contains(&&*name) && !name.starts_with("user.") {
            return no(format!("this folder has its own setting {name}"));
        }
    }
    Ok(())
}
/// The index of a handover, in git's folder for this worktree.
const OWN: &str = "zack-index";
/// All that this folder has, as one commit on top of its own. The same folder gives the same commit.
pub async fn snapshot(dir: &Path) -> Result<Snapshot> {
    let top = git(dir, &["rev-parse", "--show-toplevel"]).await?;
    let dir = Path::new(&top);
    let head = git(dir, &["rev-parse", "--verify", "HEAD"]).await?;
    // Beside the real one, and a copy of it: it knows what git ignores and somebody added anyway.
    let place = git(dir, &["rev-parse", "--absolute-git-dir"]).await?;
    let place = Dir::open(&os::canonicalize(Path::new(&place)).at(&place)?)?;
    let real = place.path().join("index");
    own::write(&place, OWN, &std::fs::read(&real).at(real.display())?)?;
    let made = commit(dir, &head, &place.path().join(OWN)).await;
    let _ = own::remove(&place, OWN);
    made
}
async fn commit(dir: &Path, head: &str, index: &Path) -> Result<Snapshot> {
    let when = [
        "show",
        "--no-patch",
        "--no-show-signature",
        "--format=%cI",
        head,
    ];
    let when = git(dir, &when).await?;
    let index_name = index.to_string_lossy();
    let env = [
        ("GIT_INDEX_FILE", &*index_name),
        ("GIT_AUTHOR_DATE", &when),
        ("GIT_COMMITTER_DATE", &when),
    ];
    let git = async |args: &[&str]| git_with(dir, &env, args).await;
    whole(dir, &env).await?;
    let ends = ends(dir, &env).await?;
    git(&["-c", ends, "add", "--all", ":/"]).await?;
    let mut held: Vec<String> = vec![];
    loop {
        let tree = git(&["write-tree"]).await?;
        let commit = match git(&["rev-parse", &format!("{head}^{{tree}}")]).await? == tree {
            true => head.to_owned(),
            false => {
                let says = "The files as they were when the work went on elsewhere";
                let who = ["-c", "user.name=Zack", "-c", "user.email=zack@localhost"];
                let args = ["commit-tree", "-p", head, "-m", says, &tree];
                git(&[&who[..], &args[..]].concat()).await?
            }
        };
        let found = keys(dir, &[&commit, "--not", head]).await?;
        if found.is_empty() {
            let lost = lost(dir, &env, index, [head, &commit], &held).await?;
            return Ok(Snapshot { commit, held, lost });
        }
        if found.iter().any(|path| held.contains(path)) {
            return no("nobody can name a file that looks like a key");
        }
        let args = ["--literal-pathspecs", "reset", "--quiet", head, "--"];
        let paths: Vec<&str> = found.iter().map(String::as_str).collect();
        git(&[&args[..], &paths].concat()).await?;
        held.extend(found);
    }
}
/// How git reads the files of this folder. Where it wrote them with CRLF itself, as Git for Windows
/// does, a CRLF is an LF of the repository, or every line of a changed file would be a change. Besides
/// the setting the folder has to show it: a file that differs from the repository in nothing else, and
/// no rule says so.
async fn ends(dir: &Path, env: &[(&str, &str)]) -> Result<&'static str> {
    const READS: &str = "core.autocrlf=input";
    if !yes(&theirs(dir, "core.autocrlf").await) {
        return Ok("core.autocrlf=false");
    }
    let ask = ["-c", READS, "diff-files", "--name-only", "-z"];
    let changed: BTreeSet<String> = names(dir, env, &ask).await?.into_iter().collect();
    let all = names(dir, env, &["ls-files", "--eol", "-z"]).await?;
    let wrote = all.iter().any(|line| {
        let (said, name) = line.split_once('\t').unwrap_or_default();
        let said: Vec<&str> = said.split_whitespace().collect();
        said == ["i/lf", "w/crlf", "attr/"] && !changed.contains(name)
    });
    Ok(match wrote {
        true => READS,
        false => "core.autocrlf=false",
    })
}
/// What this computer has set, without what Zack asks git for.
async fn theirs(dir: &Path, name: &str) -> String {
    let ask = ["config", "--show-scope", "--get-all", name];
    let all = git(dir, &ask).await.unwrap_or_default();
    let mut all = all.lines().filter_map(|line| line.split_once('\t'));
    let last = all.rfind(|(scope, _)| *scope != "command");
    last.map_or(String::new(), |(_, value)| value.to_lowercase())
}
fn yes(value: &str) -> bool {
    matches!(value, "true" | "yes" | "on" | "1")
}
/// Nothing in this folder is missing in its last commit.
async fn clean(dir: &Path) -> Result<bool> {
    const ASK: [&str; 3] = ["status", "--porcelain", "--untracked-files=all"];
    if git(dir, &ASK).await?.is_empty() {
        return Ok(true);
    }
    let how = ["-c", ends(dir, &[]).await?];
    Ok(git(dir, &[&how[..], &ASK].concat()).await?.is_empty())
}
/// Whether git on this computer writes CRLF by itself.
async fn writes_crlf(dir: &Path) -> bool {
    match &*theirs(dir, "core.autocrlf").await {
        "input" => false,
        value if yes(value) => true,
        _ => match &*theirs(dir, "core.eol").await {
            "crlf" => true,
            "lf" => false,
            _ => cfg!(windows),
        },
    }
}
/// A commit would have all of it. Asked before git reads one file, because a filter is a program.
async fn whole(dir: &Path, env: &[(&str, &str)]) -> Result<()> {
    let parts = names(dir, env, &["ls-files", "--stage", "-z"]).await?;
    let list = [
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "-z",
    ];
    let files = names(dir, env, &list).await?;
    // Another repository inside of this one has the form of a folder.
    if parts.iter().any(|part| part.starts_with("160000 "))
        || files.iter().any(|name| name.ends_with('/') || lfs(name))
    {
        return no(OTHERS);
    }
    unfiltered(dir, env, &files).await
}
/// No rule that counts in this folder gives one of these files to a program, also none that is only
/// on this computer.
async fn unfiltered(dir: &Path, env: &[(&str, &str)], files: &[String]) -> Result<()> {
    let input = files.join("\0") + "\0";
    let ask = ["check-attr", "-z", "--stdin", "filter"];
    let said = raw(dir, env, &ask, input.as_bytes()).await?;
    let said: Vec<&[u8]> = said.split(|b| *b == 0).collect();
    let free = |value: &[u8]| matches!(value, b"unspecified" | b"unset");
    match said.as_chunks::<3>().0.iter().all(|one| free(one[2])) {
        true => Ok(()),
        false => no(OTHERS),
    }
}
fn lfs(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.eq_ignore_ascii_case(".lfsconfig")
}
/// What the folder has and the commit does not, or not in the same way.
async fn lost(
    dir: &Path,
    env: &[(&str, &str)],
    index: &Path,
    [head, commit]: [&str; 2],
    held: &[String],
) -> Result<Vec<String>> {
    let mut lost = BTreeSet::new();
    // Nothing on Windows says that a file is a program.
    #[cfg(windows)]
    let _ = index;
    // This computer writes them like that by itself, and a checkout elsewhere does it in its own way.
    let own = writes_crlf(dir).await;
    for line in names(dir, env, &["ls-files", "--eol", "-z"]).await? {
        // What the repository has, what the folder has, which rule says so.
        let Some((said, name)) = line.split_once('\t') else {
            continue;
        };
        let mut said = said.split_whitespace();
        let (there, here) = (said.next().unwrap_or("-"), said.next().unwrap_or("-"));
        // Not in this folder at all, or the same.
        let same = here == "w/" || there.get(2..) == here.get(2..);
        let back = here == "w/crlf" && (own || said.any(|rule| rule == "eol=crlf"));
        if !same && !back {
            lost.insert(format!("the line ends of {name}"));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ask = [
            "config",
            "--type=bool",
            "--default=true",
            "--get",
            "core.filemode",
        ];
        // Some disks call every file a program. Then this one is one too.
        let honest = index.metadata().is_ok_and(|m| m.mode() & 0o111 == 0);
        if honest && git(dir, &ask).await? == "false" {
            let ask = [
                "-c",
                "core.filemode=true",
                "diff-files",
                "--name-only",
                "-z",
            ];
            for name in names(dir, env, &ask).await? {
                lost.insert(format!("that {name} is a program or none"));
            }
        }
    }
    let ask = [
        "ls-files",
        "--others",
        "--directory",
        "--exclude-standard",
        "-z",
    ];
    for name in names(dir, env, &ask).await? {
        if name.ends_with('/') && hollow(&dir.join(&name)) {
            lost.insert(format!("the empty folder {name}"));
        }
    }
    // The real index can have a version that is in no file any more.
    let staged = ["diff-index", "--cached", "--name-only", "-z"];
    let since = names(dir, &[], &[&staged[..], &[head]].concat()).await?;
    let other = names(dir, &[], &[&staged[..], &[commit]].concat()).await?;
    for name in since.iter().filter(|name| other.contains(name)) {
        lost.insert(format!("the staged version of {name}"));
    }
    let skipped = skipped(dir, env).await?;
    lost.extend(skipped.iter().map(|name| skips(name)));
    let is_held = |what: &String| held.iter().any(|name| what.contains(name));
    Ok(lost.into_iter().filter(|what| !is_held(what)).collect())
}
/// Somebody told git not to look at these, so to git they are always as they were.
async fn skipped(dir: &Path, env: &[(&str, &str)]) -> Result<Vec<String>> {
    let all = names(dir, env, &["ls-files", "-v", "-z"]).await?;
    let all = all.iter().filter_map(|line| line.split_once(' '));
    let all = all.filter(|(tag, name)| {
        (*tag == "S" || tag.chars().all(char::is_lowercase)) && dir.join(name).exists()
    });
    Ok(all.map(|(_, name)| name.to_owned()).collect())
}
fn skips(name: &str) -> String {
    format!("changes in {name}, which git is told to skip")
}
/// Nothing but folders.
fn hollow(dir: &Path) -> bool {
    let Ok(mut all) = std::fs::read_dir(dir) else {
        return false;
    };
    all.all(|one| one.is_ok_and(|one| one.path().is_dir() && hollow(&one.path())))
}
/// The files in these commits that look like keys, by their names or by what was added to them.
async fn keys(dir: &Path, new: &[&str]) -> Result<Vec<String>> {
    let files = log(dir, &["-z", "--name-only", "--diff-filter=d"], new).await?;
    let files = String::from_utf8(files);
    let files = files.map_err(|_| Error::invalid("a file has a name that is not text"))?;
    let files: BTreeSet<&str> = files.split('\0').filter(|name| !name.is_empty()).collect();
    let mut found: Vec<String> = vec![];
    found.extend(
        files
            .iter()
            .filter(|name| secrets::is_key_file(name))
            .map(|name| name.to_string()),
    );
    let text = ["--patch", "--unified=0", "--text"];
    if is_key(&log(dir, &text, new).await?) {
        for name in files {
            let only = format!(":(top,literal){name}");
            let one = [new, &["--", &only]].concat();
            if !found.iter().any(|known| known == name) && is_key(&log(dir, &text, &one).await?) {
                found.push(name.into());
            }
        }
        if found.is_empty() {
            return no("something in it looks like a key");
        }
    }
    Ok(found)
}
/// What these commits change. Nothing that the repository configured runs for it.
async fn log(dir: &Path, how: &[&str], new: &[&str]) -> Result<Vec<u8>> {
    const LOG: &str = "log --format= --no-show-signature --no-ext-diff --no-textconv --no-color --no-renames --no-relative --root -c";
    let args: Vec<&str> = LOG.split(' ').collect();
    raw(dir, &[], &[&args, how, new].concat(), b"").await
}
/// Whether a change adds something that looks like a key. Whoever takes one out does not.
fn is_key(patch: &[u8]) -> bool {
    let added = |line: &&[u8]| {
        // Of a merge there is one sign for each side. The head of a part shows a line from before.
        ![&b"-"[..], b" -", b"@@"]
            .iter()
            .any(|p| line.starts_with(p))
    };
    // Some editors write two bytes for each letter.
    let lines = patch.split(|b| *b == b'\n').filter(added);
    has_key(lines.flat_map(|line| line.iter().chain(b"\n")).copied())
}
fn has_key(text: impl IntoIterator<Item = u8>) -> bool {
    let text: Vec<u8> = text.into_iter().filter(|b| *b != 0).collect();
    secrets::censor(&String::from_utf8_lossy(&text), "").1 > 0
}
/// Puts the commit on `origin`, on top of what is there and never over it. Returns its branch. A
/// second time there is nothing to do.
pub async fn send(dir: &Path, commit: &str, key: &str, run: &str) -> Result<String> {
    let fetch = ["fetch", "--quiet", "--recurse-submodules=no", "origin"];
    let _ = git(dir, &fetch).await;
    let new = [commit, "--not", "--remotes=origin"];
    // Whatever is in a commit already cannot stay behind alone.
    if let Some(key) = keys(dir, &new).await?.first() {
        return no(format!("{key} is in a commit and looks like a key"));
    }
    let words = ["log", "--no-show-signature", "--format=%B%n%an%n%ae"];
    // A line of a message can begin like anything, so this is no patch.
    let said = raw(dir, &[], &[&words[..], &new].concat(), b"").await?;
    if has_key(said) {
        return no("the text of a commit has something that looks like a key");
    }
    let branch = format!("zack/{}", key.to_ascii_lowercase());
    let Err(why) = push(dir, commit, &branch).await else {
        return Ok(branch);
    };
    let there = format!("refs/heads/{branch}");
    if git(dir, &[&fetch[..], &[&there]].concat()).await.is_err() {
        return Err(why);
    }
    let part = ["merge-base", "--is-ancestor", commit, "FETCH_HEAD"];
    if git(dir, &part).await.is_ok() {
        return Ok(branch);
    }
    // Somebody else goes on there.
    let branch = format!("{branch}-from-{run}");
    push(dir, commit, &branch).await.map(|()| branch)
}
async fn push(dir: &Path, commit: &str, branch: &str) -> Result<()> {
    let to = format!("{commit}:refs/heads/{branch}");
    let push = [
        "push",
        "--quiet",
        "--no-follow-tags",
        "--recurse-submodules=no",
        "origin",
        &to,
    ];
    git(dir, &push).await.map(drop)
}
/// After a result: all of the folder is on its branch, so it may go. Whoever cannot commit there gets
/// it done here.
pub async fn settle(dir: &Path, repo: &Path, branch: &str, commits: bool) -> Result<()> {
    belongs(dir, repo).await?;
    if on(dir).await.as_deref() != Some(branch) {
        return no(format!("it is not on its branch {branch}"));
    }
    let clean = clean(dir).await?;
    if !clean && !commits {
        return no("not all of it is in a commit");
    }
    let ends = ends(dir, &[]).await?;
    if !clean {
        let all = snapshot(dir).await?;
        if let Some(name) = all.held.first() {
            return no(format!("{name} looks like a key"));
        }
        if let Some(what) = all.lost.first() {
            return no(format!("git cannot keep {what}"));
        }
        // It has all that the index had, so nothing is lost with this.
        let reset = ["-c", ends, "reset", "--quiet", "--mixed", &all.commit];
        git(dir, &reset).await?;
    }
    if let Some(name) = skipped(dir, &[]).await?.first() {
        return no(format!("nobody knows of {}", skips(name)));
    }
    // Refuses if something came in between.
    let shown = dir.to_string_lossy();
    let remove = ["-c", ends, "worktree", "remove", &shown];
    git(repo, &remove).await.map(drop)
}

// ---- the folder where it goes on ----

async fn on(dir: &Path) -> Option<String> {
    git(dir, &["symbolic-ref", "--short", "HEAD"]).await.ok()
}
/// Still on its branch and, for work that came from elsewhere, exactly what was handed over.
pub async fn is_still(dir: &Path, repo: &Path, branch: &str, commit: Option<&str>) -> Result<()> {
    belongs(dir, repo).await?;
    if on(dir).await.as_deref() != Some(branch) {
        return no(format!("its folder is not on {branch} any more"));
    }
    let Some(commit) = commit else {
        return Ok(());
    };
    let head = git(dir, &["rev-parse", "HEAD"]).await?;
    let clean = clean(dir).await? && skipped(dir, &[]).await?.is_empty();
    match head == commit && clean {
        true => Ok(()),
        false => no("its folder is not what was handed over any more"),
    }
}
/// The folder and the branch for an issue. What this agent had goes on where it is. What comes from
/// somebody else gets a new folder, unless the last one is exactly that.
pub async fn place(
    repo: &Path,
    number: i64,
    key: Option<&str>,
    aliases: &[String],
    handed: Option<&Handed>,
) -> Result<(PathBuf, String)> {
    let key = zack_proto::issue_key(number, key);
    let fetch = ["fetch", "--quiet", "--recurse-submodules=no", "origin"];
    let _ = git(repo, &fetch).await;
    let find = async |name: &str| {
        let name = format!("{name}^{{commit}}");
        let ask = ["rev-parse", "--verify", "--quiet", &name];
        git(repo, &ask).await.ok()
    };
    let start = match handed.and_then(|h| h.files.as_ref()) {
        // Exactly this one, and nothing that somebody else put on a branch.
        Some(files) => {
            let commit = &files.commit;
            let hex = |b| matches!(b, b'0'..=b'9' | b'a'..=b'f');
            if !(40..=64).contains(&commit.len()) || !commit.bytes().all(hex) {
                return no("the server did not name a commit");
            }
            if find(commit).await.is_none() {
                // A clone of one branch or of the last commits gets only its own.
                let ours = "+refs/heads/zack/*:refs/remotes/origin/zack/*";
                let _ = git(repo, &[&fetch[..], &[ours]].concat()).await;
            }
            if find(commit).await.is_none() {
                return no("the files of the other agent are not on origin any more");
            }
            carries(repo, commit).await?;
            commit.clone()
        }
        None => match find("origin/HEAD").await {
            Some(commit) => commit,
            None => git(repo, &["rev-parse", "HEAD"]).await?,
        },
    };
    git(repo, &["worktree", "prune"]).await?;
    let folders = repo.file_name().unwrap_or_default().to_string_lossy();
    let folders = repo.with_file_name(format!("{folders}.zack"));
    let workspace = format!("Z-{number}");
    let earlier = aliases
        .iter()
        .filter(|s| matches!(s.parse(), Ok(zack_proto::Ref::IssueKey(_))));
    let keys = std::iter::once(&key).chain(earlier).chain([&workspace]);
    let (first, last) = last(repo, &folders, keys)
        .await?
        .unwrap_or_else(|| (key.to_ascii_lowercase(), 0));
    let name = |n: u32| match n {
        0 | 1 => first.clone(),
        n => format!("{first}-{n}"),
    };
    let (dir, branch) = (folders.join(name(last)), format!("zack/{}", name(last)));
    let shown = dir.to_string_lossy();
    if last > 0 {
        let commit = handed.map(|_| &*start);
        let same = is_still(&dir, repo, &branch, commit).await;
        match (handed, dir.exists()) {
            (_, true) if same.is_ok() => return Ok((dir, branch)),
            (None, true) => return same.map(|()| (dir, branch)),
            (None, false) => {
                // The person's own clone ran what `origin/HEAD` names. Anything else came later.
                if rules(repo, &branch).await? != rules(repo, &start).await? {
                    carries(repo, &branch).await?;
                }
                git(repo, &["worktree", "add", &shown, &branch]).await?;
                return Ok((dir, branch));
            }
            _ => {}
        }
    }
    let (dir, branch) = (
        folders.join(name(last + 1)),
        format!("zack/{}", name(last + 1)),
    );
    let shown = dir.to_string_lossy();
    let add = [
        "worktree",
        "add",
        "--no-track",
        "-b",
        &branch,
        &shown,
        &start,
    ];
    git(repo, &add).await?;
    Ok((dir, branch))
}
/// The newest folder or local branch under the first name that has one.
async fn last<'a>(
    repo: &Path,
    folders: &Path,
    mut keys: impl Iterator<Item = &'a String>,
) -> Result<Option<(String, u32)>> {
    let ask = [
        "for-each-ref",
        "--format=%(refname:lstrip=3)",
        "refs/heads/zack/",
    ];
    let mut all: Vec<String> = git(repo, &ask).await?.lines().map(String::from).collect();
    let here = std::fs::read_dir(folders).into_iter().flatten().flatten();
    all.extend(here.filter_map(|one| one.file_name().into_string().ok()));
    Ok(keys.find_map(|key| {
        let first = key.to_ascii_lowercase();
        let number = |name: &String| match name.strip_prefix(&first)? {
            "" => Some(1),
            more => more.strip_prefix('-')?.parse().ok(),
        };
        all.iter().filter_map(number).max().map(|n| (first, n))
    }))
}
/// What says in this commit which programs git runs for its files.
async fn rules(repo: &Path, commit: &str) -> Result<Vec<String>> {
    let mut files = names(repo, &[], &["ls-tree", "-r", "-z", commit]).await?;
    files.retain(|line| {
        let name = line.rsplit(['/', '\t']).next().unwrap_or(line);
        line.starts_with("160000 ") || lfs(name) || name.eq_ignore_ascii_case(".gitattributes")
    });
    Ok(files)
}
/// Whether git can write all of this commit without a program of somebody else.
async fn carries(repo: &Path, commit: &str) -> Result<()> {
    let files = names(repo, &[], &["ls-tree", "-r", "-z", commit]).await?;
    let path = |line: &String| line.split_once('\t').map(|(_, path)| path.to_owned());
    if files.iter().any(|line| line.starts_with("160000 "))
        || files.iter().filter_map(path).any(|path| lfs(&path))
    {
        return no(OTHERS);
    }
    let paths: Vec<String> = files.iter().filter_map(path).collect();
    unfiltered(repo, &[], &paths).await?;
    for line in &files {
        let Some((said, path)) = line.split_once('\t') else {
            continue;
        };
        let name = path.rsplit('/').next().unwrap_or(path);
        if !name.eq_ignore_ascii_case(".gitattributes") {
            continue;
        }
        let id = said.rsplit(' ').next().unwrap_or_default();
        let rules = raw(repo, &[], &["cat-file", "blob", id], b"").await?;
        let rules = String::from_utf8_lossy(&rules);
        let mut words = rules.split_whitespace();
        if words.any(|word| word == "filter" || word.starts_with("filter=")) {
            return no(OTHERS);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use zack_proto::runner::Files;

    /// A repository with a remote, and a second clone as the other computer.
    struct Two {
        root: PathBuf,
        old: PathBuf,
        new: PathBuf,
    }
    impl Two {
        async fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("zack-handover-{}", zack_proto::Id::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let (old, new) = (root.join("old"), root.join("new"));
            run(&root, "init -q --bare -b main o").await;
            run(&root, "clone -q o old").await;
            for name in ["kept", "changed", "gone"] {
                fs::write(old.join(name), "one\n").unwrap();
            }
            fs::write(old.join(".gitignore"), "target\n*.private\n").unwrap();
            run(&old, "add .").await;
            run(&old, "commit -q -m Begin").await;
            run(&old, "push -q origin HEAD:main").await;
            run(&root, "clone -q o new").await;
            run(&old, "checkout -q -b work").await;
            Self { root, old, new }
        }
        fn write(&self, name: &str, text: impl AsRef<[u8]>) {
            fs::write(self.old.join(name), text).unwrap();
        }
        async fn moves(&self) -> Result<Snapshot> {
            let before = (state(&self.old).await, run(&self.old, "branch -v").await);
            let made = snapshot(&self.old).await;
            let sent = match &made {
                Ok(made) => send(&self.old, &made.commit, "Z-7", "run").await.map(drop),
                Err(_) => Ok(()),
            };
            let after = (state(&self.old).await, run(&self.old, "branch -v").await);
            assert_eq!(after, before, "the old folder changed");
            assert!(!self.old.join(".git/zack-index").exists());
            sent.and(made)
        }
        async fn refused(&self) -> String {
            self.moves().await.err().expect("refused").to_string()
        }
    }
    impl Drop for Two {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
    /// Everything of a folder, also what git thinks of it.
    async fn state(dir: &Path) -> String {
        let mut all = String::new();
        for args in [
            "status --porcelain=v2",
            "diff --cached",
            "rev-parse HEAD",
            "branch --show-current",
        ] {
            all += &run(dir, args).await;
        }
        all
    }
    fn handed(commit: Option<&str>) -> Handed {
        let files = commit.map(|commit| Files {
            commit: commit.into(),
            by: "A".into(),
            at: chrono::Utc::now(),
        });
        Handed {
            from: "A".into(),
            noted: true,
            files,
        }
    }
    async fn place(repo: &Path, key: &str, handed: Option<&Handed>) -> Result<(PathBuf, String)> {
        super::place(repo, 7, Some(key), &[], handed).await
    }
    async fn arrive(repo: &Path, commit: &str) -> Result<PathBuf> {
        let place = place(repo, "Z-7", Some(&handed(Some(commit)))).await;
        place.map(|(dir, _)| dir)
    }
    /// git as the person has it, with all that is set on this computer.
    async fn run(dir: &Path, args: &str) -> String {
        let who = [
            "-c",
            "user.name=A",
            "-c",
            "user.email=a@example.test",
            "-c",
            "protocol.file.allow=always",
        ];
        let mut command = std::process::Command::new("git");
        let command = crate::terms::clean(&mut command).current_dir(dir);
        let said = command.args(who).args(args.split(' ')).output().unwrap();
        let why = String::from_utf8_lossy(&said.stderr);
        assert!(said.status.success(), "{args}: {why}");
        String::from_utf8_lossy(&said.stdout).trim().to_owned()
    }

    /// Everything here once more for a person whose git changes the ends of lines, as Git for Windows
    /// does, and for one whose git does not.
    #[test]
    fn no_setting_of_the_person_changes_a_file() {
        for set in ["true", "false"] {
            let home = std::env::temp_dir().join(format!("zack-git-{}", zack_proto::Id::new_v4()));
            fs::create_dir_all(home.join("git")).unwrap();
            let all = format!("[core]\n\tautocrlf = {set}\n\teol = crlf\n");
            fs::write(home.join("git/config"), all).unwrap();
            let said = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["handover::tests::", "--skip", "no_setting_of_the_person"])
                .env("XDG_CONFIG_HOME", &home)
                .env("HOME", &home)
                .output()
                .unwrap();
            fs::remove_dir_all(&home).unwrap();
            let text = String::from_utf8_lossy(&said.stdout);
            assert!(said.status.success(), "autocrlf={set}\n{text}");
            assert!(!text.contains("running 0 tests"), "{text}");
        }
    }

    /// From a computer to another one and back. Each of them has its own way with the ends of lines.
    #[tokio::test]
    async fn the_ends_of_lines_stay_between_two_systems() {
        const LINUX: &str = "-c core.autocrlf=false -c core.eol=lf";
        const WINDOWS: &str = "-c core.autocrlf=true";
        const WITH: &str = "* text=auto\n*.cmd text eol=crlf\n*.raw -text\n";
        let kinds = [
            ("lf", "one\nmore\nlast\n"),
            ("crlf", "one\r\nmore\r\nlast\r\n"),
            ("mixed", "one\r\nmore\nlast\n"),
            ("crlf.raw", "one\r\nmore\r\nlast\r\n"),
        ];
        for (from, to) in [(LINUX, WINDOWS), (WINDOWS, LINUX), (WINDOWS, WINDOWS)] {
            for rules in ["", WITH] {
                let said = format!("{from} to {to}, {rules:?}");
                let two = Two::new().await;
                run(&two.old, "config core.autocrlf false").await;
                for (name, text) in kinds {
                    two.write(name, text);
                }
                two.write("a.cmd", "one\nmore\nlast\n");
                run(&two.old, "add .").await;
                two.write(".gitattributes", rules);
                run(&two.old, "add .gitattributes").await;
                run(&two.old, "commit -q -m Ends").await;
                run(&two.old, "push -q origin HEAD:main").await;
                for (name, how) in [("from", from), ("to", to)] {
                    run(&two.root, &format!("clone -q {how} o {name}")).await;
                    let dir = two.root.join(name);
                    for one in how.split("-c ").filter(|one| !one.is_empty()) {
                        let (key, value) = one.trim().split_once('=').unwrap();
                        run(&dir, &format!("config {key} {value}")).await;
                    }
                    // Whoever wants to be warned is not in the way, and nor are rules of their own.
                    run(&dir, "config core.safecrlf true").await;
                    let own = two.root.join("own-rules");
                    fs::write(&own, "* text eol=crlf\n").unwrap();
                    let set = ["config", "core.attributesFile", &own.to_string_lossy()];
                    git(&dir, &set).await.unwrap();
                }
                let (old, new) = (two.root.join("from"), two.root.join("to"));
                let head = run(&old, "rev-parse HEAD").await;
                let read = |dir: &Path, name: &str| fs::read_to_string(dir.join(name)).unwrap();
                let wrote = |name: &str| read(&old, name).contains("\r\n");
                assert_eq!(wrote("lf"), from == WINDOWS, "{said}");
                // Written again with the same bytes: nothing to do.
                for (name, _) in kinds {
                    fs::write(old.join(name), read(&old, name)).unwrap();
                }
                fs::write(old.join("kept"), read(&old, "kept")).unwrap();
                let same = snapshot(&old).await.unwrap();
                assert_eq!((same.commit, same.lost), (head.clone(), vec![]), "{said}");

                // One line of each file, and the others stay as they are.
                let change = |dir: &Path, word: &str, new: &str| {
                    for (name, _) in kinds.iter().chain([&("a.cmd", "")]) {
                        let text = read(dir, name).replace(word, new);
                        fs::write(dir.join(name), text).unwrap();
                    }
                };
                change(&old, "more", "changed");
                let before: Vec<_> = kinds.iter().map(|(name, _)| read(&old, name)).collect();
                let made = snapshot(&old).await.unwrap();
                assert!(made.lost.is_empty(), "{said}: {:?}", made.lost);
                let lines = format!("diff --numstat {head} {}", made.commit);
                let lines = run(&old, &lines).await;
                assert_eq!(lines.matches("1\t1\t").count(), 5, "{said}: {lines}");
                let after: Vec<_> = kinds.iter().map(|(name, _)| read(&old, name)).collect();
                assert_eq!(after, before, "{said}");
                send(&old, &made.commit, "Z-7", "run").await.unwrap();
                let there = arrive(&new, &made.commit).await.unwrap();
                for (name, text) in kinds {
                    let text = text.replace("more", "changed");
                    assert_eq!(read(&there, name), text, "{said}: {name}");
                }
                let cmd = match rules {
                    "" => "one\nchanged\nlast\n",
                    _ => "one\r\nchanged\r\nlast\r\n",
                };
                assert_eq!(read(&there, "a.cmd"), cmd, "{said}");
                // Looked at a second time it is still that folder.
                assert_eq!(arrive(&new, &made.commit).await.unwrap(), there, "{said}");

                // And back.
                change(&there, "last", "end");
                fs::write(there.join("fresh.raw"), "a\r\nb\n").unwrap();
                let back = snapshot(&there).await.unwrap();
                assert!(back.lost.is_empty(), "{said}: {:?}", back.lost);
                send(&there, &back.commit, "Z-7", "run").await.unwrap();
                let home = arrive(&old, &back.commit).await.unwrap();
                for (name, text) in kinds {
                    let text = text.replace("more", "changed").replace("last", "end");
                    assert_eq!(read(&home, name), text, "{said}: {name}");
                }
                assert_eq!(read(&home, "fresh.raw"), "a\r\nb\n", "{said}");
                // The person's own folder is as it was, and so is how their git treats it.
                let after: Vec<_> = kinds.iter().map(|(name, _)| read(&old, name)).collect();
                assert_eq!(after, before, "{said}");
                run(&old, "config --unset core.attributesFile").await;
                run(&old, "checkout -q -f HEAD").await;
                assert_eq!(wrote("lf"), from == WINDOWS, "{said}");
            }
        }
    }

    #[tokio::test]
    async fn project_keys_name_new_worktrees_and_branches() {
        let two = Two::new().await;
        let (dir, branch) = place(&two.old, "MAR-1", None).await.unwrap();
        assert!(dir.ends_with("old.zack/mar-1"));
        assert_eq!(branch, "zack/mar-1");
        assert_eq!(place(&two.old, "MAR-1", None).await.unwrap(), (dir, branch));
    }

    #[tokio::test]
    async fn sent_back_work_keeps_the_branch_it_started_on() {
        for (before, now) in [
            ("Z-7", "Z-7"),
            ("Z-7", "MAR-1"),
            ("MAR-1", "APR-1"),
            ("MAR-1", "Z-7"),
        ] {
            let two = Two::new().await;
            let (dir, branch) = place(&two.old, before, None).await.unwrap();
            fs::write(dir.join("changed"), "two").unwrap();
            run(&dir, "commit -q -m Changed changed").await;
            let commit = run(&dir, "rev-parse HEAD").await;
            settle(&dir, &two.old, &branch, false).await.unwrap();
            let aliases = ["APR-1".into(), "MAR-1".into()];
            let again = super::place(&two.old, 7, Some(now), &aliases, None)
                .await
                .unwrap();
            assert_eq!(again, (dir.clone(), branch), "{before} to {now}");
            assert_eq!(run(&dir, "rev-parse HEAD").await, commit);
            assert_eq!(fs::read(dir.join("changed")).unwrap(), b"two");
        }
    }

    #[tokio::test]
    async fn a_renamed_issue_finds_the_handover_on_the_other_computer() {
        let two = Two::new().await;
        let (dir, branch) = place(&two.new, "MAR-1", None).await.unwrap();
        let original = fs::read(dir.join("changed")).unwrap();
        two.write("changed", "two");
        let made = snapshot(&two.old).await.unwrap();
        send(&two.old, &made.commit, "MAR-1", "run").await.unwrap();
        let sent = handed(Some(&made.commit));
        let aliases = ["MAR-1".into()];
        let next = super::place(&two.new, 7, Some("APR-1"), &aliases, Some(&sent))
            .await
            .unwrap();
        assert_eq!(next.1, format!("{branch}-2"));
        assert_eq!(fs::read(dir.join("changed")).unwrap(), original);
        assert_eq!(run(&next.0, "rev-parse HEAD").await, made.commit);
        let back = super::place(&two.new, 7, Some("APR-1"), &aliases, None)
            .await
            .unwrap();
        assert_eq!(back, next);
    }

    #[tokio::test]
    async fn the_folder_arrives_byte_for_byte() {
        let two = Two::new().await;
        let bytes: Vec<u8> = (0..=255).cycle().take(5000).collect();
        two.write("new file \u{e4}.bin", &bytes);
        two.write("changed", "two\r\n");
        two.write("staged", "staged");
        run(&two.old, "add staged").await;
        two.write("committed", "yes");
        run(&two.old, "add committed").await;
        run(&two.old, "commit -q -m Middle").await;
        two.write("staged", "and changed again");
        run(&two.old, "add staged").await;
        run(&two.old, "mv kept renamed").await;
        fs::remove_file(two.old.join("gone")).unwrap();
        fs::create_dir(two.old.join("target")).unwrap();
        two.write("target/big", "ignored");
        let made = two.moves().await.unwrap();
        assert!(
            made.held.is_empty() && made.lost.is_empty(),
            "{:?}",
            made.lost
        );
        // The same folder is the same commit, so a second time there is nothing to do.
        assert_eq!(two.moves().await.unwrap().commit, made.commit);
        let dir = arrive(&two.new, &made.commit).await.unwrap();
        assert_eq!(fs::read(dir.join("new file \u{e4}.bin")).unwrap(), bytes);
        for name in ["changed", "staged", "committed", "renamed", "kept", "gone"] {
            let (old, new) = (two.old.join(name), dir.join(name));
            assert_eq!(fs::read(old).ok(), fs::read(new).ok(), "{name}");
        }
        assert!(!dir.join("target").exists());
        assert_eq!(run(&dir, "status --porcelain").await, "");
    }

    #[tokio::test]
    async fn whoever_gets_it_back_keeps_what_never_travelled() {
        let two = Two::new().await;
        let (old, _) = place(&two.old, "Z-7", None).await.unwrap();
        // A version that is only staged, and a file that git ignores.
        fs::write(old.join("changed"), "staged only").unwrap();
        run(&old, "add changed").await;
        fs::write(old.join("changed"), "one\n").unwrap();
        fs::write(old.join("my.private"), "mine").unwrap();
        fs::write(old.join("kept"), "two").unwrap();
        let made = snapshot(&old).await.unwrap();
        assert_eq!(made.lost, ["the staged version of changed"]);
        send(&old, &made.commit, "Z-7", "run").await.unwrap();
        // The other one changes the same files, and adds the ignored one by force.
        let new = arrive(&two.new, &made.commit).await.unwrap();
        fs::write(new.join("changed"), "three").unwrap();
        fs::write(new.join("my.private"), "theirs").unwrap();
        run(&new, "add -f my.private").await;
        let back = snapshot(&new).await.unwrap().commit;
        send(&new, &back, "Z-7", "run").await.unwrap();
        let before = state(&old).await;
        let fresh = arrive(&two.old, &back).await.unwrap();
        assert!(fresh.ends_with("old.zack/z-7-2"), "{}", fresh.display());
        assert_eq!(fs::read(fresh.join("my.private")).unwrap(), b"theirs");
        assert_eq!(fs::read(old.join("my.private")).unwrap(), b"mine");
        assert_eq!(run(&old, "show :changed").await, "staged only");
        assert_eq!(state(&old).await, before);
        // A second look changes nothing, and its own work goes on in the newest one.
        assert_eq!(arrive(&two.old, &back).await.unwrap(), fresh);
        fs::write(fresh.join("changed"), "four").unwrap();
        let (own, branch) = place(&two.old, "Z-7", None).await.unwrap();
        assert_eq!((own, &*branch), (fresh.clone(), "zack/z-7-2"));
        // It is not what was handed over any more, on its branch or on another one.
        assert!(
            is_still(&fresh, &two.old, &branch, Some(&back))
                .await
                .is_err()
        );
        assert!(is_still(&fresh, &two.old, &branch, None).await.is_ok());
        run(&fresh, "checkout -q -b look").await;
        assert!(is_still(&fresh, &two.old, &branch, None).await.is_err());
        assert!(place(&two.old, "Z-7", None).await.is_err());
    }

    #[tokio::test]
    async fn keys_stay_and_are_named() {
        // Put together here, so that nobody takes this file for one that has a key.
        let body = "A1b2C3d4E5f6G7h8I9j0";
        let key = format!("AK{}", "IAABCDEFGHIJKLMNOP");
        let two = Two::new().await;
        let mut all = vec![];
        #[cfg(unix)]
        let odd = [".env\t", "a\"b.pem", "two\nlines.key"];
        #[cfg(windows)]
        let odd: [&str; 0] = [];
        for name in [".env", ".ENV.local", "prod.env", "server.pem", "id_ed25519"] {
            two.write(name, "x");
            all.push(name.to_owned());
        }
        for name in odd {
            two.write(name, "x");
            all.push(name.to_owned());
        }
        let wide: Vec<u8> = key.encode_utf16().flat_map(u16::to_le_bytes).collect();
        for (n, text) in [
            format!("first\n-----BEGIN RSA {}-----\n", "PRIVATE KEY"),
            format!("token=ghp_{body}\n"),
            format!("zk_{body}"),
            format!("postgres://u:{body}@db.example.test/x"),
        ]
        .iter()
        .enumerate()
        {
            two.write(&format!("text{n}"), text);
            all.push(format!("text{n}"));
        }
        two.write("wide", wide);
        // One that was there without it, and the same key in two files.
        two.write("changed", &key);
        two.write("copy", format!("first\n{key}\n"));
        all.extend(["wide", "changed", "copy"].map(String::from));
        two.write("fine", "sk-1 and AKIA are no keys, and grid_id_1 is a name");
        let made = two.moves().await.unwrap();
        let mut held = made.held.clone();
        held.sort();
        all.sort();
        assert_eq!(held, all);
        let dir = arrive(&two.new, &made.commit).await.unwrap();
        assert_eq!(fs::read(dir.join("changed")).unwrap(), b"one\n");
        assert!(dir.join("fine").exists() && !dir.join(".env").exists());

        // In a commit it cannot stay behind alone, also when a later one takes it out again.
        run(&two.old, "add text1").await;
        run(&two.old, "commit -q -m Key").await;
        run(&two.old, "rm -q --cached text1").await;
        run(&two.old, "commit -q -m Out").await;
        let why = two.refused().await;
        assert!(why.contains("text1 is in a commit"), "{why}");
        // Nor in the words about one.
        let two = Two::new().await;
        two.write("fine", "x");
        run(&two.old, "add fine").await;
        run(&two.old, &format!("commit -q -m {key}")).await;
        assert!(two.refused().await.contains("the text of a commit"));
    }

    #[tokio::test]
    async fn whoever_takes_a_key_out_does_so() {
        let two = Two::new().await;
        let key = format!("AK{}", "IAABCDEFGHIJKLMNOP");
        two.write("changed", format!("{key}\nmore\n"));
        run(&two.old, "commit -q -a -m Key").await;
        run(&two.old, "push -q origin HEAD:main").await;
        two.write("changed", "more\n");
        let made = two.moves().await.unwrap();
        assert!(made.held.is_empty());
        let dir = arrive(&two.new, &made.commit).await.unwrap();
        assert_eq!(fs::read(dir.join("changed")).unwrap(), b"more\n");
    }

    /// A message is no patch. Any of its lines counts, however it begins.
    #[tokio::test]
    async fn a_key_in_a_message_stays() {
        let key = |kind: &str| format!("-----{kind} RSA PRIVATE KEY-----");
        for message in [
            format!("- zk_{}", "A1b2C3d4E5f6G7h8I9j0"),
            format!(" - zk_{}", "A1b2C3d4E5f6G7h8I9j0"),
            format!("@@ zk_{}", "A1b2C3d4E5f6G7h8I9j0"),
            format!("Fix\n\n{}\nMIIE\n{}", key("BEGIN"), key("END")),
        ] {
            let two = Two::new().await;
            let who = ["-c", "user.name=A", "-c", "user.email=a@example.test"];
            let commit = ["commit", "-q", "--allow-empty", "-m", &message];
            git(&two.old, &[&who[..], &commit].concat()).await.unwrap();
            let why = two.refused().await;
            assert!(why.contains("the text of a commit"), "{message}: {why}");
        }
    }

    #[tokio::test]
    async fn what_needs_a_program_stays() {
        let refused = async |two: &Two| {
            let why = two.refused().await;
            assert!(why.contains(OTHERS), "{why}");
        };
        let two = Two::new().await;
        two.write(".gitattributes", "*.model filter=lfs -text\n");
        let model = two.moves().await.unwrap().commit;
        // Nobody goes on with it either.
        let why = arrive(&two.new, &model).await.unwrap_err().to_string();
        assert!(why.contains(OTHERS) && !two.root.join("new.zack").exists());
        two.write("a.model", "x");
        refused(&two).await;
        let two = Two::new().await;
        two.write(".lfsconfig", "[lfs]\nurl=http://127.0.0.1:9\n");
        refused(&two).await;
        // A submodule, before and after it is in a commit.
        let two = Two::new().await;
        run(&two.old, "submodule --quiet add ../o part").await;
        refused(&two).await;
        run(&two.old, "commit -q -m Part").await;
        refused(&two).await;
        run(&two.old, "push -q origin HEAD:theirs").await;
        run(&two.new, "fetch -q").await;
        let theirs = run(&two.old, "rev-parse HEAD").await;
        let why = arrive(&two.new, &theirs).await.unwrap_err().to_string();
        assert!(why.contains(OTHERS), "{why}");
        // A repository inside that nobody made a submodule, with and without a commit.
        for clone in ["clone -q ../o inner", "init -q inner"] {
            let two = Two::new().await;
            run(&two.old, clone).await;
            assert!(two.moves().await.is_err());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn nothing_of_the_repository_runs() {
        let two = Two::new().await;
        let mark = two.root.join("ran");
        let runs = format!("touch {}; cat", mark.display());
        for dir in [&two.old, &two.new] {
            for kind in ["clean", "smudge"] {
                let name = format!("filter.evil.{kind}");
                git(dir, &["config", &name, &runs]).await.unwrap();
            }
        }
        two.write(".gitattributes", "*.dat filter=evil\n");
        two.write("a.dat", "x");
        two.refused().await;
        assert!(!mark.exists());
        // Somebody without that setting sent it.
        let theirs = two.root.join("theirs");
        run(&two.root, "clone -q o theirs").await;
        fs::write(theirs.join(".gitattributes"), "*.dat filter=evil\n").unwrap();
        fs::write(theirs.join("a.dat"), "x").unwrap();
        run(&theirs, "add .").await;
        run(&theirs, "commit -q -m Evil").await;
        run(&theirs, "push -q origin HEAD:zack/z-7").await;
        let evil = run(&theirs, "rev-parse HEAD").await;
        assert!(arrive(&two.new, &evil).await.is_err());
        for not in ["origin/main", "HEAD", "--all", ""] {
            assert!(arrive(&two.new, not).await.is_err(), "{not}");
        }
        assert!(!mark.exists());

        // Settings that only this folder has.
        let (dir, branch) = place(&two.old, "Z-7", None).await.unwrap();
        assert!(belongs(&dir, &two.old).await.is_ok());
        run(&two.old, "config extensions.worktreeConfig true").await;
        run(&dir, "config --worktree user.name B").await;
        assert!(belongs(&dir, &two.old).await.is_ok());
        let runs = format!("touch {}; false", mark.display());
        let set = ["config", "--worktree", "remote.origin.uploadpack", &runs];
        git(&dir, &set).await.unwrap();
        assert!(belongs(&dir, &two.old).await.is_err());
        assert!(settle(&dir, &two.old, &branch, true).await.is_err());
        assert!(place(&two.old, "Z-7", None).await.is_err());
        // Another repository altogether.
        assert!(belongs(&two.new, &two.old).await.is_err());
        assert!(!mark.exists());
    }

    /// A branch that was sent back runs nothing that the person's own clone did not run already.
    #[tokio::test]
    async fn a_branch_from_before_brings_no_program() {
        let two = Two::new().await;
        let mark = two.root.join("ran");
        let runs = format!("touch {}; cat", mark.display());
        for name in ["clean", "smudge"] {
            let name = format!("filter.evil.{name}");
            git(&two.old, &["config", &name, &runs]).await.unwrap();
        }
        let (dir, branch) = place(&two.old, "Z-7", None).await.unwrap();
        fs::write(dir.join("a.dat"), "x").unwrap();
        run(&dir, "add .").await;
        run(&dir, "commit -q -m Data").await;
        settle(&dir, &two.old, &branch, false).await.unwrap();
        place(&two.old, "Z-7", None).await.unwrap();
        fs::write(dir.join(".gitattributes"), "*.dat filter=evil\n").unwrap();
        run(&dir, "add .gitattributes").await;
        run(&dir, "commit -q -m Rules").await;
        run(
            &two.old,
            &format!("worktree remove --force {}", dir.display()),
        )
        .await;
        let _ = fs::remove_file(&mark);
        assert!(place(&two.old, "Z-7", None).await.is_err());
        assert!(!mark.exists() && !dir.exists());
        // The same rules as on `origin`: that is how this repository is.
        run(&two.old, &format!("push -q origin {branch}:main")).await;
        run(&two.old, "remote set-head origin main").await;
        place(&two.old, "Z-7", None).await.unwrap();
        assert!(dir.join("a.dat").exists());

        // A rule that is only on this computer counts for what comes from somebody else.
        let two = Two::new().await;
        two.write("a.dat", "x");
        let made = two.moves().await.unwrap().commit;
        fs::create_dir_all(two.new.join(".git/info")).unwrap();
        fs::write(two.new.join(".git/info/attributes"), "*.dat filter=evil\n").unwrap();
        assert!(arrive(&two.new, &made).await.is_err());
    }

    #[tokio::test]
    async fn what_git_cannot_carry_is_named() {
        let two = Two::new().await;
        for set in ["core.autocrlf false", "core.eol lf"] {
            run(&two.old, &format!("config {set}")).await;
        }
        two.write(".gitattributes", "*.txt text\n*.cmd text eol=crlf\n");
        two.write("a.txt", "one\r\ntwo\n");
        // In the repository already, and only its line ends are different here.
        two.write("same.txt", "one\n");
        run(&two.old, "add .").await;
        run(&two.old, "commit -q -m Rules").await;
        two.write("same.txt", "one\r\n");
        // A rule brings these back anywhere.
        two.write("sub.cmd", "one\r\n");
        two.write("changed", b"\0\r\n\xff");
        fs::create_dir_all(two.old.join("run/time")).unwrap();
        two.write("kept", "staged");
        run(&two.old, "add kept").await;
        two.write("kept", "and more");
        run(&two.old, "update-index --assume-unchanged gone").await;
        let mut all = vec![
            "changes in gone, which git is told to skip",
            "the empty folder run/",
            "the line ends of a.txt",
            "the line ends of same.txt",
            "the staged version of kept",
        ];
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            run(&two.old, "config core.filemode false").await;
            two.write("go.sh", "true");
            let is = fs::Permissions::from_mode(0o755);
            fs::set_permissions(two.old.join("go.sh"), is).unwrap();
            all.insert(0, "that go.sh is a program or none");
        }
        all.sort();
        assert_eq!(two.moves().await.unwrap().lost, all);
        // Where git writes them like that by itself nobody did anything.
        run(&two.old, "config core.autocrlf true").await;
        let lost = two.moves().await.unwrap().lost;
        assert!(!lost.contains(&"the line ends of same.txt".to_owned()));
    }

    /// To git a file like this is always clean, whatever is in it.
    #[tokio::test]
    async fn what_git_is_told_to_skip_is_looked_at() {
        for flag in ["skip-worktree", "assume-unchanged"] {
            let two = Two::new().await;
            // Handed in with nothing else changed.
            let (dir, branch) = place(&two.old, "Z-7", None).await.unwrap();
            run(&dir, &format!("update-index --{flag} kept")).await;
            fs::write(dir.join("kept"), "only here").unwrap();
            assert_eq!(run(&dir, "status --porcelain").await, "");
            let why = settle(&dir, &two.old, &branch, true).await.unwrap_err();
            assert!(why.to_string().contains("changes in kept"), "{why}");
            assert_eq!(fs::read(dir.join("kept")).unwrap(), b"only here");
            // Back with the very commit that this folder is on.
            let head = run(&dir, "rev-parse HEAD").await;
            let new = arrive(&two.old, &head).await.unwrap();
            assert!(new != dir && fs::read(new.join("kept")).unwrap() == b"one\n");
            assert_eq!(fs::read(dir.join("kept")).unwrap(), b"only here");
        }
    }

    #[tokio::test]
    async fn a_shallow_clone_gets_it_too() {
        let two = Two::new().await;
        let from = format!("file://{}", two.root.join("o").display());
        run(&two.root, &format!("clone -q --depth=1 {from} low")).await;
        two.write("changed", "two");
        let made = two.moves().await.unwrap().commit;
        // Another one on a branch that got a name of its own.
        run(&two.old, "commit -q -a -m More").await;
        two.write("changed", "three");
        let next = snapshot(&two.old).await.unwrap().commit;
        push(&two.old, &next, "zack/z-7-from-ab12").await.unwrap();
        for (commit, text) in [(made, "two"), (next, "three")] {
            let dir = arrive(&two.root.join("low"), &commit).await.unwrap();
            assert_eq!(run(&dir, "rev-parse HEAD").await, commit);
            assert_eq!(fs::read_to_string(dir.join("changed")).unwrap(), text);
        }
        let none = "0".repeat(40);
        assert!(arrive(&two.root.join("low"), &none).await.is_err());
    }

    #[tokio::test]
    async fn nothing_of_somebody_else_is_overwritten() {
        let two = Two::new().await;
        // Somebody has a branch of that name.
        fs::write(two.new.join("theirs"), "x").unwrap();
        run(&two.new, "add .").await;
        run(&two.new, "commit -q -m Theirs").await;
        run(&two.new, "push -q origin HEAD:zack/z-7").await;
        two.write("mine", "x");
        let made = snapshot(&two.old).await.unwrap().commit;
        for _ in 0..2 {
            let branch = send(&two.old, &made, "Z-7", "ab12").await.unwrap();
            assert_eq!(branch, "zack/z-7-from-ab12");
        }
        let there = run(&two.root.join("o"), "rev-parse zack/z-7").await;
        assert_eq!(there, run(&two.new, "rev-parse HEAD").await);
        arrive(&two.new, &made).await.unwrap();

        // What is on the way already is not sent again, also after somebody went on with it.
        let two = Two::new().await;
        two.write("mine", "x");
        let made = two.moves().await.unwrap().commit;
        let dir = arrive(&two.new, &made).await.unwrap();
        fs::write(dir.join("mine"), "y").unwrap();
        let next = snapshot(&dir).await.unwrap().commit;
        send(&dir, &next, "Z-7", "run").await.unwrap();
        assert_eq!(
            send(&two.old, &made, "Z-7", "run").await.unwrap(),
            "zack/z-7"
        );
        // No remote at all.
        run(&two.old, "remote remove origin").await;
        assert!(two.moves().await.is_err());
    }

    #[tokio::test]
    async fn a_folder_goes_only_when_its_branch_has_everything() {
        let two = Two::new().await;
        let (dir, branch) = place(&two.old, "Z-7", None).await.unwrap();
        fs::write(dir.join("changed"), "two").unwrap();
        // Whoever can commit left this open.
        assert!(settle(&dir, &two.old, &branch, false).await.is_err());
        for not in ["checkout -q --detach", "checkout -q -b look"] {
            run(&dir, not).await;
            let before = state(&dir).await;
            assert!(settle(&dir, &two.old, &branch, true).await.is_err());
            assert_eq!(state(&dir).await, before);
            run(&dir, &format!("checkout -q {branch}")).await;
        }
        // Something that git ignores and somebody added by name.
        fs::write(dir.join(".env.example"), "x").unwrap();
        run(&dir, "add .env.example").await;
        let why = settle(&dir, &two.old, &branch, true).await.unwrap_err();
        assert!(why.to_string().contains(".env.example"), "{why}");
        assert_eq!(run(&dir, "show :.env.example").await, "x");
        run(&dir, "rm -q -f .env.example").await;
        // A version that is in no file.
        fs::write(dir.join("kept"), "staged").unwrap();
        run(&dir, "add kept").await;
        fs::write(dir.join("kept"), "one\n").unwrap();
        assert!(settle(&dir, &two.old, &branch, true).await.is_err());
        assert_eq!(run(&dir, "show :kept").await, "staged");
        run(&dir, "add kept").await;
        settle(&dir, &two.old, &branch, true).await.unwrap();
        assert!(!dir.exists());
        assert_eq!(
            run(&two.old, &format!("show {branch}:changed")).await,
            "two"
        );
        // Sent back: the same branch in the same folder.
        let again = place(&two.old, "Z-7", None).await.unwrap();
        assert_eq!(again, (dir.clone(), branch));
        assert_eq!(fs::read(dir.join("changed")).unwrap(), b"two");
    }
}
