use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use jail::{Program, Quiet, SpawnRequest, Supervisor, SupervisorConfig, Work};
use parking_lot::Mutex;

use super::{Kind, Launch, Running, WRITE_DEADLINE, read_lines};

#[derive(Clone)]
pub(super) struct Run {
    supervisor: Arc<Mutex<Supervisor>>,
    id: jail::RunId,
}

impl Run {
    pub(super) fn stop(&self, grace: Duration) {
        let run = self.clone();
        if let Err(error) =
            crate::counted::thread_under("plugin-terminate", crate::counted::token(), move || {
                run.supervisor.lock().stop(run.id, grace);
            })
        {
            log::warn!("the plugin stop worker couldn't start: {error}");
        }
    }
}

fn held(path: &str, flags: i32) -> io::Result<OwnedFd> {
    jail::sys::openat2(
        libc::AT_FDCWD,
        Path::new(path),
        flags,
        libc::RESOLVE_NO_SYMLINKS,
    )
}

fn directory(path: &str) -> io::Result<OwnedFd> {
    held(path, libc::O_PATH | libc::O_DIRECTORY)
}

fn logging(mut log: jail::log::LogPump, stream: OwnedFd) {
    let fd = stream.as_raw_fd();
    while let Ok(drained) = log.drain(fd) {
        match drained {
            jail::log::Drained::Closed => break,
            jail::log::Drained::Idle => {
                if jail::sys::wait_readable(fd, std::time::Instant::now() + Duration::from_secs(1))
                    .is_err()
                {
                    break;
                }
            }
            jail::log::Drained::Backpressure => break,
            jail::log::Drained::Bytes(_) => {}
        }
    }
}

fn watched(
    fd: OwnedFd,
    run: Run,
    running: Arc<Running>,
    on_exit: impl FnOnce(Option<i32>, Option<i32>),
) {
    let fd = fd.as_raw_fd();
    let mut event = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        if unsafe { libc::poll(&mut event, 1, -1) } >= 0
            || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted
        {
            break;
        }
    }
    running.close();
    let report = run.supervisor.lock().finish(run.id);
    on_exit(
        report.and_then(|done| done.status),
        report.and_then(|done| done.signal),
    );
}

pub fn spawn(
    launch: &Launch,
    publish: impl FnOnce(&Arc<Running>) -> bool,
    on_line: impl FnMut(String) + Send + 'static,
    on_exit: impl FnOnce(Option<i32>, Option<i32>) + Send + 'static,
) -> Result<Arc<Running>, String> {
    launch.sandbox.checked()?;
    let spec = &launch.sandbox;
    if spec.kind == Kind::Program && spec.network {
        return Err("native plugin network access isn't available in the Linux jail".into());
    }
    let setup = |error: io::Error| format!("the plugin jail couldn't start ({error})");
    let launcher =
        super::host_binary().ok_or("Ardia's Linux plugin launcher is missing from the app")?;
    let bwrap = held("/usr/bin/bwrap", libc::O_PATH).ok();
    let mut config = SupervisorConfig::new(
        held(
            launcher.to_str().ok_or("invalid launcher path")?,
            libc::O_RDONLY,
        )
        .map_err(setup)?,
        bwrap,
    );
    config.forbidden = [&spec.home, &spec.config, &spec.app_data]
        .into_iter()
        .map(|path| directory(path))
        .collect::<io::Result<_>>()
        .map_err(setup)?;
    config.plugin_parents = [
        Path::new(&spec.config).join("plugins"),
        Path::new(&spec.app_data).join("OfficialPlugins"),
    ]
    .iter()
    .filter_map(|path| path.to_str().and_then(|path| directory(path).ok()))
    .collect();
    let work = match spec.kind {
        Kind::Script => {
            let Some((mode, args)) = launch.arguments.split_first() else {
                return Err("the plugin host launch has no mode".into());
            };
            if mode != "host" {
                return Err("the plugin host launch has the wrong mode".into());
            }
            Work::Host {
                args: args.to_vec(),
            }
        }
        Kind::Program => {
            let file = held(&launch.launched, libc::O_PATH).map_err(setup)?;
            let program = Program::resolve(file, &config.forbidden).map_err(setup)?;
            Work::Sidecar {
                program,
                args: launch.arguments.clone(),
            }
        }
    };
    let (stream, peer) = UnixStream::pair().map_err(setup)?;
    let reader = stream.try_clone().map_err(setup)?;
    let writer = stream.try_clone().map_err(setup)?;
    let data = directory(&spec.data).map_err(setup)?;
    let log = jail::log::LogPump::new(data.try_clone().map_err(setup)?);
    let mut supervisor = Supervisor::new(config).map_err(setup)?;
    let launched = supervisor
        .spawn(
            SpawnRequest {
                work,
                plugin_name: launch.name.clone(),
                plugin_dir: directory(&spec.plugin).map_err(setup)?,
                data_dir: data,
                channel: peer.into(),
                env: Vec::new(),
                memory_mb: 256,
            },
            &mut Quiet,
        )
        .map_err(|error| error.to_string())?;
    let fd = supervisor
        .ended_fd(launched.id)
        .ok_or("the plugin jail couldn't watch the process")?;
    let fd = unsafe { BorrowedFd::borrow_raw(fd) }
        .try_clone_to_owned()
        .map_err(setup)?;
    let run = Run {
        supervisor: Arc::new(Mutex::new(supervisor)),
        id: launched.id,
    };
    let running = Arc::new(Running {
        pid: launched.main_pid.unwrap_or(launched.outer_pid) as u32,
        run: run.clone(),
        stream,
        outbox: Mutex::default(),
        ready: Default::default(),
    });
    let count = crate::counted::token();
    let logs = crate::counted::thread_under("plugin-jail-log", count.clone(), move || {
        logging(log, launched.log);
    });
    if let Err(error) = logs {
        return Err(setup(error));
    }
    let published = publish(&running);
    if !published {
        running.close();
        running.terminate(Duration::ZERO);
    }
    let watched_run = running.clone();
    if let Err(error) =
        crate::counted::thread_under("plugin-jail-watch", count.clone(), move || {
            watched(fd, run, watched_run, on_exit);
        })
    {
        running.close();
        running.terminate(Duration::ZERO);
        return Err(setup(error));
    }
    if published {
        let queued = running.clone();
        let started = crate::counted::thread_under("plugin-jail-write", count.clone(), move || {
            queued.write_queued(writer, WRITE_DEADLINE);
        })
        .and_then(|_| {
            crate::counted::thread_under("plugin-jail-read", count, move || {
                read_lines(reader, on_line);
            })
        });
        if let Err(error) = started {
            running.close();
            running.terminate(Duration::ZERO);
            return Err(setup(error));
        }
    }
    Ok(running)
}

#[cfg(test)]
mod tests {
    use super::super::SandboxSpec;
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn desktop_folder_plugin_host_runs_under_the_existing_jail() {
        let Some(exe) = super::super::host_binary() else {
            assert!(std::env::var_os("ARDIA_REQUIRE_PLUGIN_LAUNCHER").is_none());
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let config = base.join("config");
        let plugin = config.join("plugins/notes");
        let app = base.join("app");
        let data = app.join("PluginData/notes");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(
            plugin.join("main.js"),
            br#"__ardiaBridge.onLine(line => __ardiaBridge.send(line));
__ardiaBridge.send(JSON.stringify({ id: 1, method: "hello" }));"#,
        )
        .unwrap();
        let path = |p: &Path| p.to_str().unwrap().to_owned();
        let launch = Launch {
            name: "notes".into(),
            sandbox: SandboxSpec {
                home: path(base),
                config: path(&config),
                app_data: path(&app),
                plugin: path(&plugin),
                data: path(&data),
                program: path(&exe),
                network: false,
                kind: Kind::Script,
            },
            launched: path(&exe),
            cwd: plugin,
            arguments: vec!["host".into(), "--entry".into(), "main.js".into()],
            env: Vec::new(),
            log: data.join("plugin.log"),
        };
        let (lines, input) = mpsc::channel();
        let (exit, exited) = mpsc::channel();
        let running = spawn(
            &launch,
            |_| true,
            move |line| {
                let _ = lines.send(line);
            },
            move |code, signal| {
                let _ = exit.send((code, signal));
            },
        )
        .unwrap();
        let first = input.recv_timeout(Duration::from_secs(5));
        let response = r#"{"id":1,"result":"acknowledged"}"#;
        assert!(running.send(response));
        let echo = input.recv_timeout(Duration::from_secs(5));
        running.close();
        running.terminate(Duration::ZERO);
        let details = || std::fs::read_to_string(&launch.log).unwrap_or_default();
        let first: serde_json::Value =
            serde_json::from_str(&first.unwrap_or_else(|error| panic!("{error}: {}", details())))
                .unwrap();
        assert_eq!(first["method"], "hello");
        assert_eq!(
            echo.unwrap_or_else(|error| panic!("{error}: {}", details())),
            response
        );
        assert!(exited.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn desktop_folder_native_network_stays_closed_until_the_jail_supports_it() {
        let launch = Launch {
            name: "notes".into(),
            sandbox: SandboxSpec {
                home: "/home/user".into(),
                app_data: "/home/user/app".into(),
                config: "/home/user/config".into(),
                plugin: "/home/user/config/plugins/notes".into(),
                data: "/home/user/app/PluginData/notes".into(),
                program: "/usr/bin/sh".into(),
                network: true,
                kind: Kind::Program,
            },
            launched: "/usr/bin/sh".into(),
            arguments: Vec::new(),
            cwd: "/".into(),
            env: Vec::new(),
            log: "/dev/null".into(),
        };
        assert!(
            spawn(
                &launch,
                |_| panic!("a process was published"),
                |_| {},
                |_, _| {}
            )
            .err()
            .is_some_and(|e| e.contains("network access"))
        );
    }
}
