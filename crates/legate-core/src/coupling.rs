//! How the worktrees of one plan touch each other: files several of them change, and pairs
//! whose changes conflict. The plan review and the Lead's finish report show it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ChangeSet;

/// A file changed in more than one worktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedFile {
    pub path: String,
    /// The worktrees that change it, in the order they were given.
    pub changes: Vec<String>,
}

/// Two worktrees whose changes cannot both be merged as they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub first: String,
    pub second: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Coupling {
    pub shared: Vec<SharedFile>,
    pub conflicts: Vec<Conflict>,
}

impl Coupling {
    pub fn is_empty(&self) -> bool {
        self.shared.is_empty() && self.conflicts.is_empty()
    }
}

/// Files changed in more than one of `changes`, sorted by path.
pub fn shared_files(changes: &[ChangeSet]) -> Vec<SharedFile> {
    let mut by_path: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for change in changes {
        for file in &change.files {
            let ids = by_path.entry(file.path.as_str()).or_default();
            if !ids.contains(&change.id) {
                ids.push(change.id.clone());
            }
        }
    }
    by_path
        .into_iter()
        .filter(|(_, ids)| ids.len() > 1)
        .map(|(path, changes)| SharedFile {
            path: path.to_string(),
            changes,
        })
        .collect()
}

/// Pairs of `changes` (in order) that change at least one file in common: the only pairs
/// that can conflict.
pub fn overlapping_pairs(changes: &[ChangeSet]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for (i, a) in changes.iter().enumerate() {
        for (j, b) in changes.iter().enumerate().skip(i + 1) {
            if a.files
                .iter()
                .any(|f| b.files.iter().any(|g| g.path == f.path))
            {
                pairs.push((i, j));
            }
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChangedFile;

    fn change(id: &str, files: &[&str]) -> ChangeSet {
        ChangeSet {
            id: id.into(),
            branch: format!("orch/{id}"),
            path: String::new(),
            files: files
                .iter()
                .map(|path| ChangedFile {
                    path: (*path).into(),
                    insertions: Some(1),
                    deletions: Some(0),
                })
                .collect(),
            insertions: 1,
            deletions: 0,
            name: None,
            setup: None,
            proof: None,
        }
    }

    #[test]
    fn shared_files_lists_only_files_two_or_more_worktrees_change() {
        let changes = [
            change("a", &["src/auth.rs", "README.md"]),
            change("b", &["src/auth.rs", "src/db.rs"]),
            change("c", &["src/db.rs", "src/auth.rs"]),
            change("d", &["docs/x.md"]),
        ];
        assert_eq!(
            shared_files(&changes),
            [
                SharedFile {
                    path: "src/auth.rs".into(),
                    changes: vec!["a".into(), "b".into(), "c".into()],
                },
                SharedFile {
                    path: "src/db.rs".into(),
                    changes: vec!["b".into(), "c".into()],
                },
            ]
        );
    }

    #[test]
    fn only_worktrees_sharing_a_file_are_paired() {
        let changes = [
            change("a", &["x"]),
            change("b", &["y"]),
            change("c", &["x", "y"]),
        ];
        assert_eq!(overlapping_pairs(&changes), [(0, 2), (1, 2)]);
        assert!(overlapping_pairs(&changes[..2]).is_empty());
    }
}
