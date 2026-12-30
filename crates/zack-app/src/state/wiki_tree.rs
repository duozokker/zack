//! The page tree belongs to the workspace. Each page has its own editor.
use super::*;
use std::path::PathBuf;

const FOLD_OTHERS: bool = false;

pub(crate) struct Tree {
    file: Option<PathBuf>,
    open: HashSet<String>,
    pub fold_others: bool,
    way: Vec<String>,
    restoring: bool,
}

impl Tree {
    // Beside the replica, whose name already includes server, workspace and person.
    pub fn read(file: Option<PathBuf>) -> Self {
        let saved = file
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let restoring = saved.is_some();
        let (open, fold_others) = saved.unwrap_or_else(|| (HashSet::new(), FOLD_OTHERS));
        Self {
            file,
            open,
            fold_others,
            way: vec![],
            restoring,
        }
    }

    pub fn reopen(&self) -> Self {
        Self::read(self.file.clone())
    }

    fn save(&self) {
        if let Some(file) = &self.file
            && let Ok(bytes) = serde_json::to_vec(&(&self.open, self.fold_others))
        {
            let _ = std::fs::write(file, bytes);
        }
    }

    pub fn retain(&mut self, db: &Db) {
        // A live window starts empty, before the replica answers.
        if self.restoring && db.pages.is_empty() {
            return;
        }
        let keys: HashSet<_> = db.pages.iter().map(|p| p.key()).collect();
        let n = self.open.len();
        self.open.retain(|key| keys.contains(key.as_str()));
        if self.open.len() != n {
            self.save();
        }
    }

    pub fn rename(&mut self, from: &str, to: &str) {
        if self.open.remove(from) {
            self.open.insert(to.into());
        }
    }

    pub fn expanded(&self, page: &Page) -> bool {
        self.open.contains(page.key())
    }

    pub fn set(&mut self, key: &str, open: bool) {
        let changed = if open {
            self.open.insert(key.to_owned())
        } else {
            self.open.remove(key)
        };
        if changed {
            self.save();
        }
    }

    /// Follow a move as well as a link. Receiving the same path again must
    /// leave a branch folded if the person closed it while reading.
    pub fn follow(&mut self, db: &Db, page: &str) {
        let mut way = vec![];
        let mut next = db.page(page);
        while let Some(p) = next {
            if way.iter().any(|key| key == p.key()) {
                break;
            }
            way.push(p.key().to_owned());
            next = p.parent.as_deref().and_then(|id| db.page(id));
        }
        if self.way != way {
            self.way = way;
            // The first page is selected automatically on startup. Keep saved folds.
            if !std::mem::take(&mut self.restoring) {
                self.show(self.fold_others);
            }
        }
    }

    pub fn show(&mut self, only: bool) {
        let mut changed = only;
        if only {
            self.open.clear();
        }
        for key in &self.way {
            changed |= self.open.insert(key.clone());
        }
        if changed {
            self.save();
        }
    }

    pub fn all(&mut self, db: &Db, open: bool) {
        self.open.clear();
        if open {
            let parents: HashSet<_> = db
                .pages
                .iter()
                .filter_map(|p| p.parent.as_deref())
                .collect();
            for p in db.pages.iter().filter(|p| parents.contains(p.id.as_str())) {
                self.open.insert(p.key().to_owned());
            }
        }
        self.save();
    }

    pub fn switch(&mut self) {
        self.fold_others = !self.fold_others;
        if self.fold_others {
            self.show(true);
        } else {
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fold_survives_the_automatic_selection_at_startup() {
        let file = std::env::temp_dir().join(format!("zack-tree-{}", uuid::Uuid::new_v4()));
        let db = demo::db();
        let mut tree = Tree::read(Some(file.clone()));
        tree.follow(&db, "payments");
        tree.all(&db, false);
        let mut tree = Tree::read(Some(file.clone()));
        tree.follow(&db, "payments");
        assert!(tree.open.is_empty());
        tree.follow(&db, "refunds");
        assert!(tree.open.contains("payments"));
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn only_branches_still_here_return_on_restart() {
        let file = std::env::temp_dir().join(format!("zack-tree-{}", uuid::Uuid::new_v4()));
        let mut tree = Tree::read(Some(file.clone()));
        assert!(!tree.fold_others);
        tree.switch();
        tree.set("payments", true);
        tree.set("gone", true);
        let mut tree = Tree::read(Some(file.clone()));
        tree.retain(&demo::db());
        let tree = Tree::read(Some(file.clone()));
        assert!(tree.fold_others);
        assert_eq!(tree.open, HashSet::from(["payments".into()]));
        std::fs::remove_file(file).unwrap();
    }
}
