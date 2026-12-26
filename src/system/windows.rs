//! The real computer, through the Windows API.

use super::{Access, Partition, Place, System};
use crate::loadopt::HardDrive;
use anyhow::{Context as _, Result, bail};
use std::ffi::c_void;
use std::io::Error;
use std::mem::{size_of, zeroed};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::*;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::System::Time::*;
use windows_sys::Win32::System::WindowsProgramming::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_sys::core::GUID;

const EFI_GLOBAL: &str = "{8BE4DF61-93CA-11D2-AA0D-00E098032B8C}";
const EFI_GLOBAL_GUID: GUID = GUID::from_u128(0x8be4df61_93ca_11d2_aa0d_00e098032b8c);
const ESP_TYPE: GUID = GUID::from_u128(0xc12a7328_f81f_11d2_ba4b_00a0c93ec93b);
/// Non-volatile, visible to boot services and to the running system.
const ATTRIBUTES: u32 = 7;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtEnumerateSystemEnvironmentValuesEx(class: u32, buffer: *mut c_void, len: *mut u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn text(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn guid_bytes(g: &GUID) -> [u8; 16] {
    let mut out = [0; 16];
    out[..4].copy_from_slice(&g.data1.to_le_bytes());
    out[4..6].copy_from_slice(&g.data2.to_le_bytes());
    out[6..8].copy_from_slice(&g.data3.to_le_bytes());
    out[8..].copy_from_slice(&g.data4);
    out
}

/// The number in a `Boot####` name.
pub fn entry_id(name: &str) -> Option<u16> {
    let digits = name.strip_prefix("Boot")?;
    let valid = digits.len() == 4 && digits.chars().all(|c| matches!(c, '0'..='9' | 'A'..='F'));
    valid.then(|| u16::from_str_radix(digits, 16).ok())?
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn token(access: TOKEN_ACCESS_MASK) -> Result<Handle> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut token) } == 0 {
        return Err(Error::last_os_error().into());
    }
    Ok(Handle(token))
}

fn is_elevated() -> bool {
    let Ok(token) = token(TOKEN_QUERY) else {
        return false;
    };
    let mut info = TOKEN_ELEVATION::default();
    let mut len = 0;
    let ok = unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            (&raw mut info).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    };
    ok != 0 && info.TokenIsElevated != 0
}

fn enable_firmware_privilege() -> Result<()> {
    let token = token(TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES)?;
    unsafe {
        let mut privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: zeroed(),
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let name = wide("SeSystemEnvironmentPrivilege");
        if LookupPrivilegeValueW(null(), name.as_ptr(), &mut privileges.Privileges[0].Luid) == 0
            || AdjustTokenPrivileges(token.0, 0, &privileges, 0, null_mut(), null_mut()) == 0
            || GetLastError() != ERROR_SUCCESS
        {
            return Err(Error::last_os_error()).context("Windows did not allow firmware access");
        }
    }
    Ok(())
}

/// Opens a disk or volume just to ask about it, which needs no rights.
fn open_device(path: &str) -> Option<Handle> {
    let handle = unsafe {
        CreateFileW(
            wide(path).as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        )
    };
    (handle != INVALID_HANDLE_VALUE).then_some(Handle(handle))
}

/// Runs a query that fills `out`, which is `u64` based to keep it aligned.
fn query(device: &Handle, code: u32, out: &mut [u64]) -> bool {
    let mut len = 0;
    let size = size_of_val(out) as u32;
    let buffer = out.as_mut_ptr().cast();
    unsafe { DeviceIoControl(device.0, code, null(), 0, buffer, size, &mut len, null_mut()) != 0 }
}

struct Volume {
    disk: u32,
    partition: u32,
    root: String,
    letter: Option<char>,
}

fn dos_target(name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let len = unsafe { QueryDosDeviceW(wide(name).as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    (len != 0).then(|| text(&buf))
}

fn volumes() -> Vec<Volume> {
    let letters: Vec<(char, String)> = ('A'..='Z')
        .filter_map(|l| Some((l, dos_target(&format!("{l}:"))?)))
        .collect();
    let mut out = Vec::new();
    let mut name = [0u16; 64];
    unsafe {
        let find = FindFirstVolumeW(name.as_mut_ptr(), name.len() as u32);
        if find == INVALID_HANDLE_VALUE {
            return out;
        }
        loop {
            let root = text(&name);
            let bare = root.trim_end_matches('\\');
            let mut number = [0u64; 2];
            if let Some(device) = open_device(bare)
                && query(&device, IOCTL_STORAGE_GET_DEVICE_NUMBER, &mut number)
            {
                let number = &*number.as_ptr().cast::<STORAGE_DEVICE_NUMBER>();
                let target = dos_target(bare.trim_start_matches(r"\\?\"));
                out.push(Volume {
                    disk: number.DeviceNumber,
                    partition: number.PartitionNumber,
                    letter: letters
                        .iter()
                        .find(|(_, t)| Some(t) == target.as_ref())
                        .map(|(l, _)| *l),
                    root,
                });
            }
            if FindNextVolumeW(find, name.as_mut_ptr(), name.len() as u32) == 0 {
                break;
            }
        }
        FindVolumeClose(find);
    }
    out
}

fn free_space(root: &str) -> Option<u64> {
    let mut free = 0;
    let ok = unsafe { GetDiskFreeSpaceExW(wide(root).as_ptr(), &mut free, null_mut(), null_mut()) };
    (ok != 0).then_some(free)
}

fn system_tool(name: &str) -> Command {
    let mut command = Command::new(windows_dir().join("System32").join(name));
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

fn run(command: &mut Command) -> Result<()> {
    let out = command.output().context("Could not start the Windows tool")?;
    if !out.status.success() {
        let said = [out.stdout, out.stderr].concat();
        let said = String::from_utf8_lossy(&said);
        bail!("Windows reported a problem: {}", said.trim());
    }
    Ok(())
}

fn windows_dir() -> PathBuf {
    let mut buf = [0u16; 260];
    unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
    let dir = text(&buf);
    if dir.is_empty() {
        r"C:\Windows".into()
    } else {
        dir.into()
    }
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let mut path = null_mut();
        let ok = SHGetKnownFolderPath(id, 0, null_mut(), &mut path) >= 0;
        let result = (ok && !path.is_null()).then(|| {
            let len = (0..).take_while(|i| *path.add(*i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(path, len)).into()
        });
        CoTaskMemFree(path.cast());
        result
    }
}

/// Local date and time such as "Dec 14, 18:20", with the year when it is not this one.
pub fn local_time(unix: u64) -> String {
    let ticks = (unix + 11_644_473_600) * 10_000_000;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (t, now) = unsafe {
        let (mut utc, mut local, mut now) = (zeroed(), zeroed(), zeroed());
        FileTimeToSystemTime(&file, &mut utc);
        SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local);
        GetLocalTime(&mut now);
        (local, now)
    };
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = MONTHS[usize::from(t.wMonth.clamp(1, 12)) - 1];
    let year = if t.wYear == now.wYear {
        String::new()
    } else {
        format!(" {}", t.wYear)
    };
    format!("{month} {}{year}, {:02}:{:02}", t.wDay, t.wHour, t.wMinute)
}

pub struct Windows {
    access: Access,
}

impl Windows {
    pub fn new() -> Self {
        let mut kind = 0;
        let known = unsafe { GetFirmwareType(&mut kind) } != 0;
        let access = if known && kind != FirmwareTypeUefi {
            Access::LegacyBios
        } else if is_elevated() && enable_firmware_privilege().is_ok() {
            Access::Ready
        } else {
            Access::NotAdmin
        };
        Self { access }
    }
}

impl System for Windows {
    fn access(&self) -> Access {
        self.access
    }

    fn get(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let (name_w, guid) = (wide(name), wide(EFI_GLOBAL));
        let mut buf = vec![0u8; 4096];
        loop {
            let len = unsafe {
                GetFirmwareEnvironmentVariableW(
                    name_w.as_ptr(),
                    guid.as_ptr(),
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                )
            };
            if len != 0 {
                buf.truncate(len as usize);
                return Ok(Some(buf));
            }
            let error = Error::last_os_error();
            match error.raw_os_error().unwrap_or(0) as u32 {
                ERROR_ENVVAR_NOT_FOUND | ERROR_SUCCESS => return Ok(None),
                ERROR_INSUFFICIENT_BUFFER if buf.len() < 1 << 20 => buf.resize(buf.len() * 4, 0),
                _ => {
                    return Err(error).with_context(|| format!("Could not read {name}"));
                }
            }
        }
    }

    fn set(&self, name: &str, data: &[u8]) -> Result<()> {
        let (name_w, guid) = (wide(name), wide(EFI_GLOBAL));
        let ok = unsafe {
            if data.is_empty() {
                SetFirmwareEnvironmentVariableW(name_w.as_ptr(), guid.as_ptr(), null(), 0)
            } else {
                SetFirmwareEnvironmentVariableExW(
                    name_w.as_ptr(),
                    guid.as_ptr(),
                    data.as_ptr().cast(),
                    data.len() as u32,
                    ATTRIBUTES,
                )
            }
        };
        if ok == 0 {
            let error = Error::last_os_error();
            if data.is_empty() && error.raw_os_error() == Some(ERROR_ENVVAR_NOT_FOUND as i32) {
                return Ok(());
            }
            return Err(error.into());
        }
        Ok(())
    }

    fn entry_ids(&self) -> Result<Vec<u16>> {
        const NAMES: u32 = 1;
        const TOO_SMALL: i32 = 0xC000_0023_u32 as i32;
        let mut buf = vec![0u64; 8192];
        let len = loop {
            let mut len = size_of_val(&buf[..]) as u32;
            let status = unsafe {
                NtEnumerateSystemEnvironmentValuesEx(NAMES, buf.as_mut_ptr().cast(), &mut len)
            };
            match status {
                0.. => break len as usize,
                TOO_SMALL if buf.len() < 1 << 20 => buf.resize(buf.len() * 4, 0),
                _ => bail!("Could not list the firmware variables ({status:#010x})."),
            }
        };
        let bytes: Vec<u8> = buf.iter().flat_map(|w| w.to_ne_bytes()).take(len).collect();
        let vendor = guid_bytes(&EFI_GLOBAL_GUID);
        // Each record is: next offset (4), vendor GUID (16), name in UTF-16.
        let (mut at, mut out) = (0, Vec::new());
        while at + 20 <= bytes.len() {
            let next = u32::from_le_bytes(bytes[at..at + 4].try_into()?) as usize;
            let end = if next == 0 { bytes.len() } else { (at + next).min(bytes.len()) };
            if end > at + 20 && bytes[at + 4..at + 20] == vendor {
                let name: Vec<u16> = bytes[at + 20..end]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                out.extend(entry_id(&text(&name)));
            }
            if next == 0 {
                break;
            }
            at += next;
        }
        out.sort_unstable();
        Ok(out)
    }

    fn partitions(&self) -> Result<Vec<Partition>> {
        let volumes = volumes();
        let system = windows_dir().to_string_lossy().chars().next();
        let windows_disk = volumes
            .iter()
            .find(|v| v.letter == system && system.is_some())
            .map(|v| v.disk);
        let mut out = Vec::new();
        for disk in 0..64 {
            let Some(device) = open_device(&format!(r"\\.\PhysicalDrive{disk}")) else {
                continue;
            };
            let mut geometry = [0u64; 4];
            let mut layout = vec![0u64; 8192];
            if !query(&device, IOCTL_DISK_GET_DRIVE_GEOMETRY, &mut geometry)
                || !query(&device, IOCTL_DISK_GET_DRIVE_LAYOUT_EX, &mut layout)
            {
                continue;
            }
            // The kernel filled both buffers with these structures, and they are aligned.
            let (sector, layout) = unsafe {
                let geometry = &*geometry.as_ptr().cast::<DISK_GEOMETRY>();
                let layout = &*layout.as_ptr().cast::<DRIVE_LAYOUT_INFORMATION_EX>();
                (u64::from(geometry.BytesPerSector).max(1), layout)
            };
            if layout.PartitionStyle != PARTITION_STYLE_GPT as u32 {
                continue;
            }
            let entries = unsafe {
                std::slice::from_raw_parts(
                    (&raw const layout.PartitionEntry).cast::<PARTITION_INFORMATION_EX>(),
                    layout.PartitionCount as usize,
                )
            };
            for p in entries {
                let gpt = unsafe { p.Anonymous.Gpt };
                if p.PartitionLength <= 0 || p.PartitionNumber == 0 {
                    continue;
                }
                let volume = volumes
                    .iter()
                    .find(|v| (v.disk, v.partition) == (disk, p.PartitionNumber));
                out.push(Partition {
                    disk,
                    hd: HardDrive {
                        partition: p.PartitionNumber,
                        start_lba: p.StartingOffset as u64 / sector,
                        size_lba: p.PartitionLength as u64 / sector,
                        guid: guid_bytes(&gpt.PartitionId),
                    },
                    esp: guid_bytes(&gpt.PartitionType) == guid_bytes(&ESP_TYPE),
                    windows: windows_disk == Some(disk),
                    root: volume.map(|v| v.root.clone().into()),
                    letter: volume.and_then(|v| v.letter),
                    size: p.PartitionLength as u64,
                    free: volume.and_then(|v| free_space(&v.root)).unwrap_or(0),
                });
            }
        }
        Ok(out)
    }

    fn assign_letter(&self, partition: &Partition) -> Result<char> {
        let root = partition.root.as_ref().context("Windows cannot read this partition.")?;
        let used = unsafe { GetLogicalDrives() };
        let letter = ('D'..='Z')
            .rev()
            .find(|l| used & (1 << (*l as u32 - 65)) == 0 && dos_target(&format!("{l}:")).is_none())
            .context("There are no free drive letters.")?;
        let ok = unsafe {
            SetVolumeMountPointW(
                wide(&format!("{letter}:\\")).as_ptr(),
                wide(&root.to_string_lossy()).as_ptr(),
            )
        };
        if ok == 0 {
            return Err(Error::last_os_error()).context("Could not assign a drive letter");
        }
        Ok(letter)
    }

    fn remove_letter(&self, partition: &Partition) -> Result<()> {
        let letter = partition.letter.context("This partition has no drive letter.")?;
        let removed = unsafe {
            // The second form undoes `mountvol /S`, which does not register a mount point.
            DeleteVolumeMountPointW(wide(&format!("{letter}:\\")).as_ptr()) != 0
                || DefineDosDeviceW(
                    DDD_REMOVE_DEFINITION,
                    wide(&format!("{letter}:")).as_ptr(),
                    null(),
                ) != 0
        };
        if !removed {
            return Err(Error::last_os_error()).context("Could not remove the drive letter");
        }
        Ok(())
    }

    fn secure_boot(&self) -> bool {
        let (mut value, mut len) = (0u32, 4u32);
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                wide(r"SYSTEM\CurrentControlSet\Control\SecureBoot\State").as_ptr(),
                wide("UEFISecureBootEnabled").as_ptr(),
                RRF_RT_REG_DWORD,
                null_mut(),
                (&raw mut value).cast(),
                &mut len,
            )
        };
        status == 0 && value == 1
    }

    fn places(&self) -> Vec<Place> {
        let mut out: Vec<Place> = [("Downloads", &FOLDERID_Downloads), ("Desktop", &FOLDERID_Desktop)]
            .into_iter()
            .filter_map(|(name, id)| {
                Some(Place {
                    name: name.into(),
                    path: known_folder(id)?,
                })
            })
            .collect();
        let used = unsafe { GetLogicalDrives() };
        for letter in ('A'..='Z').filter(|l| used & (1 << (*l as u32 - 65)) != 0) {
            let root = format!("{letter}:\\");
            // Removable, fixed and network drives.
            if matches!(unsafe { GetDriveTypeW(wide(&root).as_ptr()) }, 2..=4) {
                out.push(Place {
                    name: format!("{letter}:"),
                    path: root.into(),
                });
            }
        }
        out
    }

    fn backup_dir(&self) -> PathBuf {
        known_folder(&FOLDERID_LocalAppData)
            .unwrap_or_else(std::env::temp_dir)
            .join("uefimanager")
            .join("backups")
    }

    fn repair_windows(&self, partition: &Partition) -> Result<()> {
        // bcdboot only accepts a drive letter.
        let letter = match partition.letter {
            Some(l) => l,
            None => self.assign_letter(partition)?,
        };
        let result = run(system_tool("bcdboot.exe")
            .arg(windows_dir())
            .args(["/s", &format!("{letter}:"), "/f", "UEFI"]));
        if partition.letter.is_none() {
            let _ = self.remove_letter(&Partition {
                letter: Some(letter),
                ..partition.clone()
            });
        }
        result
    }

    fn export_bcd(&self, to: &Path) -> Result<()> {
        run(system_tool("bcdedit.exe").arg("/export").arg(to))
    }

    fn restart(&self, firmware_settings: bool) -> Result<()> {
        let mut command = system_tool("shutdown.exe");
        command.args(["/r", "/t", "0"]);
        if firmware_settings {
            command.arg("/fw");
        }
        run(&mut command)
    }

    fn relaunch_as_admin(&self) -> Result<()> {
        let exe = wide(&std::env::current_exe()?.to_string_lossy());
        let verb = wide("runas");
        let code = unsafe {
            ShellExecuteW(null_mut(), verb.as_ptr(), exe.as_ptr(), null(), null(), SW_SHOWNORMAL)
        };
        if code as usize <= 32 {
            bail!("Windows did not give administrator access.");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert_eq!(entry_id("Boot001F"), Some(0x1F));
        for bad in ["BootOrder", "Boot001f", "Boot+123", "Boot00001", "Key0001"] {
            assert_eq!(entry_id(bad), None, "{bad}");
        }
    }

    /// Read-only: lists the disks of the computer running the tests.
    #[test]
    fn reads_partitions_without_rights() {
        let parts = Windows { access: Access::NotAdmin }.partitions().unwrap();
        for p in parts {
            println!(
                "{} esp={} windows={} root={:?} letter={:?} size={} free={} {:?}",
                p.place(), p.esp, p.windows, p.root, p.letter, p.size, p.free, p.hd
            );
        }
        println!("{} secure_boot={}", local_time(0), Windows { access: Access::NotAdmin }.secure_boot());
    }
}
