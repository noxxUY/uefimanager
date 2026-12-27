<img src="design/icon.svg" width="72" height="72" alt="uefimanager logo">

# uefimanager

A native Windows app to manage UEFI boot entries without typing console commands.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/boot-dark.png">
  <img src="docs/images/boot-light.png" width="1080" alt="Boot order screen: a numbered list of boot entries with a switch for each one, and the actions for the selected entry on the right">
</picture>

## Download

Get the installer from [Releases](https://github.com/noxxUY/uefimanager/releases). The current version is a test release.

## Features

- Reorder, enable, disable, create, edit and delete boot entries.
- Boot an entry once, or restart straight into it or into the firmware settings.
- Copy or move a boot file to an EFI partition, for example from Downloads to `Z:\EFI\custom`.
- Back up and restore boot entries and EFI partition files. Entries are backed up before each save.
- Repair the Windows boot files.

<img src="docs/images/copy-file.png" width="1080" alt="Copy to EFI partition dialog, copying bootx64.efi to Z:\EFI\custom">

<img src="docs/images/efi-partition.png" width="1080" alt="EFI partition screen, showing the Boot and Microsoft folders">

## Requirements

Windows 10 or 11 (x64) started in UEFI mode, and administrator rights.

A wrong change can stop a computer from starting. Keep a Windows recovery USB drive and your BitLocker key at hand.

## Building

Install [Rust](https://rustup.rs/) and the Visual Studio Build Tools with the C++ workload, then run:

```
cargo build --release
```

To try the app with sample data, without touching your computer:

```
target\release\uefimanager.exe --demo
```

To build the installer, also install Inno Setup 6 and run `installer\build.ps1`.

## License

[MIT](LICENSE)
