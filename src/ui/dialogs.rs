//! Everything that opens over the window.

use super::input::TextInput;
use super::views::scrim;
use super::widgets::*;
use super::{Guid, Main, plain_path};
use crate::files::{self, EfiFile, Item, size_text};
use crate::model::Entry;
use crate::system::{Partition, Place, windows::local_time};
use gpui::{AnyElement, App, Context, Div, Entity, Role, SharedString, Window, div, prelude::*, px};
use std::path::PathBuf;

type Check = ((Option<Guid>, String), Result<EfiFile, String>);

pub struct EditForm {
    /// The entry being edited, or `None` for a new one.
    pub id: Option<u16>,
    /// Entries that do not start from a file on a known disk only get a new name.
    pub fixed: bool,
    pub part: Option<Guid>,
    pub name: Entity<TextInput>,
    pub path: Entity<TextInput>,
    /// `None` when the parameters are binary data that must be kept as is.
    pub args: Option<Entity<TextInput>>,
    pub once: bool,
    pub check: Option<Check>,
    pub error: Option<SharedString>,
}

#[derive(Clone)]
pub enum Source {
    Computer(Place),
    Esp(Guid),
}

pub struct PickForm {
    /// The entry form to go back to, or `None` when adding a file to the partition.
    pub ret: Option<Box<EditForm>>,
    pub source: Source,
    pub places: Vec<Place>,
    pub dir: Vec<String>,
    pub items: Result<Vec<Item>, String>,
    pub file: Option<String>,
}

impl PickForm {
    pub fn list(&mut self, parts: &[Partition]) {
        let root = match &self.source {
            Source::Computer(place) => Some(place.path.clone()),
            Source::Esp(guid) => {
                let part = parts.iter().find(|p| p.hd.guid == *guid);
                part.and_then(|p| p.root.clone())
            }
        };
        self.items = match root {
            Some(mut path) => {
                path.extend(&self.dir);
                files::list(&path).map_err(|e| format!("Could not open this folder: {e}"))
            }
            None => Err("Windows cannot read this partition.".into()),
        };
    }
}

pub struct PlaceForm {
    pub pick: Box<PickForm>,
    pub from: PathBuf,
    /// The original path as the picker shows it.
    pub shown: String,
    pub part: Option<Guid>,
    pub dir: Entity<TextInput>,
    pub name: Entity<TextInput>,
    pub remove: bool,
    pub clash: bool,
    pub replace: bool,
    pub error: Option<SharedString>,
}

pub enum Dialog {
    Save,
    DeleteEntry,
    DeleteFile,
    DeleteBackup,
    Repair,
    RestoreFiles,
    Restart { id: Option<u16>, firmware: bool },
    Rejected { text: SharedString },
    Failed { title: SharedString, text: SharedString },
    Folder { name: Entity<TextInput>, error: Option<SharedString> },
    Edit(EditForm),
    Pick(PickForm),
    Place(PlaceForm),
}

impl Dialog {
    pub fn folder(cx: &mut App) -> Self {
        let name = TextInput::new("Folder name", "", false, "", cx);
        Self::Folder { name, error: None }
    }

    pub fn inputs(&self) -> Vec<Entity<TextInput>> {
        match self {
            Self::Folder { name, .. } => vec![name.clone()],
            Self::Edit(f) if f.fixed => {
                [Some(&f.name), f.args.as_ref()].into_iter().flatten().cloned().collect()
            }
            Self::Edit(f) => {
                [Some(&f.name), Some(&f.path), f.args.as_ref()].into_iter().flatten().cloned().collect()
            }
            Self::Place(f) => vec![f.dir.clone(), f.name.clone()],
            _ => vec![],
        }
    }
}

type Act = fn(&mut Main, &mut Window, &mut Context<Main>);

impl Main {
    pub fn dialog(&self, cx: &mut Context<Self>) -> Option<Div> {
        let dialog = self.dialog.as_ref()?;
        let changes = self.changes();
        let name = self.selected().map(|e| e.name().to_string()).unwrap_or_default();
        let content = match dialog {
            Dialog::Save => self.confirm(
                "Save to firmware",
                "The current entries are backed up first.",
                self.sentences(&changes),
                ("Save changes", Kind::Main),
                |this, window, cx| {
                    let then = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                        this.say("Changes saved. The previous version is in Backups.", cx);
                    };
                    this.save(then, window, cx);
                },
                cx,
            ),
            Dialog::DeleteEntry => self.confirm(
                format!("Delete “{name}”?"),
                "Removes the boot entry only. The system’s files stay on the disk.",
                vec![],
                ("Delete entry", Kind::Danger),
                |this, _, _| this.delete_entry(),
                cx,
            ),
            Dialog::DeleteFile => self.confirm(
                format!("Delete {}?", self.file.clone().unwrap_or_default()),
                "Any system that needs this file will stop booting. This happens now and cannot be undone.",
                vec![],
                ("Delete file", Kind::Danger),
                |this, _, cx| this.delete_file(cx),
                cx,
            ),
            Dialog::DeleteBackup => self.confirm(
                "Delete this backup?",
                "This cannot be undone.",
                vec![],
                ("Delete backup", Kind::Danger),
                |this, _, cx| this.delete_backup(cx),
                cx,
            ),
            Dialog::Repair if !changes.is_empty() => self.message(
                "Save or discard your changes first",
                "Repairing Windows reads the boot entries again, which would lose them.",
                cx,
            ),
            Dialog::Repair => self.confirm(
                "Repair Windows boot?",
                "Copies the Windows boot files to this partition again and restores the entry if it is missing. Windows may move itself to the top of the boot order. Other systems’ files are not touched.",
                vec![],
                ("Repair", Kind::Main),
                |this, window, cx| this.repair(window, cx),
                cx,
            ),
            Dialog::RestoreFiles => {
                let b = self.backups.get(self.backup)?;
                let place = b.partition.as_ref().map(|p| p.1.clone()).unwrap_or_default();
                let text = format!(
                    "Puts back the files that were on {place} on {}. Files added since then are kept.",
                    local_time(b.time)
                );
                self.confirm(
                    "Restore the partition files?",
                    text,
                    vec![],
                    ("Restore", Kind::Main),
                    |this, window, cx| this.restore_files(window, cx),
                    cx,
                )
            }
            Dialog::Restart { id, firmware } => {
                let entry = id.and_then(|id| self.edit.get(id)).map(Entry::name);
                let title = match entry {
                    _ if *firmware => "Restart into firmware settings?".into(),
                    Some(name) => format!("Restart into “{name}”?"),
                    None => "Restart now?".into(),
                };
                let text = if changes.is_empty() {
                    "Save your work first. Open programs will be closed."
                } else {
                    "Your unsaved changes will be saved first. Save your work: open programs will be closed."
                };
                self.confirm_with(title, text, vec![], ("Restart", Kind::Main), cx, |this, d, window, cx| {
                    if let Dialog::Restart { id, firmware } = d {
                        this.restart(id, firmware, window, cx);
                    }
                })
            }
            Dialog::Rejected { text } => {
                let hint = "The boot order on screen has not been saved. Some motherboards block changes: look for a boot order lock in the firmware settings and turn it off.";
                let discard = self.button("reject-discard", "Discard changes", Kind::Normal, true, cx, |this, window, cx| {
                    this.take_dialog(window, cx);
                    this.discard();
                });
                let review = self.button("review", "Review changes", Kind::Main, true, cx, |this, window, cx| {
                    let pending = !this.changes().is_empty();
                    this.take_dialog(window, cx);
                    if pending {
                        this.open(Dialog::Save, window, cx);
                    }
                });
                column()
                    .child(self.title("The changes were not saved"))
                    .child(div().text_color(self.theme.danger).child(text.clone()))
                    .child(div().mt(px(8.)).text_color(self.theme.muted).child(hint))
                    .child(foot().child(discard).child(review))
            }
            Dialog::Failed { title, text } => self.message(title.clone(), text.clone(), cx),
            Dialog::Folder { name, error } => {
                let place = self.esp().map(|p| p.show(&format!("{}\\", self.dir_path())));
                column()
                    .child(self.title("New folder"))
                    .child(self.field("Name", name.clone()))
                    .child(div().mt(px(8.)).text_color(self.theme.muted).children(place.map(|p| format!("In {p}"))))
                    .child(self.error(error))
                    .child(
                        foot()
                            .child(self.cancel_button(cx))
                            .child(self.button("create-folder", "Create folder", Kind::Main, true, cx, Self::submit_folder)),
                    )
            }
            Dialog::Edit(form) => self.edit_dialog(form, cx),
            Dialog::Pick(form) => self.pick_dialog(form, cx),
            Dialog::Place(form) => self.place_dialog(form, cx),
        };
        let t = self.theme;
        let wide = matches!(dialog, Dialog::Pick(_));
        Some(
            scrim().child(
                column()
                    .id("dialog")
                    .role(Role::Dialog)
                    .w(px(if wide { 740. } else { 500. }))
                    .max_h_full()
                    .overflow_y_scroll()
                    .p(px(22.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(t.edge)
                    .bg(t.bg)
                    .child(content.flex_none()),
            ),
        )
    }

    // ---- Pieces ----

    fn title(&self, text: impl Into<SharedString>) -> Div {
        bold(text).text_size(px(18.)).line_height(px(24.)).mb(px(5.))
    }

    fn error(&self, error: &Option<SharedString>) -> Div {
        let text = error.clone().map(|e| div().mt(px(10.)).text_color(self.theme.danger).child(e));
        div().children(text)
    }

    fn field(&self, label: &'static str, input: Entity<TextInput>) -> Div {
        column().mt(px(13.)).gap(px(4.)).child(bold(label)).child(input)
    }

    fn cancel_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.button("cancel", "Cancel", Kind::Normal, true, cx, |this, window, cx| {
            this.take_dialog(window, cx);
        })
    }

    fn message(&self, title: impl Into<SharedString>, text: impl Into<SharedString>, cx: &mut Context<Self>) -> Div {
        let close = self.button("cancel", "Close", Kind::Main, true, cx, |this, window, cx| {
            this.take_dialog(window, cx);
        });
        column()
            .child(self.title(title))
            .child(div().text_color(self.theme.muted).child(text.into()))
            .child(foot().child(close))
    }

    fn confirm(
        &self,
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        list: Vec<Div>,
        button: (&'static str, Kind),
        action: Act,
        cx: &mut Context<Self>,
    ) -> Div {
        self.confirm_with(title, text, list, button, cx, move |this, _, window, cx| action(this, window, cx))
    }

    fn confirm_with(
        &self,
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        list: Vec<Div>,
        (label, kind): (&'static str, Kind),
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, Dialog, &mut Window, &mut Context<Self>) + 'static,
    ) -> Div {
        let ok = self.button("confirm", label, kind, true, cx, move |this, window, cx| {
            if let Some(dialog) = this.take_dialog(window, cx) {
                action(this, dialog, window, cx);
            }
        });
        column()
            .child(self.title(title))
            .child(div().text_color(self.theme.muted).child(text.into()))
            .when(!list.is_empty(), |d| {
                d.child(column().mt(px(12.)).border_t_1().border_color(self.theme.line).children(list))
            })
            .child(foot().child(self.cancel_button(cx)).child(ok))
    }

    fn partition_choice(&self, current: Option<Guid>, cx: &mut Context<Self>, set: fn(&mut Self, Guid)) -> Div {
        let options: Vec<_> = self
            .esps()
            .enumerate()
            .map(|(i, p)| {
                let guid = p.hd.guid;
                let letter = p.letter.map_or(String::new(), |l| format!("{l}: "));
                let label = format!("{letter}{} ({} free)", p.place(), size_text(p.free));
                self.option(("esp-option", i), label, current == Some(guid), true, cx, move |this, _, cx| {
                    set(this, guid);
                    this.inputs_changed(cx);
                })
            })
            .collect();
        column().mt(px(13.)).gap(px(2.)).child(bold("EFI partition")).children(options)
    }

    // ---- Entry ----

    fn edit_dialog(&self, form: &EditForm, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let new = form.id.is_none();
        let check = form.check.as_ref().filter(|c| !c.0.1.is_empty()).map(|(_, result)| {
            let small = column().mt(px(6.)).text_size(px(13.)).line_height(px(19.)).text_color(t.muted);
            match result {
                Err(e) => small.text_color(t.danger).child(e.clone()),
                Ok(f) => {
                    let found = format!("File found, EFI program for this computer, {}.", size_text(f.size));
                    let (color, sign) = match (f.signed, self.secure_boot) {
                        (true, true) => (t.muted, "Signed. Secure Boot is on, so the firmware must also trust the signer."),
                        (true, false) => (t.muted, "Signed."),
                        (false, true) => (t.danger, "Not signed. Secure Boot is on, so the firmware will refuse to start it."),
                        (false, false) => (t.muted, "Not signed. It will not start if you turn Secure Boot on."),
                    };
                    small.child(found).child(div().text_color(color).child(sign))
                }
            }
        });
        let disk = (!form.fixed).then(|| {
            let choice = self.partition_choice(form.part, cx, |this, guid| {
                if let Some(Dialog::Edit(form)) = &mut this.dialog {
                    form.part = Some(guid);
                }
            });
            let browse = self.button("browse", "Browse", Kind::Normal, true, cx, Self::browse);
            column()
                .child(choice)
                .child(
                    column()
                        .mt(px(13.))
                        .gap(px(4.))
                        .child(bold("Boot file"))
                        .child(row().gap(px(8.)).child(div().flex_1().min_w_0().child(form.path.clone())).child(browse)),
                )
                .children(check)
        });
        let args = match &form.args {
            Some(args) => self.field("Parameters (optional)", args.clone()),
            None => div()
                .mt(px(13.))
                .text_color(t.muted)
                .child("This entry has internal data from its system, which is kept as it is."),
        };
        let once = new.then(|| {
            column()
                .mt(px(13.))
                .child(self.option("try", "Try it on the next restart only", form.once, false, cx, |this, _, _| {
                    if let Some(Dialog::Edit(form)) = &mut this.dialog {
                        form.once = !form.once;
                    }
                }))
                .child(div().pl(px(29.)).text_size(px(13.)).line_height(px(19.)).text_color(t.muted).child(
                    "It is added last in the order. If it doesn’t start, restart again to use your normal order.",
                ))
        });
        let (title, label) = if new { ("New entry", "Create entry") } else { ("Edit entry", "Apply") };
        column()
            .child(self.title(title))
            .child(self.field("Name", form.name.clone()).mt(px(8.)))
            .children(disk)
            .child(args)
            .children(once)
            .child(self.error(&form.error))
            .child(
                foot()
                    .child(self.cancel_button(cx))
                    .child(self.button("apply", label, Kind::Main, true, cx, Self::submit_entry)),
            )
    }

    // ---- File picker ----

    fn pick_dialog(&self, form: &PickForm, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let adding = form.ret.is_none();
        let place = |id: (&'static str, usize), name: String, detail: Option<String>, on: bool, source: Source, cx: &mut Context<Self>| {
            let base = column()
                .id(id)
                .role(Role::ListItem)
                .aria_label(name.clone())
                .aria_selected(on)
                .flex_none()
                .px(px(8.))
                .py(px(7.))
                .rounded(px(3.))
                .when(on, |d| d.bg(t.sel))
                .hover(move |s| s.bg(t.sel))
                .child(div().truncate().child(name))
                .children(detail.map(|d| div().text_size(px(13.)).text_color(t.muted).child(d)));
            self.press(base, cx, move |this, _, _| {
                let source = source.clone();
                this.update_pick(|f| {
                    f.source = source;
                    f.dir.clear();
                    f.file = None;
                });
            })
            .into_any_element()
        };
        let heading = |text: &'static str| {
            div().px(px(8.)).pt(px(6.)).pb(px(3.)).text_size(px(13.)).text_color(t.muted).child(text).into_any_element()
        };
        let mut places: Vec<AnyElement> = vec![heading("This computer")];
        for (i, p) in form.places.iter().enumerate() {
            let on = matches!(&form.source, Source::Computer(c) if c.path == p.path);
            places.push(place(("place", i), p.name.clone(), None, on, Source::Computer(p.clone()), cx));
        }
        if !adding {
            places.push(heading("EFI partitions"));
            for (i, p) in self.esps().enumerate() {
                let on = matches!(&form.source, Source::Esp(g) if *g == p.hd.guid);
                let name = p.letter.map_or("EFI partition".into(), |l| format!("{l}:"));
                places.push(place(("esp-place", i), name, Some(p.place()), on, Source::Esp(p.hd.guid), cx));
            }
        }
        let root = match &form.source {
            Source::Computer(p) => p.name.clone(),
            Source::Esp(g) => self
                .part(*g)
                .and_then(|p| p.letter)
                .map_or("EFI partition".into(), |l| format!("{l}:")),
        };
        let crumbs = self.crumbs("pick-crumb", root, &form.dir, cx, |this, i| {
            this.update_pick(|f| {
                f.dir.truncate(i);
                f.file = None;
            });
        });
        let allowed: fn(&Item) -> bool = if adding { |_| true } else { |i| i.name.to_lowercase().ends_with(".efi") };
        let lines = self.file_lines("pick-file", &form.items, form.file.as_deref(), allowed, cx, |this, item| {
            this.update_pick(|f| {
                if item.dir {
                    f.dir.push(item.name.clone());
                    f.file = None;
                } else {
                    f.file = Some(item.name.clone());
                }
            });
        });
        let (title, text) = if adding {
            let to = self.esp().map(|p| p.show(&format!("{}\\", self.dir_path()))).unwrap_or_default();
            ("Add file", format!("It will be copied or moved to {to}"))
        } else {
            (
                "Choose a boot file",
                "Files on this computer are copied to an EFI partition first, so the firmware can read them.".into(),
            )
        };
        let next = if matches!(form.source, Source::Esp(_)) { "Use this file" } else { "Continue" };
        let back = if adding { "Cancel" } else { "Back" };
        column()
            .child(self.title(title))
            .child(div().text_color(t.muted).child(text))
            .child(
                div()
                    .flex()
                    .mt(px(14.))
                    .h(px(300.))
                    .border_1()
                    .border_color(t.line)
                    .rounded(px(5.))
                    .overflow_hidden()
                    .child(
                        column()
                            .id("places")
                            .w(px(200.))
                            .flex_none()
                            .h_full()
                            .overflow_y_scroll()
                            .p(px(8.))
                            .bg(t.panel)
                            .border_r_1()
                            .border_color(t.line)
                            .children(places),
                    )
                    .child(
                        column()
                            .id("files")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .p(px(8.))
                            .child(crumbs)
                            .children(lines),
                    ),
            )
            .child(
                foot()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(t.muted)
                            .child(form.file.clone().unwrap_or_else(|| "No file selected".into())),
                    )
                    .child(self.button("back", back, Kind::Normal, true, cx, Self::back))
                    .child(self.button("choose", next, Kind::Main, form.file.is_some(), cx, Self::picked)),
            )
    }

    fn place_dialog(&self, form: &PlaceForm, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let dir = plain_path(form.dir.read(cx).text());
        let part = form.part.and_then(|g| self.part(g));
        let target = format!("{dir}\\{}", form.name.read(cx).text().trim());
        let target = part.map_or(target.clone(), |p| p.show(&target));
        let missing = part.and_then(|p| p.file(&dir)).is_some_and(|d| !d.exists());
        let choice = self.partition_choice(form.part, cx, |this, guid| {
            if let Some(Dialog::Place(form)) = &mut this.dialog {
                form.part = Some(guid);
            }
        });
        let mut mode = |id: &'static str, label: &'static str, remove: bool| {
            self.option(id, label, form.remove == remove, true, cx, move |this, _, _| {
                if let Some(Dialog::Place(form)) = &mut this.dialog {
                    form.remove = remove;
                }
            })
        };
        let (copy, remove) = (mode("copy", "Copy", false), mode("move", "Move (removes the original)", true));
        let replace = form.clash.then(|| {
            div().mt(px(10.)).child(self.option("replace", "Replace the existing file", form.replace, false, cx, |this, _, _| {
                if let Some(Dialog::Place(form)) = &mut this.dialog {
                    form.replace = !form.replace;
                    form.error = None;
                }
            }))
        });
        let (title, label) = if form.remove {
            ("Move to EFI partition", "Move file")
        } else {
            ("Copy to EFI partition", "Copy file")
        };
        column()
            .child(self.title(title))
            .child(div().text_color(t.muted).child(format!("From {}", form.shown)))
            .child(choice)
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(self.field("Folder", form.dir.clone()).flex_1().min_w_0())
                    .child(self.field("File name", form.name.clone()).flex_1().min_w_0()),
            )
            .child(div().flex().gap(px(18.)).mt(px(13.)).child(copy).child(remove))
            .child(
                column()
                    .mt(px(12.))
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(4.))
                    .bg(t.panel)
                    .child(div().font_family("Consolas").child(target))
                    .children(missing.then(|| {
                        div().text_size(px(13.)).text_color(t.muted).child("The folder will be created.")
                    })),
            )
            .children(replace)
            .child(self.error(&form.error))
            .child(
                foot()
                    .child(self.button("back", "Back", Kind::Normal, true, cx, Self::back))
                    .child(self.button("place", label, Kind::Main, true, cx, Self::submit_place)),
            )
    }
}

fn foot() -> Div {
    row().justify_end().gap(px(8.)).mt(px(20.))
}
