//! What the app needs from the computer, with a real and a sample version.

pub mod demo;
pub mod windows;

use crate::loadopt::HardDrive;
use anyhow::Result;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Partition {
    pub disk: u32,
    pub hd: HardDrive,
    /// Whether this is an EFI system partition.
    pub esp: bool,
    /// Whether Windows is installed on the same disk.
    pub windows: bool,
    /// Where its files can be read, if it is accessible.
    pub root: Option<PathBuf>,
    pub letter: Option<char>,
    pub size: u64,
    pub free: u64,
}

impl Partition {
    pub fn place(&self) -> String {
        format!("Disk {}, partition {}", self.disk, self.hd.partition)
    }

    pub fn file(&self, path: &str) -> Option<PathBuf> {
        crate::files::inside(self.root.as_ref()?, path)
    }

    /// The path as the user knows it, with the drive letter when there is one.
    pub fn show(&self, path: &str) -> String {
        match self.letter {
            Some(l) => format!("{l}:{path}"),
            None => path.into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Place {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Ready,
    NotAdmin,
    LegacyBios,
}

pub trait System: Send + Sync {
    fn access(&self) -> Access;
    fn get(&self, name: &str) -> Result<Option<Vec<u8>>>;
    /// Writes a variable; empty data deletes it.
    fn set(&self, name: &str, data: &[u8]) -> Result<()>;
    fn entry_ids(&self) -> Result<Vec<u16>>;
    fn partitions(&self) -> Result<Vec<Partition>>;
    fn assign_letter(&self, partition: &Partition) -> Result<char>;
    fn remove_letter(&self, partition: &Partition) -> Result<()>;
    fn secure_boot(&self) -> bool;
    fn places(&self) -> Vec<Place>;
    fn backup_dir(&self) -> PathBuf;
    fn repair_windows(&self, partition: &Partition) -> Result<()>;
    /// Saves a copy of a boot database that Windows keeps open.
    fn export_bcd(&self, to: &std::path::Path) -> Result<()>;
    fn restart(&self, firmware_settings: bool) -> Result<()>;
    fn relaunch_as_admin(&self) -> Result<()>;
    fn is_demo(&self) -> bool {
        false
    }
}
