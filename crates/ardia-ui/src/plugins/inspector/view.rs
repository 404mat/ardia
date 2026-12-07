use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Hsla, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Task, Window, WindowAppearance,
    div, hsla, px,
};

use super::model::{
    AppReport, ConsoleKind, InspectorAction, InspectorSnapshot, PluginSection, ProcessRow, SlotRow,
    format_bytes, format_ms, snapshot, source,
};

pub const REFRESH: Duration = Duration::from_millis(500);
pub const CONSOLE_SHOWN: usize = 30;
pub const TAIL_SHOWN: usize = 6;

#[derive(Clone, Copy)]
struct Palette {
    background: Hsla,
    card: Hsla,
    text: Hsla,
    muted: Hsla,
    border: Hsla,
    accent: Hsla,
    danger: Hsla,
    warn: Hsla,
}

fn palette(appearance: WindowAppearance) -> Palette {
    let dark = matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    if dark {
        Palette {
            background: hsla(0.0, 0.0, 0.1, 1.0),
            card: hsla(0.0, 0.0, 0.14, 1.0),
            text: hsla(0.0, 0.0, 0.93, 1.0),
            muted: hsla(0.0, 0.0, 0.62, 1.0),
            border: hsla(0.0, 0.0, 1.0, 0.1),
            accent: hsla(0.6, 0.85, 0.65, 1.0),
            danger: hsla(0.0, 0.75, 0.62, 1.0),
            warn: hsla(0.11, 0.85, 0.6, 1.0),
        }
    } else {
        Palette {
            background: hsla(0.0, 0.0, 0.97, 1.0),
            card: hsla(0.0, 0.0, 1.0, 1.0),
            text: hsla(0.0, 0.0, 0.1, 1.0),
            muted: hsla(0.0, 0.0, 0.42, 1.0),
            border: hsla(0.0, 0.0, 0.0, 0.1),
            accent: hsla(0.6, 0.8, 0.45, 1.0),
            danger: hsla(0.0, 0.7, 0.45, 1.0),
            warn: hsla(0.09, 0.85, 0.4, 1.0),
        }
    }
}

pub struct PluginInspectorView {
    snapshot: InspectorSnapshot,
    hovered: Option<u64>,
    _refresh: Task<()>,
    _released: Subscription,
}

impl PluginInspectorView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let refresh = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                if this.update(cx, |view, cx| view.refresh(cx)).is_err() {
                    break;
                }
            }
        });
        let released = cx.on_release(|view: &mut PluginInspectorView, cx| {
            if view.hovered.take().is_some() {
                crate::chrome_slots::set_highlight(None, cx);
            }
        });
        let mut view = PluginInspectorView {
            snapshot: InspectorSnapshot::default(),
            hovered: None,
            _refresh: refresh,
            _released: released,
        };
        view.snapshot = collect(cx);
        view
    }

    pub fn snapshot(&self) -> &InspectorSnapshot {
        &self.snapshot
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let next = collect(cx);
        if next != self.snapshot {
            self.snapshot = next;
            cx.notify();
        }
    }

    pub fn hover(&mut self, contribution: Option<u64>, cx: &mut Context<Self>) {
        if self.hovered == contribution {
            return;
        }
        self.hovered = contribution;
        crate::chrome_slots::set_highlight(contribution, cx);
        cx.notify();
    }

    pub fn toggle_mute(&mut self, contribution: u64, cx: &mut Context<Self>) {
        let muted = crate::chrome_slots::contribution_muted(contribution, cx);
        crate::chrome_slots::set_contribution_muted(contribution, !muted, cx);
        self.refresh(cx);
    }

    pub fn act(&mut self, action: InspectorAction, cx: &mut Context<Self>) {
        match action {
            InspectorAction::ExitSafeMode => {
                if !crate::chrome_slots::exit_safe_mode(cx)
                    && let Some(source) = source(cx)
                {
                    source.act(InspectorAction::ExitSafeMode, cx);
                }
            }
            InspectorAction::EnterSafeMode => {
                if !crate::chrome_slots::enter_safe_mode(cx)
                    && let Some(source) = source(cx)
                {
                    source.act(InspectorAction::EnterSafeMode, cx);
                }
            }
            other => {
                if let Some(source) = source(cx) {
                    source.act(other, cx);
                }
            }
        }
        self.refresh(cx);
    }
}

fn collect(cx: &App) -> InspectorSnapshot {
    let report = source(cx)
        .map(|source| source.report(cx))
        .unwrap_or_else(AppReport::default);
    snapshot(report, cx)
}

fn button(
    id: impl Into<SharedString>,
    label: &'static str,
    color: Hsla,
    p: Palette,
    cx: &mut Context<PluginInspectorView>,
    on: impl Fn(&mut PluginInspectorView, &mut Context<PluginInspectorView>) + 'static,
) -> AnyElement {
    let id: SharedString = id.into();
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(p.border)
        .text_color(color)
        .text_size(px(11.0))
        .cursor_pointer()
        .hover(move |style| style.bg(p.border))
        .child(label)
        .on_click(cx.listener(move |view, _, _, cx| on(view, cx)))
        .into_any_element()
}

fn heading(text: impl Into<SharedString>, p: Palette) -> AnyElement {
    div()
        .pt(px(8.0))
        .pb(px(2.0))
        .text_size(px(11.0))
        .text_color(p.muted)
        .child(text.into())
        .into_any_element()
}

fn line(text: impl Into<SharedString>, color: Hsla) -> AnyElement {
    div()
        .text_size(px(11.0))
        .text_color(color)
        .truncate()
        .child(text.into())
        .into_any_element()
}

fn process_row(
    plugin: &str,
    row: &ProcessRow,
    p: Palette,
    cx: &mut Context<PluginInspectorView>,
) -> AnyElement {
    let cpu = row
        .cpu_percent
        .map_or_else(|| "–".to_owned(), |cpu| format!("{cpu:.1}%"));
    let rss = row.rss_bytes.map_or_else(|| "–".to_owned(), format_bytes);
    let summary = format!("{}  {}  CPU {cpu}  RSS {rss}", row.pid, row.argv.join(" "));
    let kill_plugin = plugin.to_owned();
    let process = row.id;
    let tail = row.tail.iter().rev().take(TAIL_SHOWN).rev().map(|tail| {
        let color = if tail.stream == super::model::Stream::Stderr {
            p.warn
        } else {
            p.muted
        };
        line(format!("{}  {}", tail.stream.as_str(), tail.text), color)
    });
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(line(summary, p.text)))
                .child(button(
                    format!("inspector-kill:{plugin}:{process}"),
                    "Kill",
                    p.danger,
                    p,
                    cx,
                    move |view, cx| {
                        view.act(
                            InspectorAction::Kill {
                                plugin: kill_plugin.clone(),
                                process,
                            },
                            cx,
                        )
                    },
                )),
        )
        .children(tail)
        .into_any_element()
}

fn slot_row(
    row: &SlotRow,
    hovered: bool,
    p: Palette,
    cx: &mut Context<PluginInspectorView>,
) -> AnyElement {
    let contribution = row.contribution;
    let state = if row.muted {
        "muted"
    } else if row.shadowed {
        "shadowed"
    } else {
        "live"
    };
    let label = format!("{}  {}  {}  {state}", row.place, row.mode, row.priority);
    let hover_id = SharedString::from(format!("inspector-slot:{contribution}"));
    div()
        .id(hover_id.clone())
        .debug_selector(move || hover_id.to_string())
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(4.0))
        .rounded(px(4.0))
        .when_hovered(hovered, p.border)
        .on_hover(cx.listener(move |view, entered: &bool, _, cx| {
            view.hover(entered.then_some(contribution), cx)
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(line(label, if row.muted { p.muted } else { p.text })),
        )
        .child(button(
            format!("inspector-mute:{contribution}"),
            if row.muted { "Unmute" } else { "Mute" },
            p.accent,
            p,
            cx,
            move |view, cx| view.toggle_mute(contribution, cx),
        ))
        .into_any_element()
}

trait HoverFill {
    fn when_hovered(self, hovered: bool, fill: Hsla) -> Self;
}

impl HoverFill for gpui::Stateful<gpui::Div> {
    fn when_hovered(self, hovered: bool, fill: Hsla) -> Self {
        if hovered { self.bg(fill) } else { self }
    }
}

fn plugin_card(
    section: &PluginSection,
    hovered: Option<u64>,
    p: Palette,
    cx: &mut Context<PluginInspectorView>,
) -> AnyElement {
    let report = &section.report;
    let id = report.id.clone();
    let reload_id = id.clone();
    let disable_id = id.clone();
    let status = if report.running { "running" } else { "paused" };
    let reloaded = report
        .last_reload_ms
        .map(|ms| format!("  ·  last reload {}", format_ms(ms)))
        .unwrap_or_default();
    let mut body: Vec<AnyElement> = vec![
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .text_color(p.text)
                    .truncate()
                    .child(format!(
                        "{} {}  ·  {status}{reloaded}",
                        report.name, report.version
                    )),
            )
            .child(button(
                format!("inspector-reload:{id}"),
                "Reload",
                p.accent,
                p,
                cx,
                move |view, cx| view.act(InspectorAction::Reload(reload_id.clone()), cx),
            ))
            .child(button(
                format!("inspector-disable:{id}"),
                "Disable",
                p.danger,
                p,
                cx,
                move |view, cx| view.act(InspectorAction::Disable(disable_id.clone()), cx),
            ))
            .into_any_element(),
    ];
    body.extend(
        report
            .problems
            .iter()
            .map(|problem| line(problem.clone(), p.danger)),
    );
    body.push(heading(
        format!("Processes ({})", report.processes.len()),
        p,
    ));
    for row in &report.processes {
        body.push(process_row(&report.id, row, p, cx));
    }
    body.push(heading(
        format!("Slots & docks ({})", section.slots.len()),
        p,
    ));
    for row in &section.slots {
        body.push(slot_row(row, hovered == Some(row.contribution), p, cx));
    }
    body.push(heading(
        format!(
            "Extensions ({})  ·  scripts {}  ·  styles {}  ·  bridge clients {}",
            report.extensions.len(),
            report.scripts.len(),
            report.styles.len(),
            report.bridge_clients
        ),
        p,
    ));
    for extension in &report.extensions {
        body.push(line(
            format!(
                "{}  {}  {}",
                extension.name, extension.id, extension.profile
            ),
            p.text,
        ));
    }
    for matched in report.scripts.iter().chain(report.styles.iter()) {
        body.push(line(matched.clone(), p.muted));
    }
    body.push(heading("View render time", p));
    for view in &report.views {
        body.push(line(
            format!(
                "{}  last {}  avg {}  peak {}  ({} renders)",
                view.view,
                format_ms(view.last_ms),
                format_ms(view.average_ms),
                format_ms(view.peak_ms),
                view.renders
            ),
            p.text,
        ));
    }
    body.push(heading(format!("Console ({})", report.console.len()), p));
    for row in report.console.iter().rev().take(CONSOLE_SHOWN).rev() {
        let color = match row.kind {
            ConsoleKind::Error => p.danger,
            ConsoleKind::Warn => p.warn,
            ConsoleKind::Debug => p.muted,
            ConsoleKind::Log => p.text,
        };
        body.push(line(format!("{}  {}", row.at_ms, row.message), color));
    }
    div()
        .id(SharedString::from(format!(
            "inspector-plugin:{}",
            report.id
        )))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .p(px(12.0))
        .rounded(px(8.0))
        .bg(p.card)
        .border_1()
        .border_color(p.border)
        .children(body)
        .into_any_element()
}

impl Render for PluginInspectorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(window.appearance());
        let banner = self.snapshot.safe_mode.clone();
        let latched = self.snapshot.latched || banner.is_some();
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .text_size(px(15.0))
                    .text_color(p.text)
                    .child("Plugin Inspector"),
            )
            .child(if latched {
                button(
                    "inspector-exit-safe-mode",
                    "Exit Safe Mode",
                    p.accent,
                    p,
                    cx,
                    |view, cx| view.act(InspectorAction::ExitSafeMode, cx),
                )
            } else {
                button(
                    "inspector-enter-safe-mode",
                    "Safe Mode",
                    p.danger,
                    p,
                    cx,
                    |view, cx| view.act(InspectorAction::EnterSafeMode, cx),
                )
            });
        let hovered = self.hovered;
        let cards: Vec<AnyElement> = self
            .snapshot
            .plugins
            .clone()
            .iter()
            .map(|section| plugin_card(section, hovered, p, cx))
            .collect();
        let empty = cards.is_empty();
        div()
            .id("plugin-inspector")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(16.0))
            .bg(p.background)
            .overflow_y_scroll()
            .child(header)
            .children(banner.map(|banner| {
                div()
                    .id("inspector-safe-mode-banner")
                    .debug_selector(|| "inspector-safe-mode-banner".into())
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(p.warn.opacity(0.15))
                    .text_color(p.text)
                    .text_size(px(12.0))
                    .child(banner)
            }))
            .children(empty.then(|| line("No Plugins v3 plugins are installed.", p.muted)))
            .children(cards)
    }
}
