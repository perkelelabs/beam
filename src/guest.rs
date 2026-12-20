use std::fs;
use std::io::{self, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::auth::{ct_eq, generate_token};
use crate::config::AppConfig;
use crate::desktop::execute_effects_with_app;
use crate::json::{escape_json_str, parse_json};
use crate::protocol::{
    BodyReader, HttpRequestHead, ParseHeadError, SniffedPayload, create_temp_file,
    extract_multipart_boundary, is_single_url, parse_multipart_to_dir, read_request_head,
    sniff_payload,
};
use crate::qr::QrCode;
use crate::server::{finalize_file, unix_now, write_bytes_response, write_json_response};
use crate::state::{DropEvent, DropPolicy, DropState, human_size};
use crate::web::{ICON_SVG, render_guest_html};

const MAX_GUEST_CONNS: usize = 16;
const ALLOWED_FUNNEL_PORTS: [u16; 3] = [443, 8443, 10000];

#[derive(Debug, Clone)]
pub struct GuestConfig {
    pub minutes: u64,
    pub max_files: usize,
    pub max_total_mb: u64,
    pub funnel_port: u16,
    pub path_prefix: String,
    pub save_dir: PathBuf,
    pub convert_heic: bool,
    pub push_to_ledge: bool,
    pub notify: bool,
    pub allow_clipboard: bool,
    pub use_funnel: bool,
    pub svg_path: Option<PathBuf>,
}

impl GuestConfig {
    pub fn from_app(app: &AppConfig) -> Self {
        Self {
            minutes: 15,
            max_files: 20,
            max_total_mb: 500,
            funnel_port: 443,
            path_prefix: "/beam-guest".to_string(),
            save_dir: app.save_dir.clone(),
            convert_heic: app.convert_heic,
            push_to_ledge: app.push_to_ledge,
            notify: app.notify,
            allow_clipboard: false,
            use_funnel: true,
            svg_path: None,
        }
    }

    pub fn normalized_prefix(&self) -> String {
        let trimmed = self.path_prefix.trim().trim_matches('/');
        if trimmed.is_empty() {
            "/beam-guest".to_string()
        } else {
            format!("/{trimmed}")
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.use_funnel && !ALLOWED_FUNNEL_PORTS.contains(&self.funnel_port) {
            return Err(format!(
                "invalid --funnel-port {}; Tailscale Funnel supports 443, 8443, or 10000",
                self.funnel_port
            ));
        }
        if self.max_files == 0 {
            return Err("--max-files must be at least 1".to_string());
        }
        if self.max_total_mb == 0 {
            return Err("--max-mb must be at least 1".to_string());
        }
        Ok(())
    }

    pub fn clamped_minutes(&self) -> u64 {
        self.minutes.clamp(1, 1440)
    }

    pub fn max_total_bytes(&self) -> u64 {
        self.max_total_mb.saturating_mul(1024 * 1024)
    }

    pub fn to_app_config(&self) -> AppConfig {
        AppConfig {
            save_dir: self.save_dir.clone(),
            convert_heic: self.convert_heic,
            copy_image_to_clipboard: self.allow_clipboard,
            copy_text_to_clipboard: self.allow_clipboard,
            push_to_ledge: self.push_to_ledge,
            notify: self.notify,
            max_upload_mb: self.max_total_mb,
            ..AppConfig::default()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuestReject {
    Expired,
    Closed,
    FileLimitReached,
    QuotaExceeded,
}

impl GuestReject {
    pub fn http_status(self) -> (u16, &'static str, &'static str) {
        match self {
            GuestReject::Expired => (410, "Gone", "This drop link has expired."),
            GuestReject::Closed => (410, "Gone", "This drop link is closed."),
            GuestReject::FileLimitReached => (
                413,
                "Payload Too Large",
                "File limit reached for this link.",
            ),
            GuestReject::QuotaExceeded => (
                413,
                "Payload Too Large",
                "Size limit reached for this link.",
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub struct GuestSession {
    pub token: String,
    pub expires_unix: u64,
    pub max_files: usize,
    pub max_total_bytes: u64,
    pub files_received: usize,
    pub bytes_received: u64,
    pub texts_received: usize,
    pub closed: bool,
}

impl GuestSession {
    pub fn new(
        token: String,
        now_unix: u64,
        ttl_secs: u64,
        max_files: usize,
        max_total_bytes: u64,
    ) -> Self {
        Self {
            token,
            expires_unix: now_unix.saturating_add(ttl_secs),
            max_files,
            max_total_bytes,
            files_received: 0,
            bytes_received: 0,
            texts_received: 0,
            closed: false,
        }
    }

    pub fn verify_token(&self, candidate: &str) -> bool {
        !self.token.is_empty() && ct_eq(candidate.as_bytes(), self.token.as_bytes())
    }

    pub fn remaining_seconds(&self, now_unix: u64) -> u64 {
        self.expires_unix.saturating_sub(now_unix)
    }

    pub fn remaining_files(&self) -> usize {
        self.max_files.saturating_sub(self.files_received)
    }

    pub fn remaining_bytes(&self) -> u64 {
        self.max_total_bytes.saturating_sub(self.bytes_received)
    }

    pub fn check_open(&self, now_unix: u64) -> Result<(), GuestReject> {
        if self.closed {
            return Err(GuestReject::Closed);
        }
        if now_unix >= self.expires_unix {
            return Err(GuestReject::Expired);
        }
        Ok(())
    }

    pub fn check_incoming_bytes(&self, now_unix: u64, bytes: u64) -> Result<(), GuestReject> {
        self.check_open(now_unix)?;
        if self.files_received >= self.max_files {
            return Err(GuestReject::FileLimitReached);
        }
        if bytes > self.remaining_bytes() {
            return Err(GuestReject::QuotaExceeded);
        }
        Ok(())
    }

    /// Records received files and returns `true` if the session has reached a limit and closed.
    pub fn record_files(&mut self, count: usize, bytes: u64) -> bool {
        self.files_received = self.files_received.saturating_add(count);
        self.bytes_received = self.bytes_received.saturating_add(bytes);
        if self.files_received >= self.max_files || self.bytes_received >= self.max_total_bytes {
            self.closed = true;
            true
        } else {
            false
        }
    }

    /// Records a received text/URL snippet and returns `true` if the byte quota closed the session.
    pub fn record_text(&mut self, bytes: u64) -> bool {
        self.texts_received = self.texts_received.saturating_add(1);
        self.bytes_received = self.bytes_received.saturating_add(bytes);
        if self.bytes_received >= self.max_total_bytes {
            self.closed = true;
            true
        } else {
            false
        }
    }
}

struct GuestContext {
    config: GuestConfig,
    app_config: AppConfig,
    host_label: String,
    path_prefix: String,
    session: Mutex<GuestSession>,
    drop_state: Mutex<DropState>,
    shutdown: AtomicBool,
    active_conns: AtomicUsize,
}

struct FunnelGuard {
    child: Option<Child>,
    port: u16,
    path_prefix: String,
}

impl FunnelGuard {
    fn start(local_port: u16, funnel_port: u16, path_prefix: &str) -> Result<Self, String> {
        let port_arg = format!("--https={funnel_port}");
        let path_arg = format!("--set-path={path_prefix}");
        let target = format!("http://127.0.0.1:{local_port}");
        let child = Command::new("tailscale")
            .args(["funnel", &port_arg, &path_arg, &target])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to launch tailscale funnel: {e}"))?;
        Ok(Self {
            child: Some(child),
            port: funnel_port,
            path_prefix: path_prefix.to_string(),
        })
    }
}

impl Drop for FunnelGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let port_arg = format!("--https={}", self.port);
        let path_arg = format!("--set-path={}", self.path_prefix);
        let _ = Command::new("tailscale")
            .args(["funnel", &port_arg, &path_arg, "off"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

pub fn run_guest_session(
    cfg: GuestConfig,
    host_label: String,
    public_dns: Option<String>,
) -> Result<(), String> {
    cfg.validate()?;
    fs::create_dir_all(&cfg.save_dir)
        .map_err(|e| format!("cannot create save_dir {}: {e}", cfg.save_dir.display()))?;

    let token_full = generate_token()?;
    let token = token_full[..32].to_string(); // 128-bit secret hex
    let path_prefix = cfg.normalized_prefix();
    let ttl_secs = cfg.clamped_minutes().saturating_mul(60);

    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("failed to bind ephemeral guest port: {e}"))?;
    let local_port = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?
        .port();
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("set_nonblocking: {e}"))?;

    let now = unix_now();
    let session = GuestSession::new(
        token.clone(),
        now,
        ttl_secs,
        cfg.max_files,
        cfg.max_total_bytes(),
    );

    let policy = DropPolicy {
        copy_single_image_to_clipboard: cfg.allow_clipboard,
        copy_text_to_clipboard: cfg.allow_clipboard,
        push_to_ledge: cfg.push_to_ledge,
        notify: cfg.notify,
        ..DropPolicy::default()
    };

    let ctx = Arc::new(GuestContext {
        app_config: cfg.to_app_config(),
        config: cfg.clone(),
        host_label: host_label.clone(),
        path_prefix: path_prefix.clone(),
        session: Mutex::new(session),
        drop_state: Mutex::new(DropState::new(policy)),
        shutdown: AtomicBool::new(false),
        active_conns: AtomicUsize::new(0),
    });

    let _funnel_guard = if cfg.use_funnel {
        let guard = FunnelGuard::start(local_port, cfg.funnel_port, &path_prefix)?;
        // Brief pause so tailscale funnel registers before printing URL/QR.
        thread::sleep(Duration::from_millis(600));
        Some(guard)
    } else {
        None
    };

    let guest_url = if cfg.use_funnel {
        let dns = public_dns
            .as_deref()
            .ok_or("could not detect Tailscale DNS name; use --no-funnel for local testing")?;
        if cfg.funnel_port == 443 {
            format!("https://{dns}{path_prefix}/{token}")
        } else {
            format!("https://{dns}:{}{path_prefix}/{token}", cfg.funnel_port)
        }
    } else {
        format!("http://127.0.0.1:{local_port}/{token}")
    };

    if let Some(ref svg_path) = cfg.svg_path {
        let qr = QrCode::encode(guest_url.as_bytes())?;
        fs::write(svg_path, qr.render_svg(8))
            .map_err(|e| format!("write {}: {e}", svg_path.display()))?;
        println!("Wrote guest QR SVG to {}", svg_path.display());
    }

    println!("=== Beam Guest Drop ({host_label}) ===\n");
    println!("Guest URL:  {guest_url}");
    println!(
        "Limits:     {} min, {} file(s), {} MB total",
        cfg.clamped_minutes(),
        cfg.max_files,
        cfg.max_total_mb
    );
    println!("Save dir:   {}", cfg.save_dir.display());
    if cfg.use_funnel {
        println!(
            "Exposure:   Tailscale Funnel :{}{} (auto-removed on exit)",
            cfg.funnel_port, path_prefix
        );
    } else {
        println!("Exposure:   localhost only (--no-funnel)");
    }
    println!();
    if let Ok(qr) = QrCode::encode(guest_url.as_bytes()) {
        print!("{}", qr.render_terminal_utf8());
    }
    println!("\nWaiting for drops... Press Ctrl+C to close link.");

    let ctx_mon = Arc::clone(&ctx);
    let monitor = thread::spawn(move || {
        while !ctx_mon.shutdown.load(Ordering::SeqCst) {
            let expired_or_closed = {
                let s = ctx_mon.session.lock().unwrap_or_else(|e| e.into_inner());
                s.closed || unix_now() >= s.expires_unix
            };
            if expired_or_closed {
                ctx_mon.shutdown.store(true, Ordering::SeqCst);
                break;
            }
            thread::sleep(Duration::from_millis(250));
        }
    });

    serve_guest_listener(listener, Arc::clone(&ctx));
    ctx.shutdown.store(true, Ordering::SeqCst);
    let _ = monitor.join();

    let (files, bytes, texts) = {
        let s = ctx.session.lock().unwrap_or_else(|e| e.into_inner());
        (s.files_received, s.bytes_received, s.texts_received)
    };
    println!(
        "\nGuest link closed. Received {files} file(s) ({}) and {texts} note(s).",
        human_size(bytes)
    );
    Ok(())
}

fn serve_guest_listener(listener: TcpListener, ctx: Arc<GuestContext>) {
    while !ctx.shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let active = ctx.active_conns.fetch_add(1, Ordering::SeqCst);
                if active >= MAX_GUEST_CONNS {
                    ctx.active_conns.fetch_sub(1, Ordering::SeqCst);
                    let mut s = stream;
                    let _ = write_json_response(
                        &mut s,
                        503,
                        "Service Unavailable",
                        r#"{"error":"busy"}"#,
                    );
                    continue;
                }
                let ctx_clone = Arc::clone(&ctx);
                thread::spawn(move || {
                    struct Guard<'a>(&'a AtomicUsize);
                    impl Drop for Guard<'_> {
                        fn drop(&mut self) {
                            self.0.fetch_sub(1, Ordering::SeqCst);
                        }
                    }
                    let _guard = Guard(&ctx_clone.active_conns);
                    handle_guest_connection(stream, &ctx_clone);
                });
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(100));
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

enum GuestRoute<'a> {
    Icon,
    Page { token: &'a str },
    Upload { token: &'a str },
    Text { token: &'a str },
    NotFound,
}

fn parse_guest_route<'a>(path: &'a str, path_prefix: &str) -> GuestRoute<'a> {
    let stripped = path
        .strip_prefix(path_prefix)
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        .unwrap_or(path);
    let clean = stripped.trim_start_matches('/');
    if clean == "icon.svg" {
        return GuestRoute::Icon;
    }
    let parts: Vec<&str> = clean.split('/').filter(|s| !s.is_empty()).collect();
    match parts.as_slice() {
        [tok] => GuestRoute::Page { token: tok },
        [_, "icon.svg"] => GuestRoute::Icon,
        [tok, "upload"] => GuestRoute::Upload { token: tok },
        [tok, "text"] => GuestRoute::Text { token: tok },
        _ => GuestRoute::NotFound,
    }
}

fn handle_guest_connection(stream: TcpStream, ctx: &GuestContext) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::with_capacity(64 * 1024, stream);

    let head = match read_request_head(&mut reader) {
        Ok(h) => h,
        Err(ParseHeadError::Eof) => return,
        Err(ParseHeadError::TooLarge) => {
            let _ = write_json_response(
                &mut writer,
                431,
                "Request Header Fields Too Large",
                r#"{"error":"headers too large"}"#,
            );
            return;
        }
        Err(ParseHeadError::BadRequest(msg)) => {
            let body = format!(r#"{{"error":{}}}"#, escape_json_str(&msg));
            let _ = write_json_response(&mut writer, 400, "Bad Request", &body);
            return;
        }
        Err(ParseHeadError::Io(_)) => return,
    };

    match (
        head.method.as_str(),
        parse_guest_route(&head.path, &ctx.path_prefix),
    ) {
        ("GET", GuestRoute::Icon) => {
            let _ = write_bytes_response(
                &mut writer,
                200,
                "OK",
                "image/svg+xml",
                ICON_SVG.as_bytes(),
                &[("Cache-Control", "public, max-age=86400")],
            );
        }
        ("GET", GuestRoute::Page { token }) => {
            let now = unix_now();
            let snapshot = {
                let s = ctx.session.lock().unwrap_or_else(|e| e.into_inner());
                if !s.verify_token(token) {
                    Err(None)
                } else if let Err(rej) = s.check_open(now) {
                    Err(Some(rej))
                } else {
                    Ok((
                        s.remaining_seconds(now),
                        s.remaining_files(),
                        s.remaining_bytes(),
                    ))
                }
            };
            match snapshot {
                Ok((rem_secs, rem_files, rem_bytes)) => {
                    let base_path = if ctx.config.use_funnel {
                        ctx.path_prefix.as_str()
                    } else {
                        ""
                    };
                    let html = render_guest_html(
                        &ctx.host_label,
                        token,
                        rem_secs,
                        rem_files,
                        rem_bytes,
                        base_path,
                    );
                    let _ = write_bytes_response(
                        &mut writer,
                        200,
                        "OK",
                        "text/html; charset=utf-8",
                        html.as_bytes(),
                        &[
                            ("Cache-Control", "no-store"),
                            ("X-Content-Type-Options", "nosniff"),
                        ],
                    );
                }
                Err(None) => {
                    let _ = write_json_response(
                        &mut writer,
                        404,
                        "Not Found",
                        r#"{"error":"not found"}"#,
                    );
                }
                Err(Some(rej)) => {
                    let (code, reason, msg) = rej.http_status();
                    let body = format!(r#"{{"error":{}}}"#, escape_json_str(msg));
                    let _ = write_json_response(&mut writer, code, reason, &body);
                }
            }
        }
        ("POST", GuestRoute::Upload { token }) => {
            if !verify_guest_token(ctx, token) {
                let _ =
                    write_json_response(&mut writer, 404, "Not Found", r#"{"error":"not found"}"#);
                return;
            }
            if head.expect_continue {
                let _ = writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
                let _ = writer.flush();
            }
            handle_guest_upload(&head, &mut reader, &mut writer, ctx);
        }
        ("POST", GuestRoute::Text { token }) => {
            if !verify_guest_token(ctx, token) {
                let _ =
                    write_json_response(&mut writer, 404, "Not Found", r#"{"error":"not found"}"#);
                return;
            }
            handle_guest_text(&head, &mut reader, &mut writer, ctx);
        }
        _ => {
            let _ = write_json_response(&mut writer, 404, "Not Found", r#"{"error":"not found"}"#);
        }
    }
}

fn verify_guest_token(ctx: &GuestContext, token: &str) -> bool {
    let s = ctx.session.lock().unwrap_or_else(|e| e.into_inner());
    s.verify_token(token)
}

fn handle_guest_upload(
    head: &HttpRequestHead,
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    ctx: &GuestContext,
) {
    let now = unix_now();
    let (rem_files, rem_bytes) = {
        let s = ctx.session.lock().unwrap_or_else(|e| e.into_inner());
        let expected_len = head.content_length.unwrap_or(0);
        if let Err(rej) = s.check_incoming_bytes(now, expected_len) {
            let (code, reason, msg) = rej.http_status();
            let body = format!(r#"{{"error":{}}}"#, escape_json_str(msg));
            let _ = write_json_response(writer, code, reason, &body);
            return;
        }
        (s.remaining_files(), s.remaining_bytes())
    };

    let body_reader = match BodyReader::from_head(reader, head, rem_bytes) {
        Ok(r) => r,
        Err(msg) => {
            let body = format!(r#"{{"error":{}}}"#, escape_json_str(&msg));
            let _ = write_json_response(writer, 413, "Payload Too Large", &body);
            return;
        }
    };

    let content_type = head.header("content-type");
    let mut received_files = Vec::new();
    let mut received_texts = Vec::new();
    let mut total_bytes: u64 = 0;

    if let Some(boundary) = content_type.and_then(extract_multipart_boundary) {
        let saved_parts =
            match parse_multipart_to_dir(body_reader, &boundary, &ctx.config.save_dir, rem_bytes) {
                Ok(p) => p,
                Err(msg) => {
                    let status = if msg.contains("max size") {
                        (413, "Payload Too Large")
                    } else {
                        (400, "Bad Request")
                    };
                    let body = format!(r#"{{"error":{}}}"#, escape_json_str(&msg));
                    let _ = write_json_response(writer, status.0, status.1, &body);
                    return;
                }
            };

        for part in saved_parts {
            if part.size == 0 {
                let _ = fs::remove_file(&part.temp_path);
                continue;
            }
            if part.meta.filename.is_none()
                && matches!(
                    sniff_payload(&part.prefix, part.meta.content_type.as_deref(), part.size),
                    SniffedPayload::Url | SniffedPayload::Text
                )
            {
                if let Ok(raw) = fs::read_to_string(&part.temp_path) {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() && !trimmed.contains('\0') {
                        received_texts.push(trimmed.to_string());
                        total_bytes = total_bytes.saturating_add(trimmed.len() as u64);
                    }
                }
                let _ = fs::remove_file(&part.temp_path);
                continue;
            }
            if received_files.len() >= rem_files {
                let _ = fs::remove_file(&part.temp_path);
                continue;
            }
            match finalize_file(
                &ctx.app_config,
                &part.temp_path,
                part.meta.filename.as_deref(),
                part.meta.content_type.as_deref(),
                &part.prefix,
                part.size,
                now,
            ) {
                Ok(rf) => {
                    total_bytes = total_bytes.saturating_add(rf.size);
                    received_files.push(rf);
                }
                Err(msg) => {
                    let _ = fs::remove_file(&part.temp_path);
                    let body = format!(r#"{{"error":{}}}"#, escape_json_str(&msg));
                    let _ = write_json_response(writer, 500, "Internal Server Error", &body);
                    return;
                }
            }
        }
    } else {
        let (temp_path, mut file) = match create_temp_file(&ctx.config.save_dir, 0) {
            Ok(x) => x,
            Err(msg) => {
                let body = format!(r#"{{"error":{}}}"#, escape_json_str(&msg));
                let _ = write_json_response(writer, 500, "Internal Server Error", &body);
                return;
            }
        };
        let mut body_reader = body_reader;
        let mut buf = [0u8; 64 * 1024];
        let mut prefix = Vec::with_capacity(64);
        let mut written: u64 = 0;

        loop {
            match body_reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    written = written.saturating_add(n as u64);
                    if written > rem_bytes {
                        drop(file);
                        let _ = fs::remove_file(&temp_path);
                        let _ = write_json_response(
                            writer,
                            413,
                            "Payload Too Large",
                            r#"{"error":"Size limit reached for this link."}"#,
                        );
                        return;
                    }
                    if prefix.len() < 64 {
                        let need = 64 - prefix.len();
                        prefix.extend_from_slice(&buf[..n.min(need)]);
                    }
                    if let Err(e) = file.write_all(&buf[..n]) {
                        drop(file);
                        let _ = fs::remove_file(&temp_path);
                        let body = format!(r#"{{"error":{}}}"#, escape_json_str(&e.to_string()));
                        let _ = write_json_response(writer, 500, "Internal Server Error", &body);
                        return;
                    }
                }
                Err(e) => {
                    drop(file);
                    let _ = fs::remove_file(&temp_path);
                    let status = if e.kind() == io::ErrorKind::FileTooLarge {
                        (413, "Payload Too Large")
                    } else {
                        (400, "Bad Request")
                    };
                    let body = format!(r#"{{"error":{}}}"#, escape_json_str(&e.to_string()));
                    let _ = write_json_response(writer, status.0, status.1, &body);
                    return;
                }
            }
        }
        let _ = file.flush();
        drop(file);

        if written == 0 {
            let _ = fs::remove_file(&temp_path);
            let _ = write_json_response(writer, 400, "Bad Request", r#"{"error":"empty body"}"#);
            return;
        }
        let explicit_name = head
            .header("x-filename")
            .or_else(|| head.query.get("filename").map(String::as_str))
            .and_then(|s| {
                crate::protocol::percent_decode(s)
                    .ok()
                    .or_else(|| Some(s.to_string()))
            });
        match finalize_file(
            &ctx.app_config,
            &temp_path,
            explicit_name.as_deref(),
            content_type,
            &prefix,
            written,
            now,
        ) {
            Ok(rf) => {
                total_bytes = rf.size;
                received_files.push(rf);
            }
            Err(msg) => {
                let _ = fs::remove_file(&temp_path);
                let body = format!(r#"{{"error":{}}}"#, escape_json_str(&msg));
                let _ = write_json_response(writer, 500, "Internal Server Error", &body);
                return;
            }
        }
    }

    if received_files.is_empty() && received_texts.is_empty() {
        let _ = write_json_response(writer, 400, "Bad Request", r#"{"error":"empty upload"}"#);
        return;
    }

    let (files_now, max_files, rem_files_after, rem_bytes_after) = {
        let mut s = ctx.session.lock().unwrap_or_else(|e| e.into_inner());
        let file_bytes: u64 = received_files.iter().map(|f| f.size).sum();
        let text_bytes: u64 = received_texts.iter().map(|t| t.len() as u64).sum();
        if !received_files.is_empty() {
            s.record_files(received_files.len(), file_bytes);
        }
        for _ in &received_texts {
            s.record_text(0);
        }
        if text_bytes > 0 {
            s.bytes_received = s.bytes_received.saturating_add(text_bytes);
            if s.bytes_received >= s.max_total_bytes {
                s.closed = true;
            }
        }
        (
            s.files_received,
            s.max_files,
            s.remaining_files(),
            s.remaining_bytes(),
        )
    };
    let _ = total_bytes;

    for (idx, f) in received_files.iter().enumerate() {
        let slot = files_now.saturating_sub(received_files.len()) + idx + 1;
        println!(
            "[{slot}/{max_files}] {} ({}) -> {}",
            f.filename,
            human_size(f.size),
            f.path.display()
        );
    }

    let mut effects = Vec::new();
    {
        let mut st = ctx.drop_state.lock().unwrap_or_else(|e| e.into_inner());
        if !received_files.is_empty() {
            effects.extend(st.handle(DropEvent::FilesReceived {
                sender: "guest".to_string(),
                received_unix: now,
                files: received_files.clone(),
            }));
        }
        for txt in &received_texts {
            effects.extend(st.handle(DropEvent::TextReceived {
                sender: "guest".to_string(),
                received_unix: now,
                text: txt.clone(),
                is_url: is_single_url(txt),
            }));
        }
    }
    execute_effects_with_app(effects, "Beam (Guest)");

    let files_json: Vec<String> = received_files
        .iter()
        .map(|f| {
            format!(
                r#"{{"filename":{},"size":{},"kind":{}}}"#,
                escape_json_str(&f.filename),
                f.size,
                escape_json_str(f.kind.as_str())
            )
        })
        .collect();
    let body = format!(
        r#"{{"ok":true,"count":{},"remaining_files":{rem_files_after},"remaining_bytes":{rem_bytes_after},"files":[{}]}}"#,
        received_files.len() + received_texts.len(),
        files_json.join(",")
    );
    let _ = write_json_response(writer, 200, "OK", &body);
}

fn handle_guest_text(
    head: &HttpRequestHead,
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    ctx: &GuestContext,
) {
    let now = unix_now();
    let rem_bytes = {
        let s = ctx.session.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(rej) = s.check_open(now) {
            let (code, reason, msg) = rej.http_status();
            let body = format!(r#"{{"error":{}}}"#, escape_json_str(msg));
            let _ = write_json_response(writer, code, reason, &body);
            return;
        }
        s.remaining_bytes().min(256 * 1024)
    };

    let mut body_reader = match BodyReader::from_head(reader, head, rem_bytes) {
        Ok(r) => r,
        Err(msg) => {
            let body = format!(r#"{{"error":{}}}"#, escape_json_str(&msg));
            let _ = write_json_response(writer, 413, "Payload Too Large", &body);
            return;
        }
    };
    let mut raw = String::new();
    if body_reader.read_to_string(&mut raw).is_err() {
        let _ = write_json_response(writer, 400, "Bad Request", r#"{"error":"invalid utf-8"}"#);
        return;
    }

    let is_json = head
        .header("content-type")
        .map(|c| c.to_ascii_lowercase().starts_with("application/json"))
        .unwrap_or(false);
    let text = if is_json {
        match parse_json(&raw)
            .ok()
            .and_then(|v| v.get("text").and_then(|t| t.as_str()).map(str::to_string))
        {
            Some(s) => s,
            None => {
                let _ = write_json_response(
                    writer,
                    400,
                    "Bad Request",
                    r#"{"error":"expected json {\"text\":\"...\"}"}"#,
                );
                return;
            }
        }
    } else {
        raw
    };

    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        let _ = write_json_response(writer, 400, "Bad Request", r#"{"error":"invalid text"}"#);
        return;
    }

    {
        let mut s = ctx.session.lock().unwrap_or_else(|e| e.into_inner());
        s.record_text(trimmed.len() as u64);
    }

    let is_url = is_single_url(trimmed);
    println!("[note] {trimmed}");
    let effects = {
        let mut st = ctx.drop_state.lock().unwrap_or_else(|e| e.into_inner());
        st.handle(DropEvent::TextReceived {
            sender: "guest".to_string(),
            received_unix: now,
            text: trimmed.to_string(),
            is_url,
        })
    };
    execute_effects_with_app(effects, "Beam (Guest)");

    let kind = if is_url { "url" } else { "text" };
    let body = format!(r#"{{"ok":true,"kind":"{kind}"}}"#);
    let _ = write_json_response(writer, 200, "OK", &body);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_session_enforces_token_ttl_and_quotas() {
        let mut s = GuestSession::new("abc123token".to_string(), 1000, 60, 2, 100);
        assert!(s.verify_token("abc123token"));
        assert!(!s.verify_token("wrong"));
        assert_eq!(s.remaining_seconds(1020), 40);
        assert_eq!(s.check_open(1059), Ok(()));
        assert_eq!(s.check_open(1060), Err(GuestReject::Expired));

        assert_eq!(
            s.check_incoming_bytes(1010, 101),
            Err(GuestReject::QuotaExceeded)
        );
        assert!(!s.record_files(1, 40));
        assert_eq!(s.remaining_files(), 1);
        assert_eq!(s.remaining_bytes(), 60);
        assert!(s.record_files(1, 20));
        assert!(s.closed);
        assert_eq!(s.check_open(1010), Err(GuestReject::Closed));
    }

    #[test]
    fn route_parser_handles_prefixed_and_stripped_paths() {
        assert!(matches!(
            parse_guest_route("/tok123", "/beam-guest"),
            GuestRoute::Page { token: "tok123" }
        ));
        assert!(matches!(
            parse_guest_route("/beam-guest/tok123/upload", "/beam-guest"),
            GuestRoute::Upload { token: "tok123" }
        ));
        assert!(matches!(
            parse_guest_route("/tok123/text", "/beam-guest"),
            GuestRoute::Text { token: "tok123" }
        ));
        assert!(matches!(
            parse_guest_route("/api/recent", "/beam-guest"),
            GuestRoute::NotFound
        ));
        assert!(matches!(
            parse_guest_route("/api/outbox", "/beam-guest"),
            GuestRoute::NotFound
        ));
    }

    #[test]
    fn guest_http_isolation_upload_and_expiry() {
        let dir = std::env::temp_dir().join(format!("beam-guest-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let cfg = GuestConfig {
            minutes: 5,
            max_files: 2,
            max_total_mb: 1,
            funnel_port: 443,
            path_prefix: "/beam-guest".to_string(),
            save_dir: dir.clone(),
            convert_heic: false,
            push_to_ledge: false,
            notify: false,
            allow_clipboard: false,
            use_funnel: false,
            svg_path: None,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();

        let now = unix_now();
        let ctx = Arc::new(GuestContext {
            app_config: cfg.to_app_config(),
            config: cfg,
            host_label: "alicebox".to_string(),
            path_prefix: "/beam-guest".to_string(),
            session: Mutex::new(GuestSession::new(
                "secretguesttok".to_string(),
                now,
                300,
                2,
                1024,
            )),
            drop_state: Mutex::new(DropState::new(DropPolicy {
                copy_single_image_to_clipboard: false,
                copy_text_to_clipboard: false,
                push_to_ledge: false,
                notify: false,
                ..Default::default()
            })),
            shutdown: AtomicBool::new(false),
            active_conns: AtomicUsize::new(0),
        });

        let c = Arc::clone(&ctx);
        let srv = thread::spawn(move || serve_guest_listener(listener, c));

        let send = |req: &[u8]| -> String {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(req).unwrap();
            let mut resp = Vec::new();
            s.read_to_end(&mut resp).unwrap();
            String::from_utf8_lossy(&resp).into_owned()
        };

        // 1. Valid guest page
        let r = send(b"GET /secretguesttok HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 200"), "resp={r}");
        assert!(r.contains("Beam to alicebox"));

        // 2. Wrong token and owner APIs return 404
        assert!(send(b"GET /wrongtok HTTP/1.1\r\nHost: x\r\n\r\n").starts_with("HTTP/1.1 404"));
        assert!(send(b"GET /api/recent HTTP/1.1\r\nHost: x\r\n\r\n").starts_with("HTTP/1.1 404"));
        assert!(send(b"GET /api/outbox HTTP/1.1\r\nHost: x\r\n\r\n").starts_with("HTTP/1.1 404"));

        // 3. Upload succeeds and decrements quota
        let jpg = b"\xFF\xD8\xFF\xE0GUEST";
        let mut req = format!(
            "POST /secretguesttok/upload HTTP/1.1\r\nHost: x\r\nX-Filename: hello.jpg\r\nContent-Length: {}\r\n\r\n",
            jpg.len()
        )
        .into_bytes();
        req.extend_from_slice(jpg);
        let r = send(&req);
        assert!(r.starts_with("HTTP/1.1 200"), "resp={r}");
        assert!(r.contains(r#""remaining_files":1"#));
        assert!(dir.join("hello.jpg").is_file());

        // 4. Text note works
        let note = b"https://example.com/guest";
        let mut req = format!(
            "POST /beam-guest/secretguesttok/text HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n",
            note.len()
        )
        .into_bytes();
        req.extend_from_slice(note);
        let r = send(&req);
        assert!(r.starts_with("HTTP/1.1 200"), "resp={r}");

        // 5. Over-quota upload returns 413
        let r = send(
            b"POST /secretguesttok/upload HTTP/1.1\r\nHost: x\r\nContent-Length: 5000\r\n\r\n",
        );
        assert!(r.starts_with("HTTP/1.1 413"), "resp={r}");

        // 6. Expired session returns 410
        {
            let mut s = ctx.session.lock().unwrap();
            s.expires_unix = 1;
        }
        let r = send(b"GET /secretguesttok HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(r.starts_with("HTTP/1.1 410"), "resp={r}");

        ctx.shutdown.store(true, Ordering::SeqCst);
        let _ = srv.join();
        let _ = fs::remove_dir_all(&dir);
    }
}
