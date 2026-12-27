//! `EFI_LOAD_OPTION` and device path encoding, as stored in `Boot####` variables.

use anyhow::{Result, bail};

pub const ACTIVE: u32 = 0x1;
pub const HIDDEN: u32 = 0x8;
const CATEGORY: u32 = 0x1F00;
const CATEGORY_APP: u32 = 0x0100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadOption {
    pub attributes: u32,
    pub description: String,
    pub device_path: Vec<u8>,
    pub optional_data: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HardDrive {
    pub partition: u32,
    pub start_lba: u64,
    pub size_lba: u64,
    pub guid: [u8; 16],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Disk(HardDrive),
    Network,
    Usb,
    Firmware,
    Other,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn wide(b: &[u8]) -> Vec<u16> {
    b.chunks_exact(2).map(|c| u16_at(c, 0)).collect()
}

pub fn wide_bytes(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

impl LoadOption {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 8 {
            bail!("the boot entry is too short");
        }
        let attributes = u32::from_le_bytes(data[..4].try_into()?);
        let path_len = u16_at(data, 4) as usize;
        let text = wide(&data[6..]);
        let Some(end) = text.iter().position(|c| *c == 0) else {
            bail!("the boot entry has no end of name");
        };
        let path = 6 + (end + 1) * 2;
        if path + path_len > data.len() {
            bail!("the boot entry is truncated");
        }
        Ok(Self {
            attributes,
            description: String::from_utf16_lossy(&text[..end]),
            device_path: data[path..path + path_len].to_vec(),
            optional_data: data[path + path_len..].to_vec(),
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut out = self.attributes.to_le_bytes().to_vec();
        out.extend(u16::try_from(self.device_path.len())?.to_le_bytes());
        out.extend(wide_bytes(&self.description));
        out.extend(&self.device_path);
        out.extend(&self.optional_data);
        Ok(out)
    }

    /// Entries the firmware keeps for its own menus, such as "Setup".
    pub fn is_internal(&self) -> bool {
        self.attributes & HIDDEN != 0 || self.attributes & CATEGORY == CATEGORY_APP
    }

    /// The parameters as text, or `None` when they are binary data.
    pub fn args(&self) -> Option<String> {
        let data = &self.optional_data;
        if data.is_empty() {
            return Some(String::new());
        }
        if data.len() % 2 != 0 {
            return None;
        }
        let mut text = wide(data);
        while text.last() == Some(&0) {
            text.pop();
        }
        let text = String::from_utf16(&text).ok()?;
        (!text.is_empty() && !text.chars().any(char::is_control)).then_some(text)
    }

    pub fn set_args(&mut self, args: &str) {
        self.optional_data = if args.is_empty() {
            Vec::new()
        } else {
            wide_bytes(args)
        };
    }

    fn nodes(&self) -> Vec<(u8, u8, &[u8])> {
        let mut rest = &self.device_path[..];
        let mut out = Vec::new();
        while rest.len() >= 4 {
            let len = u16_at(rest, 2) as usize;
            if rest[0] == 0x7F || len < 4 || len > rest.len() {
                break;
            }
            out.push((rest[0], rest[1], &rest[4..len]));
            rest = &rest[len..];
        }
        out
    }

    pub fn device(&self) -> Device {
        let nodes = self.nodes();
        for (kind, sub, body) in &nodes {
            // Hard drive node with a GPT signature.
            if (*kind, *sub) == (4, 1) && body.len() >= 38 && body[37] == 2 {
                return Device::Disk(HardDrive {
                    partition: u32::from_le_bytes(body[..4].try_into().unwrap()),
                    start_lba: u64::from_le_bytes(body[4..12].try_into().unwrap()),
                    size_lba: u64::from_le_bytes(body[12..20].try_into().unwrap()),
                    guid: body[20..36].try_into().unwrap(),
                });
            }
        }
        let has = |k: u8, subs: &[u8]| nodes.iter().any(|n| n.0 == k && subs.contains(&n.1));
        if has(3, &[11, 12, 13]) {
            Device::Network
        } else if has(3, &[5, 15, 16]) {
            Device::Usb
        } else if has(4, &[6, 7]) {
            Device::Firmware
        } else {
            Device::Other
        }
    }

    /// The boot file path, starting with a backslash, or an empty string.
    pub fn file(&self) -> String {
        let mut path = String::new();
        for (kind, sub, body) in self.nodes() {
            if (kind, sub) == (4, 4) {
                let text = wide(body);
                let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
                let part = String::from_utf16_lossy(&text[..end]).replace('/', "\\");
                let part = part.trim_matches('\\');
                if !part.is_empty() {
                    path.push('\\');
                    path.push_str(part);
                }
            }
        }
        path
    }
}

pub fn disk_file_path(hd: &HardDrive, file: &str) -> Vec<u8> {
    let mut out = vec![4, 1, 42, 0];
    out.extend(hd.partition.to_le_bytes());
    out.extend(hd.start_lba.to_le_bytes());
    out.extend(hd.size_lba.to_le_bytes());
    out.extend(hd.guid);
    out.extend([2, 2]);
    let name = wide_bytes(file);
    out.extend([4, 4]);
    out.extend((name.len() as u16 + 4).to_le_bytes());
    out.extend(name);
    out.extend([0x7F, 0xFF, 4, 0]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hd() -> HardDrive {
        HardDrive {
            partition: 1,
            start_lba: 2048,
            size_lba: 409600,
            guid: [7; 16],
        }
    }

    #[test]
    fn round_trip() {
        let option = LoadOption {
            attributes: ACTIVE,
            description: "Custom é".into(),
            device_path: disk_file_path(&hd(), "\\EFI\\custom\\bootx64.efi"),
            optional_data: wide_bytes("root=/dev/sda2 quiet"),
        };
        let back = LoadOption::parse(&option.encode().unwrap()).unwrap();
        assert_eq!(back, option);
        assert_eq!(back.device(), Device::Disk(hd()));
        assert_eq!(back.file(), "\\EFI\\custom\\bootx64.efi");
        assert_eq!(back.args().as_deref(), Some("root=/dev/sda2 quiet"));
    }

    /// Same layout as entries written by Windows and by real firmware, with made-up identifiers.
    #[test]
    fn real_layouts_survive() {
        let raw = |name: &str, path: &[u8], data: &[u8]| {
            let mut out = vec![1, 0, 0, 0];
            out.extend((path.len() as u16).to_le_bytes());
            out.extend(wide_bytes(name));
            out.extend(path);
            out.extend(data);
            out
        };
        let mut data = b"WINDOWS\0\x01\0\0\0\x88\0\0\0\x78\0\0\0".to_vec();
        data.extend(wide_bytes("BCDOBJECT={9dea862c-5cdd-4e70-acc1-f32b344d4795}"));
        data.extend([0, 0, 1, 0, 0, 0, 16, 0, 0, 0, 4, 0, 0, 0, 0x7F, 0xFF, 4, 0]);
        assert_eq!(data.len(), 136);
        let windows = raw(
            "Windows Boot Manager",
            &disk_file_path(&hd(), "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"),
            &data,
        );
        assert_eq!(windows.len(), 300);

        // A USB drive found by the firmware: no file, and a second path after the first end.
        let mut usb = vec![2, 1, 12, 0, 0xD0, 0x41, 3, 10, 0, 0, 0, 0, 1, 1, 6, 0, 1, 2];
        usb.extend([3, 5, 6, 0, 6, 0]);
        let disk = disk_file_path(&hd(), "");
        usb.extend(&disk[..42]);
        usb.extend([0x7F, 0xFF, 4, 0, 1, 4, 24, 0]);
        usb.extend([9; 20]);
        usb.extend([0x7F, 0xFF, 4, 0]);
        let usb = raw("UEFI: USB, Partition 1", &usb, &[0, 0, 0x42, 0x4F]);

        for (bytes, file) in [(windows, "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"), (usb, "")] {
            let option = LoadOption::parse(&bytes).unwrap();
            assert_eq!(option.encode().unwrap(), bytes);
            assert_eq!(option.device(), Device::Disk(hd()));
            assert_eq!(option.file(), file);
            assert_eq!(option.args(), None);
        }
    }

    #[test]
    fn binary_data_is_not_text() {
        let mut option = LoadOption {
            attributes: 0,
            description: String::new(),
            device_path: vec![],
            optional_data: b"WINDOWS\0\x01\0\0\0".to_vec(),
        };
        assert_eq!(option.args(), None);
        option.set_args("");
        assert_eq!(option.args().as_deref(), Some(""));
    }

    #[test]
    fn bad_input_is_rejected() {
        assert!(LoadOption::parse(&[]).is_err());
        assert!(LoadOption::parse(&[1, 0, 0, 0, 0, 0, 65, 0]).is_err());
        assert!(LoadOption::parse(&[1, 0, 0, 0, 200, 0, 0, 0]).is_err());
        // A node with a bogus length must not loop or panic.
        let option = LoadOption {
            attributes: 0,
            description: "x".into(),
            device_path: vec![4, 4, 0, 0, 9, 9],
            optional_data: vec![],
        };
        assert_eq!(option.file(), "");
        assert_eq!(option.device(), Device::Other);
    }
}
