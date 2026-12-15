use jarvis_gateway::{
    auth::{admin_key, Issue, Store},
    Config, Server, MODELS,
};
use std::{
    env,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
static STOP: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
unsafe extern "system" fn stop(signal: u32) -> i32 {
    if matches!(signal, 0 | 1) {
        STOP.store(true, Ordering::Release);
        1
    } else {
        0
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut dir = PathBuf::from(
        env::var_os("JARVIS_GATEWAY_DATA_DIR").unwrap_or_else(|| "jarvis-gateway-data".into()),
    );
    let models: Vec<String> = env::var("JARVIS_ALLOWED_MODELS")
        .unwrap_or_else(|_| MODELS.into())
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    let mut label = None;
    let mut daily = 100000;
    let mut rpm = 30;
    let mut args = env::args().skip(1);
    while let Some(flag) = args.next() {
        if flag == "--generate-admin-key" {
            println!("{}", admin_key()?);
            return Ok(());
        }
        let v = args.next().ok_or("missing flag value")?;
        match flag.as_str() {
            "--issue-token" => label = Some(v),
            "--daily-limit" => daily = v.parse()?,
            "--rpm" => rpm = v.parse()?,
            "--data-dir" => dir = v.into(),
            _ => return Err("unknown flag".into()),
        }
    }
    if let Some(label) = label {
        println!(
            "{}",
            Store::open(&dir)?.issue(
                Issue {
                    label,
                    daily_token_limit: daily,
                    rpm_limit: rpm,
                    expires_in_hours: None,
                    allowed_models: None
                },
                &models
            )?
        );
        return Ok(());
    }
    let server = Server::start(Config {
        data_dir: dir,
        bind: env::var("JARVIS_GATEWAY_BIND").unwrap_or_else(|_| "127.0.0.1:8787".into()),
        upstream_base_url: env::var("JARVIS_UPSTREAM_BASE_URL")?,
        upstream_api_key: env::var("JARVIS_UPSTREAM_API_KEY")?,
        admin_key: env::var("JARVIS_GATEWAY_ADMIN_KEY")?,
        allowed_models: models,
    })?;
    // Only signals a flag. Shutdown and joining happen on the main thread.
    #[cfg(windows)]
    if unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(stop), 1) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    eprintln!("jarvis-gateway listening on {}", server.addr);
    while !STOP.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(100));
    }
    server.shutdown();
    Ok(())
}
