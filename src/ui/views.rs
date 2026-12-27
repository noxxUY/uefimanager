//! The title bar and the three screens.

use super::dialogs::Dialog;
use super::theme::Theme;
use super::widgets::*;
use super::{FocusNext, FocusPrevious, Main, View};
use crate::files::{Item, size_text};
use crate::model::{Entry, Health};
use crate::system::{Access, windows::local_time};
use gpui::{
    AnyElement, Bounds, Context, Div, FontWeight, PathBuilder, Pixels, Point, Role, SharedString,
    Stateful, Window, WindowControlArea, canvas, deferred, div, point, prelude::*, px, rgb,
};

const ROW: f32 = 64.;
const TOP: f32 = 44.;
const LINE_X: f32 = 48.;

struct DraggedEntry {
    from: usize,
    name: SharedString,
}

struct DragLabel {
    name: SharedString,
    at: Point<Pixels>,
}

impl Render for DragLabel {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(window);
        div().pl(self.at.x).pt(self.at.y).child(
            div()
                .px(px(12.))
                .py(px(8.))
                .rounded(px(5.))
                .border_1()
                .border_color(t.ink)
                .bg(t.panel)
                .text_color(t.ink)
                .text_size(px(14.))
                .font_family("Segoe UI")
                .child(self.name.clone()),
        )
    }
}

impl Render for Main {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = Theme::of(window);
        let t = self.theme;
        self.reachable.set(self.dialog.is_none());
        let title_bar = self.title_bar(window, cx);
        let body = match self.access {
            Access::Ready => self.body(cx),
            Access::NotAdmin => self.notice(
                "Administrator access needed",
                "Windows only lets administrators read and change boot entries.",
                Some("Restart as administrator"),
                cx,
            ),
            Access::LegacyBios => self.notice(
                "This computer started in BIOS mode",
                "Boot entries only exist in UEFI mode. Turn on UEFI in the firmware settings; the system disk must use GPT.",
                None,
                cx,
            ),
        };
        self.reachable.set(true);
        let dialog = self.dialog(cx);
        column()
            .id("window")
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::refresh))
            .bg(t.bg)
            .text_color(t.ink)
            .font_family("Segoe UI")
            .text_size(px(14.))
            .line_height(px(20.))
            .child(title_bar)
            .child(
                column()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .children(dialog)
                    .children(self.busy.map(|label| {
                        let text = div().p(px(20.)).rounded(px(7.)).border_1().border_color(t.edge).bg(t.bg);
                        scrim().child(text.child(label))
                    })),
            )
    }
}

/// Dims what is behind a dialog and keeps the mouse away from it.
pub fn scrim() -> Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .p(px(16.))
        .bg(gpui::black().opacity(0.5))
}

impl Main {
    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let ready = self.access == Access::Ready;
        let control = |id: &'static str, label: &'static str, lines: Lines, area: WindowControlArea| {
            let close = area == WindowControlArea::Close;
            row()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .justify_center()
                .w(px(46.))
                .h_full()
                .occlude()
                .window_control_area(area)
                .hover(move |s| if close { s.bg(rgb(0xC42B1C)) } else { s.bg(t.sel) })
                .child(icon(lines, 16., 16., 1., t.ink))
        };
        let maximize = if window.is_maximized() { RESTORE } else { MAXIMIZE };
        row()
            .h(px(46.))
            .flex_none()
            .border_b_1()
            .border_color(t.line)
            .child(
                row()
                    .h_full()
                    .gap(px(8.))
                    .pl(px(14.))
                    .pr(px(20.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon(LOGO, 64., 20., 2.8, t.ink))
                    .child(bold("uefimanager")),
            )
            .when(ready, |d| {
                d.child(self.tab("Boot order", View::Boot, cx))
                    .child(self.tab("EFI partition", View::Esp, cx))
                    .child(self.tab("Backups", View::Backups, cx))
            })
            .child(div().flex_1().h_full().window_control_area(WindowControlArea::Drag))
            .when(ready, |d| d.child(self.restart_menu(cx)))
            .child(control("min", "Minimize", MINIMIZE, WindowControlArea::Min))
            .child(control("max", "Maximize", maximize, WindowControlArea::Max))
            .child(control("close", "Close", CLOSE, WindowControlArea::Close))
    }

    fn tab(&self, label: &'static str, view: View, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let on = self.view == view;
        let tab = row()
            .id(label)
            .role(Role::Tab)
            .aria_label(label)
            .aria_selected(on)
            .h_full()
            .px(px(13.))
            .border_b_2()
            .border_color(if on { t.ink } else { gpui::transparent_black() })
            .text_color(if on { t.ink } else { t.muted })
            .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
            .hover(move |s| s.text_color(t.ink))
            .child(label);
        self.press(tab, cx, move |this, _, _| {
            if this.dialog.is_none() {
                this.menu = false;
                this.view = view;
                if view == View::Esp {
                    if this.dir.is_empty() && this.file.is_none() && let Some(guid) = this.esp {
                        this.choose_esp(guid);
                    }
                    this.refresh_disks();
                }
            }
        })
    }

    fn restart_menu(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let button = self
            .button("restart", "Restart", Kind::Quiet, true, cx, |this, _, _| {
                this.menu = !this.menu && this.dialog.is_none();
            })
            .aria_expanded(self.menu);
        let next = self.edit.next.and_then(|id| self.edit.get(id));
        let detail = match next {
            Some(e) => format!("Uses “{}” this time", e.name()),
            None => "Follows the boot order".into(),
        };
        let mut item = |id: &'static str, label: &'static str, detail: String, firmware: bool| {
            let base = column()
                .id(id)
                .role(Role::MenuItem)
                .aria_label(label)
                .px(px(10.))
                .py(px(8.))
                .rounded(px(3.))
                .hover(move |s| s.bg(t.sel))
                .child(label)
                .child(div().text_color(t.muted).text_size(px(13.)).truncate().child(detail));
            self.press(base, cx, move |this, window, cx| {
                this.open(Dialog::Restart { id: None, firmware }, window, cx);
            })
        };
        let menu = self.menu.then(|| {
            let normal = item("restart-normal", "Restart normally", detail, false);
            let note = "No need to press F2 or Del at startup".into();
            let firmware = item("restart-firmware", "Open firmware settings", note, true);
            deferred(
                column()
                    .absolute()
                    .right_0()
                    .top(px(38.))
                    .w(px(290.))
                    .p(px(4.))
                    .occlude()
                    .bg(t.bg)
                    .border_1()
                    .border_color(t.edge)
                    .rounded(px(6.))
                    .shadow_lg()
                    .child(normal)
                    .child(firmware),
            )
        });
        div()
            .relative()
            .mr(px(6.))
            .child(button)
            .children(menu)
            .when(self.menu, |d| {
                d.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.menu = false;
                    cx.notify();
                }))
            })
    }

    fn notice(
        &self,
        title: &'static str,
        text: &'static str,
        action: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> Div {
        let button = action.map(|label| {
            self.button("elevate", label, Kind::Main, true, cx, |this, _, cx| {
                match this.sys.relaunch_as_admin() {
                    Ok(()) => cx.quit(),
                    Err(e) => this.fail("Could not get administrator access", &e),
                }
            })
        });
        row().size_full().justify_center().child(
            column()
                .w(px(440.))
                .items_start()
                .gap(px(8.))
                .child(bold(title).text_size(px(22.)).line_height(px(30.)))
                .child(div().w_full().text_size(px(15.)).text_color(self.theme.muted).child(text))
                .children(button.map(|b| div().mt(px(10.)).child(b))),
        )
    }

    fn body(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let (list, side) = match self.view {
            View::Boot => (self.boot_list(cx), self.boot_side(cx)),
            View::Esp => (self.esp_list(cx), self.esp_side(cx)),
            View::Backups => (self.backup_list(cx), self.backup_side(cx)),
        };
        let changes = self.changes();
        let toast = self.toast.clone().map(|text| {
            div()
                .absolute()
                .left(px(20.))
                .bottom(px(18.))
                .max_w(px(640.))
                .px(px(14.))
                .py(px(10.))
                .rounded(px(4.))
                .bg(t.ink)
                .text_color(t.bg)
                .child(text)
        });
        let name = match self.view {
            View::Boot => "boot",
            View::Esp => "esp",
            View::Backups => "backups",
        };
        column()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        column()
                            .id((name, 0usize))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .p(px(20.))
                            .child(list),
                    )
                    .child(
                        column()
                            .id((name, 1usize))
                            .flex_none()
                            .w(px(330.))
                            .h_full()
                            .overflow_y_scroll()
                            .p(px(20.))
                            .bg(t.panel)
                            .border_l_1()
                            .border_color(t.line)
                            .child(side),
                    )
                    .children(toast),
            )
            .when(!changes.is_empty(), |d| {
                let count = match changes.len() {
                    1 => "1 unsaved change".to_string(),
                    n => format!("{n} unsaved changes"),
                };
                d.child(
                    row()
                        .flex_none()
                        .gap(px(10.))
                        .px(px(20.))
                        .py(px(10.))
                        .bg(t.panel)
                        .border_t_1()
                        .border_color(t.edge)
                        .child(bold(count).flex_none())
                        .child(div().flex_1().min_w_0().truncate().text_color(t.muted).child(changes[0].clone()))
                        .child(self.button("discard", "Discard", Kind::Quiet, true, cx, |this, _, _| {
                            this.discard();
                        }))
                        .child(self.button("save", "Save changes", Kind::Main, true, cx, |this, window, cx| {
                            this.open(Dialog::Save, window, cx);
                        })),
                )
            })
    }

    fn head(&self, title: &'static str, text: &'static str, buttons: Vec<Stateful<Div>>) -> Div {
        div()
            .flex()
            .flex_none()
            .gap(px(8.))
            .mb(px(12.))
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .child(bold(title).text_size(px(20.)).line_height(px(26.)))
                    .child(div().text_color(self.theme.muted).child(text)),
            )
            .children(buttons)
    }

    // ---- Boot order ----

    fn boot_list(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let entries = &self.edit.entries;
        let new = self.button("new", "New entry", Kind::Normal, true, cx, |this, window, cx| {
            let form = this.edit_form(None, cx);
            this.open(Dialog::Edit(form), window, cx);
        });
        let head = self.head("Boot order", "The computer tries each entry from top to bottom.", vec![new]);
        if entries.is_empty() {
            let text = "There are no boot entries. Create one or restore a backup.";
            return column().child(head).child(div().text_color(t.muted).child(text));
        }
        let rows: Vec<_> = (0..entries.len()).map(|i| self.boot_row(i, cx)).collect();
        let on: Vec<bool> = entries.iter().map(Entry::enabled).collect();
        let next = entries.iter().position(|e| Some(e.id) == self.edit.next);
        let mut number = 0;
        let pads = entries.iter().enumerate().map(|(i, e)| {
            let y = TOP + ROW * i as f32 + ROW / 2.;
            let circle = |r: f32| {
                row()
                    .absolute()
                    .justify_center()
                    .left(px(LINE_X - r))
                    .top(px(y - r))
                    .size(px(r * 2.))
                    .rounded_full()
                    .border_2()
            };
            let pad = if e.enabled() {
                number += 1;
                let text = bold(number.to_string()).text_size(px(13.)).text_color(t.bg);
                circle(13.).bg(t.ink).border_color(t.ink).child(text)
            } else {
                circle(13.).bg(t.bg).border_color(t.edge)
            };
            let ring = (next == Some(i)).then(|| circle(18.).bg(t.bg).border_color(t.ink));
            div().children(ring).child(pad)
        });
        let pads: Vec<_> = pads.collect();
        column().child(head).child(
            column()
                .relative()
                .child(trace(on, next, t).absolute().left_0().top_0().w(px(78.)).h_full())
                .child(
                    div()
                        .absolute()
                        .left(px(LINE_X - 6.))
                        .top(px(16.))
                        .size(px(12.))
                        .rounded_full()
                        .border_2()
                        .border_color(t.ink)
                        .bg(t.bg),
                )
                .children(pads)
                .child(row().h(px(TOP)).pl(px(80.)).text_color(t.muted).child("Power on"))
                .children(rows),
        )
    }

    fn boot_row(&self, i: usize, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let e = &self.edit.entries[i];
        let (id, on, selected) = (e.id, e.enabled(), Some(e.id) == self.sel);
        let name = SharedString::from(e.name().to_string());
        let note = |text: &'static str| div().flex_none().text_size(px(13.)).child(text);
        let note = if self.edit.next == Some(id) {
            Some(note("Next restart only").font_weight(FontWeight::SEMIBOLD))
        } else {
            match self.health.get(&id) {
                Some(Health::FileMissing) => Some(note("File missing").text_color(t.danger)),
                Some(Health::DiskMissing) => Some(note("Disk not connected").text_color(t.danger)),
                _ if self.current == Some(id) => Some(note("In use now").text_color(t.muted)),
                _ if !e.in_order => Some(note("Not in the order").text_color(t.muted)),
                _ => None,
            }
        };
        let main = column()
            .id(("entry", i))
            .role(Role::ListItem)
            .aria_label(name.clone())
            .aria_selected(selected)
            .flex_1()
            .min_w_0()
            .h_full()
            .justify_center()
            .px(px(12.))
            .rounded(px(5.))
            .child(
                div()
                    .truncate()
                    .text_size(px(15.))
                    .map(|d| if on { d.font_weight(FontWeight::SEMIBOLD) } else { d.text_color(t.muted) })
                    .child(name.clone()),
            )
            .child(
                div().truncate().text_size(px(13.)).text_color(t.muted).child(e.location(&self.parts)),
            );
        let main = self.press(main, cx, move |this, _, _| this.sel = Some(id));
        let switch = self.switch(("on", i), format!("Enable {name}"), on, cx, move |this, _, _| {
            this.toggle(id);
        });
        row().h(px(ROW)).pl(px(76.)).child(
            row()
                .id(("row", i))
                .flex_1()
                .min_w_0()
                .h(px(58.))
                .gap(px(12.))
                .pr(px(12.))
                .rounded(px(5.))
                .border_1()
                .border_color(if selected { t.edge } else { gpui::transparent_black() })
                .when(selected, |d| d.bg(t.panel))
                .hover(move |s| s.bg(t.panel))
                .on_drag(DraggedEntry { from: i, name }, |drag, at, _, cx| {
                    let name = drag.name.clone();
                    cx.new(|_| DragLabel { name, at })
                })
                .drag_over::<DraggedEntry>(move |s, _, _, _| s.border_color(t.ink).bg(t.sel))
                .on_drop(cx.listener(move |this, drag: &DraggedEntry, _, cx| {
                    this.sel = this.edit.entries.get(drag.from).map(|e| e.id);
                    this.move_entry(drag.from, i);
                    cx.notify();
                }))
                .child(main)
                .children(note)
                .child(switch),
        )
    }

    fn boot_side(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Some(e) = self.selected() else {
            return div().text_color(t.muted).child("Select an entry to see its details.");
        };
        let id = e.id;
        let at = self.edit.entries.iter().position(|x| x.id == id).unwrap_or(0);
        let last = at + 1 == self.edit.entries.len();
        // Firmware may refuse to start a disabled entry, even just once.
        let (good, once) = (self.is_good(id) && e.enabled(), self.edit.next == Some(id));
        let problem = match self.health.get(&id) {
            Some(Health::FileMissing) => {
                Some("The boot file does not exist. This entry is probably left over from a removed system.")
            }
            Some(Health::DiskMissing) => Some("The disk this entry starts from is not connected."),
            _ => None,
        };
        let status = if self.current == Some(id) {
            "This computer started from this entry."
        } else if e.enabled() {
            "Enabled"
        } else {
            "Disabled. Enable it to start from it."
        };
        let file = e.option.file();
        let file = match e.partition(&self.parts) {
            Some(p) if !file.is_empty() => p.show(&file),
            _ => file,
        };
        let args = e.option.args().unwrap_or_else(|| "Internal data of this system".into());
        let binary = e.option.args().is_none();
        let half = |b: Stateful<Div>| b.flex_1().px(px(4.));
        let restart = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.open(Dialog::Restart { id: Some(id), firmware: false }, window, cx);
        };
        let (label, kind) = if once { ("Cancel boot once", Kind::On) } else { ("Boot once", Kind::Normal) };
        column()
            .child(bold(e.name().to_string()).text_size(px(18.)).line_height(px(24.)))
            .child(div().text_color(t.muted).child(status))
            .children(problem.map(|p| div().mt(px(10.)).text_color(t.danger).child(p)))
            .child(
                column()
                    .gap(px(8.))
                    .my(px(16.))
                    .child(self.button("go", "Restart into this entry", Kind::Main, good, cx, restart))
                    .child(self.button("once", label, kind, good || once, cx, move |this, _, _| {
                        this.edit.next = if once { None } else { Some(id) };
                    }))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(half(self.button("up", "Move up", Kind::Normal, at > 0, cx, |this, _, _| {
                                this.move_selected(-1);
                            })))
                            .child(half(self.button("down", "Move down", Kind::Normal, !last, cx, |this, _, _| {
                                this.move_selected(1);
                            }))),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(half(self.button("edit", "Edit", Kind::Normal, true, cx, move |this, window, cx| {
                                let form = this.edit_form(Some(id), cx);
                                this.open(Dialog::Edit(form), window, cx);
                            })))
                            .child(half(self.button("delete", "Delete", Kind::Danger, true, cx, |this, window, cx| {
                                this.open(Dialog::DeleteEntry, window, cx);
                            }))),
                    ),
            )
            .child(self.facts(&[
                ("Location", e.location(&self.parts), false),
                ("File", file, true),
                ("Parameters", args, !binary),
                ("Firmware ID", format!("Boot{id:04X}"), true),
            ]))
    }

    // ---- EFI partition ----

    /// The path of the open folder, each part clickable.
    pub fn crumbs(
        &self,
        id: &'static str,
        root: String,
        dir: &[String],
        cx: &mut Context<Self>,
        go: fn(&mut Self, usize),
    ) -> Div {
        let t = self.theme;
        let mut out = row().flex_wrap().flex_none().mb(px(4.));
        for (i, name) in [root].iter().chain(dir).enumerate() {
            let crumb = div()
                .id((id, i))
                .role(Role::Link)
                .aria_label(name.clone())
                .px(px(7.))
                .py(px(5.))
                .rounded(px(3.))
                .hover(move |s| s.bg(t.sel))
                .child(name.clone());
            out = out
                .when(i > 0, |d| d.child(div().text_color(t.muted).child("\\")))
                .child(self.press(crumb, cx, move |this, _, _| go(this, i)));
        }
        out
    }

    pub fn file_lines(
        &self,
        id: &'static str,
        items: &Result<Vec<Item>, String>,
        selected: Option<&str>,
        allowed: fn(&Item) -> bool,
        cx: &mut Context<Self>,
        go: fn(&mut Self, &Item),
    ) -> Vec<AnyElement> {
        let t = self.theme;
        let note = |text: String| div().px(px(9.)).py(px(8.)).text_color(t.muted).child(text);
        let items = match items {
            Err(e) => return vec![note(e.clone()).text_color(t.danger).into_any_element()],
            Ok(i) if i.is_empty() => return vec![note("This folder is empty.".into()).into_any_element()],
            Ok(i) => i,
        };
        let line = |(i, item): (usize, &Item)| {
            let detail = if item.dir { String::new() } else { size_text(item.size) };
            let (lines, on) = (if item.dir { FOLDER } else { FILE }, selected == Some(&item.name));
            if !item.dir && !allowed(item) {
                return row()
                    .gap(px(9.))
                    .h(px(38.))
                    .flex_none()
                    .px(px(9.))
                    .border_b_1()
                    .border_color(t.line)
                    .opacity(0.42)
                    .child(icon(lines, 16., 16., 1.3, t.ink))
                    .child(div().flex_1().min_w_0().truncate().child(item.name.clone()))
                    .child(div().text_size(px(13.)).child(detail))
                    .into_any_element();
            }
            let picked = item.clone();
            self.line((id, i), lines, &item.name, detail, on, cx, move |this, _, _| go(this, &picked))
                .into_any_element()
        };
        items.iter().enumerate().map(line).collect()
    }

    fn esp_list(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let readable = self.items.is_ok();
        let folder = self.button("folder", "New folder", Kind::Normal, readable, cx, |this, window, cx| {
            let dialog = Dialog::folder(cx);
            this.open(dialog, window, cx);
        });
        let add = self.button("add", "Add file", Kind::Main, readable, cx, |this, window, cx| {
            this.browse(window, cx);
        });
        let head = self.head("EFI partition", "The files that start each system.", vec![folder, add]);
        let Some(esp) = self.esp() else {
            let text = "No EFI partition was found on the connected disks.";
            return column().child(head).child(div().text_color(t.muted).child(text));
        };
        let cards: Vec<_> = self
            .esps()
            .enumerate()
            .map(|(i, p)| {
                let (guid, on) = (p.hd.guid, p.hd.guid == esp.hd.guid);
                let name = match p.letter {
                    Some(l) => format!("{l}: {}", p.place()),
                    None => p.place(),
                };
                let space = format!("{} free of {}", size_text(p.free), size_text(p.size));
                let card = column()
                    .id(("part", i))
                    .role(Role::Button)
                    .aria_label(name.clone())
                    .aria_selected(on)
                    .flex_1()
                    .min_w(px(210.))
                    .px(px(13.))
                    .py(px(11.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(if on { t.ink } else { t.line })
                    .when(on, |d| d.bg(t.panel))
                    .hover(move |s| s.bg(t.panel))
                    .child(bold(name))
                    .child(div().text_color(t.muted).text_size(px(13.)).child(space));
                self.press(card, cx, move |this, _, _| this.choose_esp(guid))
            })
            .collect();
        let root = esp.letter.map_or("EFI partition".into(), |l| format!("{l}:"));
        let crumbs = self.crumbs("crumb", root, &self.dir, cx, |this, i| {
            let dir = this.dir[..i].to_vec();
            this.open_folder(dir);
        });
        let lines = self.file_lines("file", &self.items, self.file.as_deref(), |_| true, cx, |this, item| {
            if item.dir {
                let mut dir = this.dir.clone();
                dir.push(item.name.clone());
                this.open_folder(dir);
            } else {
                let same = this.file.as_ref() == Some(&item.name);
                this.file = (!same).then(|| item.name.clone());
            }
        });
        column()
            .child(head)
            .child(div().flex().flex_wrap().flex_none().gap(px(8.)).mb(px(14.)).children(cards))
            .child(crumbs)
            .children(lines)
    }

    fn esp_side(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Some(p) = self.esp() else { return div() };
        let title = |text: String| bold(text).text_size(px(18.)).line_height(px(24.));
        if let Some(file) = &self.file {
            let path = format!("{}\\{file}", self.dir_path());
            let size = self.items.iter().flatten().find(|i| i.name == *file).map_or(0, |i| i.size);
            let is_efi = file.to_lowercase().ends_with(".efi");
            let create = is_efi.then(|| {
                self.button("from", "Create boot entry", Kind::Main, true, cx, |this, window, cx| {
                    let form = this.edit_form(None, cx);
                    let path = format!("{}\\{}", this.dir_path(), this.file.clone().unwrap_or_default());
                    form.path.update(cx, |i, cx| i.set_text(&path, cx));
                    this.open(Dialog::Edit(form), window, cx);
                })
            });
            let delete = self.button("delete-file", "Delete file", Kind::Danger, true, cx, |this, window, cx| {
                this.open(Dialog::DeleteFile, window, cx);
            });
            return column()
                .child(title(file.clone()))
                .child(column().gap(px(8.)).my(px(16.)).children(create).child(delete))
                .child(self.facts(&[("Path", p.show(&path), true), ("Size", size_text(size), false)]));
        }
        let empty = !self.dir.is_empty() && matches!(&self.items, Ok(i) if i.is_empty());
        let letter = if p.letter.is_some() { "Remove drive letter" } else { "Assign drive letter" };
        let used: Vec<_> = self
            .edit
            .entries
            .iter()
            .filter(|e| e.partition(&self.parts).is_some_and(|q| q.hd.guid == p.hd.guid))
            .map(Entry::name)
            .collect();
        let used = if used.is_empty() { "No entries".into() } else { used.join(", ") };
        let readable = p.root.is_some();
        column()
            .child(title(p.letter.map_or("EFI partition".into(), |l| format!("{l}:"))))
            .child(div().text_color(t.muted).child(p.place()))
            .child(
                column()
                    .gap(px(8.))
                    .my(px(16.))
                    .children(empty.then(|| {
                        self.button("delete-folder", "Delete empty folder", Kind::Danger, true, cx, |this, _, cx| {
                            this.delete_folder(cx);
                        })
                    }))
                    .child(self.button("backup-part", "Back up partition", Kind::Normal, readable, cx, |this, window, cx| {
                        this.back_up_partition(window, cx);
                    }))
                    .child(self.button("letter", letter, Kind::Normal, readable, cx, |this, _, cx| {
                        this.switch_letter(cx);
                    }))
                    .children(self.holds_windows(p).then(|| {
                        self.button("repair", "Repair Windows boot", Kind::Normal, true, cx, |this, window, cx| {
                            this.open(Dialog::Repair, window, cx);
                        })
                    })),
            )
            .child(self.facts(&[("Used by", used, false)]))
    }

    // ---- Backups ----

    fn backup_list(&self, cx: &mut Context<Self>) -> Div {
        let new = self.button("backup-now", "Back up now", Kind::Normal, true, cx, |this, _, cx| {
            this.back_up_entries(cx);
        });
        let head = self.head("Backups", "One is made automatically each time you save changes.", vec![new]);
        let lines: Vec<_> = self
            .backups
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let on = i == self.backup;
                self.line(("backup", i), FILE, &b.title, local_time(b.time), on, cx, move |this, _, _| {
                    this.backup = i;
                })
            })
            .collect();
        let empty = lines.is_empty().then(|| div().text_color(self.theme.muted).child("There are no backups yet."));
        column().child(head).children(lines).children(empty)
    }

    fn backup_side(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Some(b) = self.backups.get(self.backup) else { return div() };
        let changes = match b.state() {
            Ok(state) if !b.is_partition() => {
                let mut now = self.edit.clone();
                now.next = None;
                Some(now.changes(&state))
            }
            _ => None,
        };
        let useful = changes.as_ref().is_none_or(|c| !c.is_empty());
        let detail = match (&changes, &b.partition) {
            (_, Some((_, place))) => column().child(div().text_color(t.muted).child(format!("All files from {place}."))),
            (Some(c), _) if c.is_empty() => {
                column().child(div().text_color(t.muted).child("It matches the current entries."))
            }
            (Some(c), _) => column().child(bold("Restoring will")).children(self.sentences(c)),
            _ => column().child(div().text_color(t.danger).child("This backup is damaged.")),
        };
        column()
            .child(bold(b.title.clone()).text_size(px(18.)).line_height(px(24.)))
            .child(div().text_color(t.muted).child(local_time(b.time)))
            .child(
                column()
                    .gap(px(8.))
                    .my(px(16.))
                    .child(self.button("restore", "Restore", Kind::Main, useful, cx, |this, window, cx| {
                        this.restore(window, cx);
                    }))
                    .child(self.button("delete-backup", "Delete backup", Kind::Danger, true, cx, |this, window, cx| {
                        this.open(Dialog::DeleteBackup, window, cx);
                    })),
            )
            .child(detail)
    }

    pub fn sentences(&self, list: &[String]) -> Vec<Div> {
        let line = self.theme.line;
        let item = |s: &String| div().py(px(8.)).border_b_1().border_color(line).child(s.clone());
        list.iter().map(item).collect()
    }
}

/// The line from "Power on" through the enabled entries, around the disabled ones,
/// with a dashed branch to the entry that boots next.
fn trace(on: Vec<bool>, next: Option<usize>, t: Theme) -> gpui::Canvas<()> {
    canvas(
        |_, _, _| (),
        move |b: Bounds<Pixels>, (), window, _| {
            let (x, aside, far, half) = (LINE_X, 24., 8., ROW / 2.);
            let y = |i: usize| TOP + ROW * i as f32 + half;
            let mut points = vec![(x, 22.)];
            let mut lane = x;
            let last = on.iter().rposition(|on| *on);
            for (i, on) in on.iter().enumerate().take(last.map_or(0, |l| l + 1)) {
                let to = if *on { x } else { aside };
                if to != lane {
                    points.push((lane, y(i) - half - 12.));
                    points.push((to, y(i) - half + 12.));
                    lane = to;
                }
                points.push((lane, y(i)));
            }
            let mut draw = |points: &[(f32, f32)], dashed: bool| {
                let mut path = PathBuilder::stroke(px(2.5));
                if dashed {
                    path = path.dash_array(&[px(5.), px(4.)]);
                }
                for (i, (x, y)) in points.iter().enumerate() {
                    let at = b.origin + point(px(*x), px(*y));
                    if i == 0 { path.move_to(at) } else { path.line_to(at) }
                }
                if points.len() > 1 && let Ok(path) = path.build() {
                    window.paint_path(path, t.ink);
                }
            };
            draw(&points, false);
            if let Some(i) = next {
                let y = y(i);
                let turn = far + 12.;
                draw(&[(x, 22.), (turn, 22.), (far, 34.), (far, y - 12.), (turn, y), (x, y)], true);
            }
        },
    )
}

