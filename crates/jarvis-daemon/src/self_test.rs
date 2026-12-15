use std::{fs, sync::Arc, time::Duration};

use jarvis_platform_win::{
    named_pipe::{normalize_pipe_name, PipeConnection},
    privilege,
};
use jarvis_protocol::{
    DaemonRequest, DaemonResponse, IpcRequestEnvelope, IpcResponseEnvelope, JarvisConfig,
};
use serde::Serialize;

use crate::{config::TestDirectory, dispatcher::Dispatcher, service, AppResult};

#[derive(Serialize)]
struct Report {
    ok: bool,
    started_at: String,
    pipe_name: String,
    checks: Vec<&'static str>,
    e2e_memory_bytes: u64,
    cpu_cores: usize,
    cleaner_scan_id: String,
    cleaner_categories: usize,
    server_stopped: bool,
    is_elevated: bool,
}

pub fn run() -> AppResult<()> {
    let directory = TestDirectory::new()?;
    let pipe_name = normalize_pipe_name(&format!("jarvis-daemon-selftest-{}", std::process::id()))?;
    let started_at = chrono::Utc::now().to_rfc3339();
    let state = Arc::new(Dispatcher::new(
        directory.0.clone(),
        pipe_name.clone(),
        true,
    )?);
    let worker = service::start(&pipe_name, Arc::clone(&state))?;
    let result = (|| -> AppResult<(PipeConnection, Report)> {
        let token = fs::read_to_string(directory.0.join("ipc.token"))?;
        let mut client = PipeConnection::connect(&pipe_name, Duration::from_secs(5))?;
        let mut exchange = |id, request| call(&mut client, &token, id, request);
        let mut checks = Vec::new();

        let pong = exchange("ping", DaemonRequest::Ping)?;
        if !matches!(pong, DaemonResponse::Pong { timestamp_ms } if timestamp_ms > 0) {
            return Err("Ping did not return a valid timestamp".into());
        }
        checks.push("ping");

        let DaemonResponse::Status(status) = exchange("status", DaemonRequest::GetStatus)? else {
            return Err("GetStatus did not return status".into());
        };
        if status.pid != std::process::id()
            || status.pipe_name != pipe_name
            || status.is_elevated != privilege::is_elevated()
        {
            return Err("daemon status does not match the running process".into());
        }
        checks.push("status");

        let DaemonResponse::Telemetry(telemetry) =
            exchange("telemetry", DaemonRequest::GetTelemetry)?
        else {
            return Err("GetTelemetry did not return a snapshot".into());
        };
        if telemetry.memory_total_bytes == 0
            || telemetry.cpu_per_core_pct.is_empty()
            || telemetry.process_count == 0
            || telemetry.gpu_name.is_empty()
        {
            return Err("telemetry snapshot lacks hardware or process data".into());
        }
        checks.push("telemetry");

        let DaemonResponse::Config(mut config) = exchange("config", DaemonRequest::GetConfig)?
        else {
            return Err("GetConfig did not return a configuration".into());
        };
        if config != JarvisConfig::default() {
            return Err(
                "new isolated data directory did not return the default configuration".into(),
            );
        }
        config.telemetry_interval_ms += 250;
        checks.push("get_config");
        if exchange("update", DaemonRequest::UpdateConfig(config.clone()))?
            != DaemonResponse::Config(config.clone())
            || exchange("readback", DaemonRequest::GetConfig)?
                != DaemonResponse::Config(config.clone())
            || toml::from_str::<JarvisConfig>(&fs::read_to_string(
                directory.0.join("config.toml"),
            )?)? != config
        {
            return Err("updated configuration did not persist".into());
        }
        checks.push("update_config_and_disk_readback");

        let DaemonResponse::CleanScan(scan) = exchange("scan", DaemonRequest::ScanCleaner)? else {
            return Err("ScanCleaner did not return a scan".into());
        };
        if scan.scan_id.is_empty() {
            return Err("ScanCleaner returned an empty scan identifier".into());
        }
        checks.push("scan_cleaner");

        let mut wrong_token = token.clone();
        wrong_token.replace_range(..1, if token.starts_with('a') { "b" } else { "a" });
        let rejected = request(
            &mut client,
            &wrong_token,
            "bad-token",
            DaemonRequest::ShutdownDaemon,
        )?;
        if rejected.ok
            || rejected.response.is_some()
            || rejected.error.as_deref() != Some("authentication failed")
        {
            return Err("invalid token was not rejected".into());
        }
        if client.read_line()?.is_some() {
            return Err("invalid token did not close the connection".into());
        }
        checks.push("reject_invalid_token");
        let mut client = PipeConnection::connect(&pipe_name, Duration::from_secs(5))?;

        // Keep a second connection open while stopping to exercise cancellation of
        // idle client workers as well as the pending listener.
        let idle_client = PipeConnection::connect(&pipe_name, Duration::from_secs(5))?;

        if !matches!(
            call(
                &mut client,
                &token,
                "shutdown",
                DaemonRequest::ShutdownDaemon
            )?,
            DaemonResponse::Ack { .. }
        ) {
            return Err("ShutdownDaemon did not acknowledge the request".into());
        }
        checks.push("shutdown_ack");
        Ok((
            idle_client,
            Report {
                ok: true,
                started_at,
                pipe_name,
                checks,
                e2e_memory_bytes: telemetry.memory_total_bytes,
                cpu_cores: telemetry.cpu_per_core_pct.len(),
                cleaner_scan_id: scan.scan_id,
                cleaner_categories: scan.categories.len(),
                server_stopped: state.stopping(),
                is_elevated: status.is_elevated,
            },
        ))
    })();
    // Any early assertion failure still shuts down and joins the actual listener.
    if result.is_err() {
        state.stop();
    }
    worker.join().map_err(|_| "self-test listener panicked")??;
    let (_idle_client, mut report) = result?;
    if !state.stopping() {
        return Err("daemon listener did not stop".into());
    }
    report.server_stopped = true;
    report.checks.push("listener_joined");
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn request(
    client: &mut PipeConnection,
    token: &str,
    id: &str,
    request: DaemonRequest,
) -> AppResult<IpcResponseEnvelope> {
    let envelope = IpcRequestEnvelope {
        id: id.into(),
        token: token.into(),
        request,
    };
    client.write_line(&serde_json::to_vec(&envelope)?)?;
    let frame = client
        .read_line()?
        .ok_or("IPC closed before a response arrived")?;
    let response: IpcResponseEnvelope = serde_json::from_slice(&frame)?;
    if response.id != id {
        return Err(format!("unexpected response id for {id}").into());
    }
    Ok(response)
}

fn call(
    client: &mut PipeConnection,
    token: &str,
    id: &str,
    message: DaemonRequest,
) -> AppResult<DaemonResponse> {
    let response = request(client, token, id, message)?;
    if !response.ok {
        return Err(format!("{id}: {}", response.error.as_deref().unwrap_or("failed")).into());
    }
    response
        .response
        .ok_or_else(|| format!("{id}: missing response body").into())
}
