//! Jarvis Windows daemon with an authenticated local Named Pipe and native tray.
#![forbid(unsafe_code)]

mod config;
mod dispatcher;
mod self_test;
mod service;

use std::{
    env,
    error::Error,
    process::ExitCode,
    sync::{mpsc, Arc},
    thread,
    time::{Duration, Instant},
};

use jarvis_platform_win::{
    autostart, install_console_stop_handler,
    instance::{ShowPanelSignal, SingleInstanceGuard},
    named_pipe::{normalize_pipe_name, PipeConnection},
    privilege,
    tray::{self, TrayAction},
};
use jarvis_protocol::{
    DaemonRequest, DaemonResponse, IpcRequestEnvelope, IpcResponseEnvelope, DAEMON_PIPE_NAME,
};
use thiserror::Error;

use crate::{config::ConfigStore, dispatcher::Dispatcher};

type AppResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Debug, Error)]
#[error("{0}")]
struct CliError(String);

const HELP: &str = "Usage: jarvis-daemon [--autostart] [--no-tray] [--no-auto-ui] [--wait-for-prev] [--pipe-name <name>]\n\
                    Commands: --install-task | --uninstall-task | --stop | --headless-test | --help";

#[derive(Debug, PartialEq, Eq)]
enum Mode {
    Run,
    InstallTask,
    UninstallTask,
    Stop,
    SelfTest,
    Help,
}

#[derive(Debug)]
struct Options {
    mode: Mode,
    autostart: bool,
    no_tray: bool,
    no_auto_ui: bool,
    wait_for_prev: bool,
    pipe_name: Option<String>,
}

impl Options {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, CliError> {
        let mut options = Self {
            mode: Mode::Run,
            autostart: false,
            no_tray: false,
            no_auto_ui: false,
            wait_for_prev: false,
            pipe_name: None,
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mode = match arg.as_str() {
                "--autostart" => {
                    options.autostart = true;
                    continue;
                }
                "--no-tray" => {
                    options.no_tray = true;
                    continue;
                }
                "--no-auto-ui" => {
                    options.no_auto_ui = true;
                    continue;
                }
                "--wait-for-prev" => {
                    options.wait_for_prev = true;
                    continue;
                }
                "--pipe-name" => {
                    let name = args
                        .next()
                        .filter(|value| !value.starts_with("--"))
                        .ok_or_else(|| CliError("--pipe-name requires a name".into()))?;
                    options.pipe_name = Some(
                        normalize_pipe_name(&name).map_err(|error| CliError(error.to_string()))?,
                    );
                    continue;
                }
                "--install-task" => Mode::InstallTask,
                "--uninstall-task" => Mode::UninstallTask,
                "--stop" => Mode::Stop,
                "--headless-test" => Mode::SelfTest,
                "--help" | "-h" => Mode::Help,
                _ => return Err(CliError(format!("unknown argument {arg}"))),
            };
            if options.mode != Mode::Run {
                return Err(CliError("choose a single command".into()));
            }
            options.mode = mode;
        }
        if options.mode != Mode::Run
            && options.mode != Mode::Stop
            && (options.autostart
                || options.no_tray
                || options.no_auto_ui
                || options.wait_for_prev
                || options.pipe_name.is_some())
        {
            return Err(CliError(
                "service options can only be used when running the daemon".into(),
            ));
        }
        Ok(options)
    }
}

fn main() -> ExitCode {
    let result = Options::parse(env::args().skip(1))
        .map_err(Into::into)
        .and_then(run);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Jarvis: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> AppResult<()> {
    match options.mode {
        Mode::Help => {
            println!("{HELP}");
            Ok(())
        }
        Mode::InstallTask => Ok(autostart::install_autostart_task(&env::current_exe()?)?),
        Mode::UninstallTask => Ok(autostart::uninstall_autostart_task()?),
        Mode::Stop => stop_running_daemon(options.pipe_name.as_deref().unwrap_or(DAEMON_PIPE_NAME)),
        Mode::SelfTest => match self_test::run() {
            Ok(()) => Ok(()),
            Err(error) => {
                println!(
                    "{}",
                    serde_json::json!({"ok": false, "error": error.to_string()})
                );
                Err(error)
            }
        },
        Mode::Run => run_service(options),
    }
}

fn run_service(options: Options) -> AppResult<()> {
    let pipe_name = options.pipe_name.as_deref().unwrap_or(DAEMON_PIPE_NAME);
    let interactive_start = !options.autostart
        && !options.no_auto_ui
        && (!options.no_tray || (cfg!(unix) && options.pipe_name.is_none()));
    // A normal double-click should ask the registered interactive task to start the
    // daemon with its existing elevation, instead of opening a competing daemon.
    if cfg!(windows)
        && pipe_name == DAEMON_PIPE_NAME
        && interactive_start
        && !privilege::is_elevated()
        && autostart::is_autostart_task_installed()
    {
        if ShowPanelSignal::notify().is_err() {
            autostart::trigger_autostart_task()?;
            notify_started_daemon()?;
        }
        return Ok(());
    }

    let guard = if pipe_name == DAEMON_PIPE_NAME {
        let mut acquired = SingleInstanceGuard::acquire()?;
        if acquired.is_none() && options.wait_for_prev {
            let deadline = Instant::now() + Duration::from_secs(6);
            while acquired.is_none() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(120));
                acquired = SingleInstanceGuard::acquire()?;
            }
        }
        let Some(guard) = acquired else {
            if interactive_start {
                notify_started_daemon()?;
            }
            return Ok(());
        };
        Some(guard)
    } else {
        None
    };
    let show_panel = if cfg!(windows) && options.no_tray {
        None
    } else {
        guard
            .as_ref()
            .map(SingleInstanceGuard::show_panel_signal)
            .transpose()?
    };

    install_console_stop_handler()?;
    let display_pipe = if cfg!(windows) {
        pipe_name.to_owned()
    } else {
        normalize_pipe_name(pipe_name)?
    };
    let state = Arc::new(Dispatcher::new(
        ConfigStore::data_dir()?,
        display_pipe,
        false,
    )?);
    let listener = service::start(pipe_name, Arc::clone(&state))?;
    run_listener(
        state,
        listener,
        cfg!(windows) && options.no_tray,
        interactive_start,
        show_panel,
    )
}

fn run_listener(
    state: Arc<Dispatcher>,
    listener: thread::JoinHandle<AppResult<()>>,
    no_tray: bool,
    interactive_start: bool,
    show_panel: Option<ShowPanelSignal>,
) -> AppResult<()> {
    let tray_result: AppResult<()> = if no_tray {
        Ok(())
    } else {
        let poller_state = Arc::clone(&state);
        let poller = thread::spawn(move || {
            while !poller_state.stopping() {
                poller_state.poll_game_guard_tick();
                for _ in 0..20 {
                    if poller_state.stopping() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });
        let (send, receive) = mpsc::channel();
        let tray_state = Arc::clone(&state);
        let actions = thread::spawn(move || handle_tray_actions(&tray_state, receive, show_panel));
        if interactive_start && dispatcher::find_ui().is_ok() {
            let _ = send.send(TrayAction::OpenPanel);
        }
        let tray_result = tray::run(send, || state.stopping());
        state.stop();
        let _ = poller.join();
        actions
            .join()
            .map_err(|_| "tray action thread panicked".into())
            .and_then(|_| tray_result.map_err(Into::into))
    };
    let listener_result = listener.join().map_err(|_| "IPC listener panicked")?;
    // Drain all writers and the game guard poller BEFORE restoring active sessions
    // and releasing writer.lock, so no in-flight mutation races clean shutdown.
    state.mark_clean_shutdown();
    listener_result?;
    tray_result
}

fn stop_running_daemon(pipe_name: &str) -> AppResult<()> {
    let dir = ConfigStore::data_dir()?;
    let token = std::fs::read_to_string(dir.join("ipc.token"))
        .map_err(|e| CliError(format!("无法读取守护认证令牌: {e}")))?
        .trim()
        .to_string();
    let mut client = PipeConnection::connect(pipe_name, Duration::from_secs(3))?;
    client.set_io_timeout(Duration::from_secs(6));
    let envelope = IpcRequestEnvelope {
        id: "cli-stop".into(),
        token,
        request: DaemonRequest::ShutdownDaemon,
    };
    client.write_line(&serde_json::to_vec(&envelope)?)?;
    let reply = client
        .read_line()?
        .ok_or("daemon closed the connection before acknowledging shutdown")?;
    let response: IpcResponseEnvelope = serde_json::from_slice(&reply)?;
    if response.id != envelope.id
        || !response.ok
        || !matches!(response.response, Some(DaemonResponse::Ack { .. }))
    {
        return Err("daemon did not authorize shutdown".into());
    }
    // Wait briefly for the previous daemon to finish restoring sessions and exit.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if PipeConnection::connect(pipe_name, Duration::from_millis(120)).is_err() {
            break;
        }
        thread::sleep(Duration::from_millis(120));
    }
    Ok(())
}

fn notify_started_daemon() -> AppResult<()> {
    let start = Instant::now();
    loop {
        match ShowPanelSignal::notify() {
            Ok(()) => return Ok(()),
            Err(error) if start.elapsed() >= Duration::from_secs(5) => return Err(error.into()),
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn handle_tray_actions(
    state: &Arc<Dispatcher>,
    receive: mpsc::Receiver<TrayAction>,
    show_panel: Option<ShowPanelSignal>,
) {
    let mut launch = None;
    let mut scan = None;
    while !state.stopping() {
        if show_panel
            .as_ref()
            .is_some_and(|signal| signal.poll().unwrap_or(false))
        {
            start_tray_request(state, &mut launch, DaemonRequest::LaunchUi);
        }
        match receive.recv_timeout(Duration::from_millis(100)) {
            Ok(TrayAction::Quit) => state.stop(),
            Ok(TrayAction::OpenPanel) => {
                start_tray_request(state, &mut launch, DaemonRequest::LaunchUi)
            }
            Ok(TrayAction::ScanCleaner) => {
                start_tray_request(state, &mut scan, DaemonRequest::ScanCleaner)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    for task in [launch, scan].into_iter().flatten() {
        let _ = task.join();
    }
}

fn start_tray_request(
    state: &Arc<Dispatcher>,
    current: &mut Option<thread::JoinHandle<()>>,
    request: DaemonRequest,
) {
    if current.as_ref().is_some_and(|task| !task.is_finished()) {
        return;
    }
    let state = Arc::clone(state);
    *current = Some(thread::spawn(move || {
        if let Err(error) = state.dispatch(request) {
            eprintln!("Jarvis tray action: {error}");
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_tray_drains_listener_before_clean_shutdown() {
        let dir = config::TestDirectory::new().unwrap();
        let name = format!("jarvis-no-tray-{}", std::process::id());
        let state = Arc::new(Dispatcher::new(dir.0.clone(), name.clone(), true).unwrap());
        let listener = service::start(&name, Arc::clone(&state)).unwrap();
        assert!(dir.0.join("ledger").join("state.json").exists());
        state.stop();
        run_listener(state, listener, true, false, None).unwrap();
        let reopened = jarvis_ledger::LedgerStore::open(&dir.0).unwrap();
        let report = reopened
            .run_crash_recovery(|_| Ok("unused".into()))
            .unwrap();
        assert!(!report.had_unclean_shutdown);
    }

    #[test]
    fn command_line_distinguishes_modes_and_rejects_missing_pipe_name() {
        let parse = |args: &[&str]| Options::parse(args.iter().map(|arg| (*arg).to_owned()));
        let options =
            parse(&["--autostart", "--no-tray", "--no-auto-ui", "--pipe-name", "jarvis-unit"])
                .unwrap();
        assert!(options.no_tray && options.autostart && options.no_auto_ui);
        #[cfg(windows)]
        assert_eq!(options.pipe_name.as_deref(), Some(r"\\.\pipe\jarvis-unit"));
        #[cfg(not(windows))]
        assert!(options
            .pipe_name
            .as_deref()
            .is_some_and(|name| name.ends_with(".sock") && name.len() < 100));
        assert_eq!(parse(&["--headless-test"]).unwrap().mode, Mode::SelfTest);
        assert!(parse(&["--pipe-name", "--no-tray"]).is_err());
        assert!(parse(&["--install-task", "--uninstall-task"]).is_err());
    }
}
