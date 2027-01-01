use super::ImeInput;
use gpui::{
    App, Bounds, Empty, InputHandler, Pixels, PlatformInputHandler, Point, TestAppContext,
    UTF16Selection, Window,
};
use std::{cell::RefCell, ops::Range, rc::Rc};

#[derive(Clone, Debug, PartialEq)]
struct Field {
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
}

#[derive(Debug, PartialEq)]
enum Edit {
    Replace,
    ReplaceAndMark,
}

#[derive(Clone)]
struct Handler {
    field: Rc<RefCell<Field>>,
    edits: Rc<RefCell<Vec<Edit>>>,
}

impl Handler {
    fn replace(&self, range: Option<Range<usize>>, text: &str, mark: bool) {
        let mut field = self.field.borrow_mut();
        let range = range
            .or(field.marked.take())
            .unwrap_or(field.selected.clone());
        field.text.replace_range(range.clone(), text);
        let end = range.start + text.len();
        field.selected = end..end;
        field.marked = (mark && !text.is_empty()).then_some(range.start..end);
    }
}

impl InputHandler for Handler {
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut App,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.field.borrow().selected.clone(),
            reversed: false,
        })
    }

    fn marked_text_range(&mut self, _: &mut Window, _: &mut App) -> Option<Range<usize>> {
        self.field.borrow().marked.clone()
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<String> {
        self.field.borrow().text.get(range).map(Into::into)
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        _: &mut App,
    ) {
        self.edits.borrow_mut().push(Edit::Replace);
        self.replace(range, text, false);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        _: &mut App,
    ) {
        self.edits.borrow_mut().push(Edit::ReplaceAndMark);
        self.replace(range, text, true);
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut App) {
        self.field.borrow_mut().marked = None;
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<Bounds<Pixels>> {
        None
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<usize> {
        None
    }
}

fn handler(cx: &mut TestAppContext, field: Field) -> (PlatformInputHandler, Handler) {
    let handler = Handler {
        field: Rc::new(RefCell::new(field)),
        edits: Rc::default(),
    };
    let window = cx.add_window(|_, _| Empty);
    let cx = window
        .update(cx, |_, window, cx| window.to_async(cx))
        .unwrap();
    (
        PlatformInputHandler::new(cx, Box::new(handler.clone())),
        handler,
    )
}

fn composing() -> Field {
    Field {
        text: "kanaABCDE".into(),
        selected: 4..4,
        marked: Some(0..4),
    }
}

#[gpui::test]
fn clearing_the_preedit_after_a_press_keeps_the_selection(cx: &mut TestAppContext) {
    let (mut platform, handler) = handler(cx, composing());
    ImeInput::UnmarkText.dispatch(&mut platform);
    handler.field.borrow_mut().selected = 4..9;
    ImeInput::Preedit(String::new()).dispatch(&mut platform);
    let expected = Field {
        text: "kanaABCDE".into(),
        selected: 4..9,
        marked: None,
    };
    assert_eq!(*handler.field.borrow(), expected);
    assert_eq!(*handler.edits.borrow(), []);
}

#[gpui::test]
fn clearing_the_preedit_removes_the_marked_text(cx: &mut TestAppContext) {
    let (mut platform, handler) = handler(cx, composing());
    ImeInput::Preedit("kan".into()).dispatch(&mut platform);
    assert_eq!(handler.field.borrow().marked, Some(0..3));
    ImeInput::Preedit(String::new()).dispatch(&mut platform);
    let expected = Field {
        text: "ABCDE".into(),
        selected: 0..0,
        marked: None,
    };
    assert_eq!(*handler.field.borrow(), expected);
    assert_eq!(
        *handler.edits.borrow(),
        [Edit::ReplaceAndMark, Edit::ReplaceAndMark]
    );
}

#[gpui::test]
fn an_empty_preedit_without_a_composition_keeps_the_selection(cx: &mut TestAppContext) {
    let field = Field {
        text: "ABCDE".into(),
        selected: 1..4,
        marked: None,
    };
    let (mut platform, handler) = handler(cx, field.clone());
    ImeInput::Preedit(String::new()).dispatch(&mut platform);
    assert_eq!(*handler.field.borrow(), field);
    assert_eq!(*handler.edits.borrow(), []);
}

#[cfg(feature = "x11")]
mod xim {
    use super::{Field, Handler, ImeInput, composing, handler};
    use crate::linux::XimComposition;
    use gpui::{PlatformInputHandler, TestAppContext};

    const PRESSED_AT: u32 = u32::MAX;
    const KEY_BEFORE: u32 = PRESSED_AT - 1;
    const KEY_AFTER: u32 = PRESSED_AT.wrapping_add(2);

    fn shift_click_while_composing(
        cx: &mut TestAppContext,
    ) -> (PlatformInputHandler, Handler, XimComposition) {
        let field = Field {
            text: "ABCDE".into(),
            selected: 0..0,
            marked: None,
        };
        let (mut platform, handler) = handler(cx, field);
        let mut composition = XimComposition::default();
        composition.preedit("kana".into()).dispatch(&mut platform);
        assert_eq!(*handler.field.borrow(), composing());
        composition.keep_on_press(PRESSED_AT);
        composition.reset();
        ImeInput::UnmarkText.dispatch(&mut platform);
        handler.field.borrow_mut().selected = 4..9;
        (platform, handler, composition)
    }

    fn commit(composition: &mut XimComposition, text: &str, platform: &mut PlatformInputHandler) {
        if let Some(input) = composition.commit(text.into()) {
            input.dispatch(platform);
        }
    }

    #[gpui::test]
    fn committing_the_preedit_after_a_press_keeps_the_selection(cx: &mut TestAppContext) {
        let (mut platform, handler, mut composition) = shift_click_while_composing(cx);
        composition.key_returned(KEY_BEFORE);
        composition.key_returned(x11rb::CURRENT_TIME);
        composition.preedit(String::new()).dispatch(&mut platform);
        commit(&mut composition, "kana", &mut platform);
        let expected = Field {
            text: "kanaABCDE".into(),
            selected: 4..9,
            marked: None,
        };
        assert_eq!(*handler.field.borrow(), expected);

        commit(&mut composition, "kana", &mut platform);
        assert_eq!(handler.field.borrow().text, "kanakana");
    }

    #[gpui::test]
    fn text_committed_after_a_press_is_inserted(cx: &mut TestAppContext) {
        type Step = fn(&mut XimComposition, &mut PlatformInputHandler);
        let other_text: Step = |composition, platform| commit(composition, "x", platform);
        let after_key: Step = |composition, platform| {
            composition.key_returned(KEY_AFTER);
            commit(composition, "kana", platform);
        };
        let after_preedit: Step = |composition, platform| {
            composition.preedit("ka".into()).dispatch(platform);
            commit(composition, "kana", platform);
        };
        for (step, expected) in [
            (other_text, "kanax"),
            (after_key, "kanakana"),
            (after_preedit, "kanakana"),
        ] {
            let (mut platform, handler, mut composition) = shift_click_while_composing(cx);
            composition.preedit(String::new()).dispatch(&mut platform);
            step(&mut composition, &mut platform);
            assert_eq!(handler.field.borrow().text, expected);
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Step {
        Preedit(&'static str),
        Commit(&'static str),
        Press,
        LoseFocus,
        KeyReturned(u32),
    }

    const STEPS: [Step; 9] = [
        Step::Preedit("ka"),
        Step::Preedit("kana"),
        Step::Preedit(""),
        Step::Commit("ka"),
        Step::Commit("kana"),
        Step::Press,
        Step::LoseFocus,
        Step::KeyReturned(KEY_BEFORE),
        Step::KeyReturned(KEY_AFTER),
    ];

    fn composed_text(before: &[Step]) -> &'static str {
        let last = before
            .iter()
            .rfind(|step| !matches!(step, Step::KeyReturned(_)));
        match last {
            Some(Step::Preedit(text)) => text,
            _ => "",
        }
    }

    fn field_already_holds(text: &str, before: &[Step]) -> bool {
        before.iter().enumerate().any(|(at, step)| {
            *step == Step::Press
                && composed_text(&before[..at]) == text
                && before[at..].iter().all(|later| {
                    matches!(
                        later,
                        Step::Press
                            | Step::LoseFocus
                            | Step::Preedit("")
                            | Step::KeyReturned(KEY_BEFORE)
                    )
                })
        })
    }

    #[test]
    fn only_the_answer_to_a_press_is_dropped_in_any_order_of_events() {
        const DEPTH: u32 = 5;
        let mut dropped = 0;
        for order in 0..STEPS.len().pow(DEPTH) {
            let steps = (0..DEPTH)
                .map(|at| STEPS[order / STEPS.len().pow(at) % STEPS.len()])
                .collect::<Vec<_>>();
            let mut composition = XimComposition::default();
            for (at, step) in steps.iter().enumerate() {
                match *step {
                    Step::Preedit(text) => {
                        composition.preedit(text.into());
                    }
                    Step::Commit(text) => {
                        let held = field_already_holds(text, &steps[..at]);
                        assert_eq!(composition.commit(text.into()).is_none(), held, "{steps:?}");
                        dropped += usize::from(held);
                    }
                    Step::Press => {
                        composition.keep_on_press(PRESSED_AT);
                        composition.reset();
                    }
                    Step::LoseFocus => composition.reset(),
                    Step::KeyReturned(time) => composition.key_returned(time),
                }
                assert_eq!(
                    composition.is_composing(),
                    !composed_text(&steps[..=at]).is_empty(),
                    "{steps:?}"
                );
            }
        }
        assert!(dropped > 0, "no order dropped a commit");
    }
}
