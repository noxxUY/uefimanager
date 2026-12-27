//! Copying boot files and checking that they are usable.

use anyhow::{Context as _, Result, bail};
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

pub fn list(path: &Path) -> Result<Vec<Item>> {
    let mut out: Vec<Item> = fs::read_dir(path)?
        .flatten()
        .filter_map(|e| {
            // Follow links so that shortcuts to folders open as folders.
            let meta = fs::metadata(e.path()).or_else(|_| e.metadata()).ok()?;
            Some(Item {
                name: e.file_name().into_string().ok()?,
                dir: meta.is_dir(),
                size: meta.len(),
            })
        })
        .collect();
    out.sort_by_key(|i| (!i.dir, i.name.to_lowercase()));
    Ok(out)
}

pub fn size_text(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.0} KB", b / 1024.),
        1_048_576..104_857_600 => format!("{:.1} MB", b / 1_048_576.),
        104_857_600..1_073_741_824 => format!("{:.0} MB", b / 1_048_576.),
        _ => format!("{:.1} GB", b / 1_073_741_824.),
    }
}

pub fn valid_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    !name.is_empty()
        && name.len() < 200
        && !name.ends_with(['.', ' '])
        && !name.starts_with(' ')
        && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control)
        && !["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        && !numbered("COM")
        && !numbered("LPT")
}

pub fn segments(path: &str) -> Vec<&str> {
    path.split(['\\', '/']).filter(|s| !s.is_empty()).collect()
}

/// Joins a path typed by the user to a partition root, refusing `..` and the like.
pub fn inside(root: &Path, path: &str) -> Option<PathBuf> {
    let mut out = root.to_path_buf();
    for s in segments(path) {
        if !valid_name(s) {
            return None;
        }
        out.push(s);
    }
    Some(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EfiFile {
    pub size: u64,
    pub signed: bool,
}

/// Reads the PE headers and explains why a file cannot be started, if it cannot.
pub fn inspect(path: &Path) -> Result<EfiFile> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let mut dos = [0u8; 64];
    let not_efi = "This is not an EFI program.";
    if f.read_exact(&mut dos).is_err() || &dos[..2] != b"MZ" {
        bail!(not_efi);
    }
    let at = u32::from_le_bytes(dos[60..64].try_into()?);
    let mut head = [0u8; 24 + 152];
    f.seek(SeekFrom::Start(at.into()))?;
    if f.read_exact(&mut head).is_err() || &head[..4] != b"PE\0\0" {
        bail!(not_efi);
    }
    let word = |o: usize| u16::from_le_bytes([head[o], head[o + 1]]);
    let native = if cfg!(target_arch = "aarch64") {
        0xAA64
    } else {
        0x8664
    };
    if !(10..=13).contains(&word(24 + 68)) {
        bail!("This is a program, but not an EFI one.");
    }
    if word(4) != native || word(24) != 0x20B {
        bail!("This EFI program is for a different processor type.");
    }
    // Data directory 4 is the certificate table.
    let dirs = u32::from_le_bytes(head[24 + 108..24 + 112].try_into()?);
    let cert = u32::from_le_bytes(head[24 + 148..24 + 152].try_into()?);
    Ok(EfiFile {
        size,
        signed: dirs > 4 && cert > 0,
    })
}

/// What tells one file from another. Paths cannot: Windows does not resolve them
/// on a partition without a drive letter.
fn identity(path: &Path) -> Result<(u32, u32, u32)> {
    let file = File::open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok((info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
}

fn same(a: &Path, b: &Path) -> Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut x, mut y) = (vec![0; 1 << 20], vec![0; 1 << 20]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

/// Copies through a temporary file, so a failure never damages an existing one,
/// and compares the result before the original of a move is deleted.
pub fn place(from: &Path, to: &Path, replace: bool, remove: bool) -> Result<()> {
    if !from.is_file() {
        bail!("The original file is no longer there.");
    }
    if to.is_dir() {
        bail!("A folder with that name already exists.");
    }
    if to.exists() {
        if !replace {
            bail!("That file already exists.");
        }
        if identity(from)? == identity(to)? {
            bail!("That is the same file.");
        }
    }
    let parent = to.parent().context("That folder is not valid.")?;
    fs::create_dir_all(parent).context("Could not create the folder")?;
    let temp = parent.join("uefimgr.tmp");
    let result = (|| -> Result<()> {
        let mut input = File::open(from).context("Could not read the original file")?;
        let mut output = File::create(&temp).context("Could not write to the partition")?;
        std::io::copy(&mut input, &mut output).context("Could not copy the file")?;
        output.flush()?;
        output.sync_all()?;
        drop(output);
        if !same(from, &temp)? {
            bail!("The copy does not match the original. Nothing was changed.");
        }
        fs::rename(&temp, to).context("Could not put the file in place")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result?;
    if remove {
        fs::remove_file(from).context("The file was copied, but the original could not be deleted")?;
    }
    Ok(())
}

/// Copies a folder tree and returns the files that were in use and skipped.
pub fn copy_tree(from: &Path, to: &Path) -> Result<Vec<PathBuf>> {
    let mut skipped = Vec::new();
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type()?.is_dir() {
            if entry.file_name().eq_ignore_ascii_case("System Volume Information") {
                continue;
            }
            skipped.extend(copy_tree(&src, &dst)?);
        } else if let Err(e) = fs::copy(&src, &dst) {
            // 32 and 33: Windows keeps its boot database open.
            if matches!(e.raw_os_error(), Some(32 | 33)) || e.kind() == ErrorKind::PermissionDenied {
                skipped.push(src);
            } else {
                return Err(e).with_context(|| format!("Could not copy {}", src.display()));
            }
        }
    }
    Ok(skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for ok in ["custom", "bootx64.efi", "a b", "com"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["", "..", ".", "a:b", "a.", "nul.efi", "COM1", "a\\b"] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert!(inside(Path::new("X"), "\\EFI\\..\\..").is_none());
        assert_eq!(
            inside(Path::new("X"), "\\EFI\\custom"),
            Some(Path::new("X").join("EFI").join("custom"))
        );
    }

    #[test]
    fn copy_move_and_replace() {
        let dir = std::env::temp_dir().join(format!("uefimanager-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.efi"), dir.join("EFI/custom/b.efi"));
        fs::write(&a, b"one").unwrap();
        place(&a, &b, false, false).unwrap();
        assert_eq!(fs::read(&b).unwrap(), b"one");
        fs::write(&a, b"two").unwrap();
        assert!(place(&a, &b, false, false).is_err());
        assert_eq!(fs::read(&b).unwrap(), b"one");
        assert!(place(&b, &b, true, true).is_err());
        // Another spelling of the same path is still the same file.
        assert!(place(&dir.join("efi/CUSTOM/B.EFI"), &b, true, true).is_err());
        place(&a, &b, true, true).unwrap();
        assert_eq!(fs::read(&b).unwrap(), b"two");
        assert!(!a.exists());
        assert!(inspect(&b).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
