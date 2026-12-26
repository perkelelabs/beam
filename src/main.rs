mod auth;
mod config;
mod desktop;
mod guest;
mod json;
mod nan;
mod protocol;
mod qr;
mod server;
mod state;
mod web;

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::auth::AuthConfig;
use crate::config::{AppConfig, config_dir, load_or_create_token, rotate_token};
use crate::desktop::{detect_tailscale_info, open_target};
use crate::guest::{GuestConfig, run_guest_session};
use crate::json::{escape_json_str, parse_json};
use crate::nan::{NAN_SERVICE_NAME, cmd_nan_publish, print_nan_status};
use crate::qr::QrCode;
use crate::server::{ServerContext, run_server};
use crate::state::DropState;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("help");

    let res = match cmd {
        "daemon" | "run" => cmd_daemon(&args[1..]),
        "guest" => cmd_guest(&args[1..]),
        "nan" => cmd_nan(&args[1..]),
        "send" => cmd_send(&args[1..]),
        "status" => cmd_status(),
        "setup" | "qr" => cmd_setup(&args[1..]),
        "token" => cmd_token(&args[1..]),
        "open" => cmd_open(),
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => Err(format!(
            "unknown command: {other}\nRun 'beam help' for usage."
        )),
    };

    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("beam: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn print_usage() {
    println!(
        "\
beam - Fast AirDrop-style receiver for Linux over Tailscale, Funnel, and Wi-Fi Aware

USAGE:
  beam daemon [OPTIONS]         Start the background HTTP receiver
  beam guest [OPTIONS]          Open a temporary guest drop link over Tailscale Funnel
  beam nan status|publish       Inspect or publish Wi-Fi Aware (NAN) service
  beam send <FILE...>           Share local file(s) to your iPhone via the Outbox
  beam status                   Show daemon, Tailscale URL, and configuration status
  beam setup [--svg PATH] [--pair-qr]
                                Print pairing QR code and iOS setup steps
  beam token [--rotate]         Show or rotate the upload secret token
  beam open                     Open the receive directory in Files

DAEMON OPTIONS:
  --bind <ADDR>                 Bind address (default: 127.0.0.1)
  --port <PORT>                 Local port (default: 8771)
  --nan-port <PORT>             Wi-Fi Aware link-local IPv6 port (default: 8772)
  --no-nan                      Disable the Wi-Fi Aware listener
  --save-dir <DIR>              Directory for incoming files (default: ~/Downloads)
  --allowed-user <LOGIN>        Override allowed Tailscale login
  --public-host <HOST>          Override public Tailscale DNS hostname
  --no-heic-convert             Keep .HEIC files instead of converting to .jpg
  --no-clipboard                Do not auto-copy received photo/text to clipboard
  --no-ledge                    Do not push received files to Ledge shelf
  --no-notify                   Disable GNOME desktop notifications

GUEST OPTIONS:
  --minutes <N>                 Link lifetime in minutes (default: 15, max: 1440)
  --max-files <N>               Max files accepted (default: 20)
  --max-mb <N>                  Max total upload size in MB (default: 500)
  --funnel-port <PORT>          Tailscale Funnel HTTPS port (443, 8443, 10000; default: 443)
  --path <PREFIX>               Funnel URL path prefix (default: /beam-guest)
  --save-dir <DIR>              Directory for guest uploads (default: ~/Downloads)
  --clipboard                   Also copy guest text/images to clipboard
  --svg <PATH>                  Save guest QR code as SVG
  --no-funnel                   Run locally on loopback only (testing)
"
    );
}

fn resolve_runtime(mut cfg: AppConfig) -> Result<(AppConfig, String, String, String), String> {
    let token = load_or_create_token(&config_dir())?;
    let ts = detect_tailscale_info();

    if cfg.allowed_user.is_none() {
        cfg.allowed_user = ts.as_ref().map(|t| t.login_name.clone());
    }
    if cfg.public_host.is_none() {
        cfg.public_host = ts.as_ref().map(|t| t.dns_name.clone());
    }

    let (host_label, public_base_url) = if let Some(ref url) = cfg.public_url {
        (hostname_short(), url.trim_end_matches('/').to_string())
    } else if let Some(ref host) = cfg.public_host {
        let short = host.split('.').next().unwrap_or(host).to_string();
        let url = if cfg.port == 443 {
            format!("https://{host}")
        } else {
            format!("https://{host}:{}", cfg.port)
        };
        (short, url)
    } else {
        let short = hostname_short();
        let url = format!("http://{}:{}", cfg.bind, cfg.port);
        (short, url)
    };

    Ok((cfg, token, host_label, public_base_url))
}

fn hostname_short() -> String {
    fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "linux".to_string())
}

fn cmd_daemon(args: &[String]) -> Result<(), String> {
    let mut cfg = AppConfig::load_default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => {
                i += 1;
                cfg.bind = args.get(i).ok_or("--bind requires a value")?.clone();
            }
            "--port" => {
                i += 1;
                cfg.port = args
                    .get(i)
                    .ok_or("--port requires a value")?
                    .parse::<u16>()
                    .map_err(|_| "invalid port")?;
            }
            "--nan-port" => {
                i += 1;
                cfg.nan_port = args
                    .get(i)
                    .ok_or("--nan-port requires a value")?
                    .parse::<u16>()
                    .map_err(|_| "invalid nan port")?;
            }
            "--no-nan" => cfg.nan_enabled = false,
            "--save-dir" => {
                i += 1;
                cfg.save_dir = PathBuf::from(args.get(i).ok_or("--save-dir requires a value")?);
            }
            "--allowed-user" => {
                i += 1;
                cfg.allowed_user = Some(
                    args.get(i)
                        .ok_or("--allowed-user requires a value")?
                        .clone(),
                );
            }
            "--public-host" => {
                i += 1;
                cfg.public_host =
                    Some(args.get(i).ok_or("--public-host requires a value")?.clone());
            }
            "--no-heic-convert" => cfg.convert_heic = false,
            "--no-clipboard" => {
                cfg.copy_image_to_clipboard = false;
                cfg.copy_text_to_clipboard = false;
            }
            "--no-ledge" => cfg.push_to_ledge = false,
            "--no-notify" => cfg.notify = false,
            other => return Err(format!("unknown daemon option: {other}")),
        }
        i += 1;
    }

    let (cfg, token, host_label, public_base_url) = resolve_runtime(cfg)?;
    let policy = cfg.policy();
    let auth = AuthConfig {
        token,
        allowed_user: cfg.allowed_user.clone(),
    };
    let ctx = Arc::new(ServerContext {
        config: cfg,
        auth,
        host_label,
        public_base_url,
        state: Mutex::new(DropState::new(policy)),
        active_conns: AtomicUsize::new(0),
    });

    run_server(ctx)
}

fn cmd_guest(args: &[String]) -> Result<(), String> {
    let app = AppConfig::load_default();
    let mut cfg = GuestConfig::from_app(&app);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--minutes" => {
                i += 1;
                cfg.minutes = args
                    .get(i)
                    .ok_or("--minutes requires a value")?
                    .parse::<u64>()
                    .map_err(|_| "invalid --minutes value")?;
            }
            "--max-files" => {
                i += 1;
                cfg.max_files = args
                    .get(i)
                    .ok_or("--max-files requires a value")?
                    .parse::<usize>()
                    .map_err(|_| "invalid --max-files value")?;
            }
            "--max-mb" => {
                i += 1;
                cfg.max_total_mb = args
                    .get(i)
                    .ok_or("--max-mb requires a value")?
                    .parse::<u64>()
                    .map_err(|_| "invalid --max-mb value")?;
            }
            "--funnel-port" => {
                i += 1;
                cfg.funnel_port = args
                    .get(i)
                    .ok_or("--funnel-port requires a value")?
                    .parse::<u16>()
                    .map_err(|_| "invalid --funnel-port value")?;
            }
            "--path" => {
                i += 1;
                cfg.path_prefix = args.get(i).ok_or("--path requires a value")?.clone();
            }
            "--save-dir" => {
                i += 1;
                cfg.save_dir = PathBuf::from(args.get(i).ok_or("--save-dir requires a value")?);
            }
            "--clipboard" => cfg.allow_clipboard = true,
            "--svg" => {
                i += 1;
                cfg.svg_path = Some(PathBuf::from(args.get(i).ok_or("--svg requires a path")?));
            }
            "--no-funnel" => cfg.use_funnel = false,
            other => return Err(format!("unknown guest option: {other}")),
        }
        i += 1;
    }

    let ts = detect_tailscale_info();
    let public_dns = app
        .public_host
        .clone()
        .or_else(|| ts.as_ref().map(|t| t.dns_name.clone()));
    let host_label = public_dns
        .as_deref()
        .and_then(|h| h.split('.').next())
        .map(str::to_string)
        .unwrap_or_else(hostname_short);

    run_guest_session(cfg, host_label, public_dns)
}

fn cmd_nan(args: &[String]) -> Result<(), String> {
    let (cfg, _, host_label, _) = resolve_runtime(AppConfig::load_default())?;
    let sub = args.first().map(String::as_str).unwrap_or("status");
    match sub {
        "status" => {
            print_nan_status(cfg.nan_enabled, cfg.nan_port, &host_label);
            Ok(())
        }
        "publish" => cmd_nan_publish(&args[1..], cfg.nan_port, &host_label),
        other => Err(format!(
            "unknown nan subcommand: {other}\nUsage: beam nan [status|publish]"
        )),
    }
}

fn cmd_send(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("usage: beam send <FILE...>".to_string());
    }
    let (cfg, token, _, public_base_url) = resolve_runtime(AppConfig::load_default())?;

    for raw in args {
        let canon = fs::canonicalize(raw).map_err(|e| format!("cannot open '{raw}': {e}"))?;
        if !canon.is_file() {
            return Err(format!("not a regular file: {}", canon.display()));
        }
        let body = format!(
            r#"{{"path":{}}}"#,
            escape_json_str(&canon.to_string_lossy())
        );
        let resp = local_http_request(
            &cfg.bind,
            cfg.port,
            "POST",
            "/api/outbox",
            &token,
            Some(("application/json", body.as_bytes())),
        )?;
        if !resp.status_line.contains(" 200 ") {
            return Err(format!(
                "daemon rejected outbox file ({}): {}",
                resp.status_line, resp.body
            ));
        }
        let parsed = parse_json(&resp.body).ok();
        let url = parsed
            .as_ref()
            .and_then(|v| v.get("url"))
            .and_then(|u| u.as_str())
            .unwrap_or(&public_base_url);
        println!("Queued: {} -> {url}", canon.display());
    }
    if cfg.public_url.is_some() {
        println!(
            "Open the Beam app or {public_base_url}/?token={token} on your iPhone to download."
        );
    } else {
        println!("Open Beam or {public_base_url}/ on your iPhone to download.");
    }
    Ok(())
}

fn cmd_status() -> Result<(), String> {
    let (cfg, token, host_label, public_base_url) = resolve_runtime(AppConfig::load_default())?;
    let beam_url = format!("{public_base_url}/beam/{token}");

    println!("Host:          {host_label}");
    println!("Web App URL:   {public_base_url}/");
    println!("Beam URL:      {beam_url}");
    if cfg.nan_enabled {
        println!("Wi-Fi Aware:   [::]:{} ({NAN_SERVICE_NAME})", cfg.nan_port);
    } else {
        println!("Wi-Fi Aware:   disabled");
    }
    println!("Save dir:      {}", cfg.save_dir.display());
    println!(
        "Allowed user:  {}",
        cfg.allowed_user.as_deref().unwrap_or("<token-only>")
    );

    match local_http_request(&cfg.bind, cfg.port, "GET", "/api/status", &token, None) {
        Ok(resp) if resp.status_line.contains(" 200 ") => {
            println!("Daemon:        running on {}:{}", cfg.bind, cfg.port);
            if let Ok(v) = parse_json(&resp.body) {
                let rec = v.get("recent_count").and_then(|x| x.as_u64()).unwrap_or(0);
                let out = v.get("outbox_count").and_then(|x| x.as_u64()).unwrap_or(0);
                println!("Session:       {rec} recent drop(s), {out} outbox file(s)");
            }
        }
        _ => {
            println!(
                "Daemon:        not running (start with: systemctl --user start beam.service)"
            );
        }
    }
    Ok(())
}

fn cmd_setup(args: &[String]) -> Result<(), String> {
    let mut svg_path: Option<String> = None;
    let mut pair_qr = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--svg" => {
                i += 1;
                svg_path = Some(args.get(i).ok_or("--svg requires a path")?.clone());
            }
            "--pair-qr" => pair_qr = true,
            other => return Err(format!("unknown setup option: {other}")),
        }
        i += 1;
    }

    let (cfg, token, host_label, public_base_url) = resolve_runtime(AppConfig::load_default())?;
    let pair_qr = pair_qr || cfg.public_url.is_some();
    let web_url = format!("{public_base_url}/");
    let beam_url = format!("{public_base_url}/beam/{token}");
    let qr_payload = if pair_qr {
        format!(
            "beam://pair?url={}&token={}&name={}",
            percent_encode(&public_base_url),
            percent_encode(&token),
            percent_encode(&host_label),
        )
    } else {
        web_url.clone()
    };

    let qr = QrCode::encode(qr_payload.as_bytes())?;

    if let Some(path) = svg_path {
        fs::write(&path, qr.render_svg(8)).map_err(|e| format!("write {path}: {e}"))?;
        println!("Wrote QR SVG to {path}");
        return Ok(());
    }

    println!("=== Beam Setup ({host_label}) ===\n");
    if pair_qr {
        println!("1. Scan with the Beam iOS app (instant pairing with embedded token):");
        println!("   (contains secret token; do not share this QR code)\n");
    } else {
        println!("1. Scan with the Beam iOS app (Tailscale auto-pair) or iPhone Camera (Web App):");
        println!("   {web_url}\n");
    }
    print!("{}", qr.render_terminal_utf8());
    if cfg.public_url.is_some() {
        println!(
            "\n   Note: public_url is set, so --pair-qr is enabled by default (bare HTTP needs a token)."
        );
        println!("   Safari URL: {public_base_url}/?token={token}");
    } else {
        println!("\n   Tip: run 'beam setup --pair-qr' if pairing without Tailscale user headers.");
    }
    println!("\n2. Native Beam iOS App + Share Sheet:");
    println!("   - Build and install ios/ from Xcode on your Mac (see ios/README.md)");
    println!("   - Scan the QR code above in Beam -> Settings");
    println!("   - Use Photos / Safari / Files -> Share -> Beam (no Shortcuts required)");
    println!("\n3. Guest drops (friends without Beam app):");
    println!("   - Run 'beam guest' to open a temporary Tailscale Funnel drop link with QR code");
    println!("\n4. Wi-Fi Aware (offline P2P):");
    println!("   - Run 'beam nan status' to inspect hardware and supplicant readiness");
    println!("\n5. Optional Apple Shortcuts fallback (POST /beam/<token>):");
    println!("   Endpoint URL: {beam_url}");
    println!("   - Create a Shortcut named 'Beam' with 'Show in Share Sheet' enabled");
    println!(
        "   - Repeat with Each (Shortcut Input) -> Get Contents of URL (POST, File = Repeat Item)"
    );
    println!("\nIncoming files land in: {}", cfg.save_dir.display());
    Ok(())
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            other => {
                use std::fmt::Write;
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

fn cmd_token(args: &[String]) -> Result<(), String> {
    let dir = config_dir();
    if args.first().map(String::as_str) == Some("--rotate") {
        let tok = rotate_token(&dir)?;
        println!("{tok}");
        eprintln!("Rotated token. Restart daemon: systemctl --user restart beam.service");
        return Ok(());
    }
    let tok = load_or_create_token(&dir)?;
    println!("{tok}");
    Ok(())
}

fn cmd_open() -> Result<(), String> {
    let cfg = AppConfig::load_default();
    fs::create_dir_all(&cfg.save_dir)
        .map_err(|e| format!("mkdir {}: {e}", cfg.save_dir.display()))?;
    open_target(&cfg.save_dir.to_string_lossy());
    Ok(())
}

struct SimpleResponse {
    status_line: String,
    body: String,
}

fn local_http_request(
    bind: &str,
    port: u16,
    method: &str,
    path: &str,
    token: &str,
    body: Option<(&str, &[u8])>,
) -> Result<SimpleResponse, String> {
    let connect_host = match bind {
        "0.0.0.0" | "::" => "127.0.0.1",
        other => other,
    };
    let mut stream = TcpStream::connect((connect_host, port))
        .map_err(|e| format!("cannot connect to beam daemon at {connect_host}:{port}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {connect_host}:{port}\r\nX-Beam-Token: {token}\r\nConnection: close\r\n"
    );
    if let Some((ct, bytes)) = body {
        req.push_str(&format!(
            "Content-Type: {ct}\r\nContent-Length: {}\r\n\r\n",
            bytes.len()
        ));
        stream
            .write_all(req.as_bytes())
            .and_then(|_| stream.write_all(bytes))
            .map_err(|e| format!("write request: {e}"))?;
    } else {
        req.push_str("\r\n");
        stream
            .write_all(req.as_bytes())
            .map_err(|e| format!("write request: {e}"))?;
    }
    let _ = stream.flush();

    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("read response: {e}"))?;

    let (head, resp_body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status_line = head.lines().next().unwrap_or("").to_string();
    Ok(SimpleResponse {
        status_line,
        body: resp_body.to_string(),
    })
}
