use std::ops::Deref;

use futures::channel::oneshot;

use crate::{
    AnyView, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, PromptButton, PromptLevel, Render,
    StatefulInteractiveElement, Styled, div, opaque_grey, px, white,
};

use super::Window;

/// The event emitted when a prompt's option is selected.
/// The usize is the index of the selected option, from the actions
/// passed to the prompt.
pub struct PromptResponse(pub usize);

/// A prompt that can be rendered in the window.
pub trait Prompt: EventEmitter<PromptResponse> + Focusable {}

impl<V: EventEmitter<PromptResponse> + Focusable> Prompt for V {}

/// A handle to a prompt that can be used to interact with it.
pub struct PromptHandle {
    sender: oneshot::Sender<usize>,
}

impl PromptHandle {
    pub(crate) fn new(sender: oneshot::Sender<usize>) -> Self {
        Self { sender }
    }

    /// Construct a new prompt handle from a view of the appropriate types
    pub fn with_view<V: Prompt + Render>(
        self,
        view: Entity<V>,
        window: &mut Window,
        cx: &mut App,
    ) -> RenderablePromptHandle {
        let mut sender = Some(self.sender);
        let previous_focus = match &window.prompt {
            Some(prompt) => prompt.previous_focus.clone(),
            None => window.focused(cx),
        };
        let window_handle = window.window_handle();
        let prompt_id = view.entity_id();
        cx.subscribe(&view, move |_: Entity<V>, e: &PromptResponse, cx| {
            if let Some(sender) = sender.take() {
                sender.send(e.0).ok();
                window_handle
                    .update(cx, |_, window, cx| {
                        window.dismiss_prompt(prompt_id, cx);
                    })
                    .ok();
            }
        })
        .detach();

        window.focus(&view.focus_handle(cx), cx);

        RenderablePromptHandle {
            view: Box::new(view),
            previous_focus,
        }
    }
}

/// A prompt handle capable of being rendered in a window.
pub struct RenderablePromptHandle {
    pub(crate) view: Box<dyn PromptViewHandle>,
    pub(crate) previous_focus: Option<FocusHandle>,
}

/// Use this function in conjunction with [App::set_prompt_builder] to force
/// GPUI to always use the fallback prompt renderer.
pub fn fallback_prompt_renderer(
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    actions: &[PromptButton],
    handle: PromptHandle,
    window: &mut Window,
    cx: &mut App,
) -> RenderablePromptHandle {
    let renderer = cx.new(|cx| FallbackPromptRenderer {
        _level: level,
        message: message.to_string(),
        detail: detail.map(ToString::to_string),
        actions: actions.to_vec(),
        buttons: actions.iter().map(|_| cx.focus_handle()).collect(),
        focus: cx.focus_handle(),
    });

    handle.with_view(renderer, window, cx)
}

/// The default GPUI fallback for rendering prompts, when the platform doesn't support it.
pub struct FallbackPromptRenderer {
    _level: PromptLevel,
    message: String,
    detail: Option<String>,
    actions: Vec<PromptButton>,
    buttons: Vec<FocusHandle>,
    focus: FocusHandle,
}

impl Render for FallbackPromptRenderer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cancel = self.actions.iter().position(PromptButton::is_cancel);
        let viewport = window.viewport_size();
        let prompt = div()
            .id("fallback-prompt")
            .role(accesskit::Role::Dialog)
            .aria_label(self.message.clone())
            .aria_description(self.detail.clone().unwrap_or_default())
            .debug_selector(|| "fallback-prompt".into())
            .cursor_default()
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(move |this, event: &crate::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape"
                        && let Some(index) = cancel
                    {
                        cx.emit(PromptResponse(index));
                    } else if event.keystroke.key == "tab" && !this.buttons.is_empty() {
                        let count = this.buttons.len();
                        let current = this.buttons.iter().position(|b| b.is_focused(window));
                        let next = match (current, event.keystroke.modifiers.shift) {
                            (Some(ix), true) => (ix + count - 1) % count,
                            (Some(ix), false) => (ix + 1) % count,
                            (None, true) => count - 1,
                            (None, false) => 0,
                        };
                        window.focus(&this.buttons[next], cx);
                    } else {
                        return;
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .w((viewport.width - px(32.)).max(px(0.)).min(px(480.)))
            .max_h((viewport.height - px(32.)).max(px(0.)))
            .bg(white())
            .rounded_lg()
            .overflow_hidden()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .id("fallback-prompt-body")
                    .w_full()
                    .min_h_0()
                    .flex_shrink_1()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .id("fallback-prompt-title")
                            .role(accesskit::Role::Label)
                            .aria_label(self.message.clone())
                            .w_full()
                            .flex_none()
                            .whitespace_normal()
                            .child(self.message.clone()),
                    )
                    .children(self.detail.clone().map(|detail| {
                        div()
                            .id("fallback-prompt-detail")
                            .role(accesskit::Role::Label)
                            .aria_label(detail.clone())
                            .debug_selector(|| "fallback-prompt-detail".into())
                            .w_full()
                            .flex_none()
                            .whitespace_normal()
                            .text_sm()
                            .child(detail)
                    })),
            )
            .children(self.actions.iter().enumerate().map(|(ix, action)| {
                div()
                    .id(ix)
                    .track_focus(&self.buttons[ix])
                    .focus_visible(|style| style.border_color(crate::black()))
                    .role(accesskit::Role::Button)
                    .aria_label(action.label().clone())
                    .aria_pressable()
                    .accessibility_id(format!("prompt-action-{ix}"))
                    .debug_selector(move || format!("prompt-action-{ix}"))
                    .w_full()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .justify_center()
                    .border_1()
                    .border_color(opaque_grey(0.2, 0.5))
                    .px_3()
                    .py_2()
                    .rounded_xs()
                    .cursor_pointer()
                    .text_sm()
                    .whitespace_normal()
                    .child(action.label().clone())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(PromptResponse(ix));
                        cx.stop_propagation();
                    }))
            }));

        div()
            .size_full()
            .child(
                div()
                    .size_full()
                    .occlude()
                    .bg(opaque_grey(0.5, 0.6))
                    .absolute()
                    .top_0()
                    .left_0(),
            )
            .child(
                div()
                    .size_full()
                    .absolute()
                    .top_0()
                    .left_0()
                    .flex()
                    .flex_col()
                    .justify_around()
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .justify_around()
                            .child(prompt),
                    ),
            )
    }
}

impl EventEmitter<PromptResponse> for FallbackPromptRenderer {}

impl Focusable for FallbackPromptRenderer {
    fn focus_handle(&self, _: &crate::App) -> FocusHandle {
        self.actions
            .iter()
            .position(PromptButton::is_cancel)
            .and_then(|ix| self.buttons.get(ix))
            .or_else(|| self.buttons.first())
            .unwrap_or(&self.focus)
            .clone()
    }
}

pub(crate) trait PromptViewHandle {
    fn any_view(&self) -> AnyView;
}

impl<V: Prompt + Render> PromptViewHandle for Entity<V> {
    fn any_view(&self) -> AnyView {
        self.clone().into()
    }
}

pub(crate) enum PromptBuilder {
    Default,
    Custom(
        Box<
            dyn Fn(
                PromptLevel,
                &str,
                Option<&str>,
                &[PromptButton],
                PromptHandle,
                &mut Window,
                &mut App,
            ) -> RenderablePromptHandle,
        >,
    ),
}

impl Deref for PromptBuilder {
    type Target = dyn Fn(
        PromptLevel,
        &str,
        Option<&str>,
        &[PromptButton],
        PromptHandle,
        &mut Window,
        &mut App,
    ) -> RenderablePromptHandle;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Default => &fallback_prompt_renderer,
            Self::Custom(f) => f.as_ref(),
        }
    }
}
