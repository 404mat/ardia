use gpui::{Context, Div, KeyDownEvent, SharedString, Stateful, Window, div, prelude::*};
use theme::tokens::{TypeSize, space};

use super::{CHOOSE_TITLE, ImportWindowView, command, steps};
use crate::host_data::ImportBrowser;
use crate::primitives::controls::{PushButton, RadioLook, RovingRadios, radio};
use crate::primitives::tokens::typography::TextRole;
use crate::scale::px;

const BROWSER_ROW: f32 = 52.0;

pub(super) fn list(view: &ImportWindowView, browsers: &[ImportBrowser]) -> RovingRadios {
    let selected = browsers
        .iter()
        .position(|browser| view.source.as_ref() == Some(&browser.id));
    browsers.iter().fold(
        RovingRadios::new("import-sources", selected, &view.look.p)
            .label(CHOOSE_TITLE)
            .flex()
            .flex_col()
            .gap(px(space::S)),
        |group, browser| {
            let choose = command(format!("import:source:{}", browser.id));
            group.option(browser_row(view, browser), view.emit.dismiss(choose))
        },
    )
}

fn browser_row(view: &ImportWindowView, browser: &ImportBrowser) -> Stateful<Div> {
    let p = view.look.p;
    let selected = view.source.as_deref() == Some(browser.id.as_str());
    let detail = browser.detail();
    let key = browser.id.clone();
    PushButton::card_row(
        SharedString::from(format!("import-source:{}", browser.id)),
        browser.name.clone(),
        selected,
        &p,
    )
    .debug_selector(move || format!("import-source:{key}"))
    .h(px(BROWSER_ROW))
    .flex()
    .items_center()
    .gap(px(space::L))
    .child(radio(selected, RadioLook::Form, &p))
    .child(
        div()
            .size(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .child(steps::app_icon(view, &browser.id, 32.)),
    )
    .child(
        TextRole::TitleEmphasis
            .apply(div())
            .flex_1()
            .min_w_0()
            .child(SharedString::from(browser.name.clone())),
    )
    .when(!detail.is_empty(), |this| {
        this.child(
            div()
                .text_size(px(TypeSize::Small.points()))
                .text_color(p.text_secondary)
                .child(SharedString::from(detail)),
        )
    })
}

impl ImportWindowView {
    pub(super) fn tab_through(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(back) = crate::primitives::sheets::sheet_tab_back(&event.keystroke) else {
            return;
        };
        let on_a_stop = window
            .focused(cx)
            .is_none_or(|focused| focused == self.focus || focused.tab_stop);
        if !on_a_stop {
            return;
        }
        cx.stop_propagation();
        if back {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
    }
}
