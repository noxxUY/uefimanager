//! Backups on disk: one JSON file per set of entries, one folder per partition.

use crate::loadopt::LoadOption;
use crate::model::{Entry, State};
use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Saved {
    id: u16,
    in_order: bool,
    data: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Backup {
    pub title: String,
    /// Seconds since 1970, UTC.
    pub time: u64,
    /// Set for a backup of partition files: the partition GUID and its description.
    #[serde(default)]
    pub partition: Option<(String, String)>,
    #[serde(default)]
    entries: Vec<Saved>,
    #[serde(skip)]
    pub path: PathBuf,
}

pub fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digits: Option<Vec<u32>> = text.chars().map(|c| c.to_digit(16)).collect();
    let digits = digits?;
    (digits.len() % 2 == 0).then(|| digits.chunks(2).map(|c| (c[0] * 16 + c[1]) as u8).collect())
}

impl Backup {
    pub fn is_partition(&self) -> bool {
        self.partition.is_some()
    }

    pub fn state(&self) -> Result<State> {
        let entries = self
            .entries
            .iter()
            .map(|s| {
                Ok(Entry {
                    id: s.id,
                    in_order: s.in_order,
                    option: LoadOption::parse(&unhex(&s.data).context("The backup is damaged")?)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(State {
            entries,
            next: None,
        })
    }

    pub fn files(&self) -> PathBuf {
        self.path.with_extension("files")
    }

    pub fn delete(&self) -> Result<()> {
        if self.is_partition() && self.files().exists() {
            fs::remove_dir_all(self.files())?;
        }
        fs::remove_file(&self.path)?;
        Ok(())
    }
}

fn store(dir: &Path, mut backup: Backup) -> Result<Backup> {
    fs::create_dir_all(dir)?;
    let mut n = 0;
    backup.path = loop {
        let path = dir.join(format!("{}-{n}.json", backup.time));
        if !path.exists() && !path.with_extension("files").exists() {
            break path;
        }
        n += 1;
    };
    Ok(backup)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn save_entries(dir: &Path, title: &str, state: &State) -> Result<Backup> {
    let entries = state
        .entries
        .iter()
        .map(|e| {
            Ok(Saved {
                id: e.id,
                in_order: e.in_order,
                data: hex(&e.option.encode()?),
            })
        })
        .collect::<Result<_>>()?;
    let backup = store(
        dir,
        Backup {
            title: title.into(),
            time: now(),
            partition: None,
            entries,
            path: PathBuf::new(),
        },
    )?;
    fs::write(&backup.path, serde_json::to_vec_pretty(&backup)?)?;
    Ok(backup)
}

/// Copies every file of a partition. Returns the files that were in use.
pub fn save_files(
    dir: &Path,
    root: &Path,
    guid: String,
    place: String,
) -> Result<(Backup, Vec<PathBuf>)> {
    let backup = store(
        dir,
        Backup {
            title: "EFI partition files".into(),
            time: now(),
            partition: Some((guid, place)),
            entries: vec![],
            path: PathBuf::new(),
        },
    )?;
    let skipped = match crate::files::copy_tree(root, &backup.files()) {
        Ok(s) => s,
        Err(e) => {
            let _ = fs::remove_dir_all(backup.files());
            return Err(e);
        }
    };
    fs::write(&backup.path, serde_json::to_vec_pretty(&backup)?)?;
    Ok((backup, skipped))
}

/// Every readable backup, newest first.
pub fn list(dir: &Path) -> Vec<Backup> {
    let mut out: Vec<Backup> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|path| {
            let mut backup: Backup = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            backup.path = path;
            Some(backup)
        })
        .collect();
    out.sort_by(|a, b| (b.time, &b.path).cmp(&(a.time, &a.path)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::{System, demo::Demo};

    #[test]
    fn entries_and_files_survive() {
        let sys = Demo::new("test-backup").unwrap();
        let dir = sys.backup_dir().join("unit");
        let state = State::load(&sys).unwrap();
        save_entries(&dir, "One", &state).unwrap();
        save_entries(&dir, "Two", &state).unwrap();
        let part = &sys.partitions().unwrap()[0];
        let root = part.root.clone().unwrap();
        let (files, skipped) = save_files(&dir, &root, "g".into(), "p".into()).unwrap();
        assert!(skipped.is_empty());
        assert!(files.files().join("EFI/Microsoft/Boot/bootmgfw.efi").exists());
        let all = list(&dir);
        assert_eq!(all.len(), 3);
        let one = all.iter().find(|b| b.title == "One").unwrap();
        assert_eq!(one.state().unwrap().entries, state.entries);
        for b in &all {
            b.delete().unwrap();
        }
        assert!(list(&dir).is_empty());
        assert!(!files.files().exists());
    }
}
