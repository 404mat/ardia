use std::io::PipeReader;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_state::windows::{Toast, ToastKind};
use ardia_state::{Action, BrowserState, WindowId};
use ardia_ui::popovers::toast::{GPU_LATER_ACTION, GPU_RELAUNCH_ACTION, next_toast_id};

use crate::cli::LaunchConfig;
use crate::coordinator::AppCoordinator;

pub const TITLE: &str = "Graphics acceleration is off";
pub const CRASHED_BODY: &str = "The graphics process kept crashing, so pages and video now draw on the CPU and use more power.";
pub const OFF_BODY: &str = "Pages and video now draw on the CPU and use more power.";
pub const RELAUNCH_ASK: &str = "Relaunch Ardia to turn it back on.";
pub const REOPEN_ASK: &str = "Quit and reopen Ardia to turn it back on.";
pub const ICON: &str = "exclamationmark.triangle";
pub const CHECK_EVERY: Duration = Duration::from_secs(60);
pub const REOPEN_NOTICE_MS: i64 = 15_000;
pub const OPEN: &str = "/usr/bin/open";

const WAIT_FOR_EXIT_THEN_RUN: &str = "/bin/cat >/dev/null; exec \"$@\"";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuHelper {
    Hardware,
    SoftwareGl,
    SoftwareOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuReading {
    pub helper: GpuHelper,
    pub recent_crashes: u32,
}

impl GpuReading {
    pub fn fell_back(self) -> bool {
        self.helper != GpuHelper::Hardware
    }
}

fn switch_of(arg: &str) -> Option<(&str, Option<&str>)> {
    let body = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-'))?;
    Some(match body.split_once('=') {
        Some((name, value)) => (name, Some(value)),
        None => (body, None),
    })
}

fn switches(args: &[String]) -> impl Iterator<Item = (&str, Option<&str>)> {
    args.iter()
        .take_while(|arg| arg.as_str() != "--")
        .filter_map(|arg| switch_of(arg))
}

fn software_angle(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.starts_with("swiftshader"))
}

pub fn reading_of(argv: &[String]) -> Option<GpuReading> {
    let mut gpu = false;
    let mut recent_crashes = None;
    let mut software_only = false;
    let mut software_gl = false;
    for (name, value) in switches(argv.get(1..)?) {
        match name {
            "type" => gpu = value == Some("gpu-process"),
            "use-gl" => software_only = value == Some("disabled"),
            "use-angle" => software_gl = software_angle(value),
            "gpu-recent-crash-count" => {
                recent_crashes = value.and_then(|count| count.parse::<u32>().ok());
            }
            _ => {}
        }
    }
    let recent_crashes = recent_crashes.filter(|_| gpu)?;
    let helper = if software_only {
        GpuHelper::SoftwareOnly
    } else if software_gl {
        GpuHelper::SoftwareGl
    } else {
        GpuHelper::Hardware
    };
    Some(GpuReading {
        helper,
        recent_crashes,
    })
}

pub fn fallback_of(gpu_helpers: &[Vec<String>]) -> Option<GpuReading> {
    gpu_helpers
        .iter()
        .find_map(|argv| reading_of(argv))
        .filter(|reading| reading.fell_back())
}

pub fn chosen_at_launch(engine_args: &[String]) -> bool {
    switches(engine_args).any(|(name, value)| match name {
        "disable-gpu" | "disable-gpu-compositing" => true,
        "use-gl" => {
            value.is_some_and(|value| value == "disabled" || value.starts_with("swiftshader"))
        }
        "use-angle" => software_angle(value),
        _ => false,
    })
}

pub fn bundle_of(executable: &Path) -> Option<PathBuf> {
    executable
        .ancestors()
        .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
        .map(Path::to_path_buf)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelaunchTarget {
    pub bundle: PathBuf,
    pub data_dir: Option<PathBuf>,
    pub background: bool,
}

impl RelaunchTarget {
    pub fn of(config: &LaunchConfig, executable: &Path) -> Option<Self> {
        Some(Self {
            bundle: bundle_of(executable)?,
            data_dir: config.scratch.then(|| config.data_dir.clone()),
            background: config.background,
        })
    }

    pub fn open_args(&self) -> Vec<String> {
        let mut args = vec!["-n".to_owned()];
        if self.background {
            args.push("-g".to_owned());
            args.push("--env".to_owned());
            args.push(format!("{}=1", crate::cli::BACKGROUND_ENV));
        }
        if let Some(dir) = &self.data_dir {
            args.push("--env".to_owned());
            args.push(format!("{}={}", crate::cli::DATA_DIR_ENV, dir.display()));
        }
        args.push(self.bundle.display().to_string());
        args
    }
}

pub fn waiter(lifeline: PipeReader, program: &str, args: &[String]) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(WAIT_FOR_EXIT_THEN_RUN)
        .arg("ardia-relaunch")
        .arg(program)
        .args(args)
        .stdin(Stdio::from(lifeline))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
}

pub fn notice_message(recent_crashes: u32, can_relaunch: bool) -> String {
    let why = if recent_crashes > 0 {
        CRASHED_BODY
    } else {
        OFF_BODY
    };
    let ask = if can_relaunch {
        RELAUNCH_ASK
    } else {
        REOPEN_ASK
    };
    format!("{TITLE}\n{why} {ask}")
}

pub fn notice(now: i64, can_relaunch: bool, recent_crashes: u32) -> Toast {
    let (action, expires_at) = if can_relaunch {
        (Some(GPU_RELAUNCH_ACTION.to_owned()), None)
    } else {
        (None, Some(now + REOPEN_NOTICE_MS))
    };
    Toast {
        id: next_toast_id(),
        kind: ToastKind::Error,
        message: notice_message(recent_crashes, can_relaunch),
        action,
        icon: Some(ICON.to_owned()),
        created_at: now,
        expires_at,
    }
}

pub fn notice_window(state: &BrowserState) -> Option<WindowId> {
    state
        .focus_order
        .iter()
        .chain(state.window_order.iter())
        .find(|id| {
            state
                .window(id.as_str())
                .is_some_and(|window| window.kind.has_tabs())
        })
        .cloned()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Notice {
    #[default]
    Unseen,
    Shown {
        window: WindowId,
        reading: GpuReading,
    },
    Answered,
}

impl Notice {
    pub fn shows_again(&self, window_open: impl Fn(&WindowId) -> bool) -> Option<GpuReading> {
        match self {
            Self::Shown { window, reading } if !window_open(window) => Some(*reading),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct GpuAccess {
    pub notice: Notice,
    pub target: Option<RelaunchTarget>,
}

pub fn relaunch(target: &RelaunchTarget) {
    let started = std::io::pipe().and_then(|(lifeline, keep)| {
        crate::spawn::spawn(&mut waiter(lifeline, OPEN, &target.open_args()))?;
        std::mem::forget(keep);
        Ok(())
    });
    match started {
        Ok(()) => ardia_telemetry::counts::count("gpu_fallback_relaunch_waiters_started"),
        Err(problem) => {
            ardia_telemetry::counts::count("gpu_fallback_relaunch_waiter_failures");
            log::warn!("couldn't start the relaunch after the graphics fallback: {problem}");
        }
    }
}

pub fn relaunch_if_chosen(app: &AppCoordinator) {
    if !app.quit_relaunches() {
        return;
    }
    let target = app.bridge.lock().gpu_access.target.clone();
    match target {
        Some(target) => relaunch(&target),
        None => log::warn!("no app bundle to relaunch after the graphics fallback"),
    }
}

fn set_notice(app: &AppCoordinator, notice: Notice) {
    app.bridge.lock().gpu_access.notice = notice;
}

pub fn toast_command(app: &AppCoordinator, command: &str) -> bool {
    if command == GPU_LATER_ACTION {
        set_notice(app, Notice::Answered);
        ardia_telemetry::counts::count("gpu_fallback_notices_postponed");
        return true;
    }
    if command != GPU_RELAUNCH_ACTION {
        return false;
    }
    set_notice(app, Notice::Answered);
    ardia_telemetry::counts::count("gpu_fallback_relaunches_chosen");
    app.request_quit_to_relaunch();
    true
}

fn show(app: &AppCoordinator, reading: GpuReading) -> Option<WindowId> {
    let window = notice_window(&app.store().snapshot())?;
    let can_relaunch = app.bridge.lock().gpu_access.target.is_some();
    let toast = notice(
        ardia_state::store::now_ms(),
        can_relaunch,
        reading.recent_crashes,
    );
    app.dispatch_quietly(Action::PushToast {
        window: window.clone(),
        toast,
    })?;
    Some(window)
}

fn check(app: &AppCoordinator) -> bool {
    let notice = app.bridge.lock().gpu_access.notice.clone();
    let state = app.store().snapshot();
    let (reading, first) = match &notice {
        Notice::Answered => return false,
        Notice::Unseen => match fallback_of(&crate::child_cpu::gpu_commands()) {
            Some(reading) => (reading, true),
            None => return true,
        },
        Notice::Shown { .. } => {
            match notice.shows_again(|window| state.window(window.as_str()).is_some()) {
                Some(reading) => (reading, false),
                None => return true,
            }
        }
    };
    let Some(window) = show(app, reading) else {
        return true;
    };
    {
        let mut bridge = app.bridge.lock();
        if bridge.gpu_access.notice == notice {
            bridge.gpu_access.notice = Notice::Shown { window, reading };
        }
    }
    if first {
        ardia_telemetry::counts::count("gpu_fallback_notices");
        ardia_telemetry::counts::add(
            "gpu_fallback_recent_crashes",
            u64::from(reading.recent_crashes),
        );
        log::warn!(
            "the GPU process fell back to {:?} after {} recent crash(es)",
            reading.helper,
            reading.recent_crashes
        );
    } else {
        ardia_telemetry::counts::count("gpu_fallback_notices_shown_again");
    }
    true
}

pub fn start(app: &Arc<AppCoordinator>, config: &LaunchConfig) {
    if chosen_at_launch(&config.launch_options().to_args()) {
        return;
    }
    let target = std::env::current_exe()
        .ok()
        .and_then(|executable| RelaunchTarget::of(config, &executable));
    app.bridge.lock().gpu_access.target = target;
    let me: Weak<AppCoordinator> = Arc::downgrade(app);
    let watching = std::thread::Builder::new()
        .name("ardia-gpu-access".into())
        .spawn(move || {
            loop {
                std::thread::sleep(CHECK_EVERY);
                let Some(app) = me.upgrade() else {
                    return;
                };
                if app.is_shutting_down() {
                    continue;
                }
                let consent = crate::counted::current_period();
                if !ardia_telemetry::counts::counting_under(consent, || check(&app)) {
                    return;
                }
            }
        });
    if let Err(problem) = watching {
        log::warn!("couldn't watch the GPU process: {problem}");
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    const HELPER: &str =
        "/A.app/Contents/Frameworks/Ardia Helper (GPU).app/Contents/MacOS/Ardia Helper (GPU)";

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    fn hardware() -> Vec<String> {
        argv(&[
            HELPER,
            "--type=gpu-process",
            "--gpu-recent-crash-count=0",
            "--gpu-preferences=AAAA",
        ])
    }

    fn software_only(crashes: &str) -> Vec<String> {
        argv(&[HELPER, "--type=gpu-process", crashes, "--use-gl=disabled"])
    }

    fn launch(args: &[&str], env: &[(&str, &str)]) -> LaunchConfig {
        let args: Vec<OsString> = std::iter::once("ardia")
            .chain(args.iter().copied())
            .map(OsString::from)
            .collect();
        let env: Vec<(String, String)> = std::iter::once(("HOME", "/Users/me"))
            .chain(env.iter().copied())
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        let read = |name: &str| {
            env.iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        match crate::cli::parse(args, &read) {
            crate::cli::CliOutcome::Run(config) => *config,
            other => panic!("expected a launch, got {other:?}"),
        }
    }

    const EXECUTABLE: &str = "/Applications/Ardia.app/Contents/MacOS/Ardia";

    #[test]
    fn the_software_only_gpu_helper_reads_as_a_fallback() {
        let reading = reading_of(&software_only("--gpu-recent-crash-count=1"));
        assert_eq!(
            reading,
            Some(GpuReading {
                helper: GpuHelper::SoftwareOnly,
                recent_crashes: 1
            })
        );
        assert!(reading.is_some_and(GpuReading::fell_back));
    }

    #[test]
    fn a_hardware_gpu_helper_is_not_a_fallback() {
        let reading = reading_of(&hardware()).expect("a GPU helper");
        assert_eq!(reading.helper, GpuHelper::Hardware);
        assert!(!reading.fell_back());
        assert_eq!(fallback_of(&[hardware()]), None);
    }

    #[test]
    fn swiftshader_counts_as_a_fallback() {
        let reading = reading_of(&argv(&[
            HELPER,
            "--type=gpu-process",
            "--gpu-recent-crash-count=3",
            "--use-gl=angle",
            "--use-angle=swiftshader-webgl",
        ]))
        .expect("a GPU helper");
        assert_eq!(reading.helper, GpuHelper::SoftwareGl);
        assert!(reading.fell_back());
    }

    #[test]
    fn only_a_whole_rendering_gpu_helper_is_read() {
        assert_eq!(
            reading_of(&argv(&[HELPER, "--type=renderer", "--use-gl=disabled"])),
            None
        );
        assert_eq!(
            reading_of(&argv(&[HELPER, "--type=gpu-process", "--use-gl=disabled"])),
            None
        );
        assert_eq!(
            reading_of(&argv(&[
                "--type=gpu-process --gpu-recent-crash-count=1 --use-gl=disabled"
            ])),
            None,
            "a path that reads like switches is still only the path"
        );
        assert_eq!(
            reading_of(&software_only("--gpu-recent-crash-count=lots")),
            None
        );
        assert_eq!(reading_of(&[]), None);
    }

    #[test]
    fn the_first_whole_gpu_helper_decides() {
        let half_read = argv(&[HELPER, "--type=gpu-process", "--use-gl=disabled"]);
        assert_eq!(
            fallback_of(&[
                half_read.clone(),
                software_only("--gpu-recent-crash-count=2")
            ]),
            Some(GpuReading {
                helper: GpuHelper::SoftwareOnly,
                recent_crashes: 2
            })
        );
        assert_eq!(fallback_of(&[half_read]), None);
        assert_eq!(fallback_of(&[]), None);
    }

    #[test]
    fn a_gpu_the_user_turned_off_is_never_reported() {
        for chosen in [
            "--disable-gpu",
            "--disable-gpu=1",
            "--disable-gpu=",
            "-disable-gpu",
            "--disable-gpu-compositing",
            "--disable-gpu-compositing=true",
            "--use-gl=disabled",
            "--use-gl=swiftshader",
            "--use-angle=swiftshader",
            "--use-angle=swiftshader-webgl",
        ] {
            assert!(
                chosen_at_launch(&argv(&["--user-data-dir=/x", chosen])),
                "{chosen}"
            );
        }
        for kept in [
            "--enable-smooth-scrolling",
            "--use-gl=angle",
            "--use-angle=metal",
            "--disable-gpu-sandbox",
            "--disable-gpu-shader-disk-cache",
        ] {
            assert!(
                !chosen_at_launch(&argv(&["--user-data-dir=/x", kept])),
                "{kept}"
            );
        }
        assert!(!chosen_at_launch(&argv(&["--", "--disable-gpu"])));
    }

    #[test]
    fn the_bundle_is_the_nearest_app_folder() {
        assert_eq!(
            bundle_of(Path::new(EXECUTABLE)),
            Some(PathBuf::from("/Applications/Ardia.app"))
        );
        assert_eq!(bundle_of(Path::new("/tmp/target/debug/ardia")), None);
    }

    #[test]
    fn an_installed_launch_relaunches_the_installed_profile() {
        let target =
            RelaunchTarget::of(&launch(&[], &[]), Path::new(EXECUTABLE)).expect("a bundle");
        assert_eq!(target.open_args(), argv(&["-n", "/Applications/Ardia.app"]));
        assert_eq!(
            RelaunchTarget::of(&launch(&[], &[]), Path::new("/tmp/target/debug/ardia")),
            None
        );
    }

    #[test]
    fn a_data_dir_and_background_from_the_command_line_survive_the_relaunch() {
        let target = RelaunchTarget::of(
            &launch(&["--data-dir", "/Users/me/scratch", "--background"], &[]),
            Path::new(EXECUTABLE),
        )
        .expect("a bundle");
        assert_eq!(
            target.open_args(),
            argv(&[
                "-n",
                "-g",
                "--env",
                "ARDIA_BACKGROUND=1",
                "--env",
                "ARDIA_DATA_DIR=/Users/me/scratch",
                "/Applications/Ardia.app",
            ])
        );
    }

    #[test]
    fn a_data_dir_and_background_from_the_environment_survive_the_relaunch() {
        let target = RelaunchTarget::of(
            &launch(
                &[],
                &[
                    ("ARDIA_DATA_DIR", "/Users/me/scratch"),
                    ("ARDIA_BACKGROUND", "1"),
                ],
            ),
            Path::new(EXECUTABLE),
        )
        .expect("a bundle");
        assert_eq!(target.data_dir, Some(PathBuf::from("/Users/me/scratch")));
        assert!(target.background);
    }

    #[test]
    fn the_command_line_data_dir_wins_over_the_environment() {
        let target = RelaunchTarget::of(
            &launch(
                &["--data-dir", "/Users/me/chosen"],
                &[("ARDIA_DATA_DIR", "/Users/me/older")],
            ),
            Path::new(EXECUTABLE),
        )
        .expect("a bundle");
        assert_eq!(target.data_dir, Some(PathBuf::from("/Users/me/chosen")));
        assert!(!target.background);
    }

    #[test]
    fn the_waiter_runs_open_on_the_target() {
        let (lifeline, _keep) = std::io::pipe().expect("pipe");
        let open = argv(&["-n", "/Applications/Ardia.app"]);
        let command = waiter(lifeline, OPEN, &open);
        assert_eq!(command.get_program(), "/bin/sh");
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            argv(&[
                "-c",
                WAIT_FOR_EXIT_THEN_RUN,
                "ardia-relaunch",
                OPEN,
                "-n",
                "/Applications/Ardia.app"
            ])
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_waiter_runs_only_once_every_copy_of_the_lifeline_is_gone() {
        let dir = tempfile::tempdir().expect("scratch dir");
        let marker = dir.path().join("opened");
        let (lifeline, keep) = std::io::pipe().expect("pipe");
        let mut waiting = waiter(lifeline, "/usr/bin/touch", &[marker.display().to_string()])
            .spawn()
            .expect("waiter");
        assert_eq!(waiting.try_wait().expect("still there"), None);
        assert!(!marker.exists(), "ran while the lifeline was held");
        drop(keep);
        assert!(waiting.wait().expect("waiter ends").success());
        assert!(marker.exists(), "never ran after the lifeline closed");
    }

    #[test]
    fn the_notice_offers_a_relaunch_and_stays_until_answered() {
        let toast = notice(5, true, 3);
        assert_eq!(toast.kind, ToastKind::Error);
        assert_eq!(
            toast.message,
            format!("{TITLE}\n{CRASHED_BODY} {RELAUNCH_ASK}")
        );
        assert_eq!(toast.action.as_deref(), Some(GPU_RELAUNCH_ACTION));
        assert_eq!(toast.expires_at, None);
        assert_eq!(
            ardia_ui::popovers::toast::toast_buttons(GPU_RELAUNCH_ACTION),
            vec![
                ("Relaunch", GPU_RELAUNCH_ACTION.to_owned()),
                ("Not Now", GPU_LATER_ACTION.to_owned()),
            ]
        );
        assert_eq!(ardia_ui::popovers::toast::title_lines(&toast), Some(1));
    }

    #[test]
    fn without_recent_crashes_the_notice_claims_none() {
        let toast = notice(5, true, 0);
        assert_eq!(toast.message, format!("{TITLE}\n{OFF_BODY} {RELAUNCH_ASK}"));
        assert!(!toast.message.contains("crash"));
    }

    #[test]
    fn without_a_bundle_the_notice_says_to_reopen_and_times_out() {
        let toast = notice(5, false, 1);
        assert_eq!(
            toast.message,
            format!("{TITLE}\n{CRASHED_BODY} {REOPEN_ASK}")
        );
        assert_eq!(toast.action, None);
        assert_eq!(toast.expires_at, Some(5 + REOPEN_NOTICE_MS));
    }

    #[test]
    fn an_unanswered_notice_comes_back_only_when_its_window_closed() {
        let reading = GpuReading {
            helper: GpuHelper::SoftwareOnly,
            recent_crashes: 1,
        };
        let shown = Notice::Shown {
            window: WindowId::new("w-1"),
            reading,
        };
        assert_eq!(shown.shows_again(|_| true), None);
        assert_eq!(shown.shows_again(|_| false), Some(reading));
        assert_eq!(Notice::Unseen.shows_again(|_| false), None);
        assert_eq!(Notice::Answered.shows_again(|_| false), None);
    }
}
