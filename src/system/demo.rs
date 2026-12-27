//! Sample data for screenshots and tests. Never touches the firmware: variables live
//! in memory and the partitions are ordinary folders in the temporary directory.

use super::{Access, Partition, Place, System};
use crate::loadopt::{ACTIVE, HardDrive, LoadOption, disk_file_path};
use anyhow::{Context as _, Result};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Demo {
    root: PathBuf,
    vars: Mutex<BTreeMap<String, Vec<u8>>>,
    letters: Mutex<[Option<char>; 2]>,
}

fn hd(partition: u32) -> HardDrive {
    HardDrive {
        partition,
        start_lba: 2048 * u64::from(partition),
        size_lba: 409_600,
        guid: [partition as u8; 16],
    }
}

/// The smallest header `files::inspect` accepts as an EFI program.
fn program(size: usize, signed: bool) -> Vec<u8> {
    let mut d = vec![0; size];
    d[..2].copy_from_slice(b"MZ");
    d[60] = 64;
    d[64..68].copy_from_slice(b"PE\0\0");
    let machine: u16 = if cfg!(target_arch = "aarch64") {
        0xAA64
    } else {
        0x8664
    };
    d[68..70].copy_from_slice(&machine.to_le_bytes());
    d[88..90].copy_from_slice(&0x20Bu16.to_le_bytes());
    d[88 + 68] = 10;
    d[88 + 108] = 16;
    if signed {
        d[88 + 149] = 8;
    }
    d
}

impl Demo {
    pub fn new(name: &str) -> Result<Self> {
        let root = std::env::temp_dir().join(format!("uefimanager-{name}"));
        if root.exists() {
            fs::remove_dir_all(&root)?;
        }
        let file = |path: &str, data: Vec<u8>| -> Result<()> {
            let path = root.join(path);
            fs::create_dir_all(path.parent().context("no parent")?)?;
            Ok(fs::write(path, data)?)
        };
        file("p1/EFI/Microsoft/Boot/bootmgfw.efi", program(3_040_000, true))?;
        file("p1/EFI/Microsoft/Boot/bootmgr.efi", program(3_010_000, true))?;
        file("p1/EFI/Microsoft/Boot/memtest.efi", program(2_400_000, true))?;
        file("p1/EFI/Microsoft/Boot/BCD", vec![0; 32_768])?;
        file("p1/EFI/Boot/bootx64.efi", program(3_040_000, true))?;
        file("p5/EFI/systemd/systemd-bootx64.efi", program(127_000, false))?;
        file("p5/EFI/BOOT/BOOTX64.EFI", program(127_000, false))?;
        file("p5/loader/loader.conf", b"timeout 3\n".to_vec())?;
        file("Downloads/bootx64.efi", program(1_150_000, false))?;
        file("Downloads/shimx64.efi", program(969_000, true))?;
        file("Downloads/refind/refind_x64.efi", program(325_000, false))?;
        file("Downloads/notes.txt", b"Sample file\n".to_vec())?;
        fs::create_dir_all(root.join("Desktop"))?;

        let end = [0x7F, 0xFF, 4, 0];
        let mut usb = vec![3, 5, 6, 0, 1, 0];
        usb.extend(end);
        let mut net = vec![3, 11, 37, 0];
        net.extend([0; 33]);
        net.extend(end);
        let mut vars = BTreeMap::new();
        for (id, name, on, path, data) in [
            (3, "Linux Boot Manager", true, disk_file_path(&hd(5), "\\EFI\\systemd\\systemd-bootx64.efi"), vec![]),
            (0, "Windows Boot Manager", true, disk_file_path(&hd(1), "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"), b"WINDOWS\0\x01\0\0\0".to_vec()),
            (5, "ubuntu", false, disk_file_path(&hd(1), "\\EFI\\ubuntu\\shimx64.efi"), vec![]),
            (1, "UEFI: USB drive", true, usb, vec![]),
            (2, "Network (PXE IPv4)", false, net, vec![]),
        ] {
            let option = LoadOption {
                attributes: if on { ACTIVE } else { 0 },
                description: name.into(),
                device_path: path,
                optional_data: data,
            };
            vars.insert(format!("Boot{id:04X}"), option.encode()?);
        }
        vars.insert("BootOrder".into(), vec![3, 0, 0, 0, 5, 0, 1, 0, 2, 0]);
        vars.insert("BootCurrent".into(), vec![0, 0]);
        vars.insert("OsIndicationsSupported".into(), vec![1, 0, 0, 0, 0, 0, 0, 0]);
        Ok(Self {
            root,
            vars: Mutex::new(vars),
            letters: Mutex::new([Some('Z'), None]),
        })
    }
}

impl System for Demo {
    fn access(&self) -> Access {
        Access::Ready
    }

    fn get(&self, name: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.vars.lock().unwrap().get(name).cloned())
    }

    fn set(&self, name: &str, data: &[u8]) -> Result<()> {
        let mut vars = self.vars.lock().unwrap();
        if data.is_empty() {
            vars.remove(name);
        } else {
            vars.insert(name.into(), data.into());
        }
        Ok(())
    }

    fn entry_ids(&self) -> Result<Vec<u16>> {
        let vars = self.vars.lock().unwrap();
        Ok(vars.keys().filter_map(|n| super::windows::entry_id(n)).collect())
    }

    fn partitions(&self) -> Result<Vec<Partition>> {
        let letters = *self.letters.lock().unwrap();
        Ok([(1, 200u64, 162u64), (5, 5000, 4588)]
            .into_iter()
            .zip(letters)
            .map(|((n, size, free), letter)| Partition {
                disk: 0,
                hd: hd(n),
                esp: true,
                windows: n == 1,
                root: Some(self.root.join(format!("p{n}"))),
                letter,
                size: size << 20,
                free: free << 20,
            })
            .collect())
    }

    fn assign_letter(&self, p: &Partition) -> Result<char> {
        let first = p.hd.partition == 1;
        let letter = if first { 'Z' } else { 'Y' };
        self.letters.lock().unwrap()[usize::from(!first)] = Some(letter);
        Ok(letter)
    }

    fn remove_letter(&self, p: &Partition) -> Result<()> {
        self.letters.lock().unwrap()[usize::from(p.hd.partition != 1)] = None;
        Ok(())
    }

    fn secure_boot(&self) -> bool {
        true
    }

    fn places(&self) -> Vec<Place> {
        ["Downloads", "Desktop"]
            .map(|n| Place {
                name: n.into(),
                path: self.root.join(n),
            })
            .into()
    }

    fn backup_dir(&self) -> PathBuf {
        self.root.join("backups")
    }

    fn repair_windows(&self, _: &Partition) -> Result<()> {
        Ok(())
    }

    fn export_bcd(&self, _: &Path) -> Result<()> {
        Ok(())
    }

    fn restart(&self) -> Result<()> {
        Ok(())
    }

    fn relaunch_as_admin(&self) -> Result<()> {
        Ok(())
    }

    fn is_demo(&self) -> bool {
        true
    }
}
