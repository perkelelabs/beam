use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::auth::{AuthConfig, AuthDecision, AuthInput, evaluate_auth, generate_token};
use crate::config::AppConfig;
use crate::desktop::{convert_heic_to_jpeg, execute_effects};
use crate::json::{escape_json_str, parse_json};
use crate::nan::{NAN_SERVICE_NAME, is_nan_peer_allowed};
use crate::protocol::{
    BodyReader, HttpRequestHead, ParseHeadError, SniffedPayload, create_temp_file,
    extract_multipart_boundary, is_single_url, mime_from_extension, parse_multipart_to_dir,
    read_request_head, reserve_unique_path, sanitize_filename, sniff_payload,
};
use crate::state::{DropEvent, DropState, OutboxItem, ReceivedFile, classify_file_kind};
use crate::web::{ICON_SVG, render_index_html};

const MAX_CONCURRENT_CONNS: usize = 32;

pub struct ServerContext {
    pub config: AppConfig,
    pub auth: AuthConfig,
    pub host_label: String,
    pub public_base_url: String,
    pub state: Mutex<DropState>,
    pub active_conns: AtomicUsize,
}

impl ServerContext {
    pub fn beam_url(&self) -> String {
        format!("{}/beam/{}", self.public_base_url, self.auth.token)
    }

    pub fn shortcut_url(&self) -> String {
        self.beam_url()
    }
}

pub fn run_server(ctx: Arc<ServerContext>) -> Result<(), String> {
    fs::create_dir_all(&ctx.config.save_dir).map_err(|e| {
        format!(
            "cannot create save_dir {}: {e}",
            ctx.config.save_dir.display()
        )
    })?;

    let addr = format!("{}:{}", ctx.config.bind, ctx.config.port);
    let listener = TcpListener::bind(&addr).map_err(|e| format!("failed to bind {addr}: {e}"))?;

    eprintln!(
        "beam listening on http://{addr} (public: {}, save_dir: {}, allowed_user: {})",
        ctx.public_base_url,
        ctx.config.save_dir.display(),
        ctx.auth.allowed_user.as_deref().unwrap_or("<token-only>")
    );

    if ctx.config.nan_enabled {
        let nan_addr = format!("[::]:{}", ctx.config.nan_port);
        match TcpListener::bind(&nan_addr) {
            Ok(nan_listener) => {
                eprintln!(
                    "beam Wi-Fi Aware (NAN) listening on http://{nan_addr} (service: {NAN_SERVICE_NAME}, link-local + token only)"
                );
                let nan_ctx = Arc::clone(&ctx);
                thread::spawn(move || {
                    let _ = serve_listener_with_filter(nan_listener, nan_ctx, true);
                });
            }
            Err(e) => {
                eprintln!(
                    "beam warning: could not bind Wi-Fi Aware listener on {nan_addr}: {e} (continuing with Tailscale listener only)"
                );
            }
        }
    }

    serve_listener_with_filter(listener, ctx, false)
}

pub fn serve_listener_with_filter(
    listener: TcpListener,
    ctx: Arc<ServerContext>,
    nan_peer_filter: bool,
) -> Result<(), String> {
    for stream in listener.incoming() {
        let stream = match stream {
            Ok(s) => s,
            Err(e) => {
                eprintln!("accept error: {e}");
                continue;
            }
        };
        if nan_peer_filter
            && let Ok(peer) = stream.peer_addr()
            && !is_nan_peer_allowed(peer.ip())
        {
            continue;
        }
        let active = ctx.active_conns.fetch_add(1, Ordering::SeqCst);
        if active >= MAX_CONCURRENT_CONNS {
            ctx.active_conns.fetch_sub(1, Ordering::SeqCst);
            let mut s = stream;
            let _ = write_json_response(&mut s, 503, "Service Unavailable", r#"{"error":"busy"}"#);
            continue;
        }
        let ctx_clone = Arc::clone(&ctx);
        thread::spawn(move || {
            let _guard = ConnGuard(&ctx_clone.active_conns);
            handle_connection(stream, &ctx_clone);
        });
    }
    Ok(())
}

struct ConnGuard<'a>(&'a AtomicUsize);

impl Drop for ConnGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn handle_connection(stream: TcpStream, ctx: &ServerContext) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let peer_ip = stream.peer_addr().ok().map(|addr| addr.ip());
    let local_ip = stream.local_addr().ok().map(|addr| addr.ip());
    let peer_is_loopback = peer_ip.map(|ip| ip.is_loopback()).unwrap_or(false);
    let peer_is_local = match (peer_ip, local_ip) {
        (Some(peer), Some(local)) => is_local_outbox_peer(peer, local),
        (Some(peer), None) => peer.is_loopback(),
        _ => false,
    };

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

    if head.method == "GET" && head.path == "/health" {
        let _ = write_json_response(&mut writer, 200, "OK", r#"{"ok":true}"#);
        return;
    }

    if head.method == "GET" && head.path == "/icon.svg" {
        let _ = write_bytes_response(
            &mut writer,
            200,
            "OK",
            "image/svg+xml",
            ICON_SVG.as_bytes(),
            &[("Cache-Control", "public, max-age=86400")],
        );
        return;
    }

    let (route_path, path_token) = split_upload_token(&head.path);
    let is_mutation = matches!(head.method.as_str(), "POST" | "PUT" | "DELETE");

    let auth_decision = evaluate_auth(
        &ctx.auth,
        &AuthInput {
            tailscale_user: if peer_is_loopback {
                head.header("tailscale-user-login")
            } else {
                None
            },
            bearer_token: head.bearer_token(),
            header_token: head
                .header("x-beam-token")
                .or_else(|| head.header("x-drop-token")),
            path_token,
            query_token: head.query.get("token").map(String::as_str),
            is_mutation,
        },
    );

    let identity = match auth_decision {
        AuthDecision::Allowed { identity } => identity,
        AuthDecision::Unauthorized => {
            let _ = write_json_response(
                &mut writer,
                401,
                "Unauthorized",
                r#"{"error":"unauthorized"}"#,
            );
            return;
        }
        AuthDecision::Forbidden => {
            let _ = write_json_response(&mut writer, 403, "Forbidden", r#"{"error":"forbidden"}"#);
            return;
        }
    };

    match (head.method.as_str(), route_path) {
        ("GET", "/") => {
            let display_dir = display_save_dir(&ctx.config.save_dir);
            let html = render_index_html(
                &ctx.host_label,
                &ctx.shortcut_url(),
                &ctx.auth.token,
                &display_dir,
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
        ("GET", "/api/status") => {
            let (recent_count, outbox_count) = {
                let st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                (st.recent().len(), st.outbox().len())
            };
            let body = format!(
                r#"{{"ok":true,"host":{},"port":{},"url":{},"token":{},"beam_url":{},"shortcut_url":{},"save_dir":{},"allowed_user":{},"convert_heic":{},"push_to_ledge":{},"nan_enabled":{},"nan_port":{},"nan_service":{},"recent_count":{recent_count},"outbox_count":{outbox_count}}}"#,
                escape_json_str(&ctx.host_label),
                ctx.config.port,
                escape_json_str(&ctx.public_base_url),
                escape_json_str(&ctx.auth.token),
                escape_json_str(&ctx.beam_url()),
                escape_json_str(&ctx.shortcut_url()),
                escape_json_str(&ctx.config.save_dir.to_string_lossy()),
                ctx.auth
                    .allowed_user
                    .as_deref()
                    .map(escape_json_str)
                    .unwrap_or_else(|| "null".to_string()),
                ctx.config.convert_heic,
                ctx.config.push_to_ledge,
                ctx.config.nan_enabled,
                ctx.config.nan_port,
                escape_json_str(NAN_SERVICE_NAME),
            );
            let _ = write_json_response(&mut writer, 200, "OK", &body);
        }
        ("GET", "/api/recent") => {
            let body = {
                let st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                let mut parts = Vec::with_capacity(st.recent().len());
                for item in st.recent() {
                    parts.push(format!(
                        r#"{{"id":{},"kind":{},"title":{},"size":{},"sender":{},"received_unix":{}}}"#,
                        item.id,
                        escape_json_str(item.kind.as_str()),
                        escape_json_str(&item.title),
                        item.size,
                        escape_json_str(&item.sender),
                        item.received_unix,
                    ));
                }
                format!("[{}]", parts.join(","))
            };
            let _ = write_json_response(&mut writer, 200, "OK", &body);
        }
        ("GET", "/api/outbox") => {
            let body = {
                let st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                let mut parts = Vec::with_capacity(st.outbox().len());
                for item in st.outbox() {
                    parts.push(format!(
                        r#"{{"id":{},"filename":{},"size":{},"mime":{},"created_unix":{}}}"#,
                        escape_json_str(&item.id),
                        escape_json_str(&item.filename),
                        item.size,
                        escape_json_str(&item.mime),
                        item.created_unix,
                    ));
                }
                format!("[{}]", parts.join(","))
            };
            let _ = write_json_response(&mut writer, 200, "OK", &body);
        }
        ("GET" | "HEAD", p) if p.starts_with("/outbox/") => {
            let id = &p["/outbox/".len()..];
            let item = {
                let st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                st.find_outbox(id).cloned()
            };
            let Some(item) = item else {
                let _ =
                    write_json_response(&mut writer, 404, "Not Found", r#"{"error":"not found"}"#);
                return;
            };
            serve_outbox_file(&mut writer, &item, head.method == "HEAD");
        }
        ("POST", "/beam" | "/drop") => {
            if head.expect_continue {
                let _ = writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
                let _ = writer.flush();
            }
            handle_drop(&head, &mut reader, &mut writer, ctx, &identity);
        }
        ("POST", "/api/text") => {
            if head.expect_continue {
                let _ = writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
                let _ = writer.flush();
            }
            handle_text_drop(&head, &mut reader, &mut writer, ctx, &identity);
        }
        ("POST", "/api/outbox") => {
            handle_outbox_add(&head, &mut reader, &mut writer, ctx, peer_is_local);
        }
        ("DELETE", p) if p.starts_with("/api/outbox/") => {
            let id = p["/api/outbox/".len()..].to_string();
            let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            st.handle(DropEvent::OutboxRemoved { id });
            let _ = write_json_response(&mut writer, 200, "OK", r#"{"ok":true}"#);
        }
        _ => {
            let _ = write_json_response(&mut writer, 404, "Not Found", r#"{"error":"not found"}"#);
        }
    }
}

fn split_upload_token(path: &str) -> (&str, Option<&str>) {
    for prefix in ["/beam/", "/drop/"] {
        if let Some(rest) = path.strip_prefix(prefix)
            && !rest.is_empty()
            && !rest.contains('/')
        {
            return ("/beam", Some(rest));
        }
    }
    (path, None)
}

fn handle_drop(
    head: &HttpRequestHead,
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    ctx: &ServerContext,
    identity: &str,
) {
    let max_bytes = ctx.config.max_upload_bytes();
    let body_reader = match BodyReader::from_head(reader, head, max_bytes) {
        Ok(r) => r,
        Err(msg) => {
            let body = format!(r#"{{"error":{}}}"#, escape_json_str(&msg));
            let _ = write_json_response(writer, 413, "Payload Too Large", &body);
            return;
        }
    };

    let now = unix_now();
    let content_type = head.header("content-type");

    if let Some(boundary) = content_type.and_then(extract_multipart_boundary) {
        let saved_parts =
            match parse_multipart_to_dir(body_reader, &boundary, &ctx.config.save_dir, max_bytes) {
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

        let mut received_files = Vec::new();
        let mut received_texts = Vec::new();

        for part in saved_parts {
            if part.size == 0 {
                let _ = fs::remove_file(&part.temp_path);
                continue;
            }
            let is_text_field = part.meta.filename.is_none()
                && matches!(
                    part.meta.field_name.to_ascii_lowercase().as_str(),
                    "text" | "url" | "note" | "clipboard"
                );
            if is_text_field && part.size <= 64 * 1024 {
                if let Ok(raw) = fs::read_to_string(&part.temp_path) {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() && !trimmed.contains('\0') {
                        received_texts.push(trimmed.to_string());
                    }
                }
                let _ = fs::remove_file(&part.temp_path);
                continue;
            }

            // If no filename and looks like plain text/URL, treat as text drop
            if part.meta.filename.is_none() {
                match sniff_payload(&part.prefix, part.meta.content_type.as_deref(), part.size) {
                    SniffedPayload::Url | SniffedPayload::Text => {
                        if let Ok(raw) = fs::read_to_string(&part.temp_path) {
                            let trimmed = raw.trim();
                            if !trimmed.is_empty() && !trimmed.contains('\0') {
                                received_texts.push(trimmed.to_string());
                                let _ = fs::remove_file(&part.temp_path);
                                continue;
                            }
                        }
                    }
                    SniffedPayload::Binary { .. } => {}
                }
            }

            match finalize_file(
                &ctx.config,
                &part.temp_path,
                part.meta.filename.as_deref(),
                part.meta.content_type.as_deref(),
                &part.prefix,
                part.size,
                now,
            ) {
                Ok(rf) => received_files.push(rf),
                Err(msg) => {
                    let _ = fs::remove_file(&part.temp_path);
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

        let mut effects = Vec::new();
        {
            let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            if !received_files.is_empty() {
                effects.extend(st.handle(DropEvent::FilesReceived {
                    sender: identity.to_string(),
                    received_unix: now,
                    files: received_files.clone(),
                }));
            }
            for txt in &received_texts {
                effects.extend(st.handle(DropEvent::TextReceived {
                    sender: identity.to_string(),
                    received_unix: now,
                    text: txt.clone(),
                    is_url: is_single_url(txt),
                }));
            }
        }
        execute_effects(effects);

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
            r#"{{"ok":true,"count":{},"files":[{}]}}"#,
            received_files.len() + received_texts.len(),
            files_json.join(",")
        );
        let _ = write_json_response(writer, 200, "OK", &body);
        return;
    }

    // Raw binary or text POST (e.g. iOS Shortcuts Request Body: File)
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
    let mut total_size: u64 = 0;

    loop {
        match body_reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total_size = total_size.saturating_add(n as u64);
                if total_size > max_bytes {
                    drop(file);
                    let _ = fs::remove_file(&temp_path);
                    let _ = write_json_response(
                        writer,
                        413,
                        "Payload Too Large",
                        r#"{"error":"payload exceeds max size"}"#,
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

    if total_size == 0 {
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

    if explicit_name.is_none() {
        match sniff_payload(&prefix, content_type, total_size) {
            SniffedPayload::Url | SniffedPayload::Text => {
                if let Ok(raw) = fs::read_to_string(&temp_path) {
                    let trimmed = raw.trim();
                    if !trimmed.is_empty() && !trimmed.contains('\0') {
                        let _ = fs::remove_file(&temp_path);
                        let is_url = is_single_url(trimmed);
                        let effects = {
                            let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                            st.handle(DropEvent::TextReceived {
                                sender: identity.to_string(),
                                received_unix: now,
                                text: trimmed.to_string(),
                                is_url,
                            })
                        };
                        execute_effects(effects);
                        let kind = if is_url { "url" } else { "text" };
                        let body = format!(r#"{{"ok":true,"kind":"{kind}"}}"#);
                        let _ = write_json_response(writer, 200, "OK", &body);
                        return;
                    }
                }
            }
            SniffedPayload::Binary { .. } => {}
        }
    }

    match finalize_file(
        &ctx.config,
        &temp_path,
        explicit_name.as_deref(),
        content_type,
        &prefix,
        total_size,
        now,
    ) {
        Ok(rf) => {
            let effects = {
                let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                st.handle(DropEvent::FilesReceived {
                    sender: identity.to_string(),
                    received_unix: now,
                    files: vec![rf.clone()],
                })
            };
            execute_effects(effects);
            let body = format!(
                r#"{{"ok":true,"count":1,"files":[{{"filename":{},"size":{},"kind":{}}}]}}"#,
                escape_json_str(&rf.filename),
                rf.size,
                escape_json_str(rf.kind.as_str())
            );
            let _ = write_json_response(writer, 200, "OK", &body);
        }
        Err(msg) => {
            let _ = fs::remove_file(&temp_path);
            let body = format!(r#"{{"error":{}}}"#, escape_json_str(&msg));
            let _ = write_json_response(writer, 500, "Internal Server Error", &body);
        }
    }
}

pub(crate) fn finalize_file(
    cfg: &AppConfig,
    temp_path: &Path,
    explicit_name: Option<&str>,
    content_type: Option<&str>,
    prefix: &[u8],
    raw_size: u64,
    now_unix: u64,
) -> Result<ReceivedFile, String> {
    let sniffed = sniff_payload(prefix, content_type, raw_size);
    let (sniffed_ext, sniffed_mime) = match sniffed {
        SniffedPayload::Binary { ext, mime } => (ext, mime),
        SniffedPayload::Url | SniffedPayload::Text => ("txt", "text/plain; charset=utf-8"),
    };

    let desired_name = match explicit_name.and_then(sanitize_filename) {
        Some(mut name) => {
            // If filename lacks an extension, append sniffed extension.
            if !name.contains('.') && sniffed_ext != "bin" {
                name.push('.');
                name.push_str(sniffed_ext);
            }
            name
        }
        None => {
            let prefix_label = match sniffed_ext {
                "jpg" | "png" | "heic" | "webp" | "gif" | "avif" => "photo",
                "mov" | "mp4" => "video",
                _ => "drop",
            };
            format!(
                "{prefix_label}_{}.{sniffed_ext}",
                format_local_timestamp(now_unix)
            )
        }
    };

    let ext_lower = Path::new(&desired_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| sniffed_ext.to_string());

    let is_heic = ext_lower == "heic" || ext_lower == "heif" || sniffed_ext == "heic";

    if is_heic && cfg.convert_heic {
        let stem = Path::new(&desired_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("photo");
        let jpg_name = format!("{stem}.jpg");
        let (conv_tmp, conv_file) = create_temp_file(&cfg.save_dir, 999)?;
        drop(conv_file);
        if convert_heic_to_jpeg(temp_path, &conv_tmp) {
            let jpg_path = reserve_unique_path(&cfg.save_dir, &jpg_name)?;
            if fs::rename(&conv_tmp, &jpg_path).is_ok() {
                let _ = fs::remove_file(temp_path);
                let _ = fs::set_permissions(&jpg_path, fs::Permissions::from_mode(0o600));
                let size = fs::metadata(&jpg_path).map(|m| m.len()).unwrap_or(raw_size);
                let filename = jpg_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&jpg_name)
                    .to_string();
                return Ok(ReceivedFile {
                    filename,
                    path: jpg_path,
                    size,
                    mime: "image/jpeg".to_string(),
                    kind: classify_file_kind("jpg", "image/jpeg"),
                });
            }
            let _ = fs::remove_file(&jpg_path);
        }
        let _ = fs::remove_file(&conv_tmp);
    }

    let final_path = reserve_unique_path(&cfg.save_dir, &desired_name)?;
    fs::rename(temp_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&final_path);
        format!("rename to {}: {e}", final_path.display())
    })?;
    let _ = fs::set_permissions(&final_path, fs::Permissions::from_mode(0o600));
    let filename = final_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&desired_name)
        .to_string();
    let mime = if sniffed_mime != "application/octet-stream" {
        sniffed_mime.to_string()
    } else {
        mime_from_extension(&ext_lower).to_string()
    };
    let kind = classify_file_kind(&ext_lower, &mime);
    Ok(ReceivedFile {
        filename,
        path: final_path,
        size: raw_size,
        mime,
        kind,
    })
}

fn handle_text_drop(
    head: &HttpRequestHead,
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    ctx: &ServerContext,
    identity: &str,
) {
    let mut body_reader = match BodyReader::from_head(reader, head, 256 * 1024) {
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

    let is_url = is_single_url(trimmed);
    let effects = {
        let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        st.handle(DropEvent::TextReceived {
            sender: identity.to_string(),
            received_unix: unix_now(),
            text: trimmed.to_string(),
            is_url,
        })
    };
    execute_effects(effects);

    let kind = if is_url { "url" } else { "text" };
    let body = format!(r#"{{"ok":true,"kind":"{kind}"}}"#);
    let _ = write_json_response(writer, 200, "OK", &body);
}

fn is_local_outbox_peer(peer_ip: std::net::IpAddr, local_ip: std::net::IpAddr) -> bool {
    peer_ip.is_loopback() || peer_ip == local_ip
}

fn handle_outbox_add(
    head: &HttpRequestHead,
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    ctx: &ServerContext,
    peer_is_local: bool,
) {
    // Only allow local CLI (local peer and no Tailscale/reverse-proxy headers) to register local paths into outbox.
    if !peer_is_local
        || head.header("tailscale-user-login").is_some()
        || head.header("x-forwarded-for").is_some()
        || head.header("tailscale-caps").is_some()
    {
        let _ = write_json_response(
            writer,
            403,
            "Forbidden",
            r#"{"error":"outbox add is local-only"}"#,
        );
        return;
    }

    let mut body_reader = match BodyReader::from_head(reader, head, 64 * 1024) {
        Ok(r) => r,
        Err(msg) => {
            let body = format!(r#"{{"error":{}}}"#, escape_json_str(&msg));
            let _ = write_json_response(writer, 400, "Bad Request", &body);
            return;
        }
    };
    let mut raw = String::new();
    if body_reader.read_to_string(&mut raw).is_err() {
        let _ = write_json_response(writer, 400, "Bad Request", r#"{"error":"invalid body"}"#);
        return;
    }
    let path_str = match parse_json(&raw)
        .ok()
        .and_then(|v| v.get("path").and_then(|p| p.as_str()).map(str::to_string))
    {
        Some(p) => p,
        None => {
            let _ = write_json_response(
                writer,
                400,
                "Bad Request",
                r#"{"error":"missing path field"}"#,
            );
            return;
        }
    };
    let canon = match fs::canonicalize(PathBuf::from(&path_str)) {
        Ok(p) if p.is_file() => p,
        _ => {
            let _ = write_json_response(
                writer,
                400,
                "Bad Request",
                r#"{"error":"file does not exist"}"#,
            );
            return;
        }
    };
    let meta = match fs::metadata(&canon) {
        Ok(m) => m,
        Err(_) => {
            let _ = write_json_response(
                writer,
                500,
                "Internal Server Error",
                r#"{"error":"stat failed"}"#,
            );
            return;
        }
    };
    let filename = canon
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file.bin")
        .to_string();
    let mime = canon
        .extension()
        .and_then(|e| e.to_str())
        .map(mime_from_extension)
        .unwrap_or("application/octet-stream")
        .to_string();
    let id = generate_token()
        .map(|t| t[..16].to_string())
        .unwrap_or_else(|_| format!("{}", unix_now()));

    let item = OutboxItem {
        id: id.clone(),
        filename: filename.clone(),
        path: canon,
        size: meta.len(),
        mime,
        created_unix: unix_now(),
    };

    {
        let mut st = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        st.handle(DropEvent::OutboxAdded(item));
    }

    let body = format!(
        r#"{{"ok":true,"id":{},"filename":{},"url":{}}}"#,
        escape_json_str(&id),
        escape_json_str(&filename),
        escape_json_str(&format!("{}/outbox/{id}", ctx.public_base_url)),
    );
    let _ = write_json_response(writer, 200, "OK", &body);
}

fn serve_outbox_file(writer: &mut TcpStream, item: &OutboxItem, head_only: bool) {
    let Ok(mut file) = File::open(&item.path) else {
        let _ = write_json_response(writer, 404, "Not Found", r#"{"error":"file gone"}"#);
        return;
    };
    let size = file.metadata().map(|m| m.len()).unwrap_or(item.size);
    let ascii_name: String = item
        .filename
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && !matches!(c, '"' | '\\' | ';') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let utf8_name = percent_encode_rfc5987(&item.filename);
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {size}\r\nContent-Disposition: attachment; filename=\"{ascii_name}\"; filename*=UTF-8''{utf8_name}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        item.mime
    );
    if writer.write_all(header.as_bytes()).is_err() {
        return;
    }
    if !head_only {
        let _ = io::copy(&mut file, writer);
    }
    let _ = writer.flush();
}

fn percent_encode_rfc5987(input: &str) -> String {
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

fn display_save_dir(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && let Ok(rel) = path.strip_prefix(&home)
    {
        if rel.as_os_str().is_empty() {
            return "~".to_string();
        }
        return format!("~/{}", rel.display());
    }
    path.display().to_string()
}

pub(crate) fn write_json_response(
    writer: &mut TcpStream,
    code: u16,
    reason: &str,
    body: &str,
) -> io::Result<()> {
    write_bytes_response(
        writer,
        code,
        reason,
        "application/json; charset=utf-8",
        body.as_bytes(),
        &[("Cache-Control", "no-store")],
    )
}

pub(crate) fn write_bytes_response(
    writer: &mut TcpStream,
    code: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) -> io::Result<()> {
    let mut header = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        header.push_str(k);
        header.push_str(": ");
        header.push_str(v);
        header.push_str("\r\n");
    }
    header.push_str("\r\n");
    writer.write_all(header.as_bytes())?;
    writer.write_all(body)?;
    writer.flush()
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn format_local_timestamp(unix_secs: u64) -> String {
    if let Ok(out) = std::process::Command::new("date")
        .arg("+%Y-%m-%d_%H-%M-%S")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if s.len() == 19 {
            return s;
        }
    }
    format_timestamp(unix_secs)
}

fn format_timestamp(unix_secs: u64) -> String {
    // Civil date/time in UTC (Howard Hinnant algorithm) - pure std, zero deps.
    let days = (unix_secs / 86_400) as i64;
    let sod = unix_secs % 86_400;
    let h = sod / 3600;
    let m = (sod % 3600) / 60;
    let s = sod % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!("{yr:04}-{mo:02}-{d:02}_{h:02}-{m:02}-{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::DropPolicy;

    fn spawn_test_server(save_dir: PathBuf) -> (u16, Arc<ServerContext>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let cfg = AppConfig {
            port,
            save_dir,
            convert_heic: false,
            copy_image_to_clipboard: false,
            copy_text_to_clipboard: false,
            push_to_ledge: false,
            notify: false,
            ..AppConfig::default()
        };

        let ctx = Arc::new(ServerContext {
            auth: AuthConfig {
                token: "testtoken1234567890".to_string(),
                allowed_user: Some("owner@example.com".to_string()),
            },
            host_label: "test-host".to_string(),
            public_base_url: format!("http://127.0.0.1:{port}"),
            state: Mutex::new(DropState::new(DropPolicy {
                copy_single_image_to_clipboard: false,
                copy_text_to_clipboard: false,
                push_to_ledge: false,
                notify: false,
                ..Default::default()
            })),
            active_conns: AtomicUsize::new(0),
            config: cfg,
        });

        let c = Arc::clone(&ctx);
        thread::spawn(move || {
            let _ = serve_listener_with_filter(listener, c, false);
        });
        (port, ctx)
    }

    #[test]
    fn nan_listener_enforces_token_auth() {
        let dir = std::env::temp_dir().join(format!("beam-nan-srv-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let listener = TcpListener::bind(std::net::SocketAddr::from((
            std::net::Ipv6Addr::LOCALHOST,
            0,
        )))
        .unwrap();
        let port = listener.local_addr().unwrap().port();
        let cfg = AppConfig {
            port,
            save_dir: dir.clone(),
            convert_heic: false,
            copy_image_to_clipboard: false,
            copy_text_to_clipboard: false,
            push_to_ledge: false,
            notify: false,
            nan_enabled: true,
            nan_port: port,
            ..AppConfig::default()
        };
        let ctx = Arc::new(ServerContext {
            auth: AuthConfig {
                token: "nantoken1234567890".to_string(),
                allowed_user: Some("owner@example.com".to_string()),
            },
            host_label: "test-host".to_string(),
            public_base_url: format!("http://127.0.0.1:{port}"),
            state: Mutex::new(DropState::new(DropPolicy {
                copy_single_image_to_clipboard: false,
                copy_text_to_clipboard: false,
                push_to_ledge: false,
                notify: false,
                ..Default::default()
            })),
            active_conns: AtomicUsize::new(0),
            config: cfg,
        });
        let c = Arc::clone(&ctx);
        thread::spawn(move || {
            let _ = serve_listener_with_filter(listener, c, true);
        });

        let raw_v6 = |req: &[u8]| -> String {
            let mut s = TcpStream::connect(std::net::SocketAddr::from((
                std::net::Ipv6Addr::LOCALHOST,
                port,
            )))
            .unwrap();
            s.write_all(req).unwrap();
            let mut resp = Vec::new();
            s.read_to_end(&mut resp).unwrap();
            String::from_utf8_lossy(&resp).into_owned()
        };

        // Missing token must be rejected with 401
        let r = raw_v6(b"POST /beam HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\ntest");
        assert!(r.starts_with("HTTP/1.1 401"), "resp={r}");

        // Valid X-Beam-Token succeeds
        let jpg = b"\xFF\xD8\xFF\xE0NAN";
        let mut req = format!(
            "POST /beam HTTP/1.1\r\nHost: x\r\nX-Beam-Token: nantoken1234567890\r\nX-Filename: nan.jpg\r\nContent-Length: {}\r\n\r\n",
            jpg.len()
        )
        .into_bytes();
        req.extend_from_slice(jpg);
        let r = raw_v6(&req);
        assert!(r.starts_with("HTTP/1.1 200"), "resp={r}");
        assert!(dir.join("nan.jpg").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    fn raw_http(port: u16, req: &[u8]) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(req).unwrap();
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).unwrap();
        String::from_utf8_lossy(&resp).into_owned()
    }

    #[test]
    fn end_to_end_beam_raw_jpg_multipart_and_auth() {
        let dir = std::env::temp_dir().join(format!("beam-srv-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (port, ctx) = spawn_test_server(dir.clone());

        // 1. Wrong Tailscale user is forbidden even with valid token
        let r = raw_http(
            port,
            b"GET / HTTP/1.1\r\nHost: x\r\nTailscale-User-Login: intruder@example.com\r\nX-Beam-Token: testtoken1234567890\r\n\r\n",
        );
        assert!(r.starts_with("HTTP/1.1 403"));

        // 2. Owner can fetch Web UI without token
        let r = raw_http(
            port,
            b"GET / HTTP/1.1\r\nHost: x\r\nTailscale-User-Login: owner@example.com\r\n\r\n",
        );
        assert!(r.starts_with("HTTP/1.1 200"));
        assert!(r.contains("Beam"));

        // 2b. Owner can fetch /api/status without token and receive token + beam_url
        let r = raw_http(
            port,
            b"GET /api/status HTTP/1.1\r\nHost: x\r\nTailscale-User-Login: owner@example.com\r\n\r\n",
        );
        assert!(r.starts_with("HTTP/1.1 200"), "resp={r}");
        assert!(r.contains(r#""token":"testtoken1234567890""#));
        assert!(r.contains("/beam/testtoken1234567890"));

        // 3. Raw binary JPEG beam via /beam/<token>
        let jpg_bytes = b"\xFF\xD8\xFF\xE0FAKEJPEGDATA1234";
        let mut req = format!(
            "POST /beam/testtoken1234567890 HTTP/1.1\r\nHost: x\r\nTailscale-User-Login: owner@example.com\r\nContent-Length: {}\r\n\r\n",
            jpg_bytes.len()
        )
        .into_bytes();
        req.extend_from_slice(jpg_bytes);
        let r = raw_http(port, &req);
        assert!(r.starts_with("HTTP/1.1 200"), "resp={r}");
        assert!(r.contains(".jpg"));

        // 3b. Raw binary JPEG drop via legacy /drop/<token> alias
        let mut req = format!(
            "POST /drop/testtoken1234567890 HTTP/1.1\r\nHost: x\r\nTailscale-User-Login: owner@example.com\r\nContent-Length: {}\r\n\r\n",
            jpg_bytes.len()
        )
        .into_bytes();
        req.extend_from_slice(jpg_bytes);
        let r = raw_http(port, &req);
        assert!(r.starts_with("HTTP/1.1 200"), "resp={r}");
        assert!(r.contains(".jpg"));

        // 3c. Single file POST /beam with X-Beam-Token and X-Filename
        let mut req = format!(
            "POST /beam HTTP/1.1\r\nHost: x\r\nX-Beam-Token: testtoken1234567890\r\nX-Filename: single%20photo.jpg\r\nContent-Length: {}\r\n\r\n",
            jpg_bytes.len()
        )
        .into_bytes();
        req.extend_from_slice(jpg_bytes);
        let r = raw_http(port, &req);
        assert!(r.starts_with("HTTP/1.1 200"), "resp={r}");
        assert!(r.contains("single photo.jpg"));
        assert!(dir.join("single photo.jpg").is_file());

        // 4. Chunked multipart upload with 2 files
        let mut mp = Vec::new();
        mp.extend_from_slice(
            b"--BND\r\nContent-Disposition: form-data; name=\"file\"; filename=\"IMG_001.png\"\r\nContent-Type: image/png\r\n\r\n",
        );
        mp.extend_from_slice(b"\x89PNG\r\n\x1a\nBODY1\r\n");
        mp.extend_from_slice(
            b"--BND\r\nContent-Disposition: form-data; name=\"file\"; filename=\"IMG_002.png\"\r\nContent-Type: image/png\r\n\r\n",
        );
        mp.extend_from_slice(b"\x89PNG\r\n\x1a\nBODY2\r\n--BND--\r\n");
        let mut chunked_req = format!(
            "POST /beam HTTP/1.1\r\nHost: x\r\nX-Beam-Token: testtoken1234567890\r\nContent-Type: multipart/form-data; boundary=BND\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
            mp.len()
        )
        .into_bytes();
        chunked_req.extend_from_slice(&mp);
        chunked_req.extend_from_slice(b"\r\n0\r\n\r\n");
        let r = raw_http(port, &chunked_req);
        assert!(r.starts_with("HTTP/1.1 200"), "resp={r}");
        assert!(r.contains("IMG_001.png"));
        assert!(r.contains("IMG_002.png"));
        assert!(dir.join("IMG_001.png").is_file());
        assert!(dir.join("IMG_002.png").is_file());

        // 5. Remote proxy headers cannot register local files into outbox
        let sample = dir.join("IMG_001.png");
        let add_body = format!(
            r#"{{"path":{}}}"#,
            escape_json_str(&sample.to_string_lossy())
        );
        let proxied_add = format!(
            "POST /api/outbox HTTP/1.1\r\nHost: x\r\nX-Forwarded-For: 100.64.0.10\r\nX-Beam-Token: testtoken1234567890\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            add_body.len(),
            add_body
        );
        let r = raw_http(port, proxied_add.as_bytes());
        assert!(
            r.starts_with("HTTP/1.1 403"),
            "proxied outbox must be 403: {r}"
        );

        // 6. Local outbox add + download
        let add_req = format!(
            "POST /api/outbox HTTP/1.1\r\nHost: x\r\nX-Beam-Token: testtoken1234567890\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            add_body.len(),
            add_body
        );
        let r = raw_http(port, add_req.as_bytes());
        assert!(r.starts_with("HTTP/1.1 200"), "resp={r}");
        let out_id = {
            let st = ctx.state.lock().unwrap();
            st.outbox()[0].id.clone()
        };
        let dl_req = format!(
            "GET /outbox/{out_id} HTTP/1.1\r\nHost: x\r\nTailscale-User-Login: owner@example.com\r\n\r\n"
        );
        let r = raw_http(port, dl_req.as_bytes());
        assert!(r.starts_with("HTTP/1.1 200"), "resp={r}");
        assert!(r.contains("BODY1"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn formats_utc_timestamp() {
        assert_eq!(format_timestamp(0), "1970-01-01_00-00-00");
        assert_eq!(format_timestamp(1796597847), "2026-12-06_22-57-27");
    }

    #[test]
    fn outbox_peer_must_be_local_or_loopback() {
        use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
        let wg_local = IpAddr::V4(Ipv4Addr::new(10, 99, 0, 2));
        let wg_remote = IpAddr::V4(Ipv4Addr::new(10, 99, 0, 3));
        let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let loopback_v6 = IpAddr::V6(Ipv6Addr::LOCALHOST);
        assert!(is_local_outbox_peer(loopback, wg_local));
        assert!(is_local_outbox_peer(loopback_v6, wg_local));
        assert!(is_local_outbox_peer(wg_local, wg_local));
        assert!(!is_local_outbox_peer(wg_remote, wg_local));
    }
}
