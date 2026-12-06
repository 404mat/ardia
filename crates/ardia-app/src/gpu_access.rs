use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_state::windows::{Toast, ToastKind};
use ardia_state::{Action, BrowserState, WindowId};
use ardia_ui::popovers::toast::{GPU_LATER_ACTION, GPU_RELAUNCH_ACTION, next_toast_id};

use crate::coordinator::AppCoordinator;

pub const TITLE: &str = "Graphics acceleration is off";
pub const RELAUNCH_BODY: &str = "The graphics process kept crashing, so pages and video now draw on the CPU and use more power. Relaunch Ardia to turn it back on.";
pub const REOPEN_BODY: &str = "The graphics process kept crashing, so pages and video now draw on the CPU and use more power. Quit and reopen Ardia to turn it back on.";
pub const ICON: &str = "exclamationmark.triangle";
pub const CHECK_EVERY: Duration = Duration::from_secs(60);
pub const REOPEN_NOTICE_MS: i64 = 15_000;
pub const RELAUNCH_ARMED_MS: i64 = 120_000;
pub const RELAUNCH_WAIT_TICKS: u32 = 600;

const CHOSEN_SWITCHES: [&str; 4] = [
    "--disable-gpu",
    "--disable-gpu-compositing",
    "--use-gl=disabled",
    "--use-angle=swiftshader",
];
const FORWARDED_ENV: [&str; 2] = ["ARDIA_BACKGROUND", "ARDIA_DATA_DIR"];
const WAIT_THEN_OPEN: &str = "pid=$1; limit=$2; shift 2; ticks=0; while /bin/kill -0 \"$pid\" 2>/dev/null; do ticks=$((ticks + 1)); [ \"$ticks\" -gt \"$limit\" ] && exit 0; /bin/sleep 0.2; done; exec /usr/bin/open \"$@\"";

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

pub fn reading_of(command: &str) -> Option<GpuReading> {
    let mut gpu = false;
    let mut recent_crashes = None;
    let mut software_only = false;
    let mut software_gl = false;
    for arg in command.split_whitespace() {
        match arg {
            "--type=gpu-process" => gpu = true,
            "--use-gl=disabled" => software_only = true,
            "--use-angle=swiftshader" | "--use-angle=swiftshader-webgl" => software_gl = true,
            _ => {
                if let Some(count) = arg.strip_prefix("--gpu-recent-crash-count=") {
                    recent_crashes = count.parse::<u32>().ok();
                }
            }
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

pub fn chosen_at_launch(engine_args: &[String]) -> bool {
    engine_args
        .iter()
        .any(|arg| CHOSEN_SWITCHES.contains(&arg.as_str()))
}

pub fn bundle_of(executable: &Path) -> Option<PathBuf> {
    executable
        .ancestors()
        .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
        .map(Path::to_path_buf)
}

pub fn open_args(bundle: &Path, env: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut args = vec!["-n".to_owned()];
    let background = env("ARDIA_BACKGROUND").is_some_and(|value| !value.is_empty());
    if background {
        args.push("-g".to_owned());
    }
    for name in FORWARDED_ENV {
        if let Some(value) = env(name).filter(|value| !value.is_empty()) {
            args.push("--env".to_owned());
            args.push(format!("{name}={value}"));
        }
    }
    args.push(bundle.display().to_string());
    args
}

pub fn relauncher(pid: u32, open: &[String]) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(WAIT_THEN_OPEN)
        .arg("ardia-relaunch")
        .arg(pid.to_string())
        .arg(RELAUNCH_WAIT_TICKS.to_string())
        .args(open);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
}

pub fn notice(now: i64, can_relaunch: bool) -> Toast {
    let (body, action, expires_at) = if can_relaunch {
        (RELAUNCH_BODY, Some(GPU_RELAUNCH_ACTION.to_owned()), None)
    } else {
        (REOPEN_BODY, None, Some(now + REOPEN_NOTICE_MS))
    };
    Toast {
        id: next_toast_id(),
        kind: ToastKind::Error,
        message: format!("{TITLE}\n{body}"),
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

pub struct RelaunchArm(AtomicI64);

impl RelaunchArm {
    pub const fn new() -> Self {
        Self(AtomicI64::new(0))
    }

    pub fn arm(&self, now: i64) {
        self.0.store(now, Ordering::Release);
    }

    pub fn disarm(&self) {
        self.0.store(0, Ordering::Release);
    }

    pub fn take(&self, now: i64) -> bool {
        let armed = self.0.swap(0, Ordering::AcqRel);
        armed > 0 && now.saturating_sub(armed) <= RELAUNCH_ARMED_MS
    }
}

impl Default for RelaunchArm {
    fn default() -> Self {
        Self::new()
    }
}

static RELAUNCH: RelaunchArm = RelaunchArm::new();

pub fn disarm_relaunch() {
    RELAUNCH.disarm();
}

fn current_bundle() -> Option<PathBuf> {
    std::env::current_exe().ok().as_deref().and_then(bundle_of)
}

pub fn relaunch_if_chosen() {
    if !RELAUNCH.take(ardia_state::store::now_ms()) {
        return;
    }
    let Some(bundle) = current_bundle() else {
        log::warn!("no app bundle to relaunch after the graphics fallback");
        return;
    };
    let open = open_args(&bundle, |name| std::env::var(name).ok());
    match crate::spawn::spawn(&mut relauncher(std::process::id(), &open)) {
        Ok(_) => ardia_telemetry::counts::count("gpu_fallback_relaunches_started"),
        Err(problem) => {
            ardia_telemetry::counts::count("gpu_fallback_relaunch_failures");
            log::warn!("couldn't start the relaunch after the graphics fallback: {problem}");
        }
    }
}

pub fn toast_command(app: &AppCoordinator, command: &str) -> bool {
    if command == GPU_LATER_ACTION {
        ardia_telemetry::counts::count("gpu_fallback_notices_postponed");
        return true;
    }
    if command != GPU_RELAUNCH_ACTION {
        return false;
    }
    ardia_telemetry::counts::count("gpu_fallback_relaunches_chosen");
    RELAUNCH.arm(ardia_state::store::now_ms());
    app.request_quit_from_user();
    true
}

static WARNED: AtomicBool = AtomicBool::new(false);

fn warn(app: &AppCoordinator, reading: GpuReading) -> bool {
    let Some(window) = notice_window(&app.store().snapshot()) else {
        return false;
    };
    let toast = notice(ardia_state::store::now_ms(), current_bundle().is_some());
    if app
        .dispatch_quietly(Action::PushToast { window, toast })
        .is_none()
    {
        return false;
    }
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
    true
}

fn check(app: &AppCoordinator) {
    if WARNED.load(Ordering::Acquire) {
        return;
    }
    let Some(reading) = crate::child_cpu::gpu_command()
        .as_deref()
        .and_then(reading_of)
    else {
        return;
    };
    if reading.fell_back() && warn(app, reading) {
        WARNED.store(true, Ordering::Release);
    }
}

pub fn start(app: &Arc<AppCoordinator>, engine_args: &[String]) {
    if chosen_at_launch(engine_args) {
        return;
    }
    let me: Weak<AppCoordinator> = Arc::downgrade(app);
    let watching =
        crate::counted::thread_under("ardia-gpu-access", crate::counted::token(), move || {
            loop {
                std::thread::sleep(CHECK_EVERY);
                let Some(app) = me.upgrade() else {
                    return;
                };
                if app.is_shutting_down() {
                    continue;
                }
                check(&app);
                if WARNED.load(Ordering::Acquire) {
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
    use super::*;

    const HARDWARE: &str = "/A.app/Contents/Frameworks/Ardia Helper (GPU).app/Contents/MacOS/Ardia Helper (GPU) --type=gpu-process --gpu-recent-crash-count=0 --gpu-preferences=AAAA";
    const SOFTWARE_ONLY: &str = "/A.app/Contents/Frameworks/Chromium Helper (Aperitif).app/Contents/MacOS/Chromium Helper (Aperitif) --type=gpu-process --gpu-recent-crash-count=1 --use-gl=disabled";

    #[test]
    fn the_software_only_gpu_helper_reads_as_a_fallback() {
        assert_eq!(
            reading_of(SOFTWARE_ONLY),
            Some(GpuReading {
                helper: GpuHelper::SoftwareOnly,
                recent_crashes: 1
            })
        );
        assert!(reading_of(SOFTWARE_ONLY).is_some_and(GpuReading::fell_back));
    }

    #[test]
    fn a_hardware_gpu_helper_is_not_a_fallback() {
        let reading = reading_of(HARDWARE).expect("a GPU helper");
        assert_eq!(reading.helper, GpuHelper::Hardware);
        assert!(!reading.fell_back());
    }

    #[test]
    fn swiftshader_counts_as_a_fallback() {
        let reading = reading_of(
            "Helper --type=gpu-process --gpu-recent-crash-count=3 --use-gl=angle --use-angle=swiftshader-webgl",
        )
        .expect("a GPU helper");
        assert_eq!(reading.helper, GpuHelper::SoftwareGl);
        assert!(reading.fell_back());
    }

    #[test]
    fn only_the_rendering_gpu_helper_is_read() {
        assert_eq!(reading_of("Helper --type=renderer --use-gl=disabled"), None);
        assert_eq!(
            reading_of("Helper --type=gpu-process --use-gl=disabled --disable-gpu-sandbox"),
            None
        );
    }

    #[test]
    fn a_gpu_the_user_turned_off_is_never_reported() {
        let args = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(chosen_at_launch(&args(&[
            "--user-data-dir=/x",
            "--disable-gpu"
        ])));
        assert!(chosen_at_launch(&args(&["--disable-gpu-compositing"])));
        assert!(!chosen_at_launch(&args(&[
            "--user-data-dir=/x",
            "--enable-smooth-scrolling"
        ])));
    }

    #[test]
    fn the_bundle_is_the_nearest_app_folder() {
        assert_eq!(
            bundle_of(Path::new("/Applications/Ardia.app/Contents/MacOS/Ardia")),
            Some(PathBuf::from("/Applications/Ardia.app"))
        );
        assert_eq!(bundle_of(Path::new("/tmp/target/debug/ardia")), None);
    }

    #[test]
    fn a_relaunch_reopens_the_same_bundle_and_keeps_a_hidden_instance_hidden() {
        let bundle = Path::new("/Applications/Ardia.app");
        assert_eq!(
            open_args(bundle, |_| None),
            vec!["-n".to_owned(), "/Applications/Ardia.app".to_owned()]
        );
        let hidden = open_args(bundle, |name| match name {
            "ARDIA_BACKGROUND" => Some("1".to_owned()),
            "ARDIA_DATA_DIR" => Some("/Users/me/scratch".to_owned()),
            _ => None,
        });
        assert_eq!(
            hidden,
            vec![
                "-n",
                "-g",
                "--env",
                "ARDIA_BACKGROUND=1",
                "--env",
                "ARDIA_DATA_DIR=/Users/me/scratch",
                "/Applications/Ardia.app",
            ]
        );
    }

    #[test]
    fn the_relauncher_waits_for_this_process_then_opens() {
        let open = vec!["-n".to_owned(), "/Applications/Ardia.app".to_owned()];
        let command = relauncher(42, &open);
        assert_eq!(command.get_program(), "/bin/sh");
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args[0], "-c");
        assert!(args[1].contains("/bin/kill -0"));
        assert!(args[1].ends_with("exec /usr/bin/open \"$@\""));
        assert_eq!(
            &args[2..],
            [
                "ardia-relaunch",
                "42",
                "600",
                "-n",
                "/Applications/Ardia.app"
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_relauncher_opens_only_after_the_process_is_gone() {
        let dir = std::env::temp_dir().join(format!("ardia-gpu-relaunch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let marker = dir.join("opened");
        let script = WAIT_THEN_OPEN.replace("exec /usr/bin/open \"$@\"", "/usr/bin/touch \"$1\"");
        let mut running = Command::new("/bin/cat")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("cat");
        let mut waiter = Command::new("/bin/sh")
            .arg("-c")
            .arg(&script)
            .arg("ardia-relaunch")
            .arg(running.id().to_string())
            .arg(RELAUNCH_WAIT_TICKS.to_string())
            .arg(&marker)
            .spawn()
            .expect("waiter");
        assert!(!marker.exists(), "opened while the process still ran");
        drop(running.stdin.take());
        running.wait().expect("cat ends");
        waiter.wait().expect("waiter ends");
        assert!(marker.exists(), "never opened after the process ended");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_relaunch_is_kept_only_for_the_quit_it_asked_for() {
        let arm = RelaunchArm::new();
        assert!(!arm.take(1_000));
        arm.arm(1_000);
        assert!(arm.take(1_000 + RELAUNCH_ARMED_MS));
        assert!(!arm.take(1_000 + RELAUNCH_ARMED_MS), "taken once");
        arm.arm(1_000);
        assert!(
            !arm.take(1_001 + RELAUNCH_ARMED_MS),
            "a later quit doesn't relaunch"
        );
        arm.arm(1_000);
        arm.disarm();
        assert!(!arm.take(1_000));
    }

    #[test]
    fn the_notice_offers_a_relaunch_and_stays_until_answered() {
        let toast = notice(5, true);
        assert_eq!(toast.kind, ToastKind::Error);
        assert_eq!(toast.message, format!("{TITLE}\n{RELAUNCH_BODY}"));
        assert_eq!(toast.action.as_deref(), Some(GPU_RELAUNCH_ACTION));
        assert_eq!(toast.expires_at, None);
        let buttons = ardia_ui::popovers::toast::toast_buttons(GPU_RELAUNCH_ACTION);
        assert_eq!(
            buttons,
            vec![
                ("Relaunch", GPU_RELAUNCH_ACTION.to_owned()),
                ("Not Now", GPU_LATER_ACTION.to_owned()),
            ]
        );
        assert_eq!(ardia_ui::popovers::toast::title_lines(&toast), Some(1));
    }

    #[test]
    fn without_a_bundle_the_notice_says_to_reopen_and_times_out() {
        let toast = notice(5, false);
        assert_eq!(toast.message, format!("{TITLE}\n{REOPEN_BODY}"));
        assert_eq!(toast.action, None);
        assert_eq!(toast.expires_at, Some(5 + REOPEN_NOTICE_MS));
    }
}
