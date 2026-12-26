//! Small building blocks shared by every screen.

use super::Main;
use gpui::{
    Bounds, ClickEvent, Context, Div, FontWeight, Hsla, PathBuilder, Pixels, Role, SharedString,
    Stateful, Toggled, Window, canvas, div, point, prelude::*, px,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Normal,
    Main,
    Danger,
    On,
    Quiet,
}

pub type Lines = &'static [&'static [(f32, f32)]];
pub const LOGO: Lines = &[
    &[(13., 9.), (13., 38.), (26., 51.), (38., 51.), (51., 38.), (51., 9.)],
    &[(32., 9.), (32., 33.)],
];
pub const FOLDER: Lines =
    &[&[(1.5, 3.5), (6.5, 3.5), (8., 5.5), (14.5, 5.5), (14.5, 13.), (1.5, 13.), (1.5, 2.8)]];
pub const FILE: Lines = &[
    &[(9.5, 1.5), (3.5, 1.5), (3.5, 14.5), (12.5, 14.5), (12.5, 4.5), (9.5, 1.5), (9.5, 4.5), (12.5, 4.5)],
];
pub const CHECK: Lines = &[&[(3., 8.5), (6.5, 12.), (13., 4.5)]];
pub const MINIMIZE: Lines = &[&[(3., 8.), (13., 8.)]];
pub const MAXIMIZE: Lines = &[&[(3.5, 3.5), (12.5, 3.5), (12.5, 12.5), (3.5, 12.5), (3.5, 3.)]];
pub const RESTORE: Lines = &[
    &[(3.5, 5.5), (10.5, 5.5), (10.5, 12.5), (3.5, 12.5), (3.5, 5.)],
    &[(5.5, 5.5), (5.5, 3.5), (12.5, 3.5), (12.5, 10.5), (10.5, 10.5)],
];
pub const CLOSE: Lines = &[&[(3.5, 3.5), (12.5, 12.5)], &[(12.5, 3.5), (3.5, 12.5)]];

/// Draws `lines`, given on a square of side `grid`, at `side` pixels.
pub fn icon(lines: Lines, grid: f32, side: f32, width: f32, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b: Bounds<Pixels>, (), window: &mut Window, _| {
            let scale = side / grid;
            for line in lines {
                let mut path = PathBuilder::stroke(px(width));
                for (i, (x, y)) in line.iter().enumerate() {
                    let at = b.origin + point(px(x * scale), px(y * scale));
                    if i == 0 { path.move_to(at) } else { path.line_to(at) }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .size(px(side))
    .flex_none()
}

pub fn bold(text: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(text.into())
}

pub fn column() -> Div {
    div().flex().flex_col()
}

pub fn row() -> Div {
    div().flex().items_center()
}

impl Main {
    /// Makes any element clickable and reachable with the keyboard.
    pub fn press(
        &self,
        element: Stateful<Div>,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = self.theme;
        element
            .cursor_pointer()
            .when(self.reachable.get(), |d| d.tab_index(0))
            .focus_visible(move |s| s.shadow(t.ring()).border_color(t.ink))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if this.busy.is_none() {
                    action(this, window, cx);
                    cx.notify();
                }
            }))
    }

    pub fn button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        kind: Kind,
        enabled: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let (t, label) = (self.theme, label.into());
        let base = row()
            .id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .justify_center()
            .flex_none()
            .h(px(34.))
            .px(px(13.))
            .rounded(px(4.))
            .border_1()
            .border_color(t.edge)
            .whitespace_nowrap()
            .child(label);
        let base = match kind {
            Kind::Normal => base,
            Kind::Main => base
                .bg(t.ink)
                .border_color(t.ink)
                .text_color(t.bg)
                .font_weight(FontWeight::SEMIBOLD),
            Kind::Danger => base.text_color(t.danger),
            Kind::On => base.bg(t.sel).font_weight(FontWeight::SEMIBOLD),
            Kind::Quiet => base.border_color(gpui::transparent_black()),
        };
        if !enabled {
            return base.opacity(0.42);
        }
        self.press(base, cx, action).hover(move |s| {
            if kind == Kind::Main { s.opacity(0.86) } else { s.bg(t.sel) }
        })
    }

    pub fn switch(
        &self,
        id: impl Into<gpui::ElementId>,
        label: String,
        on: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = self.theme;
        let track = div()
            .id(id)
            .role(Role::Switch)
            .aria_label(label)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .relative()
            .flex_none()
            .w(px(38.))
            .h(px(22.))
            .rounded(px(11.))
            .border_1()
            .border_color(if on { t.ink } else { t.edge })
            .when(on, |d| d.bg(t.ink))
            .child(
                div()
                    .absolute()
                    .top(px(3.5))
                    .left(px(if on { 19. } else { 3.5 }))
                    .size(px(13.))
                    .rounded_full()
                    .bg(if on { t.bg } else { t.edge }),
            );
        self.press(track, cx, action)
    }

    /// A check box, or a radio button when `round`.
    pub fn option(
        &self,
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        on: bool,
        round: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let (t, label) = (self.theme, label.into());
        let mark = row()
            .justify_center()
            .flex_none()
            .size(px(16.))
            .border_1()
            .border_color(if on { t.ink } else { t.edge })
            .map(|d| if round { d.rounded_full() } else { d.rounded(px(3.)) })
            .when(on && round, |d| d.child(div().size(px(8.)).rounded_full().bg(t.ink)))
            .when(on && !round, |d| d.bg(t.ink).child(icon(CHECK, 16., 14., 1.8, t.bg)));
        let line = row()
            .id(id)
            .role(if round { Role::RadioButton } else { Role::CheckBox })
            .aria_label(label.clone())
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .gap(px(9.))
            .py(px(4.))
            .px(px(4.))
            .rounded(px(3.))
            .child(mark)
            .child(label);
        self.press(line, cx, action)
    }

    /// A line in a list of files or backups.
    pub fn line(
        &self,
        id: impl Into<gpui::ElementId>,
        lines: Lines,
        name: &str,
        detail: String,
        selected: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let t = self.theme;
        let base = row()
            .id(id)
            .role(Role::ListItem)
            .aria_label(name.to_string())
            .aria_selected(selected)
            .gap(px(9.))
            .min_h(px(38.))
            .flex_none()
            .px(px(9.))
            .border_1()
            .border_color(gpui::transparent_black())
            .border_b_1()
            .border_color(t.line)
            .border_t_0()
            .border_l_0()
            .border_r_0()
            .when(selected, |d| d.bg(t.sel))
            .child(icon(lines, 16., 16., 1.3, t.ink))
            .child(div().flex_1().min_w_0().truncate().child(name.to_string()))
            .child(div().flex_none().text_color(t.muted).text_size(px(13.)).child(detail));
        self.press(base, cx, action)
            .when(!selected, |d| d.hover(move |s| s.bg(t.panel)))
    }

    /// Label and value pairs, skipping empty values.
    pub fn facts(&self, facts: &[(&'static str, String, bool)]) -> Div {
        let t = self.theme;
        column()
            .gap(px(10.))
            .pt(px(14.))
            .border_t_1()
            .border_color(t.line)
            .children(facts.iter().filter(|f| !f.1.is_empty()).map(|(name, value, mono)| {
                column()
                    .child(div().text_color(t.muted).text_size(px(13.)).child(*name))
                    .child(
                        div()
                            .when(*mono, |d| d.font_family("Consolas"))
                            .child(value.clone()),
                    )
            }))
    }
}
