//! Writes the files of `skill.export` below one directory and nowhere else.
use crate::{
    client::Reply,
    dir::Dir,
    door,
    error::{Error, Result},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path};
use zack_proto::Bundle;

pub const OPERATION: &str = "skill.export";

/// Checks every path, digest and existing link before the first byte is written. Returns the
/// reply without the file contents. Files of an earlier export that are not in this one stay.
pub fn write(reply: &Reply, dir: &Path) -> Result<Value> {
    let bundle: Bundle = reply.parse()?;
    check(&bundle)?;
    // Checked and created step by step from the file system root. From here on only its handle
    // counts. No link is followed above or below it.
    let root = Dir::export_root(dir)?;
    for file in &bundle.files {
        check_place(&root, &file.path)?;
    }
    // SKILL.md comes first in the bundle. Written last, it never names a missing reference.
    for file in bundle.files.iter().rev() {
        let (parents, name) = split(&file.path);
        let mut parent = root.clone();
        for part in parents {
            parent = parent.child_or_new(part, 0o777)?;
        }
        door::export(&parent, name, file.markdown.as_bytes())?;
    }
    let files: Vec<Value> = bundle
        .files
        .iter()
        .map(|f| json!({"path":f.path,"sha256":f.sha256}))
        .collect();
    Ok(
        json!({"data":{"through":bundle.through,"as_of":bundle.as_of,"out":root.path(),"files":files},
        "seq":reply.body["seq"]}),
    )
}

fn check(bundle: &Bundle) -> Result<()> {
    let refuse = |path: &str, why: &str| {
        Err(Error::invalid(format!(
            "The export has a file {path:?} {why}. Nothing was written."
        )))
    };
    let mut seen = HashSet::new();
    for file in &bundle.files {
        let plain = |part: &str| {
            !matches!(part, "" | "." | "..")
                && !part.contains(|c: char| c == '\\' || c.is_control())
        };
        if !file.path.split('/').all(plain) {
            return refuse(&file.path, "that does not stay inside the directory");
        }
        // Some file systems ignore case.
        if !seen.insert(file.path.to_lowercase()) {
            return refuse(&file.path, "twice");
        }
        if hex::encode(Sha256::digest(file.markdown.as_bytes())) != file.sha256 {
            return refuse(&file.path, "that does not match its SHA-256");
        }
    }
    Ok(())
}
/// The directories above a file, and its name.
fn split(relative: &str) -> (impl Iterator<Item = &str>, &str) {
    let (parents, name) = relative.rsplit_once('/').unwrap_or(("", relative));
    (parents.split('/').filter(|part| !part.is_empty()), name)
}
/// No entry between the root and the file is a link, and each has the right type.
fn check_place(root: &Dir, relative: &str) -> Result<()> {
    let (parents, name) = split(relative);
    let mut parent = root.clone();
    for part in parents {
        parent = match parent.child(part) {
            Err(e) if e.is_not_found() => return Ok(()),
            child => child?,
        };
    }
    parent.check_replaceable(name)
}
