//! The window: its state, and everything the user can do in it.

mod dialogs;
mod input;
pub mod theme;
mod views;
mod widgets;

use crate::backup::{self, Backup};
use crate::files::{self, Item};
use crate::loadopt::{ACTIVE, Device, HardDrive, LoadOption};
use crate::model::{Entry, Health, State, open_firmware_settings};
use crate::system::{Access, Partition, Place, System};
use anyhow::{Context as _, Result, anyhow, bail};
use dialogs::{Dialog, EditForm, PickForm, PlaceForm, Source};
use gpui::{
    App, Bounds, Context, FocusHandle, Focusable, KeyBinding, SharedString, Subscription,
    TitlebarOptions, Window, WindowBounds, WindowOptions, actions, prelude::*, px, size,
};
use input::TextInput;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use theme::Theme;

actions!(uefimanager, [FocusNext, FocusPrevious, Cancel, Submit, MoveUp, MoveDown, Refresh]);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Boot,
    Esp,
    Backups,
}

type Guid = [u8; 16];

pub struct Main {
    sys: Arc<dyn System>,
    access: Access,
    focus: FocusHandle,
    theme: Theme,
    /// Off while drawing what is behind a dialog, so Tab stays inside the dialog.
    reachable: Cell<bool>,
    view: View,
    saved: State,
    edit: State,
    current: Option<u16>,
    parts: Vec<Partition>,
    health: HashMap<u16, Health>,
    secure_boot: bool,
    sel: Option<u16>,
    esp: Option<Guid>,
    dir: Vec<String>,
    items: Result<Vec<Item>, String>,
    file: Option<String>,
    backups: Vec<Backup>,
    backup: usize,
    dialog: Option<Dialog>,
    subscriptions: Vec<Subscription>,
    menu: bool,
    busy: Option<&'static str>,
    toast: Option<SharedString>,
    toast_count: usize,
}

fn plain_path(path: &str) -> String {
    // Accept a path typed with its drive letter.
    let path = match path.as_bytes() {
        [l, b':', ..] if l.is_ascii_alphabetic() => &path[2..],
        _ => path,
    };
    files::segments(path.trim()).iter().map(|s| format!("\\{s}")).collect()
}

impl Main {
    fn new(sys: Arc<dyn System>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            access: sys.access(),
            sys,
            focus,
            theme: Theme::of(window),
            reachable: Cell::new(true),
            view: View::Boot,
            saved: State::default(),
            edit: State::default(),
            current: None,
            parts: vec![],
            health: HashMap::new(),
            secure_boot: false,
            sel: None,
            esp: None,
            dir: vec![],
            items: Ok(vec![]),
            file: None,
            backups: vec![],
            backup: 0,
            dialog: None,
            subscriptions: vec![],
            menu: false,
            busy: None,
            toast: None,
            toast_count: 0,
        };
        if this.access == Access::Ready {
            this.reload();
        }
        this
    }

    // ---- State ----

    /// Reads everything again and drops unsaved changes.
    fn reload(&mut self) {
        match State::load(&*self.sys) {
            Ok(state) => {
                self.saved = state.clone();
                self.edit = state;
            }
            Err(e) => self.fail("Could not read the boot entries", &e),
        }
        self.current = State::current(&*self.sys);
        self.secure_boot = self.sys.secure_boot();
        self.backups = backup::list(&self.sys.backup_dir());
        self.refresh_disks();
        self.fix_selection();
    }

    fn refresh_disks(&mut self) {
        match self.sys.partitions() {
            Ok(parts) => self.parts = parts,
            Err(e) => self.fail("Could not read the disks", &e),
        }
        if self.esp().is_none() {
            let first = self.esps().next().map(|p| p.hd.guid);
            self.esp = first;
            self.dir.clear();
            self.file = None;
        }
        self.list_files();
    }

    fn list_files(&mut self) {
        let path = self.esp().and_then(|p| p.file(&self.dir_path()));
        self.items = match path {
            Some(path) => files::list(&path).map_err(|e| format!("Could not open this folder: {e}")),
            None => Err("Windows cannot read this partition.".into()),
        };
        if let (Ok(items), Some(file)) = (&self.items, &self.file)
            && !items.iter().any(|i| i.name == *file)
        {
            self.file = None;
        }
        self.check_health();
    }

    fn check_health(&mut self) {
        let entries = self.edit.entries.iter();
        self.health = entries.map(|e| (e.id, e.health(&self.parts))).collect();
    }

    fn fix_selection(&mut self) {
        if self.sel.is_none_or(|id| self.edit.get(id).is_none()) {
            self.sel = self.edit.entries.first().map(|e| e.id);
        }
        self.check_health();
    }

    fn changes(&self) -> Vec<String> {
        self.saved.changes(&self.edit)
    }

    fn selected(&self) -> Option<&Entry> {
        self.edit.get(self.sel?)
    }

    fn is_good(&self, id: u16) -> bool {
        self.health.get(&id).is_none_or(|h| *h == Health::Good)
    }

    fn esps(&self) -> impl Iterator<Item = &Partition> {
        self.parts.iter().filter(|p| p.esp)
    }

    fn part(&self, guid: Guid) -> Option<&Partition> {
        self.parts.iter().find(|p| p.hd.guid == guid)
    }

    fn esp(&self) -> Option<&Partition> {
        self.esps().find(|p| Some(p.hd.guid) == self.esp)
    }

    fn dir_path(&self) -> String {
        self.dir.iter().map(|s| format!("\\{s}")).collect()
    }

    /// Whether this is the EFI partition Windows starts from.
    fn holds_windows(&self, p: &Partition) -> bool {
        let has = |p: &Partition| p.file("\\EFI\\Microsoft").is_some_and(|f| f.is_dir());
        let same_disk = || self.esps().filter(|o| o.windows && o.disk == p.disk);
        p.windows
            && (has(p) || !same_disk().any(has) && same_disk().next().map(|o| o.hd) == Some(p.hd))
    }

    /// The partition as other entries describe it, since the firmware numbers
    /// partitions by their slot in the table and Windows may not.
    fn drive(&self, p: &Partition) -> HardDrive {
        let known = |e: &Entry| match e.option.device() {
            Device::Disk(hd) if hd.guid == p.hd.guid => Some(hd),
            _ => None,
        };
        self.saved.entries.iter().find_map(known).unwrap_or(p.hd)
    }

    // ---- Feedback ----

    fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast = Some(text.into());
        self.toast_count += 1;
        let count = self.toast_count;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast_count == count {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn fail(&mut self, title: &str, error: &anyhow::Error) {
        self.dialog = Some(Dialog::Failed {
            title: title.to_string().into(),
            text: format!("{error:#}").into(),
        });
    }

    /// Runs slow work away from the window, which shows `label` meanwhile.
    fn run<R: Send + 'static>(
        &mut self,
        label: &'static str,
        work: impl FnOnce() -> Result<R> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<R>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(label);
        self.menu = false;
        let task = cx.background_executor().spawn(async move { work() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                done(this, result, window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = false;
        let inputs = dialog.inputs();
        self.subscriptions = inputs
            .iter()
            .map(|i| cx.observe(i, |this, _, cx| this.inputs_changed(cx)))
            .collect();
        let focus = inputs.first().map_or(self.focus.clone(), |i| i.focus_handle(cx));
        self.dialog = Some(dialog);
        window.focus(&focus, cx);
        self.inputs_changed(cx);
    }

    /// Closes the dialog and hands its contents to the caller.
    fn take_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Dialog> {
        self.subscriptions.clear();
        window.focus(&self.focus.clone(), cx);
        cx.notify();
        self.dialog.take()
    }

    // ---- Boot entries ----

    fn toggle(&mut self, id: u16) {
        if let Some(e) = self.edit.get_mut(id) {
            e.set_enabled(!e.enabled());
            if !e.enabled() && self.edit.next == Some(id) {
                self.edit.next = None;
            }
        }
    }

    fn move_entry(&mut self, from: usize, to: usize) {
        if from < self.edit.entries.len() && to < self.edit.entries.len() && from != to {
            let mut e = self.edit.entries.remove(from);
            e.in_order = true;
            self.edit.entries.insert(to, e);
        }
    }

    fn move_selected(&mut self, by: isize) {
        let at = self.edit.entries.iter().position(|e| Some(e.id) == self.sel);
        if let Some(at) = at
            && let Some(to) = at.checked_add_signed(by)
        {
            self.move_entry(at, to);
        }
    }

    fn delete_entry(&mut self) {
        self.edit.entries.retain(|e| Some(e.id) != self.sel);
        if self.edit.next == self.sel {
            self.edit.next = None;
        }
        self.fix_selection();
    }

    fn discard(&mut self) {
        self.edit = self.saved.clone();
        self.fix_selection();
    }

    /// Backs up and writes the pending changes, then calls `then` if it went well.
    fn save(
        &mut self,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.changes().is_empty() {
            return then(self, window, cx);
        }
        let (sys, old, new) = (self.sys.clone(), self.saved.clone(), self.edit.clone());
        let work = move || {
            backup::save_entries(&sys.backup_dir(), "Automatic backup", &old)
                .context("Could not make a backup, so nothing was changed")?;
            old.write(&new, &*sys)
        };
        let done = |this: &mut Self, result: Result<()>, window: &mut Window, cx: &mut Context<Self>| {
            this.backups = backup::list(&this.sys.backup_dir());
            match result {
                Ok(()) => {
                    this.saved = this.edit.clone();
                    then(this, window, cx);
                }
                Err(e) => {
                    // Show the difference from what the firmware really holds now.
                    if let Ok(state) = State::load(&*this.sys) {
                        this.saved = state;
                    }
                    let text = format!("{e:#}").into();
                    this.open(Dialog::Rejected { text }, window, cx);
                }
            }
        };
        self.run("Saving to the firmware…", work, done, window, cx);
    }

    fn restart(&mut self, id: Option<u16>, firmware: bool, window: &mut Window, cx: &mut Context<Self>) {
        if id.is_some() {
            self.edit.next = id;
        }
        let then = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            if this.sys.is_demo() {
                return this.say("Sample data: nothing was restarted.", cx);
            }
            let settings = if firmware { open_firmware_settings(&*this.sys) } else { Ok(()) };
            if let Err(e) = settings.and_then(|()| this.sys.restart()) {
                this.fail("Could not restart", &e);
            }
        };
        self.save(then, window, cx);
    }

    fn edit_form(&self, id: Option<u16>, cx: &mut App) -> EditForm {
        let entry = id.and_then(|id| self.edit.get(id));
        let part = match entry {
            Some(e) => e.partition(&self.parts).map(|p| p.hd.guid),
            None => self.esp.or_else(|| self.esps().next().map(|p| p.hd.guid)),
        };
        let args = entry.map_or(Some(String::new()), |e| e.option.args());
        let path = entry.map(|e| e.option.file()).unwrap_or_default();
        EditForm {
            id,
            fixed: entry.is_some_and(|e| part.is_none() || e.option.file().is_empty()),
            part,
            name: TextInput::new("Name", "", false, entry.map_or("", Entry::name), cx),
            path: TextInput::new("Boot file", "\\EFI\\folder\\file.efi", true, &path, cx),
            args: args.map(|a| TextInput::new("Parameters", "", true, &a, cx)),
            once: true,
            check: None,
            error: None,
        }
    }

    fn inputs_changed(&mut self, cx: &mut Context<Self>) {
        let parts = &self.parts;
        if let Some(Dialog::Edit(form)) = &mut self.dialog {
            let key = (form.part, plain_path(form.path.read(cx).text()));
            if form.check.as_ref().is_none_or(|c| c.0 != key) {
                let file = parts
                    .iter()
                    .find(|p| Some(p.hd.guid) == key.0)
                    .and_then(|p| p.file(&key.1));
                let result = match file {
                    Some(f) if f.is_file() => files::inspect(&f).map_err(|e| e.to_string()),
                    _ => Err("File not found on this partition.".into()),
                };
                form.check = Some((key, result));
            }
        }
        cx.notify();
    }

    fn submit_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The file may have changed since it was last checked.
        if let Some(Dialog::Edit(form)) = &mut self.dialog {
            form.check = None;
        }
        self.inputs_changed(cx);
        let Some(Dialog::Edit(form)) = &self.dialog else { return };
        match self.apply_entry(form, cx) {
            Ok((state, id)) => {
                self.edit = state;
                self.sel = Some(id);
                self.view = View::Boot;
                self.take_dialog(window, cx);
                self.fix_selection();
            }
            Err(e) => {
                let Some(Dialog::Edit(form)) = &mut self.dialog else { return };
                form.error = Some(e.to_string().into());
                cx.notify();
            }
        }
    }

    fn apply_entry(&self, form: &EditForm, cx: &App) -> Result<(State, u16)> {
        let name = form.name.read(cx).text().trim().to_string();
        if name.is_empty() {
            bail!("Enter a name.");
        }
        let mut state = self.edit.clone();
        let old = form.id.and_then(|id| state.get(id)).cloned();
        let mut entry = match old.clone() {
            Some(e) => e,
            None => Entry {
                id: state.free_id(&*self.sys, &self.saved)?,
                option: LoadOption {
                    attributes: ACTIVE,
                    description: String::new(),
                    device_path: vec![],
                    optional_data: vec![],
                },
                in_order: true,
            },
        };
        entry.option.description = name;
        if let Some(args) = &form.args
            && entry.option.args().as_deref() != Some(args.read(cx).text().trim())
        {
            entry.option.set_args(args.read(cx).text().trim());
        }
        if !form.fixed {
            let path = plain_path(form.path.read(cx).text());
            let part = form.part.and_then(|g| self.part(g)).context("Choose an EFI partition.")?;
            let same = old.as_ref().is_some_and(|e| {
                e.option.file() == path && e.partition(&self.parts).map(|p| p.hd) == Some(part.hd)
            });
            if !same {
                if !path.to_lowercase().ends_with(".efi") {
                    bail!("Choose a boot file that ends in .efi.");
                }
                if let Some((_, Err(e))) = &form.check {
                    bail!("{e}");
                }
                entry.point_to(&self.drive(part), &path);
            }
        }
        let id = entry.id;
        entry.option.encode()?;
        match state.get_mut(id) {
            Some(e) => *e = entry,
            None => {
                state.entries.push(entry);
                if form.once {
                    state.next = Some(id);
                }
            }
        }
        Ok((state, id))
    }

    // ---- EFI partition ----

    fn open_folder(&mut self, dir: Vec<String>) {
        self.dir = dir;
        self.file = None;
        self.list_files();
    }

    fn choose_esp(&mut self, guid: Guid) {
        self.esp = Some(guid);
        self.open_folder(vec![]);
        if matches!(&self.items, Ok(i) if i.iter().any(|i| i.dir && i.name.eq_ignore_ascii_case("EFI"))) {
            self.open_folder(vec!["EFI".into()]);
        }
    }

    fn file_path(&self) -> Option<PathBuf> {
        let file = self.file.as_ref()?;
        self.esp()?.file(&format!("{}\\{file}", self.dir_path()))
    }

    fn delete_file(&mut self, cx: &mut Context<Self>) {
        let (Some(path), Some(name)) = (self.file_path(), self.file.take()) else { return };
        match std::fs::remove_file(path) {
            Ok(()) => self.say(format!("Deleted {name}."), cx),
            Err(e) => self.fail("Could not delete the file", &e.into()),
        }
        self.list_files();
    }

    fn delete_folder(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.esp().and_then(|p| p.file(&self.dir_path())) else { return };
        // This only succeeds on an empty folder.
        match std::fs::remove_dir(path) {
            Ok(()) => {
                let name = self.dir.pop().unwrap_or_default();
                self.say(format!("Deleted {name}."), cx);
            }
            Err(e) => self.fail("Could not delete the folder", &e.into()),
        }
        self.list_files();
    }

    fn submit_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Folder { name, .. }) = &self.dialog else { return };
        let name = name.read(cx).text().trim().to_string();
        let result = (|| -> Result<()> {
            if !files::valid_name(&name) {
                bail!("Enter a name without \\ / : * ? \" < > |");
            }
            let path = self.esp().and_then(|p| p.file(&format!("{}\\{name}", self.dir_path())));
            let path = path.context("Windows cannot read this partition.")?;
            if path.exists() {
                bail!("Something with that name already exists here.");
            }
            Ok(std::fs::create_dir(path)?)
        })();
        match result {
            Ok(()) => {
                self.take_dialog(window, cx);
                let mut dir = self.dir.clone();
                dir.push(name);
                self.open_folder(dir);
            }
            Err(e) => {
                if let Some(Dialog::Folder { error, .. }) = &mut self.dialog {
                    *error = Some(e.to_string().into());
                }
                cx.notify();
            }
        }
    }

    fn switch_letter(&mut self, cx: &mut Context<Self>) {
        let Some(part) = self.esp().cloned() else { return };
        let result = match part.letter {
            Some(l) => self.sys.remove_letter(&part).map(|()| format!("Removed {l}:")),
            None => self.sys.assign_letter(&part).map(|l| format!("Available as {l}:")),
        };
        match result {
            Ok(text) => self.say(text, cx),
            Err(e) => self.fail("Could not change the drive letter", &e),
        }
        self.refresh_disks();
    }

    fn repair(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(part) = self.esp().cloned() else { return };
        let (sys, state, drive) = (self.sys.clone(), self.saved.clone(), self.drive(&part));
        let work = move || {
            backup::save_entries(&sys.backup_dir(), "Before repairing Windows", &state)?;
            sys.repair_windows(&part)
        };
        let done = move |this: &mut Self, result: Result<()>, _: &mut Window, cx: &mut Context<Self>| {
            this.reload();
            if let Err(e) = result {
                return this.fail("Could not repair Windows boot", &e);
            }
            let file = "\\EFI\\Microsoft\\Boot\\bootmgfw.efi";
            let found = this.edit.entries.iter().any(|e| {
                e.option.file().eq_ignore_ascii_case(file)
                    && matches!(e.option.device(), Device::Disk(hd) if hd.guid == drive.guid)
            });
            if !found && let Ok(id) = this.edit.free_id(&*this.sys, &this.saved) {
                let option = LoadOption {
                    attributes: ACTIVE,
                    description: "Windows Boot Manager".into(),
                    device_path: crate::loadopt::disk_file_path(&drive, file),
                    optional_data: vec![],
                };
                this.edit.entries.push(Entry { id, option, in_order: true });
                this.fix_selection();
                return this.say("Files repaired. Save changes to add the Windows entry.", cx);
            }
            this.say("Windows boot repaired. Check the boot order.", cx);
        };
        self.run("Repairing Windows boot…", work, done, window, cx);
    }

    // ---- Choosing and copying files ----

    fn places(&self) -> Vec<Place> {
        let letters: Vec<String> =
            self.esps().filter_map(|p| p.letter).map(|l| format!("{l}:")).collect();
        let mut places = self.sys.places();
        places.retain(|p| !letters.contains(&p.name));
        places
    }

    fn pick_form(&self, ret: Option<Box<EditForm>>) -> Result<PickForm> {
        let places = self.places();
        let first = places.first().context("There are no folders to choose from.")?;
        let mut form = PickForm {
            ret,
            source: Source::Computer(first.clone()),
            places,
            dir: vec![],
            items: Ok(vec![]),
            file: None,
        };
        form.list(&self.parts);
        Ok(form)
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ret = match self.take_dialog(window, cx) {
            Some(Dialog::Edit(form)) => Some(Box::new(form)),
            _ => None,
        };
        match self.pick_form(ret) {
            Ok(form) => self.open(Dialog::Pick(form), window, cx),
            Err(e) => self.fail("Could not open the file list", &e),
        }
    }

    fn update_pick(&mut self, change: impl FnOnce(&mut PickForm)) {
        if let Some(Dialog::Pick(form)) = &mut self.dialog {
            change(form);
            form.list(&self.parts);
        }
    }

    fn picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ready = matches!(&self.dialog, Some(Dialog::Pick(p)) if p.file.is_some());
        if !ready {
            return;
        }
        let Some(Dialog::Pick(mut pick)) = self.take_dialog(window, cx) else { return };
        let file = pick.file.clone().unwrap_or_default();
        match pick.source.clone() {
            Source::Esp(guid) => {
                let Some(mut form) = pick.ret.take() else { return };
                form.part = Some(guid);
                let path: String = pick.dir.iter().chain([&file]).map(|s| format!("\\{s}")).collect();
                form.path.update(cx, |i, cx| i.set_text(&path, cx));
                form.error = None;
                self.open(Dialog::Edit(*form), window, cx);
            }
            Source::Computer(place) => {
                let shown = [&place.name].into_iter().chain(&pick.dir).chain([&file]);
                let shown = shown.map(String::as_str).collect::<Vec<_>>().join("\\");
                let mut from = place.path;
                from.extend(&pick.dir);
                from.push(&file);
                let (part, dir) = match &pick.ret {
                    Some(form) => (form.part, "\\EFI\\custom".to_string()),
                    None => (self.esp, self.dir_path()),
                };
                let form = PlaceForm {
                    part,
                    dir: TextInput::new("Folder", "\\", true, &dir, cx),
                    name: TextInput::new("File name", "", true, &file, cx),
                    pick: Box::new(pick),
                    from,
                    shown,
                    remove: false,
                    clash: false,
                    replace: false,
                    error: None,
                };
                self.open(Dialog::Place(form), window, cx);
            }
        }
    }

    fn submit_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Place(form)) = &self.dialog else { return };
        let dir = plain_path(form.dir.read(cx).text());
        let name = form.name.read(cx).text().trim().to_string();
        let path = format!("{dir}\\{name}");
        let mut clash = false;
        let target = (|| -> Result<(PathBuf, String)> {
            let part = form.part.and_then(|g| self.part(g)).context("Choose an EFI partition.")?;
            if !files::valid_name(&name) {
                bail!("The file name is not valid.");
            }
            let to = part.file(&path).context("The folder name is not valid.")?;
            if form.pick.ret.is_some() && !name.to_lowercase().ends_with(".efi") {
                bail!("The file name must end in .efi.");
            }
            if to.exists() && !form.replace {
                clash = !to.is_dir();
                bail!("Something with that name already exists there.");
            }
            if form.from.metadata()?.len() > part.free {
                bail!("There is not enough free space on this partition.");
            }
            Ok((to, part.show(&path)))
        })();
        let (to, shown) = match target {
            Ok(t) => t,
            Err(e) => {
                let Some(Dialog::Place(form)) = &mut self.dialog else { return };
                form.clash |= clash;
                form.error = Some(e.to_string().into());
                return cx.notify();
            }
        };
        let (from, replace, remove) = (form.from.clone(), form.replace, form.remove);
        let work = move || files::place(&from, &to, replace, remove);
        let done = move |this: &mut Self, result: Result<()>, window: &mut Window, cx: &mut Context<Self>| {
            this.refresh_disks();
            if let Err(e) = result {
                if let Some(Dialog::Place(form)) = &mut this.dialog {
                    form.error = Some(format!("{e:#}").into());
                }
                return;
            }
            let Some(Dialog::Place(form)) = this.take_dialog(window, cx) else { return };
            this.say(format!("{} to {shown}", if remove { "Moved" } else { "Copied" }), cx);
            if let Some(mut edit) = form.pick.ret {
                edit.part = form.part;
                edit.path.update(cx, |i, cx| i.set_text(&path, cx));
                (edit.check, edit.error) = (None, None);
                this.open(Dialog::Edit(*edit), window, cx);
            } else {
                this.esp = form.part;
                this.open_folder(files::segments(&dir).iter().map(ToString::to_string).collect());
                this.file = Some(name);
                this.list_files();
            }
        };
        self.run("Copying the file…", work, done, window, cx);
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.take_dialog(window, cx) {
            Some(Dialog::Place(form)) => self.open(Dialog::Pick(*form.pick), window, cx),
            Some(Dialog::Pick(PickForm { ret: Some(form), .. })) => {
                self.open(Dialog::Edit(*form), window, cx);
            }
            _ => {}
        }
    }

    // ---- Backups ----

    fn back_up_entries(&mut self, cx: &mut Context<Self>) {
        match backup::save_entries(&self.sys.backup_dir(), "Manual backup", &self.saved) {
            Ok(_) => self.say("Backup created.", cx),
            Err(e) => self.fail("Could not make the backup", &e),
        }
        self.backups = backup::list(&self.sys.backup_dir());
        self.backup = 0;
    }

    fn back_up_partition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(part) = self.esp().cloned() else { return };
        let sys = self.sys.clone();
        let work = move || {
            let root = part.root.clone().context("Windows cannot read this partition.")?;
            let guid = backup::hex(&part.hd.guid);
            let (saved, mut skipped) = backup::save_files(&sys.backup_dir(), &root, guid, part.place())?;
            // Windows keeps its boot database and logs open, but can export a copy.
            skipped.retain(|p| {
                let name = p.file_name().unwrap_or_default().to_string_lossy().to_uppercase();
                if name != "BCD" {
                    return !name.starts_with("BCD.LOG");
                }
                match p.strip_prefix(&root) {
                    Ok(inner) => sys.export_bcd(&saved.files().join(inner)).is_err(),
                    Err(_) => true,
                }
            });
            Ok(skipped)
        };
        let done = |this: &mut Self, result: Result<Vec<PathBuf>>, _: &mut Window, cx: &mut Context<Self>| {
            this.backups = backup::list(&this.sys.backup_dir());
            this.backup = 0;
            match result {
                Ok(s) if s.is_empty() => this.say("Partition backed up. Find it in Backups.", cx),
                Ok(s) => this.fail("The backup is not complete", &in_use(&s)),
                Err(e) => this.fail("Could not back up the partition", &e),
            }
        };
        self.run("Backing up the partition…", work, done, window, cx);
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backup) = self.backups.get(self.backup) else { return };
        if backup.is_partition() {
            return self.open(Dialog::RestoreFiles, window, cx);
        }
        match backup.state() {
            Ok(state) => {
                self.edit = state;
                self.view = View::Boot;
                self.fix_selection();
                self.say("Backup loaded. Review it and save changes.", cx);
            }
            Err(e) => self.fail("Could not read the backup", &e),
        }
    }

    fn restore_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(backup) = self.backups.get(self.backup).cloned() else { return };
        let guid = backup.partition.as_ref().map(|p| p.0.clone()).unwrap_or_default();
        let part = self.esps().find(|p| backup::hex(&p.hd.guid) == guid);
        let Some(root) = part.and_then(|p| p.root.clone()) else {
            return self.fail(
                "Could not restore the files",
                &anyhow!("The partition this backup came from is not connected."),
            );
        };
        let work = move || files::copy_tree(&backup.files(), &root);
        let done = |this: &mut Self, result: Result<Vec<PathBuf>>, _: &mut Window, cx: &mut Context<Self>| {
            this.refresh_disks();
            match result {
                Ok(s) if s.is_empty() => this.say("Partition files restored.", cx),
                Ok(s) => this.fail("Some files were not restored", &in_use(&s)),
                Err(e) => this.fail("Could not restore the files", &e),
            }
        };
        self.run("Restoring the files…", work, done, window, cx);
    }

    fn delete_backup(&mut self, cx: &mut Context<Self>) {
        let Some(backup) = self.backups.get(self.backup) else { return };
        match backup.delete() {
            Ok(()) => self.say("Backup deleted.", cx),
            Err(e) => self.fail("Could not delete the backup", &e),
        }
        self.backups = backup::list(&self.sys.backup_dir());
        self.backup = self.backup.min(self.backups.len().saturating_sub(1));
    }

    // ---- Keyboard ----

    fn cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.menu = false;
        if matches!(self.dialog, Some(Dialog::Pick(_) | Dialog::Place(_))) {
            self.back(window, cx);
        } else {
            self.take_dialog(window, cx);
        }
    }

    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        match self.dialog {
            Some(Dialog::Edit(_)) => self.submit_entry(window, cx),
            Some(Dialog::Place(_)) => self.submit_place(window, cx),
            Some(Dialog::Folder { .. }) => self.submit_folder(window, cx),
            _ => {}
        }
    }

    fn idle(&self) -> bool {
        self.dialog.is_none() && self.busy.is_none() && self.access == Access::Ready
    }

    fn move_up(&mut self, _: &MoveUp, _: &mut Window, cx: &mut Context<Self>) {
        if self.idle() && self.view == View::Boot {
            self.move_selected(-1);
            cx.notify();
        }
    }

    fn move_down(&mut self, _: &MoveDown, _: &mut Window, cx: &mut Context<Self>) {
        if self.idle() && self.view == View::Boot {
            self.move_selected(1);
            cx.notify();
        }
    }

    fn refresh(&mut self, _: &Refresh, _: &mut Window, cx: &mut Context<Self>) {
        if self.idle() {
            if self.changes().is_empty() {
                self.reload();
            } else {
                self.refresh_disks();
            }
            cx.notify();
        }
    }
}

fn in_use(files: &[PathBuf]) -> anyhow::Error {
    let names: Vec<_> = files
        .iter()
        .take(5)
        .map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned())
        .collect();
    let more = if files.len() > 5 { " and others" } else { "" };
    anyhow!("These files were in use and were skipped: {}{more}.", names.join(", "))
}

pub fn start(sys: Arc<dyn System>) {
    gpui_platform::application().run(move |cx: &mut App| {
        input::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("tab", FocusNext, None),
            KeyBinding::new("shift-tab", FocusPrevious, None),
            KeyBinding::new("escape", Cancel, None),
            KeyBinding::new("enter", Submit, Some("TextInput")),
            KeyBinding::new("alt-up", MoveUp, None),
            KeyBinding::new("alt-down", MoveDown, None),
            KeyBinding::new("f5", Refresh, None),
        ]);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(1080.), px(680.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(860.), px(560.))),
            titlebar: Some(TitlebarOptions {
                title: Some("uefimanager".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| cx.new(|cx| Main::new(sys, window, cx)))
            .detach_and_log_err(cx);
        cx.activate(true);
    });
}
