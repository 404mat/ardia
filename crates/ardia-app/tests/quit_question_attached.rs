#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::{Cell, RefCell};
    use std::ffi::CStr;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use ardia_app::shell::{Shell, ShellMode};
    use ardia_app::{AppCoordinator, CoordinatorConfig};
    use ardia_engine::mock::MockCall;
    use ardia_engine::{EngineEvent, GlobalCommand, MockBrowserEngine};
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::{BrowserState, BrowserStore};
    use block2::RcBlock;
    use gpui::ApplicationHandle;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSPoint;

    unsafe extern "C" {
        static NSRunLoopCommonModes: *mut AnyObject;
        static NSModalPanelRunLoopMode: *mut AnyObject;
    }

    fn native_app() -> *mut AnyObject {
        unsafe { msg_send![class!(NSApplication), sharedApplication] }
    }

    fn modal_window() -> Option<Retained<AnyObject>> {
        let window: *mut AnyObject = unsafe { msg_send![native_app(), modalWindow] };
        unsafe { Retained::retain(window) }
    }

    fn visible(window: &AnyObject) -> bool {
        unsafe { msg_send![window, isVisible] }
    }

    fn button(view: &AnyObject, title: &str) -> Option<Retained<AnyObject>> {
        let is_button: bool = unsafe { msg_send![view, isKindOfClass: class!(NSButton)] };
        if is_button {
            let label: *mut AnyObject = unsafe { msg_send![view, title] };
            let text: *const std::ffi::c_char = unsafe { msg_send![label, UTF8String] };
            if !text.is_null() && unsafe { CStr::from_ptr(text) }.to_bytes() == title.as_bytes() {
                return unsafe { Retained::retain(view as *const AnyObject as *mut AnyObject) };
            }
        }
        let children: *mut AnyObject = unsafe { msg_send![view, subviews] };
        let count: usize = unsafe { msg_send![children, count] };
        for index in 0..count {
            let child: *mut AnyObject = unsafe { msg_send![children, objectAtIndex: index] };
            if let Some(found) = button(unsafe { &*child }, title) {
                return Some(found);
            }
        }
        None
    }

    fn wake_modal() {
        unsafe {
            let event: *mut AnyObject = msg_send![
                class!(NSEvent),
                otherEventWithType: 15usize,
                location: NSPoint::new(0.0, 0.0),
                modifierFlags: 0usize,
                timestamp: 0.0f64,
                windowNumber: 0isize,
                context: std::ptr::null_mut::<AnyObject>(),
                subtype: 0i16,
                data1: 0isize,
                data2: 0isize
            ];
            let _: () = msg_send![native_app(), postEvent: event, atStart: true];
        }
    }

    fn pump() {
        unsafe {
            let run_loop: *mut AnyObject = msg_send![class!(NSRunLoop), currentRunLoop];
            let until: *mut AnyObject =
                msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: 0.02f64];
            let _: () = msg_send![run_loop, runUntilDate: until];
        }
    }

    fn quit_event(command: &str) -> EngineEvent {
        EngineEvent::MenuCommand {
            command: command.into(),
            arg: Some("1".into()),
        }
    }

    fn check(application: &Rc<ApplicationHandle>, stale_click: bool) -> bool {
        let mut session = SessionData::fresh(LoadOptions::default());
        session.settings.warn_before_quitting = true;
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(session, 1_795_000_000_000),
            IdGen::with_launch("quit-question-attached"),
        ));
        let engine = Arc::new(MockBrowserEngine::started());
        let coordinator = AppCoordinator::new(store, engine.clone(), CoordinatorConfig::default());
        coordinator.start();
        coordinator.pump();
        coordinator.take_effects();
        let pending = Rc::new(Cell::new(0usize));
        let started = Rc::new(Cell::new(0usize));
        application.update(|cx| {
            let executor = cx.foreground_executor().clone();
            let pending = pending.clone();
            let started = started.clone();
            coordinator.attach_spawner(move |task| {
                pending.set(pending.get() + 1);
                started.set(started.get() + 1);
                let pending = pending.clone();
                executor
                    .spawn(async move {
                        task.await;
                        pending.set(pending.get() - 1);
                    })
                    .detach();
            });
        });
        let shell = Rc::new(RefCell::new(Shell::new(
            coordinator.clone(),
            ShellMode::Hosted,
        )));
        let alert_window = Rc::new(RefCell::new(None::<Retained<AnyObject>>));
        let shown = Rc::new(Cell::new(false));
        let ended = Rc::new(Cell::new(false));
        let closed = Rc::new(Cell::new(false));
        let timed_out = Rc::new(Cell::new(false));
        let done = Rc::new(Cell::new(false));
        let deadline = Instant::now() + Duration::from_secs(5);
        let tick = RcBlock::new({
            let application = application.clone();
            let engine = engine.clone();
            let shell = shell.clone();
            let pending = pending.clone();
            let alert_window = alert_window.clone();
            let shown = shown.clone();
            let ended = ended.clone();
            let closed = closed.clone();
            let timed_out = timed_out.clone();
            let done = done.clone();
            move |_timer: *mut AnyObject| {
                if done.get() {
                    return;
                }
                let modal = modal_window();
                if !shown.get()
                    && let Some(window) = modal.as_ref().filter(|w| visible(w))
                {
                    let content: *mut AnyObject = unsafe { msg_send![&**window, contentView] };
                    let quit =
                        button(unsafe { &*content }, "Quit").expect("the native Quit button");
                    let suppression = button(unsafe { &*content }, "Don't ask again")
                        .expect("the native quit suppression checkbox");
                    *alert_window.borrow_mut() = Some(window.clone());
                    shown.set(true);
                    let engine = engine.clone();
                    let shell = shell.clone();
                    let pump_application = application.clone();
                    let ended = ended.clone();
                    application.update(|cx| {
                        cx.foreground_executor().spawn(async move {
                            engine.emit(quit_event("terminateUnanswered"));
                            ended.set(true);
                            if stale_click {
                                unsafe {
                                    let _: () = msg_send![&*suppression, setState: 1isize];
                                    let _: () = msg_send![&*quit, performClick: std::ptr::null_mut::<AnyObject>()];
                                }
                            } else {
                                pump_application.update(|cx| { shell.borrow_mut().run_pump(cx); });
                            }
                        }).detach();
                    });
                }
                if shown.get()
                    && ended.get()
                    && modal.is_none()
                    && pending.get() == 0
                    && alert_window
                        .borrow()
                        .as_ref()
                        .is_some_and(|window| !visible(window))
                {
                    closed.set(true);
                    done.set(true);
                }
                if Instant::now() >= deadline && !done.get() {
                    timed_out.set(true);
                    done.set(true);
                    if let Some(window) = modal {
                        unsafe {
                            let _: () = msg_send![native_app(), stopModalWithCode: -1001isize];
                            let _: () =
                                msg_send![&*window, orderOut: std::ptr::null_mut::<AnyObject>()];
                        }
                        wake_modal();
                    }
                }
            }
        });
        let timer: *mut AnyObject = unsafe {
            msg_send![class!(NSTimer), timerWithTimeInterval: 0.02f64, repeats: true, block: &*tick]
        };
        unsafe {
            let run_loop: *mut AnyObject = msg_send![class!(NSRunLoop), currentRunLoop];
            let _: () = msg_send![run_loop, addTimer: timer, forMode: NSRunLoopCommonModes];
            let _: () = msg_send![run_loop, addTimer: timer, forMode: NSModalPanelRunLoopMode];
        }
        engine.emit(quit_event("terminateRequested"));
        application.update(|cx| {
            shell.borrow_mut().run_pump(cx);
        });
        while !done.get() {
            pump();
        }
        unsafe {
            let _: () = msg_send![timer, invalidate];
        }
        application.update(|cx| {
            shell.borrow_mut().run_pump(cx);
        });
        let no_quit = !coordinator.is_shutting_down()
            && !engine.calls().iter().any(|call| {
                matches!(
                    call,
                    MockCall::Global(GlobalCommand::AnswerTerminate { quit: true, .. })
                        | MockCall::Quit
                )
            });
        let preference_unchanged = coordinator.store().snapshot().settings.warn_before_quitting;
        let passed = shown.get()
            && ended.get()
            && closed.get()
            && !timed_out.get()
            && no_quit
            && preference_unchanged
            && started.get() >= 2
            && pending.get() == 0;
        eprintln!(
            "quit-question native stale_click={stale_click}: shown={} ended={} closed={} timed_out={} no_quit={no_quit} preference_unchanged={preference_unchanged} pending={} started={}",
            shown.get(),
            ended.get(),
            closed.get(),
            timed_out.get(),
            pending.get(),
            started.get()
        );
        passed
    }

    pub fn run() {
        assert!(
            std::env::var_os("ARDIA_BACKGROUND").is_none(),
            "native alerts must not be auto-cancelled"
        );
        unsafe {
            let _: bool = msg_send![native_app(), setActivationPolicy: 2isize];
        }
        let application = Rc::new(gpui_platform::attached_macos_application().run_embedded(|_| {}));
        let dismissed = check(&application, false);
        let stale = check(&application, true);
        assert!(
            dismissed,
            "ending the quit must close its real native alert"
        );
        assert!(
            stale,
            "a late native answer must not quit or save suppression"
        );
    }
}
