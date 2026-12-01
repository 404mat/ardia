use ardia_state::tabs::FindState;
use ardia_state::{Action, TabId, Topics};
use ardia_theme::FieldSurface;
use gpui::{AnyElement, AppContext, Context, Entity, Window};

use super::LittleArdiaWindowView;
use crate::content::find_bar::{FindPane, ReplaceRow, find_bar, find_font};
use crate::msg::FindMsg;
use crate::primitives::text_input::{InputEvent, InputStyle, SubmitKind, TextInput};
use crate::primitives::theme_bridge::hsla;
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

pub struct LittleFind {
    pub input: Entity<TextInput>,
    pub replace: Entity<TextInput>,
}

impl LittleFind {
    pub fn new(cx: &mut Context<LittleArdiaWindowView>) -> Self {
        LittleFind {
            input: cx.new(|cx| TextInput::new(crate::content::find_bar::FIND_PLACEHOLDER, cx)),
            replace: cx.new(|cx| TextInput::new(crate::content::find_bar::REPLACE_PLACEHOLDER, cx)),
        }
    }
}

pub fn little_find_bar(
    c: &Chrome,
    find: &LittleFind,
    tab: &ardia_state::tabs::Tab,
    page: Rect,
) -> Option<AnyElement> {
    (tab.live.find.open && !tab.url.is_empty()).then(|| {
        find_bar(
            c,
            FindPane {
                tab: &tab.id,
                rect: page,
                input: Some(&find.input),
            },
            &tab.live.find,
            Some(ReplaceRow {
                input: &find.replace,
                draft: None,
                note: c.host.replace_note(&tab.id),
            }),
        )
    })
}

impl LittleArdiaWindowView {
    fn find_style(&self) -> InputStyle {
        let p = &self.look.p;
        InputStyle {
            text: p.command_text,
            placeholder: p.command_placeholder,
            caret: hsla(self.look.theme.caret_color(FieldSurface::PopoverField)),
            selection: p.selection,
            font_size: find_font(),
            weight: gpui::FontWeight::NORMAL,
        }
    }

    fn active_find(&self) -> Option<(TabId, FindState)> {
        self.state
            .active_tab(self.window_id.as_str())
            .filter(|tab| !tab.url.is_empty())
            .map(|tab| (tab.id.clone(), tab.live.find.clone()))
    }

    pub(crate) fn use_selection_for_find(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = self.host.selection_for_find(tab.clone());
        cx.spawn_in(window, async move |view, cx| {
            let Some(query) = read
                .await
                .ok()
                .flatten()
                .and_then(|text| crate::content::find_bar::selection_query(&text))
            else {
                return;
            };
            let _ = view.update_in(cx, |view, window, cx| {
                if view.active_find().is_some_and(|(active, _)| active == tab) {
                    view.find(FindMsg::OpenWith(query), window, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn find(&mut self, find: FindMsg, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab, state)) = self.active_find() else {
            return;
        };
        match find {
            FindMsg::Open | FindMsg::OpenReplace | FindMsg::OpenWith(_) => {
                if !state.open {
                    ardia_telemetry::counts::count("find_opens");
                }
                let query = match &find {
                    FindMsg::OpenWith(query) => query.clone(),
                    _ => state.query.clone(),
                };
                let replace = match &find {
                    FindMsg::OpenReplace => true,
                    FindMsg::OpenWith(_) => state.replace,
                    _ => false,
                };
                if state.open && state.replace && !replace {
                    ardia_telemetry::counts::count("find_replace_closed_by_find");
                }
                let fresh = query != state.query;
                self.host.dispatch(Action::SetFind {
                    tab: tab.clone(),
                    find: FindState {
                        open: true,
                        replace,
                        count: if fresh { None } else { state.count },
                        active: if fresh { 0 } else { state.active },
                        query: query.clone(),
                    },
                });
                if !query.is_empty() {
                    self.host.find_in_page(tab, query.clone(), true);
                }
                let style = self.find_style();
                self.find
                    .replace
                    .update(cx, |input, cx| input.set_style(style, cx));
                self.find.input.update(cx, |input, cx| {
                    input.set_style(style, cx);
                    input.set_text(query, true, cx);
                });
                crate::primitives::text_input::focus_input(&self.find.input, window, cx);
            }
            FindMsg::Close => {
                self.host.stop_finding(tab.clone());
                self.host.dispatch(Action::SetFind {
                    tab,
                    find: FindState {
                        open: false,
                        count: None,
                        active: 0,
                        ..state
                    },
                });
                self.refocus_page(window, cx);
            }
            FindMsg::Replace { all } => {
                if !state.query.is_empty() {
                    let replacement = self.find.replace.read(cx).text().to_owned();
                    self.host
                        .replace_in_page(tab, state.query, replacement, all);
                }
            }
            FindMsg::Next | FindMsg::Previous if state.query.is_empty() => {
                self.find(FindMsg::OpenWith(String::new()), window, cx);
                return;
            }
            FindMsg::Next | FindMsg::Previous => {
                ardia_telemetry::counts::count("find_steps");
                self.host
                    .find_in_page(tab, state.query, find == FindMsg::Next);
            }
        }
        self.sync(Topics::ALL, window, cx);
    }

    pub(crate) fn on_find_input(
        &mut self,
        input: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Changed { .. } => {
                let Some((tab, state)) = self.active_find() else {
                    return;
                };
                let query = input.read(cx).text().to_owned();
                if query.is_empty() {
                    self.host.stop_finding(tab.clone());
                }
                self.host.dispatch(Action::SetFind {
                    tab: tab.clone(),
                    find: FindState {
                        open: true,
                        count: None,
                        active: 0,
                        query: query.clone(),
                        ..state
                    },
                });
                if !query.is_empty() {
                    self.host.find_in_page(tab, query, true);
                }
                self.sync(Topics::ALL, window, cx);
            }
            InputEvent::Submit(SubmitKind::Shift) => self.find(FindMsg::Previous, window, cx),
            InputEvent::Submit(_) => self.find(FindMsg::Next, window, cx),
            InputEvent::Cancel => self.find(FindMsg::Close, window, cx),
            InputEvent::Up | InputEvent::Down | InputEvent::Tab | InputEvent::BackTab => {}
        }
    }

    pub(crate) fn on_replace_input(
        &mut self,
        _: &Entity<TextInput>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Submit(_) => self.find(FindMsg::Replace { all: false }, window, cx),
            InputEvent::Cancel => self.find(FindMsg::Close, window, cx),
            _ => {}
        }
    }
}
