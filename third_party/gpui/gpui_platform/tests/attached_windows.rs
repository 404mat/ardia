#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
fn main() {
    windows_host::run();
    eprintln!("attached_windows: all checks passed");
}

#[cfg(target_os = "windows")]
mod windows_host {
    use futures::channel::oneshot;
    use gpui::{
        Bounds, ContentMask, Context, DispatchEventResult, HitboxId, Hsla, IntoElement,
        NativeViewId, PaintNativeView, Platform, PlatformInput, PlatformWindow, Render,
        ScaledPixels, Scene, Window, WindowHandle, WindowId, WindowKind, WindowParams, div, point,
        px, size,
    };
    use gpui_platform::windows_pre_translate_message;
    use gpui_windows::WindowsPlatform;
    use raw_window_handle::RawWindowHandle;
    use std::{
        cell::{Cell, RefCell},
        ffi::c_void,
        ptr::NonNull,
        rc::Rc,
        time::{Duration, Instant},
    };
    use windows::{
        Win32::{
            Foundation::*,
            Graphics::Gdi::MapWindowPoints,
            System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
            UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
        },
        core::*,
    };

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    thread_local! {
        static PAGE_MESSAGES: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    }

    const PAGE: [f32; 4] = [100., 80., 400., 300.];
    const LEFT_BUTTON_HELD: usize = 1;
    const OVERLAY: [f32; 4] = [100., 80., 100., 40.];

    pub fn run() {
        std::thread::spawn(an_attached_application_runs_embedded)
            .join()
            .expect("the embedded application check");
        for check in [
            an_open_dialog_closes_before_its_window_is_destroyed as fn(),
            a_prompt_started_in_an_owned_window_while_its_owner_waits_never_outlives_it,
            an_owned_window_keeps_its_owner_after_a_standalone_platform_drops,
            a_prompt_that_completes_after_teardown_is_freed,
        ] {
            std::thread::spawn(check)
                .join()
                .expect("a window teardown check");
        }

        let quit_requested = Rc::new(Cell::new(false));
        let platform: Rc<dyn Platform> = Rc::new(
            WindowsPlatform::new_attached({
                let quit_requested = quit_requested.clone();
                move || quit_requested.set(true)
            })
            .expect("an attached Windows platform"),
        );
        assert!(
            WindowsPlatform::new_attached(|| {}).is_err(),
            "a thread runs one attached platform"
        );
        let launched = Rc::new(Cell::new(false));
        let started = Instant::now();
        platform.run(Box::new({
            let launched = launched.clone();
            move || launched.set(true)
        }));
        assert!(launched.get(), "run launches the app");
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "run returns to the host instead of running a message loop"
        );

        foreground_tasks_run_from_the_host_loop(&platform);
        let page = create_page();
        page_follows_the_scene_and_takes_routed_input(&platform, page, 1);
        page_survives_its_window(&platform, page);
        quit_asks_the_host(&platform, &quit_requested);
        drop(platform);
        let next = WindowsPlatform::new_attached(|| {});
        assert!(
            next.is_ok(),
            "a dropped attached platform frees its thread for another"
        );
        drop(next);
        unsafe { DestroyWindow(page).ok() };
    }

    #[derive(Default)]
    struct TreeWatch {
        windows: Vec<HWND>,
        destroyed: Vec<HWND>,
        destroyed_under_an_open_dialog: Vec<HWND>,
    }

    thread_local! {
        static TREE_WATCH: RefCell<TreeWatch> = RefCell::default();
    }

    unsafe extern "system" fn watch_tree_destroy(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code >= 0 {
            let message = unsafe { &*(lparam.0 as *const CWPSTRUCT) };
            if message.message == WM_DESTROY {
                let dialog_open = dialog_open_in_tree_of(message.hwnd);
                TREE_WATCH.with(|watch| {
                    let mut watch = watch.borrow_mut();
                    if watch.windows.contains(&message.hwnd) {
                        watch.destroyed.push(message.hwnd);
                        if dialog_open {
                            watch.destroyed_under_an_open_dialog.push(message.hwnd);
                        }
                    }
                });
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    struct WatchHook(HHOOK);

    impl Drop for WatchHook {
        fn drop(&mut self) {
            unsafe { UnhookWindowsHookEx(self.0).ok() };
        }
    }

    fn watch_tree(windows: &[HWND]) -> WatchHook {
        TREE_WATCH.with(|watch| {
            *watch.borrow_mut() = TreeWatch {
                windows: windows.to_vec(),
                ..TreeWatch::default()
            }
        });
        WatchHook(
            unsafe {
                SetWindowsHookExW(
                    WH_CALLWNDPROC,
                    Some(watch_tree_destroy),
                    None,
                    GetCurrentThreadId(),
                )
            }
            .expect("a hook on this thread's window procedures"),
        )
    }

    fn dialog_open_in_tree_of(root: HWND) -> bool {
        struct Search {
            root: HWND,
            found: bool,
        }
        unsafe extern "system" fn visit(hwnd: HWND, search: LPARAM) -> BOOL {
            let search = unsafe { &mut *(search.0 as *mut Search) };
            let mut class_name = [0u16; 32];
            let length = unsafe { GetClassNameW(hwnd, &mut class_name) } as usize;
            let dialog_class = w!("#32770");
            if class_name.get(..length) != Some(unsafe { dialog_class.as_wide() }) {
                return true.into();
            }
            let mut current = hwnd;
            for _ in 0..64 {
                match owner_of(current) {
                    Some(owner) if owner == search.root => {
                        search.found = true;
                        return false.into();
                    }
                    Some(owner) => current = owner,
                    None => break,
                }
            }
            true.into()
        }
        let mut search = Search { root, found: false };
        unsafe {
            EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize)).ok();
        }
        search.found
    }

    fn assert_no_window_destroyed_under_an_open_dialog(windows: &[HWND]) {
        TREE_WATCH.with(|watch| {
            let watch = watch.borrow();
            for window in windows {
                assert!(
                    watch.destroyed.contains(window),
                    "every window of the tree is destroyed"
                );
            }
            assert!(
                watch.destroyed_under_an_open_dialog.is_empty(),
                "no window is destroyed while a dialog in its tree is open"
            );
        });
    }

    fn open_prompt(window: &dyn PlatformWindow, hwnd: HWND) -> (oneshot::Receiver<usize>, HWND) {
        let answer = window
            .prompt(
                gpui::PromptLevel::Info,
                "attached shutdown",
                None,
                &[gpui::PromptButton::ok("OK")],
            )
            .expect("Windows shows native prompts");
        let mut dialog = None;
        pump_until(
            || {
                dialog = dialog_owned_by(hwnd);
                dialog.is_some()
            },
            "the prompt to open on its dialog thread",
        );
        (answer, dialog.unwrap())
    }

    fn activate(hwnd: HWND) {
        unsafe {
            SetForegroundWindow(hwnd).ok().ok();
            SetActiveWindow(hwnd).ok();
        }
        pump_until(
            || unsafe { GetActiveWindow() } == hwnd,
            "the window to become active, so a dialog window opens owned by it",
        );
    }

    fn owner_of(hwnd: HWND) -> Option<HWND> {
        unsafe { GetWindow(hwnd, GW_OWNER) }
            .ok()
            .filter(|owner| !owner.is_invalid())
    }

    fn dialog_owned_by(owner: HWND) -> Option<HWND> {
        struct Search {
            owner: HWND,
            found: Option<HWND>,
        }
        unsafe extern "system" fn visit(hwnd: HWND, search: LPARAM) -> BOOL {
            let search = unsafe { &mut *(search.0 as *mut Search) };
            let mut class_name = [0u16; 32];
            let length = unsafe { GetClassNameW(hwnd, &mut class_name) } as usize;
            let dialog_class = w!("#32770");
            let is_dialog = class_name.get(..length) == Some(unsafe { dialog_class.as_wide() });
            if is_dialog && unsafe { GetWindow(hwnd, GW_OWNER) }.ok() == Some(search.owner) {
                search.found = Some(hwnd);
                return false.into();
            }
            true.into()
        }
        let mut search = Search { owner, found: None };
        unsafe {
            EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize)).ok();
        }
        search.found
    }

    fn an_open_dialog_closes_before_its_window_is_destroyed() {
        let platform: Rc<dyn Platform> =
            Rc::new(WindowsPlatform::new_attached(|| {}).expect("an attached Windows platform"));
        platform.run(Box::new(|| {}));
        let (window, hwnd) = open_window(&platform, 3);
        pump_until(
            || unsafe { IsWindowVisible(hwnd) }.as_bool(),
            "the GPUI window to show",
        );
        let (answer, dialog) = open_prompt(window.as_ref(), hwnd);
        let _hook = watch_tree(&[hwnd]);
        drop(platform);
        pump_until(
            || {
                !unsafe { IsWindow(Some(dialog)) }.as_bool()
                    && !unsafe { IsWindow(Some(hwnd)) }.as_bool()
            },
            "the cancelled dialog to close and its owner to go after it",
        );
        assert_no_window_destroyed_under_an_open_dialog(&[hwnd]);
        drop(window);
        drop(answer);
    }

    fn a_prompt_started_in_an_owned_window_while_its_owner_waits_never_outlives_it() {
        let platform: Rc<dyn Platform> =
            Rc::new(WindowsPlatform::new_attached(|| {}).expect("an attached Windows platform"));
        platform.run(Box::new(|| {}));
        let (owner, owner_hwnd) = open_window(&platform, 10);
        activate(owner_hwnd);
        let (middle, middle_hwnd) = open_window_of_kind(&platform, 11, WindowKind::Dialog);
        assert_eq!(
            owner_of(middle_hwnd),
            Some(owner_hwnd),
            "a dialog window is owned by the active window"
        );
        let (middle_answer, _) = open_prompt(middle.as_ref(), middle_hwnd);
        let _hook = watch_tree(&[owner_hwnd, middle_hwnd]);

        drop(owner);
        activate(middle_hwnd);
        assert!(
            unsafe { IsWindow(Some(owner_hwnd)) }.as_bool(),
            "an owner whose tree has an open dialog waits"
        );
        let (inner, inner_hwnd) = open_window_of_kind(&platform, 12, WindowKind::Dialog);
        assert_eq!(
            owner_of(inner_hwnd),
            Some(middle_hwnd),
            "a window opened while the owner waits joins its tree"
        );
        let late_answer = inner.prompt(
            gpui::PromptLevel::Info,
            "started while the owner waits",
            None,
            &[gpui::PromptButton::ok("OK")],
        );
        let tree = [owner_hwnd, middle_hwnd, inner_hwnd];
        TREE_WATCH.with(|watch| watch.borrow_mut().windows.push(inner_hwnd));
        pump_until(
            || {
                tree.iter()
                    .all(|hwnd| !unsafe { IsWindow(Some(*hwnd)) }.as_bool())
            },
            "the whole tree to be destroyed once its dialogs have closed",
        );
        assert_no_window_destroyed_under_an_open_dialog(&tree);
        drop((middle, inner, middle_answer, late_answer));
        drop(platform);
    }

    fn an_owned_window_keeps_its_owner_after_a_standalone_platform_drops() {
        let platform: Rc<dyn Platform> =
            Rc::new(WindowsPlatform::new(false).expect("a standalone Windows platform"));
        drop(platform.request_windowing(gpui::WindowingRequest::Windowed(
            gpui::GraphicalEnvironment::detect(),
        )));
        let (owner, owner_hwnd) = open_window(&platform, 20);
        activate(owner_hwnd);
        let (owned, owned_hwnd) = open_window_of_kind(&platform, 21, WindowKind::Dialog);
        assert_eq!(
            owner_of(owned_hwnd),
            Some(owner_hwnd),
            "a dialog window is owned by the active window"
        );
        let (answer, _) = open_prompt(owned.as_ref(), owned_hwnd);
        let tree = [owner_hwnd, owned_hwnd];
        let _hook = watch_tree(&tree);

        drop(platform);
        drop(owner);
        pump_until(
            || {
                tree.iter()
                    .all(|hwnd| !unsafe { IsWindow(Some(*hwnd)) }.as_bool())
            },
            "both windows to be destroyed once the owned window's dialog has closed",
        );
        assert_no_window_destroyed_under_an_open_dialog(&tree);
        drop((owned, answer));
    }

    fn a_prompt_that_completes_after_teardown_is_freed() {
        let platform: Rc<dyn Platform> =
            Rc::new(WindowsPlatform::new_attached(|| {}).expect("an attached Windows platform"));
        platform.run(Box::new(|| {}));
        let (window, hwnd) = open_window(&platform, 30);
        pump_until(
            || unsafe { IsWindowVisible(hwnd) }.as_bool(),
            "the GPUI window to show",
        );
        let (mut answer, dialog) = open_prompt(window.as_ref(), hwnd);
        drop(platform);
        let mut resolved = false;
        pump_until(
            || {
                resolved = resolved || !matches!(answer.try_recv(), Ok(None));
                resolved && !unsafe { IsWindow(Some(hwnd)) }.as_bool()
            },
            "the prompt's task to be freed after the platform's last drain, and the window to go",
        );
        assert!(!unsafe { IsWindow(Some(dialog)) }.as_bool());
        drop(window);
    }

    fn an_attached_application_runs_embedded() {
        let quit_requested = Rc::new(Cell::new(false));
        let application = gpui_platform::attached_windows_application({
            let quit_requested = quit_requested.clone();
            move || quit_requested.set(true)
        })
        .expect("an attached Windows application");
        let launched = Rc::new(Cell::new(false));
        let handle = application.run_embedded({
            let launched = launched.clone();
            move |cx| {
                launched.set(true);
                assert!(cx.windows().is_empty());
            }
        });
        assert!(
            launched.get(),
            "run_embedded launches and returns to the host"
        );
        let ran = Rc::new(Cell::new(false));
        handle.update(|cx| {
            let ran = ran.clone();
            cx.spawn(async move |_| ran.set(true)).detach();
        });
        pump_until(|| ran.get(), "an app task to run from the host's loop");
        handle.update(|cx| cx.quit());
        pump_until(|| quit_requested.get(), "the app's quit to reach the host");
    }

    fn pump_until(mut done: impl FnMut() -> bool, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut msg = MSG::default();
        loop {
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                if !windows_pre_translate_message(&msg) {
                    unsafe {
                        _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            if done() {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            unsafe {
                MsgWaitForMultipleObjects(None, false, 10, QS_ALLINPUT);
            }
        }
    }

    fn pump_for(duration: Duration) {
        let until = Instant::now() + duration;
        pump_until(|| Instant::now() >= until, "a short pump");
    }

    fn foreground_tasks_run_from_the_host_loop(platform: &Rc<dyn Platform>) {
        let ran = Rc::new(Cell::new(false));
        platform
            .foreground_executor()
            .spawn({
                let ran = ran.clone();
                async move { ran.set(true) }
            })
            .detach();
        pump_until(
            || ran.get(),
            "a foreground task to run from the host's loop",
        );
    }

    fn window_params() -> WindowParams {
        WindowParams {
            bounds: Bounds::new(point(px(40.), px(40.)), size(px(800.), px(600.))),
            titlebar: None,
            kind: WindowKind::Normal,
            is_movable: true,
            app_owns_titlebar_drag: false,
            is_resizable: true,
            is_minimizable: true,
            focus: true,
            show: true,
            icon: None,
            display_id: None,
            app_id: None,
            window_min_size: None,
            host_window: None,
        }
    }

    fn open_window(platform: &Rc<dyn Platform>, id: u64) -> (Box<dyn PlatformWindow>, HWND) {
        open_window_of_kind(platform, id, WindowKind::Normal)
    }

    fn open_window_of_kind(
        platform: &Rc<dyn Platform>,
        id: u64,
        kind: WindowKind,
    ) -> (Box<dyn PlatformWindow>, HWND) {
        let handle = WindowHandle::<Blank>::new(WindowId::from(id)).into();
        let window = platform
            .open_window(
                handle,
                WindowParams {
                    kind,
                    ..window_params()
                },
            )
            .expect("an attached platform opens windows");
        let hwnd = match window.window_handle().map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => HWND(handle.hwnd.get() as *mut c_void),
            _ => panic!("a Windows window has an HWND"),
        };
        (window, hwnd)
    }

    unsafe extern "system" fn page_procedure(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if matches!(msg, WM_LBUTTONDOWN | WM_KEYDOWN | WM_SETFOCUS) {
            PAGE_MESSAGES.with(|messages| messages.borrow_mut().push(msg));
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn create_page() -> HWND {
        let instance = unsafe { GetModuleHandleW(None) }.expect("the test's module");
        let class = WNDCLASSW {
            lpfnWndProc: Some(page_procedure),
            hInstance: instance.into(),
            lpszClassName: w!("GpuiAttachedTestPage"),
            ..Default::default()
        };
        unsafe { RegisterClassW(&class) };
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("GpuiAttachedTestPage"),
                w!("page"),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .expect("a page window")
    }

    fn scaled(rect: [f32; 4], scale: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: point(ScaledPixels(rect[0] * scale), ScaledPixels(rect[1] * scale)),
            size: size(ScaledPixels(rect[2] * scale), ScaledPixels(rect[3] * scale)),
        }
    }

    fn scene_with_page(id: NativeViewId, scale: f32) -> Scene {
        let mut scene = Scene::default();
        scene.insert_primitive(PaintNativeView::new(
            id,
            HitboxId::placeholder(),
            scaled(PAGE, scale),
            ContentMask {
                bounds: scaled([0., 0., 800., 600.], scale),
            },
            Hsla::default(),
        ));
        scene.finish();
        scene
    }

    fn contains(rect: [f32; 4], position: gpui::Point<gpui::Pixels>) -> bool {
        let (x, y) = (f32::from(position.x), f32::from(position.y));
        x >= rect[0] && y >= rect[1] && x < rect[0] + rect[2] && y < rect[1] + rect[3]
    }

    fn client_rect_of(child: HWND, window: HWND) -> [i32; 4] {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(child, &mut rect).expect("a window rect") };
        let mut corners = [
            POINT {
                x: rect.left,
                y: rect.top,
            },
            POINT {
                x: rect.right,
                y: rect.bottom,
            },
        ];
        unsafe { MapWindowPoints(None, Some(window), &mut corners) };
        [
            corners[0].x,
            corners[0].y,
            corners[1].x - corners[0].x,
            corners[1].y - corners[0].y,
        ]
    }

    fn device(rect: [f32; 4], scale: f32) -> [i32; 4] {
        rect.map(|value| (value * scale).round() as i32)
    }

    fn page_message(
        page: HWND,
        message: u32,
        wparam: usize,
        client: [i32; 2],
        window: HWND,
    ) -> MSG {
        let mut point = POINT {
            x: client[0],
            y: client[1],
        };
        unsafe { MapWindowPoints(Some(window), Some(page), std::slice::from_mut(&mut point)) };
        MSG {
            hwnd: page,
            message,
            wParam: WPARAM(wparam),
            lParam: LPARAM(((point.y as u16 as isize) << 16) | (point.x as u16 as isize)),
            ..Default::default()
        }
    }

    fn deliver(msg: &MSG) -> bool {
        let taken = windows_pre_translate_message(msg);
        if !taken {
            unsafe {
                _ = TranslateMessage(msg);
                DispatchMessageW(msg);
            }
        }
        taken
    }

    fn page_messages() -> Vec<u32> {
        PAGE_MESSAGES.with(|messages| std::mem::take(&mut *messages.borrow_mut()))
    }

    fn page_follows_the_scene_and_takes_routed_input(
        platform: &Rc<dyn Platform>,
        page: HWND,
        window_id: u64,
    ) {
        let (window, hwnd) = open_window(platform, window_id);
        pump_until(
            || unsafe { IsWindowVisible(hwnd) }.as_bool(),
            "the GPUI window to show",
        );
        let scale = window.scale_factor();
        let inputs = Rc::new(RefCell::new(Vec::<PlatformInput>::new()));
        window.on_input(Box::new({
            let inputs = inputs.clone();
            move |input| {
                inputs.borrow_mut().push(input);
                DispatchEventResult::default()
            }
        }));
        let page_id = NativeViewId::for_test(7);
        window.on_hit_test_native_view(Box::new(move |position| {
            (contains(PAGE, position) && !contains(OVERLAY, position)).then_some(page_id)
        }));
        let focused = Rc::new(RefCell::new(Vec::new()));
        window.on_native_view_focused(Box::new({
            let focused = focused.clone();
            move |id| focused.borrow_mut().push(id)
        }));
        let offered = Rc::new(RefCell::new(Vec::new()));
        window.on_key_down_before_native_view(Box::new({
            let offered = offered.clone();
            move |event| {
                offered.borrow_mut().push(event.keystroke.key.clone());
                event.keystroke.key == "k"
            }
        }));

        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::new(page.0).unwrap()) }
                .expect("a child HWND attaches");
        let container = unsafe { GetParent(page) }.expect("the page has a host window");
        assert_eq!(
            unsafe { GetParent(container) }.ok(),
            Some(hwnd),
            "the page's host is a child of the GPUI window"
        );
        let style = unsafe { GetWindowLongPtrW(page, GWL_STYLE) } as u32;
        assert_ne!(style & WS_CHILD.0, 0, "the page becomes a child window");
        assert_eq!(style & WS_POPUP.0, 0, "the page stops being a pop-up");
        assert!(
            !unsafe { IsWindowVisible(container) }.as_bool(),
            "the page stays hidden until a scene paints it"
        );
        assert!(
            unsafe {
                window.attach_native_view(NativeViewId::for_test(8), NonNull::new(page.0).unwrap())
            }
            .is_none(),
            "a page attaches once"
        );
        assert!(
            unsafe {
                window.attach_native_view(NativeViewId::for_test(9), NonNull::new(hwnd.0).unwrap())
            }
            .is_none(),
            "a window can't host itself"
        );

        window.draw(&scene_with_page(page_id, scale));
        assert!(
            unsafe { IsWindowVisible(page) }.as_bool(),
            "a painted page shows"
        );
        assert_eq!(
            client_rect_of(page, hwnd),
            device(PAGE, scale),
            "the page sits where the scene painted it"
        );
        let inside = device([150., 150., 0., 0.], scale);
        let hit = unsafe {
            ChildWindowFromPointEx(
                hwnd,
                POINT {
                    x: inside[0],
                    y: inside[1],
                },
                CWP_SKIPINVISIBLE,
            )
        };
        assert_eq!(hit, container, "Windows routes the page's area to its host");
        let mut in_container = POINT {
            x: inside[0],
            y: inside[1],
        };
        unsafe {
            MapWindowPoints(
                Some(hwnd),
                Some(container),
                std::slice::from_mut(&mut in_container),
            )
        };
        let hit = unsafe { ChildWindowFromPointEx(container, in_container, CWP_SKIPINVISIBLE) };
        assert_eq!(hit, page, "and the host routes it to the page");

        page_messages();
        inputs.borrow_mut().clear();
        let click = page_message(
            page,
            WM_LBUTTONDOWN,
            LEFT_BUTTON_HELD,
            inside[..2].try_into().unwrap(),
            hwnd,
        );
        assert!(!deliver(&click), "a click on the page reaches the page");
        assert_eq!(page_messages(), [WM_LBUTTONDOWN]);
        assert!(
            inputs
                .borrow()
                .iter()
                .any(|input| matches!(input, PlatformInput::MouseDown(_))),
            "GPUI also hears a press on the page"
        );
        assert_eq!(
            *focused.borrow(),
            [page_id],
            "a click on the page focuses it"
        );
        let release = page_message(page, WM_LBUTTONUP, 0, inside[..2].try_into().unwrap(), hwnd);
        deliver(&release);
        assert!(
            inputs
                .borrow()
                .iter()
                .any(|input| matches!(input, PlatformInput::MouseUp(_))),
            "GPUI hears the release of a press it heard"
        );

        inputs.borrow_mut().clear();
        let covered = device([120., 90., 0., 0.], scale);
        let click = page_message(
            page,
            WM_LBUTTONDOWN,
            LEFT_BUTTON_HELD,
            covered[..2].try_into().unwrap(),
            hwnd,
        );
        assert!(
            deliver(&click),
            "a click where GPUI covers the page goes to GPUI"
        );
        assert!(page_messages().is_empty(), "the page never sees it");
        let downs = inputs
            .borrow()
            .iter()
            .filter_map(|input| match input {
                PlatformInput::MouseDown(event) => Some(event.position),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(downs.len(), 1, "GPUI hears it once");
        assert!(contains(OVERLAY, downs[0]), "at the position clicked");
        let release = page_message(
            page,
            WM_LBUTTONUP,
            0,
            covered[..2].try_into().unwrap(),
            hwnd,
        );
        deliver(&release);
        unsafe { ReleaseCapture().ok() };

        unsafe { SetCapture(page) };
        page_messages();
        let drag = page_message(
            page,
            WM_LBUTTONUP,
            0,
            covered[..2].try_into().unwrap(),
            hwnd,
        );
        assert!(
            !deliver(&drag),
            "a page holding capture keeps its gesture over GPUI"
        );
        unsafe { ReleaseCapture().ok() };

        unsafe { SetForegroundWindow(hwnd).ok().ok() };
        window.set_focused_native_view(Some(page_id));
        assert_eq!(
            unsafe { GetFocus() },
            page,
            "focusing the view focuses the page"
        );
        page_messages();
        let reserved = MSG {
            hwnd: page,
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_K.0 as usize),
            lParam: LPARAM(1 | (0x25 << 16)),
            ..Default::default()
        };
        assert!(
            deliver(&reserved),
            "GPUI takes a key it reserved before the page"
        );
        let free = MSG {
            hwnd: page,
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_J.0 as usize),
            lParam: LPARAM(1 | (0x24 << 16)),
            ..Default::default()
        };
        assert!(
            !deliver(&free),
            "the page keeps the keys GPUI doesn't reserve"
        );
        assert_eq!(*offered.borrow(), ["k", "j"]);
        assert!(page_messages().contains(&WM_KEYDOWN));
        window.set_focused_native_view(None);
        assert_eq!(
            unsafe { GetFocus() },
            hwnd,
            "unfocusing the view gives keys back to GPUI"
        );

        window.draw(&Scene::default());
        assert!(
            !unsafe { IsWindowVisible(container) }.as_bool(),
            "a scene without the page hides it"
        );

        drop(attachment);
        assert!(
            !unsafe { IsWindow(Some(container)) }.as_bool(),
            "detaching destroys the page's host"
        );
        assert!(
            unsafe { IsWindow(Some(page)) }.as_bool(),
            "and keeps the page"
        );
        assert!(unsafe { GetParent(page) }.is_err(), "back at the top level");
        let style = unsafe { GetWindowLongPtrW(page, GWL_STYLE) } as u32;
        assert_ne!(style & WS_POPUP.0, 0, "with its own style");
        assert!(!unsafe { IsWindowVisible(page) }.as_bool(), "and hidden");

        drop(window);
        pump_until(
            || !unsafe { IsWindow(Some(hwnd)) }.as_bool(),
            "the window to close",
        );
    }

    fn page_survives_its_window(platform: &Rc<dyn Platform>, page: HWND) {
        let (window, hwnd) = open_window(platform, 2);
        let page_id = NativeViewId::for_test(1);
        let attachment =
            unsafe { window.attach_native_view(page_id, NonNull::new(page.0).unwrap()) }
                .expect("a page attaches again after detaching");
        window.draw(&scene_with_page(page_id, window.scale_factor()));
        drop(window);
        pump_until(
            || !unsafe { IsWindow(Some(hwnd)) }.as_bool(),
            "the window to close",
        );
        assert!(
            unsafe { IsWindow(Some(page)) }.as_bool(),
            "closing a GPUI window never destroys an attached page"
        );
        assert!(
            unsafe { GetParent(page) }.is_err(),
            "the page leaves with its window"
        );
        drop(attachment);
        pump_for(Duration::from_millis(50));
    }

    fn quit_asks_the_host(platform: &Rc<dyn Platform>, quit_requested: &Rc<Cell<bool>>) {
        let attempts = Rc::new(Cell::new(0));
        platform.on_quit(Box::new({
            let attempts = attempts.clone();
            move || {
                attempts.set(attempts.get() + 1);
                attempts.get() > 1
            }
        }));
        platform.quit();
        pump_until(|| quit_requested.get(), "quit to reach the host");
        assert_eq!(
            attempts.get(),
            2,
            "a shutdown that couldn't run is tried again before the host quits"
        );
        let mut msg = MSG::default();
        let wm_quit = unsafe { PeekMessageW(&mut msg, None, WM_QUIT, WM_QUIT, PM_NOREMOVE) };
        assert!(
            !wm_quit.as_bool(),
            "quitting never posts WM_QUIT into the host's loop"
        );
    }
}
