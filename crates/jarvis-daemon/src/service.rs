use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use jarvis_platform_win::named_pipe::{
    PipeClientIdentity, PipeConnection, PipeServer, MAX_FRAME_BYTES,
};
use jarvis_protocol::IpcResponseEnvelope;

use crate::{
    config::Token,
    dispatcher::{ConnectionAction, Dispatcher},
    AppResult,
};
use jarvis_platform_win::privilege;

const MAX_CLIENTS: usize = 16;
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(2);
const SECURITY_MANDATORY_MEDIUM_RID: u32 = 0x2000;
const SECURITY_MANDATORY_HIGH_RID: u32 = 0x3000;
const CLIENT_TIMEOUT: Duration = Duration::from_secs(10);

pub fn start(pipe_name: &str, state: Arc<Dispatcher>) -> AppResult<JoinHandle<AppResult<()>>> {
    let listener = PipeServer::bind(pipe_name)?;
    // A duplicate daemon cannot invalidate the running listener's token.
    let token = Arc::new(state.listener_token()?);
    let pipe_name = pipe_name.to_owned();
    Ok(thread::Builder::new()
        .name("jarvis-listener".into())
        .spawn(move || {
            let mut workers = Vec::new();
            let result = listen(listener, &pipe_name, &state, &token, &mut workers);
            state.stop();
            for worker in workers {
                if worker.join().is_err() {
                    eprintln!("Jarvis IPC worker panicked");
                }
            }
            result
        })?)
}

fn listen(
    mut listener: PipeServer,
    pipe_name: &str,
    state: &Arc<Dispatcher>,
    token: &Arc<Token>,
    workers: &mut Vec<JoinHandle<()>>,
) -> AppResult<()> {
    let active = Arc::new(AtomicUsize::new(0));
    while let Some(connection) = listener.accept(|| state.stopping())? {
        // Keep one instance alive while opening the next to avoid an unowned name
        // between accepts and to let new clients connect immediately.
        listener = PipeServer::next_instance(pipe_name)?;
        if active.load(Ordering::Acquire) >= MAX_CLIENTS {
            continue;
        }
        let mut index = 0;
        while index < workers.len() {
            if workers[index].is_finished() {
                if workers.swap_remove(index).join().is_err() {
                    eprintln!("Jarvis IPC worker panicked");
                }
            } else {
                index += 1;
            }
        }
        {
            // Only this listener increments the count. The guard releases on panic too.
            active.fetch_add(1, Ordering::AcqRel);
            let slot = ClientSlot(Arc::clone(&active));
            let token = Arc::clone(token);
            let state = Arc::clone(state);
            let worker = thread::Builder::new()
                .name("jarvis-client".into())
                .spawn(move || {
                    let _slot = slot;
                    let _ = serve(connection, &state, &token);
                })?;
            workers.push(worker);
        }
    }
    Ok(())
}

struct ClientSlot(Arc<AtomicUsize>);
impl Drop for ClientSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

fn allowed(
    client: &PipeClientIdentity,
    user: &str,
    elevated: bool,
    daemon: &std::path::Path,
) -> bool {
    if client.user_sid != user || client.integrity_rid < SECURITY_MANDATORY_MEDIUM_RID {
        return false;
    }
    if !elevated || client.integrity_rid >= SECURITY_MANDATORY_HIGH_RID {
        return true;
    }
    let Ok(daemon) = daemon.canonicalize() else {
        return false;
    };
    let ui_name = if cfg!(windows) {
        "jarvis-ui.exe"
    } else {
        "jarvis-ui"
    };
    let expected = daemon.with_file_name(ui_name);
    // A link next to the daemon must not authorize an image in another directory.
    client
        .image_path
        .canonicalize()
        .is_ok_and(|actual| actual == expected)
}

fn serve(mut connection: PipeConnection, state: &Dispatcher, token: &Token) -> AppResult<()> {
    let identity = connection.client_identity()?;
    if !allowed(
        &identity,
        &privilege::current_user_sid()?,
        privilege::try_is_elevated()?,
        &std::env::current_exe()?,
    ) {
        return Err("untrusted pipe client".into());
    }
    connection.cancel_reads_on(Arc::clone(&state.stop));
    connection.set_io_timeout(FIRST_FRAME_TIMEOUT);
    loop {
        let frame = match connection.read_line() {
            Ok(Some(frame)) => frame,
            Ok(None) => return Ok(()),
            Err(error) => {
                connection.close_after_write();
                return Err(error.into());
            }
        };
        let (response, action) = match serde_json::from_slice(&frame) {
            Ok(envelope) => state.respond(envelope, token),
            Err(_) => (
                IpcResponseEnvelope::failure("", "invalid request JSON"),
                ConnectionAction::Close,
            ),
        };
        let mut bytes = serde_json::to_vec(&response)?;
        if bytes.len() > MAX_FRAME_BYTES {
            bytes = serde_json::to_vec(&IpcResponseEnvelope::failure(
                response.id,
                "response exceeds the 4 MiB Named Pipe limit",
            ))?;
        }
        if action == ConnectionAction::Shutdown {
            state.stop();
        }
        if action != ConnectionAction::Close {
            connection.set_io_timeout(CLIENT_TIMEOUT);
        }
        let result = connection.write_line(&bytes);
        if action != ConnectionAction::Continue {
            connection.close_after_write();
            return Ok(result?);
        }
        result?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TestDirectory;
    use std::{fs, time::Instant};

    #[test]
    fn elevated_listener_only_allows_high_or_sibling_ui_of_same_user() {
        let dir = TestDirectory::new().unwrap();
        let daemon = dir.0.join(if cfg!(windows) {
            "jarvis-daemon.exe"
        } else {
            "jarvis-daemon"
        });
        let ui_name = if cfg!(windows) {
            "jarvis-ui.exe"
        } else {
            "jarvis-ui"
        };
        let ui = dir.0.join(ui_name);
        let other = dir.0.join("other").join(ui_name);
        fs::create_dir(other.parent().unwrap()).unwrap();
        for path in [&daemon, &ui, &other] {
            fs::write(path, []).unwrap();
        }
        let mut client = PipeClientIdentity {
            pid: 1,
            user_sid: "user".into(),
            integrity_rid: 0x1000,
            image_path: ui,
        };
        assert!(!allowed(&client, "user", false, &daemon));
        client.integrity_rid = 0x2000;
        assert!(allowed(&client, "user", true, &daemon));
        client.image_path = other;
        assert!(!allowed(&client, "user", true, &daemon));
        assert!(allowed(&client, "user", false, &daemon));
        client.integrity_rid = 0x3000;
        assert!(allowed(&client, "user", true, &daemon));
        assert!(!allowed(&client, "another", true, &daemon));
    }

    #[test]
    fn pipe_limits_idle_clients_and_closes_after_rejection() {
        let dir = TestDirectory::new().unwrap();
        let name = format!("jarvis-limit-test-{}", std::process::id());
        let state = Arc::new(Dispatcher::new(dir.0.clone(), name.clone(), true).unwrap());
        let worker = start(&name, Arc::clone(&state)).unwrap();
        let connect = || {
            let mut client = PipeConnection::connect(&name, Duration::from_secs(3)).unwrap();
            client.set_io_timeout(Duration::from_secs(4));
            client
        };
        let start = Instant::now();
        let mut clients: Vec<_> = (0..MAX_CLIENTS).map(|_| connect()).collect();
        let mut extra = connect();
        assert!(extra.read_line().unwrap().is_none());
        assert!(start.elapsed() < FIRST_FRAME_TIMEOUT);
        for client in &mut clients {
            assert!(client.read_line().unwrap().is_none());
        }
        assert!(start.elapsed() >= FIRST_FRAME_TIMEOUT);
        drop(clients);
        for (frame, error) in [
            ("{", "invalid request JSON"),
            (
                r#"{"id":"test","token":"bad","request":{"type":"ping"}}"#,
                "authentication failed",
            ),
        ] {
            let mut client = connect();
            client.write_line(frame.as_bytes()).unwrap();
            let bytes = client.read_line().unwrap().unwrap();
            let response: IpcResponseEnvelope = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(response.error.as_deref(), Some(error));
            assert!(client.read_line().unwrap().is_none());
        }
        state.stop();
        worker.join().unwrap().unwrap();
    }
}
