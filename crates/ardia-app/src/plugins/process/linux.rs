use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use jail::{Program, Quiet, SpawnRequest, Supervisor, SupervisorConfig, Work};
use parking_lot::Mutex;

use super::unix_stream;
use super::{Kind, Launch};

pub(super) use super::unix_stream::{Reader, Transport, Writer};

pub(super) const HOST_BINARY_CANDIDATES: [&str; 2] = [
    "ardia-plugin-launcher",
    "../lib/ardia/ardia-plugin-launcher",
];

#[derive(Clone)]
pub(super) struct Control {
    supervisor: Arc<Mutex<Supervisor>>,
    id: jail::RunId,
}

impl Control {
    pub(super) fn terminate(&self, grace: Duration) {
        let control = self.clone();
        if let Err(error) =
            crate::counted::thread_under("plugin-terminate", crate::counted::token(), move || {
                control.supervisor.lock().stop(control.id, grace);
            })
        {
            log::warn!("the plugin stop worker couldn't start: {error}");
        }
    }
}

pub(super) struct Waiter {
    fd: OwnedFd,
    control: Control,
}

impl Waiter {
    pub(super) fn wait(self) -> (Option<i32>, Option<i32>) {
        let fd = self.fd.as_raw_fd();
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
        let report = self.control.supervisor.lock().finish(self.control.id);
        (
            report.and_then(|done| done.status),
            report.and_then(|done| done.signal),
        )
    }
}

pub(super) struct Spawned {
    pub(super) pid: u32,
    pub(super) transport: Transport,
    pub(super) writer: Writer,
    pub(super) reader: Reader,
    pub(super) control: Control,
    pub(super) waiter: Waiter,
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

fn find_bwrap() -> Option<OwnedFd> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(given) = std::env::var_os("ARDIA_PLUGIN_BWRAP").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(given));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("ardia-bwrap"));
        candidates.push(dir.join("../lib/ardia/ardia-bwrap"));
    }
    candidates.push(PathBuf::from("/usr/bin/bwrap"));
    candidates.into_iter().find_map(|path| {
        let real = std::fs::canonicalize(&path).ok()?;
        held(real.to_str()?, libc::O_PATH).ok()
    })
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

pub(super) fn launch(launch: &Launch) -> Result<Spawned, String> {
    let spec = &launch.sandbox;
    let setup = |error: io::Error| format!("the plugin jail couldn't start ({error})");
    let launcher =
        super::host_binary().ok_or("Ardia's Linux plugin launcher is missing from the app")?;
    let bwrap = find_bwrap();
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
    let (transport, writer, reader, peer) = unix_stream::pair().map_err(setup)?;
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
                network: spec.kind == Kind::Program && spec.network,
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
    let control = Control {
        supervisor: Arc::new(Mutex::new(supervisor)),
        id: launched.id,
    };
    let logs =
        crate::counted::thread_under("plugin-jail-log", crate::counted::token(), move || {
            logging(log, launched.log);
        });
    if let Err(error) = logs {
        control.terminate(Duration::ZERO);
        return Err(setup(error));
    }
    Ok(Spawned {
        pid: launched.main_pid.unwrap_or(launched.outer_pid) as u32,
        transport,
        writer,
        reader,
        control: control.clone(),
        waiter: Waiter { fd, control },
    })
}

#[cfg(test)]
mod tests {
    use super::super::{SandboxSpec, spawn};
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
    fn linux_sidecar_network_grant_controls_loopback_tcp_access() {
        let Some(exe) = super::super::host_binary() else {
            assert!(std::env::var_os("ARDIA_REQUIRE_PLUGIN_LAUNCHER").is_none());
            return;
        };
        if find_bwrap().is_none() || !Path::new("/usr/bin/python3").exists() {
            return;
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accept = std::thread::spawn(move || {
            let _ = listener.accept();
        });
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let config = base.join("config");
        let plugin = config.join("plugins/netcheck");
        let app = base.join("app");
        let data = app.join("PluginData/netcheck");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        let script = format!(
            "import os, socket, json\n\
def probe():\n\
    res = {{}}\n\
    try:\n\
        s = socket.create_connection(('127.0.0.1', {port}), timeout=2)\n\
        s.close()\n\
        res['tcp'] = 'ok'\n\
    except Exception as e:\n\
        res['tcp'] = type(e).__name__\n\
    try:\n\
        u = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)\n\
        u.close()\n\
        res['unix'] = 'ok'\n\
    except Exception as e:\n\
        res['unix'] = type(e).__name__\n\
    os.write(3, (json.dumps(res) + '\\n').encode())\n\
probe()\n"
        );
        let path = |p: &Path| p.to_str().unwrap().to_owned();
        let run_probe = |network: bool| -> serde_json::Value {
            let launch = Launch {
                name: "netcheck".into(),
                sandbox: SandboxSpec {
                    home: path(base),
                    config: path(&config),
                    app_data: path(&app),
                    plugin: path(&plugin),
                    data: path(&data),
                    program: "/usr/bin/python3".into(),
                    network,
                    kind: Kind::Program,
                },
                launched: "/usr/bin/python3".into(),
                cwd: plugin.clone(),
                arguments: vec!["-c".into(), script.clone()],
                env: Vec::new(),
                log: data.join("plugin.log"),
            };
            let _ = &exe;
            let (lines, input) = mpsc::channel();
            let running = spawn(
                &launch,
                |_| true,
                move |line| {
                    let _ = lines.send(line);
                },
                |_, _| {},
            )
            .unwrap();
            let line = input.recv_timeout(Duration::from_secs(10)).unwrap();
            running.close();
            running.terminate(Duration::ZERO);
            serde_json::from_str(&line).unwrap()
        };
        let offline = run_probe(false);
        assert_ne!(offline["tcp"], "ok", "{offline}");
        assert_ne!(offline["unix"], "ok", "{offline}");
        let online = run_probe(true);
        assert_eq!(online["tcp"], "ok", "{online}");
        assert_ne!(online["unix"], "ok", "AF_UNIX must stay denied: {online}");
        let _ = accept.join();
    }
}
