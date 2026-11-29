use std::cell::RefCell;
use std::time::Duration;

use ardia_ui::host::{SwitchPhase, UpdateChannel, UpdaterReport, UpdaterState};

pub const CHANNEL_DEFAULTS_KEY: &str = "ACUpdateChannel";
pub const NOT_SET_UP_TITLE: &str = "Updates aren't set up for this build";
pub const SWITCH_RETRY_EVERY: Duration = Duration::from_secs(1);
pub const SWITCH_RETRY_LIMIT: u32 = 1800;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchStep {
    Start,
    Waiting,
    Idle,
}

static RETRIES_STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn stop_retries() {
    RETRIES_STOPPED.store(true, std::sync::atomic::Ordering::Release);
}

pub fn retries_stopped() -> bool {
    RETRIES_STOPPED.load(std::sync::atomic::Ordering::Acquire)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitchRetry {
    scheduled: bool,
    retries: u32,
}

impl SwitchRetry {
    pub fn next(&mut self, step: SwitchStep, stopped: bool) -> Option<Duration> {
        if step != SwitchStep::Waiting {
            self.retries = 0;
            return None;
        }
        if stopped || self.scheduled || self.retries >= SWITCH_RETRY_LIMIT {
            return None;
        }
        self.retries += 1;
        self.scheduled = true;
        Some(SWITCH_RETRY_EVERY)
    }

    pub fn fired(&mut self) {
        self.scheduled = false;
    }

    pub fn gave_up(&self) -> bool {
        self.retries >= SWITCH_RETRY_LIMIT
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SwitchCheck {
    phase: Option<SwitchPhase>,
    channel: Option<UpdateChannel>,
    version: Option<String>,
    user_asked: bool,
    resume: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitchEvent {
    Switched(UpdateChannel),
    Started,
    Found(String),
    NotFound { newer_than_latest: bool },
    Finished { failed: bool },
    ManualCheck,
}

impl SwitchCheck {
    pub fn pending(&self) -> bool {
        matches!(
            self.phase,
            Some(SwitchPhase::Waiting | SwitchPhase::Checking)
        )
    }

    pub fn user_asked(&self) -> bool {
        self.user_asked
    }

    pub fn take_resume(&mut self) -> bool {
        std::mem::take(&mut self.resume) && self.phase == Some(SwitchPhase::Waiting)
    }

    pub fn waiting(&self) -> bool {
        self.phase == Some(SwitchPhase::Waiting)
    }

    pub fn starts_now(&mut self, sparkle_busy: bool) -> bool {
        let resumed = self.take_resume();
        (resumed || self.waiting()) && !sparkle_busy
    }

    pub fn step(&mut self, sparkle_busy: bool) -> SwitchStep {
        if self.starts_now(sparkle_busy) {
            SwitchStep::Start
        } else if self.waiting() {
            SwitchStep::Waiting
        } else {
            SwitchStep::Idle
        }
    }

    pub fn handle(&mut self, event: SwitchEvent) {
        match event {
            SwitchEvent::Switched(channel) => {
                *self = SwitchCheck {
                    phase: Some(SwitchPhase::Waiting),
                    channel: Some(channel),
                    ..SwitchCheck::default()
                };
            }
            SwitchEvent::Started => {
                if self.phase == Some(SwitchPhase::Waiting) {
                    self.phase = Some(SwitchPhase::Checking);
                }
            }
            SwitchEvent::Found(version) => {
                if self.phase == Some(SwitchPhase::Checking) {
                    self.phase = Some(SwitchPhase::Found);
                    self.version = Some(version);
                }
            }
            SwitchEvent::NotFound { newer_than_latest } => {
                if self.phase == Some(SwitchPhase::Checking) {
                    self.phase = Some(if newer_than_latest {
                        SwitchPhase::NewerThanLatest
                    } else {
                        SwitchPhase::UpToDate
                    });
                }
            }
            SwitchEvent::Finished { failed } => {
                if self.phase == Some(SwitchPhase::Checking) {
                    self.phase = failed.then_some(SwitchPhase::Failed);
                } else if self.phase == Some(SwitchPhase::Waiting) {
                    self.resume = true;
                }
            }
            SwitchEvent::ManualCheck => {
                if self.pending() {
                    self.user_asked = true;
                } else {
                    *self = SwitchCheck::default();
                }
            }
        }
    }

    pub fn report(&self) -> Option<UpdaterReport> {
        Some(UpdaterReport {
            phase: self.phase?,
            channel: self.channel?,
            version: self.version.clone(),
        })
    }
}

pub fn display_version(version: &str) -> String {
    let Some(at) = version.rfind("-nightly.") else {
        return version.to_owned();
    };
    let number = &version[at + "-nightly.".len()..];
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return version.to_owned();
    }
    format!("{} Nightly {number}", &version[..at])
}

pub fn channel_named(name: &str) -> Option<UpdateChannel> {
    match name {
        "stable" => Some(UpdateChannel::Stable),
        "nightly" => Some(UpdateChannel::Nightly),
        _ => None,
    }
}

pub fn channel_name(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => "stable",
        UpdateChannel::Nightly => "nightly",
    }
}

pub fn feed_configured(feed: &str, key: &str) -> bool {
    let feed = feed.trim();
    let scheme = feed
        .split_once("://")
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    matches!(scheme.as_deref(), Some("https" | "http")) && !key.trim().is_empty()
}

pub struct Updater {
    isolated: bool,
    background: bool,
    switch: SwitchCheck,
    retry: SwitchRetry,
    sparkle: Option<platform::Sparkle>,
}

thread_local! {
    static UPDATER: RefCell<Option<Updater>> = const { RefCell::new(None) };
    static NOTED: RefCell<Vec<SwitchEvent>> = const { RefCell::new(Vec::new()) };
    static CHANNEL: std::cell::Cell<UpdateChannel> = const { std::cell::Cell::new(UpdateChannel::Stable) };
}

pub fn with<T>(isolated: bool, background: bool, run: impl FnOnce(&mut Updater) -> T) -> T {
    UPDATER.with(|cell| {
        let mut cell = cell.borrow_mut();
        let updater = cell.get_or_insert_with(|| Updater::new(isolated, background));
        updater.settle_noted();
        CHANNEL.with(|current| current.set(updater.channel()));
        let result = run(updater);
        updater.settle_noted();
        CHANNEL.with(|current| current.set(updater.channel()));
        result
    })
}

pub fn settle_now() {
    UPDATER.with(|cell| {
        if let Ok(mut cell) = cell.try_borrow_mut()
            && let Some(updater) = cell.as_mut()
        {
            updater.settle_noted();
        }
    });
}

pub fn retry_switch() {
    let ran = UPDATER.with(|cell| match cell.try_borrow_mut() {
        Ok(mut cell) => {
            if let Some(updater) = cell.as_mut() {
                updater.retry.fired();
                if !retries_stopped() {
                    updater.settle_noted();
                }
            }
            true
        }
        Err(_) => false,
    });
    if !ran && !retries_stopped() {
        platform::retry_after(SWITCH_RETRY_EVERY);
    }
}

pub fn note_later(event: SwitchEvent) {
    NOTED.with(|noted| noted.borrow_mut().push(event));
}

pub fn current_channel() -> UpdateChannel {
    CHANNEL.with(|current| current.get())
}

impl Updater {
    fn new(isolated: bool, background: bool) -> Self {
        let mut updater = Updater {
            isolated,
            background,
            switch: SwitchCheck::default(),
            retry: SwitchRetry::default(),
            sparkle: None,
        };
        if !isolated {
            updater.remember_channel();
        }
        if updater.configured_by_bundle() {
            updater.sparkle = platform::Sparkle::start();
            match &updater.sparkle {
                Some(_) => log::info!(
                    "[updater] Sparkle started on the {} channel",
                    channel_name(updater.channel())
                ),
                None => log::warn!("[updater] Sparkle didn't start"),
            }
        }
        updater
    }

    fn feed_override() -> Option<String> {
        std::env::var("ARDIA_UPDATE_FEED")
            .ok()
            .filter(|feed| !feed.is_empty())
    }

    fn configured_by_bundle(&self) -> bool {
        if self.isolated && Self::feed_override().is_none() {
            return false;
        }
        let feed = Self::feed_override()
            .or_else(|| platform::info_string("SUFeedURL"))
            .unwrap_or_default();
        let key = platform::info_string("SUPublicEDKey").unwrap_or_default();
        feed_configured(&feed, &key)
    }

    pub fn configured(&self) -> bool {
        self.sparkle.is_some() && self.configured_by_bundle()
    }

    pub fn build_channel() -> UpdateChannel {
        match platform::info_string(CHANNEL_DEFAULTS_KEY).as_deref() {
            Some("nightly") => UpdateChannel::Nightly,
            _ => UpdateChannel::Stable,
        }
    }

    pub fn channel(&self) -> UpdateChannel {
        platform::default_string(CHANNEL_DEFAULTS_KEY)
            .as_deref()
            .and_then(channel_named)
            .unwrap_or_else(Self::build_channel)
    }

    fn remember_channel(&self) {
        if platform::default_string(CHANNEL_DEFAULTS_KEY).is_none() {
            platform::set_default_string(CHANNEL_DEFAULTS_KEY, channel_name(Self::build_channel()));
        }
    }

    pub fn state(&self) -> UpdaterState {
        let version = platform::info_string("CFBundleShortVersionString").unwrap_or_default();
        let sparkle = self.sparkle.as_ref();
        UpdaterState {
            configured: self.configured(),
            automatic_checks: sparkle.map_or_else(
                || platform::default_bool("SUEnableAutomaticChecks"),
                platform::Sparkle::automatic_checks,
            ),
            automatic_downloads: sparkle.map_or_else(
                || platform::default_bool("SUAutomaticallyUpdate"),
                platform::Sparkle::automatic_downloads,
            ),
            can_check: sparkle.is_none_or(platform::Sparkle::can_check),
            session_in_progress: sparkle.is_some_and(platform::Sparkle::session_in_progress),
            last_check_ms: sparkle.and_then(platform::Sparkle::last_check_ms),
            display_version: display_version(&version),
            version,
            channel: self.channel(),
            switch_check: self.switch.report(),
        }
    }

    pub fn set_automatic(&mut self, on: bool) {
        match &self.sparkle {
            Some(sparkle) => sparkle.set_automatic(on),
            None => {
                platform::set_default_bool("SUEnableAutomaticChecks", on);
                platform::set_default_bool("SUAutomaticallyUpdate", on);
            }
        }
    }

    pub fn set_channel(&mut self, channel: UpdateChannel) {
        let switched = channel != self.channel();
        platform::set_default_string(CHANNEL_DEFAULTS_KEY, channel_name(channel));
        if !switched {
            return;
        }
        let Some(sparkle) = &self.sparkle else {
            return;
        };
        self.switch.handle(SwitchEvent::Switched(channel));
        if sparkle.session_in_progress() {
            return;
        }
        self.start_switched_check();
    }

    fn start_switched_check(&mut self) {
        let Some(sparkle) = &self.sparkle else {
            return;
        };
        self.switch.handle(SwitchEvent::Started);
        if sparkle.can_check() {
            sparkle.check();
        } else {
            log::info!(
                "Sparkle can't check the {} channel after the switch yet",
                channel_name(self.channel())
            );
            self.switch.handle(SwitchEvent::Finished { failed: true });
        }
    }

    fn settle_noted(&mut self) {
        for event in NOTED.with(|noted| std::mem::take(&mut *noted.borrow_mut())) {
            self.switch.handle(event);
        }
        let busy = self
            .sparkle
            .as_ref()
            .is_some_and(platform::Sparkle::session_in_progress);
        let step = self.switch.step(busy);
        if step == SwitchStep::Start {
            self.start_switched_check();
        }
        if let Some(after) = self.retry.next(step, retries_stopped()) {
            if self.retry.gave_up() {
                log::warn!(
                    "[updater] the switch to the {} channel waited {} s for Sparkle; it checks on the next update action",
                    channel_name(self.channel()),
                    SWITCH_RETRY_LIMIT
                );
            }
            platform::retry_after(after);
        }
    }

    pub fn check_now(&mut self) {
        if !self.configured() {
            if self.background {
                log::info!("update checks are off in this instance");
            } else {
                platform::show_not_set_up();
            }
            return;
        }
        let pending = self.switch.pending();
        self.switch.handle(SwitchEvent::ManualCheck);
        if pending {
            return;
        }
        if let Some(sparkle) = &self.sparkle {
            sparkle.check();
        }
    }
}

pub fn allowed_channels(channel: UpdateChannel) -> &'static [&'static str] {
    match channel {
        UpdateChannel::Nightly => &["nightly"],
        UpdateChannel::Stable => &[],
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject};
    use objc2::{AnyThread, class, define_class, msg_send};
    use objc2_foundation::{NSError, NSSet, NSString};

    use super::{SwitchEvent, allowed_channels, current_channel, display_version, note_later};

    pub fn retry_after(after: std::time::Duration) {
        crate::counted::main_queue::later_under(
            crate::counted::token(),
            after,
            super::retry_switch,
        );
    }

    fn defaults() -> Option<Retained<AnyObject>> {
        unsafe { msg_send![class!(NSUserDefaults), standardUserDefaults] }
    }

    pub fn info_string(key: &str) -> Option<String> {
        let bundle: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSBundle), mainBundle] };
        let bundle = bundle?;
        let key = NSString::from_str(key);
        let value: Option<Retained<AnyObject>> =
            unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
        let value = value?;
        let is_string: bool = unsafe { msg_send![&*value, isKindOfClass: class!(NSString)] };
        if !is_string {
            return None;
        }
        let text: Retained<NSString> = unsafe { Retained::cast_unchecked(value) };
        Some(text.to_string()).filter(|text| !text.is_empty())
    }

    pub fn default_string(key: &str) -> Option<String> {
        let defaults = defaults()?;
        let key = NSString::from_str(key);
        let value: Option<Retained<NSString>> =
            unsafe { msg_send![&*defaults, stringForKey: &*key] };
        value.map(|value| value.to_string())
    }

    pub fn set_default_string(key: &str, value: &str) {
        let Some(defaults) = defaults() else {
            return;
        };
        let key = NSString::from_str(key);
        let value = NSString::from_str(value);
        let _: () = unsafe { msg_send![&*defaults, setObject: &*value, forKey: &*key] };
    }

    pub fn default_bool(key: &str) -> bool {
        let Some(defaults) = defaults() else {
            return false;
        };
        let key = NSString::from_str(key);
        let on: Bool = unsafe { msg_send![&*defaults, boolForKey: &*key] };
        on.as_bool()
    }

    pub fn set_default_bool(key: &str, on: bool) {
        let Some(defaults) = defaults() else {
            return;
        };
        let key = NSString::from_str(key);
        let _: () = unsafe { msg_send![&*defaults, setBool: Bool::new(on), forKey: &*key] };
    }

    pub fn show_not_set_up() {
        let alert: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSAlert), new] };
        let Some(alert) = alert else {
            return;
        };
        let name: Retained<NSString> = unsafe {
            let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
            msg_send![&*info, processName]
        };
        let title = NSString::from_str(super::NOT_SET_UP_TITLE);
        let detail = NSString::from_str(&format!(
            "This copy of {name} doesn't have an update feed, so it can't check for new versions. Get newer versions from wherever you got this one."
        ));
        let ok = NSString::from_str("OK");
        unsafe {
            let _: () = msg_send![&*alert, setMessageText: &*title];
            let _: () = msg_send![&*alert, setInformativeText: &*detail];
            let _: Option<Retained<AnyObject>> = msg_send![&*alert, addButtonWithTitle: &*ok];
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let key: Option<Retained<AnyObject>> = msg_send![&*app, keyWindow];
            let sheet: Option<Retained<AnyObject>> = match &key {
                Some(window) => msg_send![&**window, attachedSheet],
                None => None,
            };
            match (key, sheet) {
                (Some(window), None) => {
                    let _: () = msg_send![&*alert, beginSheetModalForWindow: &*window, completionHandler: std::ptr::null::<AnyObject>()];
                }
                _ => {
                    let _: isize = msg_send![&*alert, runModal];
                }
            }
        }
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "ArdiaGpuiUpdaterDelegate"]
        struct UpdaterDelegate;

        impl UpdaterDelegate {
            #[unsafe(method_id(allowedChannelsForUpdater:))]
            fn allowed(&self, _updater: &AnyObject) -> Retained<NSSet<NSString>> {
                let channel = current_channel();
                let names: Vec<Retained<NSString>> = allowed_channels(channel)
                    .iter()
                    .map(|name| NSString::from_str(name))
                    .collect();
                NSSet::from_retained_slice(&names)
            }

            #[unsafe(method(updater:didFindValidUpdate:))]
            fn found(&self, _updater: &AnyObject, item: &AnyObject) {
                let shown: Option<Retained<NSString>> = unsafe { msg_send![item, displayVersionString] };
                let version = shown.map(|v| display_version(&v.to_string())).unwrap_or_default();
                note_later(SwitchEvent::Found(version));
            }

            #[unsafe(method(updaterDidNotFindUpdate:error:))]
            fn not_found(&self, _updater: &AnyObject, error: &NSError) {
                let reason_key = NSString::from_str("SPUNoUpdateFoundReason");
                let info = error.userInfo();
                let reason: Option<Retained<AnyObject>> = info.objectForKey(&reason_key);
                let code: i32 = reason
                    .map(|number| unsafe { msg_send![&*number, intValue] })
                    .unwrap_or(0);
                note_later(SwitchEvent::NotFound { newer_than_latest: code == 2 });
            }

            #[unsafe(method(updater:didFinishUpdateCycleForUpdateCheck:error:))]
            fn finished(&self, _updater: &AnyObject, _check: isize, error: Option<&NSError>) {
                let failed = error.is_some_and(|error| {
                    !(error.domain().to_string() == "SUSparkleErrorDomain" && error.code() == 1001)
                });
                note_later(SwitchEvent::Finished { failed });
                super::settle_now();
            }
        }
    );

    pub struct Sparkle {
        updater: Retained<AnyObject>,
        _controller: Retained<AnyObject>,
        _delegate: Retained<UpdaterDelegate>,
    }

    impl Sparkle {
        pub fn start() -> Option<Sparkle> {
            let bundle: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSBundle), mainBundle] };
            let frameworks: Option<Retained<NSString>> =
                unsafe { msg_send![&*bundle?, privateFrameworksPath] };
            let path = NSString::from_str(&format!("{}/Sparkle.framework", frameworks?));
            let sparkle: Option<Retained<AnyObject>> =
                unsafe { msg_send![class!(NSBundle), bundleWithPath: &*path] };
            let sparkle = sparkle?;
            let loaded: Bool = unsafe { msg_send![&*sparkle, load] };
            if !loaded.as_bool() {
                return None;
            }
            let controller_class = AnyClass::get(c"SPUStandardUpdaterController")?;
            let delegate: Retained<UpdaterDelegate> =
                unsafe { msg_send![UpdaterDelegate::alloc(), init] };
            let controller: Option<Retained<AnyObject>> = unsafe {
                let made: *mut AnyObject = msg_send![controller_class, alloc];
                Retained::from_raw(
                    msg_send![made, initWithStartingUpdater: Bool::YES, updaterDelegate: &*delegate, userDriverDelegate: std::ptr::null::<AnyObject>()],
                )
            };
            let controller = controller?;
            let updater: Option<Retained<AnyObject>> = unsafe { msg_send![&*controller, updater] };
            Some(Sparkle {
                updater: updater?,
                _controller: controller,
                _delegate: delegate,
            })
        }

        pub fn automatic_checks(&self) -> bool {
            let on: Bool = unsafe { msg_send![&*self.updater, automaticallyChecksForUpdates] };
            on.as_bool()
        }

        pub fn automatic_downloads(&self) -> bool {
            let on: Bool = unsafe { msg_send![&*self.updater, automaticallyDownloadsUpdates] };
            on.as_bool()
        }

        pub fn set_automatic(&self, on: bool) {
            unsafe {
                let _: () =
                    msg_send![&*self.updater, setAutomaticallyChecksForUpdates: Bool::new(on)];
                let _: () =
                    msg_send![&*self.updater, setAutomaticallyDownloadsUpdates: Bool::new(on)];
            }
        }

        pub fn can_check(&self) -> bool {
            let on: Bool = unsafe { msg_send![&*self.updater, canCheckForUpdates] };
            on.as_bool()
        }

        pub fn session_in_progress(&self) -> bool {
            let on: Bool = unsafe { msg_send![&*self.updater, sessionInProgress] };
            on.as_bool()
        }

        pub fn last_check_ms(&self) -> Option<f64> {
            let date: Option<Retained<AnyObject>> =
                unsafe { msg_send![&*self.updater, lastUpdateCheckDate] };
            let seconds: f64 = unsafe { msg_send![&*date?, timeIntervalSince1970] };
            Some(seconds * 1000.0)
        }

        pub fn check(&self) {
            let _: () = unsafe { msg_send![&*self.updater, checkForUpdates] };
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    pub fn info_string(_key: &str) -> Option<String> {
        None
    }
    pub fn default_string(_key: &str) -> Option<String> {
        None
    }
    pub fn set_default_string(_key: &str, _value: &str) {}
    pub fn default_bool(_key: &str) -> bool {
        false
    }
    pub fn set_default_bool(_key: &str, _on: bool) {}
    pub fn show_not_set_up() {}
    pub fn retry_after(_after: std::time::Duration) {}

    pub struct Sparkle;

    impl Sparkle {
        pub fn start() -> Option<Sparkle> {
            None
        }
        pub fn automatic_checks(&self) -> bool {
            false
        }
        pub fn automatic_downloads(&self) -> bool {
            false
        }
        pub fn set_automatic(&self, _on: bool) {}
        pub fn can_check(&self) -> bool {
            true
        }
        pub fn session_in_progress(&self) -> bool {
            false
        }
        pub fn last_check_ms(&self) -> Option<f64> {
            None
        }
        pub fn check(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_switch_starts_once_sparkle_is_idle_even_without_a_finished_cycle() {
        let mut switch = SwitchCheck::default();
        switch.handle(SwitchEvent::Switched(UpdateChannel::Nightly));
        assert!(!switch.starts_now(true), "Sparkle is still busy");
        assert!(switch.waiting());
        assert!(
            switch.starts_now(false),
            "idle with no didFinishUpdateCycle: the switch goes ahead"
        );
        switch.handle(SwitchEvent::Started);
        assert!(
            !switch.starts_now(false),
            "a running switch check isn't started twice"
        );
    }

    #[test]
    fn a_switch_made_while_sparkle_was_busy_checks_once_that_check_ends() {
        let mut switch = SwitchCheck::default();
        switch.handle(SwitchEvent::Switched(UpdateChannel::Nightly));
        assert!(switch.pending());
        assert!(!switch.take_resume());
        switch.handle(SwitchEvent::ManualCheck);
        assert!(switch.user_asked());
        switch.handle(SwitchEvent::Finished { failed: false });
        assert!(switch.take_resume());
        assert!(!switch.take_resume());
        switch.handle(SwitchEvent::Started);
        switch.handle(SwitchEvent::NotFound {
            newer_than_latest: false,
        });
        switch.handle(SwitchEvent::Finished { failed: false });
        assert!(!switch.pending());
        assert_eq!(
            switch.report().map(|r| r.phase),
            Some(SwitchPhase::UpToDate)
        );
        switch.handle(SwitchEvent::ManualCheck);
        assert!(!switch.pending());
    }

    fn settle(
        switch: &mut SwitchCheck,
        retry: &mut SwitchRetry,
        busy: bool,
        stopped: bool,
    ) -> (bool, Option<Duration>) {
        let step = switch.step(busy);
        (step == SwitchStep::Start, retry.next(step, stopped))
    }

    #[test]
    fn a_switch_left_waiting_with_no_updater_call_after_it_starts_from_its_own_retries() {
        let mut switch = SwitchCheck::default();
        let mut retry = SwitchRetry::default();
        switch.handle(SwitchEvent::Switched(UpdateChannel::Nightly));
        switch.handle(SwitchEvent::Finished { failed: false });
        assert_eq!(
            settle(&mut switch, &mut retry, true, false),
            (false, Some(SWITCH_RETRY_EVERY)),
            "Sparkle still reads busy in its own didFinishUpdateCycle callback: a retry is scheduled"
        );
        assert_eq!(
            settle(&mut switch, &mut retry, true, false),
            (false, None),
            "a later settle doesn't stack a second timer"
        );
        let mut fired = 0;
        let started = loop {
            retry.fired();
            fired += 1;
            match settle(&mut switch, &mut retry, fired < 3, false) {
                (true, _) => break true,
                (false, Some(_)) => continue,
                (false, None) => break false,
            }
        };
        assert!(started, "the retries start the switch once Sparkle is idle");
        assert_eq!(fired, 3);
        switch.handle(SwitchEvent::Started);
        retry.fired();
        assert_eq!(settle(&mut switch, &mut retry, false, false), (false, None));
    }

    #[test]
    fn a_manual_check_during_a_waiting_switch_doesnt_queue_a_second_timer() {
        let mut switch = SwitchCheck::default();
        let mut retry = SwitchRetry::default();
        switch.handle(SwitchEvent::Switched(UpdateChannel::Nightly));
        assert!(settle(&mut switch, &mut retry, true, false).1.is_some());
        switch.handle(SwitchEvent::ManualCheck);
        switch.handle(SwitchEvent::Switched(UpdateChannel::Stable));
        assert_eq!(
            settle(&mut switch, &mut retry, true, false),
            (false, None),
            "the switch state was reset, the timer already queued still stands for it"
        );
        retry.fired();
        assert!(settle(&mut switch, &mut retry, true, false).1.is_some());
    }

    #[test]
    fn no_retry_is_queued_once_shutdown_starts() {
        let mut switch = SwitchCheck::default();
        let mut retry = SwitchRetry::default();
        switch.handle(SwitchEvent::Switched(UpdateChannel::Nightly));
        assert_eq!(settle(&mut switch, &mut retry, true, true), (false, None));
    }

    #[test]
    fn the_switch_retries_stop_at_their_limit() {
        let mut switch = SwitchCheck::default();
        let mut retry = SwitchRetry::default();
        switch.handle(SwitchEvent::Switched(UpdateChannel::Stable));
        let mut scheduled = 0;
        for _ in 0..SWITCH_RETRY_LIMIT + 50 {
            if settle(&mut switch, &mut retry, true, false).1.is_some() {
                scheduled += 1;
            }
            retry.fired();
        }
        assert_eq!(scheduled, SWITCH_RETRY_LIMIT);
        assert!(retry.gave_up());
        assert!(
            switch.waiting(),
            "it still starts on the next update action"
        );
        assert_eq!(switch.step(false), SwitchStep::Start);
    }

    #[test]
    fn a_finished_check_with_no_switch_waiting_resumes_nothing() {
        let mut switch = SwitchCheck::default();
        switch.handle(SwitchEvent::Finished { failed: false });
        assert!(!switch.take_resume());
        switch.handle(SwitchEvent::Switched(UpdateChannel::Stable));
        switch.handle(SwitchEvent::Started);
        switch.handle(SwitchEvent::Finished { failed: true });
        assert!(!switch.take_resume());
        assert_eq!(switch.report().map(|r| r.phase), Some(SwitchPhase::Failed));
    }

    #[test]
    fn switch_check_follows_the_old_state_machine() {
        let mut check = SwitchCheck::default();
        assert_eq!(check.report(), None);
        check.handle(SwitchEvent::Started);
        assert_eq!(check.report(), None);
        check.handle(SwitchEvent::Switched(UpdateChannel::Nightly));
        assert_eq!(check.report().map(|r| r.phase), Some(SwitchPhase::Waiting));
        assert!(check.pending());
        check.handle(SwitchEvent::Found("1".into()));
        assert_eq!(check.report().map(|r| r.phase), Some(SwitchPhase::Waiting));
        check.handle(SwitchEvent::Started);
        check.handle(SwitchEvent::ManualCheck);
        assert!(check.user_asked());
        assert_eq!(check.report().map(|r| r.phase), Some(SwitchPhase::Checking));
        check.handle(SwitchEvent::Found("0.3 Nightly 2".into()));
        let report = check.report().expect("report");
        assert_eq!(report.phase, SwitchPhase::Found);
        assert_eq!(report.channel, UpdateChannel::Nightly);
        assert_eq!(report.version.as_deref(), Some("0.3 Nightly 2"));
        check.handle(SwitchEvent::Finished { failed: true });
        assert_eq!(check.report().map(|r| r.phase), Some(SwitchPhase::Found));
        check.handle(SwitchEvent::ManualCheck);
        assert_eq!(check.report(), None);
    }

    #[test]
    fn switch_check_reports_newer_than_latest_and_failures() {
        let mut check = SwitchCheck::default();
        check.handle(SwitchEvent::Switched(UpdateChannel::Stable));
        check.handle(SwitchEvent::Started);
        check.handle(SwitchEvent::NotFound {
            newer_than_latest: true,
        });
        assert_eq!(
            check.report().map(|r| r.phase),
            Some(SwitchPhase::NewerThanLatest)
        );
        let mut failing = SwitchCheck::default();
        failing.handle(SwitchEvent::Switched(UpdateChannel::Stable));
        failing.handle(SwitchEvent::Started);
        failing.handle(SwitchEvent::Finished { failed: true });
        assert_eq!(failing.report().map(|r| r.phase), Some(SwitchPhase::Failed));
        let mut quiet = SwitchCheck::default();
        quiet.handle(SwitchEvent::Switched(UpdateChannel::Stable));
        quiet.handle(SwitchEvent::Started);
        quiet.handle(SwitchEvent::Finished { failed: false });
        assert_eq!(quiet.report(), None);
    }

    #[test]
    fn display_versions_read_like_the_old_about_box() {
        assert_eq!(display_version("0.2.49-nightly.1"), "0.2.49 Nightly 1");
        assert_eq!(display_version("0.2.49"), "0.2.49");
        assert_eq!(display_version("0.2.49-nightly."), "0.2.49-nightly.");
        assert_eq!(display_version("0.2.49-nightly.x"), "0.2.49-nightly.x");
    }

    #[test]
    fn feeds_need_a_web_url_and_a_key() {
        assert!(feed_configured("https://ardia.dev/appcast.xml", "key"));
        assert!(feed_configured(" http://x/appcast.xml ", "key"));
        assert!(!feed_configured("https://ardia.dev/appcast.xml", " "));
        assert!(!feed_configured("file:///appcast.xml", "key"));
        assert!(!feed_configured("", "key"));
        assert_eq!(allowed_channels(UpdateChannel::Nightly), &["nightly"]);
        assert!(allowed_channels(UpdateChannel::Stable).is_empty());
        assert_eq!(channel_named("nightly"), Some(UpdateChannel::Nightly));
        assert_eq!(channel_name(UpdateChannel::Stable), "stable");
    }
}
