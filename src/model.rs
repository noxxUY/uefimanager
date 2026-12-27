//! Boot entries, the changes between two states, and how they are written.

use crate::loadopt::{ACTIVE, Device, HardDrive, LoadOption, disk_file_path};
use crate::system::{Partition, System};
use anyhow::{Context as _, Result, bail};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: u16,
    pub option: LoadOption,
    /// Whether the entry is listed in `BootOrder`.
    pub in_order: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub entries: Vec<Entry>,
    pub next: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Health {
    Good,
    FileMissing,
    DiskMissing,
}

impl Entry {
    pub fn name(&self) -> &str {
        &self.option.description
    }

    pub fn enabled(&self) -> bool {
        self.in_order && self.option.attributes & ACTIVE != 0
    }

    pub fn set_enabled(&mut self, on: bool) {
        if on {
            self.option.attributes |= ACTIVE;
            self.in_order = true;
        } else {
            self.option.attributes &= !ACTIVE;
        }
    }

    pub fn partition<'a>(&self, partitions: &'a [Partition]) -> Option<&'a Partition> {
        match self.option.device() {
            Device::Disk(hd) => partitions.iter().find(|p| p.hd.guid == hd.guid),
            _ => None,
        }
    }

    pub fn location(&self, partitions: &[Partition]) -> String {
        match self.option.device() {
            Device::Disk(_) => self
                .partition(partitions)
                .map_or("Disk not connected".into(), Partition::place),
            Device::Network => "Network adapter".into(),
            Device::Usb => "USB drive".into(),
            Device::Firmware => "Built into the firmware".into(),
            Device::Other => "Other device".into(),
        }
    }

    pub fn health(&self, partitions: &[Partition]) -> Health {
        if !matches!(self.option.device(), Device::Disk(_)) {
            return Health::Good;
        }
        let file = self.option.file();
        match self.partition(partitions) {
            None => Health::DiskMissing,
            Some(p) if file.is_empty() || p.root.is_none() => Health::Good,
            Some(p) if p.file(&file).is_some_and(|f| f.is_file()) => Health::Good,
            Some(_) => Health::FileMissing,
        }
    }

    pub fn point_to(&mut self, hd: &HardDrive, file: &str) {
        self.option.device_path = disk_file_path(hd, file);
    }
}

fn ids(data: &[u8]) -> Vec<u16> {
    data.chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect()
}

fn var(id: u16) -> String {
    format!("Boot{id:04X}")
}

/// Asks the firmware to open its own settings on the next start.
pub fn open_firmware_settings(sys: &dyn System) -> Result<()> {
    const BOOT_TO_SETTINGS: u64 = 1;
    let flags = |name| -> Result<u64> {
        let mut bytes = [0; 8];
        for (to, from) in bytes.iter_mut().zip(sys.get(name)?.unwrap_or_default()) {
            *to = from;
        }
        Ok(u64::from_le_bytes(bytes))
    };
    if flags("OsIndicationsSupported")? & BOOT_TO_SETTINGS == 0 {
        bail!("This motherboard cannot open its settings from Windows. Restart and press its setup key.");
    }
    let wanted = flags("OsIndications")? | BOOT_TO_SETTINGS;
    sys.set("OsIndications", &wanted.to_le_bytes())
        .context("Could not ask for the firmware settings")
}

impl State {
    pub fn get(&self, id: u16) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn get_mut(&mut self, id: u16) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }

    pub fn load(sys: &dyn System) -> Result<Self> {
        let order = ids(&sys.get("BootOrder")?.unwrap_or_default());
        let mut listed = order.clone();
        listed.extend(sys.entry_ids()?);
        let (mut seen, mut entries) = (HashSet::new(), Vec::new());
        for id in listed {
            if !seen.insert(id) {
                continue;
            }
            let Some(data) = sys.get(&var(id))? else {
                continue;
            };
            let Ok(option) = LoadOption::parse(&data) else {
                continue;
            };
            let in_order = order.contains(&id);
            if in_order || !option.is_internal() {
                entries.push(Entry {
                    id,
                    option,
                    in_order,
                });
            }
        }
        let next = sys
            .get("BootNext")?
            .and_then(|d| ids(&d).first().copied())
            .filter(|id| entries.iter().any(|e| e.id == *id));
        Ok(Self { entries, next })
    }

    pub fn current(sys: &dyn System) -> Option<u16> {
        ids(&sys.get("BootCurrent").ok()??).first().copied()
    }

    /// The first identifier used neither here nor in the firmware.
    pub fn free_id(&self, sys: &dyn System, saved: &State) -> Result<u16> {
        let mut used: HashSet<u16> = sys.entry_ids()?.into_iter().collect();
        used.extend(self.entries.iter().chain(&saved.entries).map(|e| e.id));
        (0..=u16::MAX)
            .find(|id| !used.contains(id))
            .context("the firmware has no room for more entries")
    }

    fn order(&self) -> Vec<u16> {
        self.entries
            .iter()
            .filter(|e| e.in_order)
            .map(|e| e.id)
            .collect()
    }

    /// Plain sentences describing how `new` differs from `self`.
    pub fn changes(&self, new: &State) -> Vec<String> {
        let old: BTreeMap<_, _> = self.entries.iter().map(|e| (e.id, e)).collect();
        let mut out = Vec::new();
        for e in &new.entries {
            let name = e.name();
            let Some(o) = old.get(&e.id) else {
                out.push(format!("Create “{name}”"));
                continue;
            };
            if o.name() != name {
                out.push(format!("Rename “{}” to “{name}”", o.name()));
            }
            if o.enabled() != e.enabled() {
                let verb = if e.enabled() { "Enable" } else { "Disable" };
                out.push(format!("{verb} “{name}”"));
            }
            if o.option.device_path != e.option.device_path
                || o.option.optional_data != e.option.optional_data
            {
                out.push(format!("Change the file or parameters of “{name}”"));
            }
        }
        for e in &self.entries {
            if new.get(e.id).is_none() {
                out.push(format!("Delete “{}”", e.name()));
            }
        }
        let common = |s: &State, other: &State| -> Vec<u16> {
            let mut order = s.order();
            order.retain(|id| other.order().contains(id));
            order
        };
        if common(self, new) != common(new, self) {
            let names: Vec<_> = new
                .entries
                .iter()
                .filter(|e| e.in_order)
                .map(Entry::name)
                .collect();
            out.push(format!("New order: {}", names.join(", ")));
        }
        if self.next != new.next {
            out.push(match new.next.and_then(|id| new.get(id)) {
                Some(e) => format!("Boot “{}” on the next restart only", e.name()),
                None => "Cancel boot once".into(),
            });
        }
        out
    }

    /// Writes `new` over `self`, which must still match the firmware.
    pub fn write(&self, new: &State, sys: &dyn System) -> Result<()> {
        if State::load(sys)? != *self {
            bail!(
                "Another program changed the boot entries. Discard your changes to load the current ones."
            );
        }
        // Entries first, then the order that uses them, and deletions last,
        // so a failure half way never leaves the order pointing to nothing.
        for e in &new.entries {
            if self.get(e.id).is_none_or(|o| o.option != e.option) {
                sys.set(&var(e.id), &e.option.encode()?)
                    .with_context(|| format!("Could not write “{}”", e.name()))?;
            }
        }
        let bytes = |ids: &[u16]| -> Vec<u8> { ids.iter().flat_map(|i| i.to_le_bytes()).collect() };
        if self.order() != new.order() {
            sys.set("BootOrder", &bytes(&new.order()))
                .context("Could not write the boot order")?;
        }
        if self.next != new.next {
            sys.set("BootNext", &bytes(&new.next.into_iter().collect::<Vec<_>>()))
                .context("Could not set the next boot")?;
        }
        for e in &self.entries {
            if new.get(e.id).is_none() {
                sys.set(&var(e.id), &[])
                    .with_context(|| format!("Could not delete “{}”", e.name()))?;
            }
        }
        // Some firmware accepts a write and then ignores it.
        let now = State::load(sys)?;
        let kept = new.entries.iter().all(|e| {
            now.get(e.id)
                .is_some_and(|n| n.option == e.option && n.in_order == e.in_order)
        });
        let gone = self
            .entries
            .iter()
            .all(|e| new.get(e.id).is_some() || now.get(e.id).is_none());
        if !kept || !gone || now.order() != new.order() || now.next != new.next {
            bail!("The firmware did not keep the changes.");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::demo::Demo;

    #[test]
    fn load_change_and_write() {
        let sys = Demo::new("test-write").unwrap();
        let old = State::load(&sys).unwrap();
        assert_eq!(old.entries.len(), 5);
        assert!(old.changes(&old).is_empty());

        let mut new = old.clone();
        new.entries.swap(0, 1);
        new.entries.remove(2);
        new.entries[0].set_enabled(false);
        let id = new.free_id(&sys, &old).unwrap();
        assert!(old.get(id).is_none());
        let mut added = new.entries[1].clone();
        added.id = id;
        added.option.description = "Added".into();
        new.entries.push(added);
        new.next = Some(id);
        assert_eq!(old.changes(&new).len(), 5);

        old.write(&new, &sys).unwrap();
        assert_eq!(State::load(&sys).unwrap(), new);
        // `old` is stale now, so writing from it must fail.
        assert!(old.write(&new, &sys).is_err());
    }

    #[test]
    fn firmware_settings_keep_other_flags() {
        let sys = Demo::new("test-settings").unwrap();
        open_firmware_settings(&sys).unwrap();
        assert_eq!(sys.get("OsIndications").unwrap().unwrap(), [1, 0, 0, 0, 0, 0, 0, 0]);
        sys.set("OsIndications", &[4, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        open_firmware_settings(&sys).unwrap();
        assert_eq!(sys.get("OsIndications").unwrap().unwrap()[0], 5);
        sys.set("OsIndicationsSupported", &[]).unwrap();
        assert!(open_firmware_settings(&sys).is_err());
    }

    #[test]
    fn health_checks_the_file() {
        let sys = Demo::new("test-health").unwrap();
        let state = State::load(&sys).unwrap();
        let parts = sys.partitions().unwrap();
        let health = |n: &str| {
            let e = state.entries.iter().find(|e| e.name() == n).unwrap();
            e.health(&parts)
        };
        assert_eq!(health("Windows Boot Manager"), Health::Good);
        assert_eq!(health("ubuntu"), Health::FileMissing);
        assert_eq!(health("Network (PXE IPv4)"), Health::Good);
    }
}
