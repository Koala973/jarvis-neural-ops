//! Unelevated Jarvis desktop cockpit shell and local HTTP-to-Named-Pipe bridge.
//! Always runs under standard user privileges and communicates with `jarvis-daemon`
//! exclusively over `\\.\pipe\jarvis-daemon-v1`.

mod launcher;
mod pipe;
mod server;

use jarvis_protocol::DAEMON_PIPE_NAME;
use launcher::{launch_desktop_window, resolve_dist_dir, LaunchMethod};
use pipe::{default_token_path, NamedPipeClient};
use server::UiServer;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

#[derive(Debug, Default)]
struct CliOptions {
    bridge_only: bool,
    port: u16,
    dist_dir: Option<PathBuf>,
    pipe_name: Option<String>,
    token_file: Option<PathBuf>,
    show_help: bool,
}

fn parse_args<I>(args: I) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = String>,
{
    let mut opts = CliOptions::default();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--bridge-only" => opts.bridge_only = true,
            "--help" | "-h" => opts.show_help = true,
            "--port" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "--port requires a numeric port value".to_string())?;
                opts.port = raw
                    .parse::<u16>()
                    .map_err(|_| format!("invalid --port value: {raw}"))?;
            }
            "--dist-dir" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "--dist-dir requires a directory path".to_string())?;
                opts.dist_dir = Some(PathBuf::from(raw));
            }
            "--pipe" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "--pipe requires a named pipe path".to_string())?;
                opts.pipe_name = Some(raw);
            }
            "--token-file" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "--token-file requires a file path".to_string())?;
                opts.token_file = Some(PathBuf::from(raw));
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
    }
    Ok(opts)
}

fn print_usage() {
    println!(
        "jarvis-ui v{} (protocol {})\n\
         Usage: jarvis-ui [OPTIONS]\n\
         Options:\n\
           --bridge-only           Serve static UI and local RPC bridge without opening a window\n\
           --port <PORT>           Bind 127.0.0.1:<PORT> (default: 0, ephemeral)\n\
           --dist-dir <DIR>        Override frontend/dist directory\n\
           --pipe <PIPE>           Override daemon Named Pipe path\n\
           --token-file <PATH>     Override daemon IPC token file path\n\
           -h, --help              Show this help",
        env!("CARGO_PKG_VERSION"),
        jarvis_protocol::PROTOCOL_VERSION
    );
}

fn main() -> ExitCode {
    let opts = match parse_args(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("jarvis-ui: {msg}");
            print_usage();
            return ExitCode::from(2);
        }
    };

    if opts.show_help {
        print_usage();
        return ExitCode::SUCCESS;
    }

    let dist_dir = resolve_dist_dir(opts.dist_dir.as_deref());
    let pipe_name = opts
        .pipe_name
        .unwrap_or_else(|| DAEMON_PIPE_NAME.to_string());
    let token_path = opts.token_file.unwrap_or_else(default_token_path);

    let forwarder = Arc::new(NamedPipeClient::new(pipe_name, token_path));
    let ui_server = match UiServer::bind(opts.port, dist_dir.clone(), forwarder) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("jarvis-ui: failed to bind local HTTP server: {err}");
            return ExitCode::from(1);
        }
    };
    ui_server.set_auto_exit_on_close(!opts.bridge_only);

    let url = ui_server.url();
    let boot_url = ui_server.boot_url();
    println!("JARVIS_UI_URL={url}");
    println!("JARVIS_UI_BOOT_URL={boot_url}");
    let _ = std::io::stdout().flush();

    if dist_dir.is_none() {
        eprintln!(
            "jarvis-ui: warning: frontend/dist not found; static UI routes will return 404 until built"
        );
    }

    if !opts.bridge_only {
        match launch_desktop_window(&boot_url) {
            Ok(LaunchMethod::EdgeApp(edge_path)) => {
                eprintln!(
                    "jarvis-ui: launched Edge app cockpit ({}) -> {url}",
                    edge_path.display()
                );
            }
            Ok(LaunchMethod::DefaultBrowser) => {
                eprintln!("jarvis-ui: Edge not found; opened system default browser -> {url}");
            }
            Err(err) => {
                eprintln!(
                    "jarvis-ui: failed to launch window ({err}); open JARVIS_UI_BOOT_URL manually"
                );
            }
        }
    }

    if let Err(err) = ui_server.serve_forever() {
        eprintln!("jarvis-ui: server error: {err}");
        return ExitCode::from(1);
    }

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cli_options() {
        let opts = parse_args(vec![
            "--bridge-only".into(),
            "--port".into(),
            "43123".into(),
            "--dist-dir".into(),
            "frontend/dist".into(),
        ])
        .expect("parse args");
        assert!(opts.bridge_only);
        assert_eq!(opts.port, 43123);
        assert_eq!(opts.dist_dir, Some(PathBuf::from("frontend/dist")));
    }

    #[test]
    fn reject_invalid_port() {
        let err = parse_args(vec!["--port".into(), "not-a-number".into()]).unwrap_err();
        assert!(err.contains("invalid --port"));
    }
}
