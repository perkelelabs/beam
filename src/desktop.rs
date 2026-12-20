use std::env;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use crate::json::parse_json;
use crate::state::DropEffect;

#[derive(Debug, Clone)]
pub struct TailscaleInfo {
    pub dns_name: String,
    pub login_name: String,
}

pub fn detect_tailscale_info() -> Option<TailscaleInfo> {
    let output = Command::new("tailscale")
        .args(["status", "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let json = parse_json(&text).ok()?;
    let self_obj = json.get("Self")?;
    let dns_name = self_obj
        .get("DNSName")?
        .as_str()?
        .trim_end_matches('.')
        .to_string();
    let user_id = self_obj.get("UserID")?.as_u64()?;
    let login_name = json
        .get("User")?
        .get(&user_id.to_string())?
        .get("LoginName")?
        .as_str()?
        .to_string();
    if dns_name.is_empty() || login_name.is_empty() {
        return None;
    }
    Some(TailscaleInfo {
        dns_name,
        login_name,
    })
}

pub fn convert_heic_to_jpeg(src_heic: &Path, dst_jpg: &Path) -> bool {
    let status = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-i"])
        .arg(src_heic)
        .args(["-frames:v", "1", "-q:v", "2"])
        .arg(dst_jpg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    let ok = matches!(status, Ok(s) if s.success());
    if !ok {
        let _ = fs::remove_file(dst_jpg);
        return false;
    }

    let mut magic = [0u8; 3];
    let valid_jpeg = File::open(dst_jpg)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && magic == [0xFF, 0xD8, 0xFF];
    if !valid_jpeg {
        let _ = fs::remove_file(dst_jpg);
        return false;
    }
    true
}

pub fn execute_effects(effects: Vec<DropEffect>) {
    execute_effects_with_app(effects, "beam");
}

pub fn execute_effects_with_app(effects: Vec<DropEffect>, app_name: &str) {
    for effect in effects {
        let app = app_name.to_string();
        match effect {
            DropEffect::CopyImageToClipboard { path } => {
                thread::spawn(move || {
                    copy_image_to_clipboard(&path);
                });
            }
            DropEffect::CopyTextToClipboard { text } => {
                thread::spawn(move || {
                    copy_text_to_clipboard(&text);
                });
            }
            DropEffect::PushToLedge { paths } => {
                thread::spawn(move || {
                    push_to_ledge(&paths);
                });
            }
            DropEffect::NotifyFiles {
                title,
                body,
                thumbnail,
                open_path,
                reveal_path,
            } => {
                thread::spawn(move || {
                    notify_files(
                        &app,
                        &title,
                        &body,
                        thumbnail.as_deref(),
                        &open_path,
                        &reveal_path,
                    );
                });
            }
            DropEffect::NotifyUrl { title, body, url } => {
                thread::spawn(move || {
                    notify_url(&app, &title, &body, &url);
                });
            }
            DropEffect::NotifyText { title, body } => {
                thread::spawn(move || {
                    notify_text(&app, &title, &body);
                });
            }
        }
    }
}

pub fn copy_image_to_clipboard(path: &Path) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();

    let png_bytes = if ext == "png" {
        match fs::read(path) {
            Ok(b) => b,
            Err(_) => return,
        }
    } else {
        let output = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "-"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        match output {
            Ok(out) if out.status.success() && !out.stdout.is_empty() => out.stdout,
            _ => return,
        }
    };

    pipe_to_wl_copy("image/png", &png_bytes);
}

pub fn copy_text_to_clipboard(text: &str) {
    pipe_to_wl_copy("text/plain;charset=utf-8", text.as_bytes());
}

fn pipe_to_wl_copy(mime: &str, bytes: &[u8]) {
    let child = Command::new("wl-copy")
        .args(["--type", mime])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(bytes);
    }
    let _ = child.wait();
}

fn find_ledge_bin() -> Option<PathBuf> {
    if let Some(home) = env::var_os("HOME") {
        let candidate = PathBuf::from(home).join(".local/bin/ledge");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join("ledge");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn push_to_ledge(paths: &[PathBuf]) {
    let Some(ledge) = find_ledge_bin() else {
        return;
    };
    let mut cmd = Command::new(ledge);
    cmd.arg("add");
    for p in paths {
        cmd.arg(p);
    }
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn clean_arg(s: &str) -> String {
    s.chars().filter(|&c| c != '\0').collect()
}

fn notify_files(
    app_name: &str,
    title: &str,
    body: &str,
    thumbnail: Option<&Path>,
    open_path: &Path,
    reveal_path: &Path,
) {
    let title = clean_arg(title);
    let body = clean_arg(body);
    let app = clean_arg(app_name);
    let mut cmd = Command::new("notify-send");
    cmd.args(["-a", &app]);
    if let Some(thumb) = thumbnail {
        cmd.arg("-i").arg(thumb);
    } else {
        cmd.args(["-i", "document-save"]);
    }
    cmd.args(["-A", "open=Open", "-A", "folder=Show in Folder"]);
    cmd.arg(&title).arg(&body);
    cmd.stdin(Stdio::null()).stderr(Stdio::null());

    if let Ok(output) = cmd.output() {
        let choice = String::from_utf8_lossy(&output.stdout).trim().to_string();
        match choice.as_str() {
            "open" => open_target(open_path.to_string_lossy().as_ref()),
            "folder" => reveal_in_file_manager(reveal_path),
            _ => {}
        }
    }
}

fn notify_url(app_name: &str, title: &str, body: &str, url: &str) {
    let title = clean_arg(title);
    let body = clean_arg(body);
    let url = clean_arg(url);
    let app = clean_arg(app_name);
    let output = Command::new("notify-send")
        .args(["-a", &app, "-i", "web-browser", "-A", "open=Open Link"])
        .arg(&title)
        .arg(&body)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    if let Ok(out) = output
        && String::from_utf8_lossy(&out.stdout).trim() == "open"
    {
        open_target(&url);
    }
}

fn notify_text(app_name: &str, title: &str, body: &str) {
    let title = clean_arg(title);
    let body = clean_arg(body);
    let app = clean_arg(app_name);
    let _ = Command::new("notify-send")
        .args(["-a", &app, "-i", "edit-paste"])
        .arg(&title)
        .arg(&body)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

pub fn open_target(target: &str) {
    let _ = Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn reveal_in_file_manager(path: &Path) {
    let uri = file_uri(path);
    let arg = format!("['{}']", uri.replace('\'', "\\'"));
    let status = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
            &arg,
            "",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    if !matches!(status, Ok(s) if s.success())
        && let Some(parent) = path.parent()
    {
        open_target(parent.to_string_lossy().as_ref());
    }
}

fn file_uri(path: &Path) -> String {
    let s = path.to_string_lossy();
    let mut out = String::from("file://");
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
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
