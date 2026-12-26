<img src="design/icon.svg" width="72" height="72" alt="uefimanager logo">

# uefimanager

A native Windows app to manage UEFI boot entries without typing console commands.

> **In development.** There is no release yet, and saving changes to real firmware has not been tested. The images on this page show the app with its built-in sample data.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/boot-dark.png">
  <img src="docs/images/boot-light.png" width="1080" alt="Boot order screen: a numbered list of boot entries with a switch for each one, and the actions for the selected entry on the right">
</picture>

It is written in Rust with [GPUI](https://www.gpui.rs/), the UI framework behind the Zed editor. The light or dark theme follows your Windows setting.

## What it does

**Boot entries**

- Change the boot order, and enable or disable entries.
- Boot an entry once, on the next restart only.
- Restart straight into an entry or into the firmware settings.
- Create, edit and delete entries. Entries whose boot file is missing are marked.
- Try a new entry on the next restart only. If it doesn't start, restart again and the normal order applies.

**EFI partitions**

- Browse the files on every EFI partition, and assign or remove a drive letter.
- Copy or move a file from the PC, for example from Downloads to `Z:\EFI\custom`. Missing folders are created.
- Check whether a boot file is signed, with a warning that Secure Boot will refuse it if it isn't.

**Backup and repair**

- The current entries are backed up automatically before each save.
- See what a backup will change before restoring it.
- Back up and restore the files of an EFI partition.
- Repair the Windows boot files without touching other systems.

## Screenshots

Choose a boot file from the PC or from an EFI partition:

<img src="docs/images/choose-file.png" width="1080" alt="Choose a boot file dialog, with bootx64.efi selected in Downloads">

Copy it to an EFI partition. The full destination path is shown before anything is written:

<img src="docs/images/copy-file.png" width="1080" alt="Copy to EFI partition dialog, copying bootx64.efi to Z:\EFI\custom">

Browse an EFI partition:

<img src="docs/images/efi-partition.png" width="1080" alt="EFI partition screen, showing the Boot and Microsoft folders">

Restore a backup:

<img src="docs/images/backups.png" width="1080" alt="Backups screen, listing the changes that restoring the selected backup will make">

## Requirements

- Windows 10 or 11, 64-bit (x64), started in UEFI mode. Boot entries don't exist in legacy BIOS mode.
- Administrator rights. Windows only lets administrators read and change boot entries.

## Building

You need:

- Stable [Rust](https://rustup.rs/) with the MSVC toolchain
- Visual Studio Build Tools with the "Desktop development with C++" workload, including a Windows SDK

```
cargo build --release
```

The app is then at `target\release\uefimanager.exe`. To look around without administrator rights, start it with sample data. This does not touch your firmware or your disks:

```
target\release\uefimanager.exe --demo
```

The original design prototype is in `design/`. Open `design/index.html` in a browser to see it.

## Safety

uefimanager writes to firmware variables and to EFI partitions. A wrong change can leave a computer unable to start until it is repaired, and some firmware ignores or rejects changes. Keep a Windows recovery USB drive at hand before you change anything, and have your BitLocker recovery key ready if the drive is encrypted.

## License

[MIT](LICENSE)
