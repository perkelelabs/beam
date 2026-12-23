use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::auth::generate_token;
use crate::state::DropPolicy;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub bind: String,
    pub port: u16,
    pub save_dir: PathBuf,
    pub allowed_user: Option<String>,
    pub public_host: Option<String>,
    pub public_url: Option<String>,
    pub convert_heic: bool,
    pub copy_image_to_clipboard: bool,
    pub copy_text_to_clipboard: bool,
    pub push_to_ledge: bool,
    pub notify: bool,
    pub max_upload_mb: u64,
    pub nan_enabled: bool,
    pub nan_port: u16,
}

impl Default for AppConfig {
    fn default() -> Self {
        let home = home_dir();
        Self {
            bind: "127.0.0.1".to_string(),
            port: 8771,
            save_dir: home.join("Downloads"),
            allowed_user: None,
            public_host: None,
            public_url: None,
            convert_heic: true,
            copy_image_to_clipboard: true,
            copy_text_to_clipboard: true,
            push_to_ledge: true,
            notify: true,
            max_upload_mb: 2048,
            nan_enabled: true,
            nan_port: 8772,
        }
    }
}

impl AppConfig {
    pub fn policy(&self) -> DropPolicy {
        DropPolicy {
            copy_single_image_to_clipboard: self.copy_image_to_clipboard,
            copy_text_to_clipboard: self.copy_text_to_clipboard,
            push_to_ledge: self.push_to_ledge,
            notify: self.notify,
            ..DropPolicy::default()
        }
    }

    pub fn max_upload_bytes(&self) -> u64 {
        self.max_upload_mb.saturating_mul(1024 * 1024)
    }

    pub fn load_default() -> Self {
        let path = config_dir().join("config.toml");
        match fs::read_to_string(&path) {
            Ok(raw) => Self::parse(&raw, &home_dir()),
            Err(_) => Self::default(),
        }
    }

    pub fn parse(raw: &str, home: &Path) -> Self {
        let mut cfg = Self {
            save_dir: home.join("Downloads"),
            ..Self::default()
        };

        for line in raw.lines() {
            let trimmed = line.split('#').next().unwrap_or("").trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((k, v)) = trimmed.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim().trim_matches('"');
            match key {
                "bind" if !val.is_empty() => cfg.bind = val.to_string(),
                "port" => {
                    if let Ok(p) = val.parse::<u16>() {
                        cfg.port = p;
                    }
                }
                "save_dir" if !val.is_empty() => {
                    cfg.save_dir = expand_tilde(val, home);
                }
                "allowed_user" => {
                    cfg.allowed_user = if val.is_empty() {
                        None
                    } else {
                        Some(val.to_string())
                    };
                }
                "public_host" => {
                    cfg.public_host = if val.is_empty() {
                        None
                    } else {
                        Some(val.trim_end_matches('.').to_string())
                    };
                }
                "public_url" => {
                    cfg.public_url = if val.is_empty() {
                        None
                    } else {
                        Some(val.trim_end_matches('/').to_string())
                    };
                }
                "convert_heic" => {
                    if let Ok(b) = val.parse::<bool>() {
                        cfg.convert_heic = b;
                    }
                }
                "copy_image_to_clipboard" => {
                    if let Ok(b) = val.parse::<bool>() {
                        cfg.copy_image_to_clipboard = b;
                    }
                }
                "copy_text_to_clipboard" => {
                    if let Ok(b) = val.parse::<bool>() {
                        cfg.copy_text_to_clipboard = b;
                    }
                }
                "push_to_ledge" => {
                    if let Ok(b) = val.parse::<bool>() {
                        cfg.push_to_ledge = b;
                    }
                }
                "notify" => {
                    if let Ok(b) = val.parse::<bool>() {
                        cfg.notify = b;
                    }
                }
                "max_upload_mb" => {
                    if let Ok(n) = val.parse::<u64>() {
                        cfg.max_upload_mb = n.max(1);
                    }
                }
                "nan_enabled" => {
                    if let Ok(b) = val.parse::<bool>() {
                        cfg.nan_enabled = b;
                    }
                }
                "nan_port" => {
                    if let Ok(p) = val.parse::<u16>() {
                        cfg.nan_port = p;
                    }
                }
                _ => {}
            }
        }
        cfg
    }
}

pub fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn config_dir() -> PathBuf {
    if let Some(xdg) = env::var_os("XDG_CONFIG_HOME") {
        PathBuf::from(xdg).join("beam")
    } else {
        home_dir().join(".config").join("beam")
    }
}

pub fn expand_tilde(raw: &str, home: &Path) -> PathBuf {
    if raw == "~" {
        home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(raw)
    }
}

pub fn load_or_create_token(dir: &Path) -> Result<String, String> {
    fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    let path = dir.join("token");
    if let Ok(existing) = fs::read_to_string(&path) {
        let trimmed = existing.trim();
        if trimmed.len() >= 16 {
            return Ok(trimmed.to_string());
        }
    }
    rotate_token(dir)
}

pub fn rotate_token(dir: &Path) -> Result<String, String> {
    fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    let token = generate_token()?;
    let path = dir.join("token");
    let tmp = dir.join("token.tmp");
    fs::write(&tmp, format!("{token}\n")).map_err(|e| format!("write token: {e}"))?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("chmod token: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("rename token: {e}"))?;
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_config_overrides() {
        let raw = r#"
            # comment
            port = 9001
            save_dir = "~/Pictures/Drops"
            convert_heic = false
            push_to_ledge = false
            allowed_user = "alice@example.com"
        "#;
        let cfg = AppConfig::parse(raw, Path::new("/home/alice"));
        assert_eq!(cfg.port, 9001);
        assert_eq!(cfg.save_dir, PathBuf::from("/home/alice/Pictures/Drops"));
        assert!(!cfg.convert_heic);
        assert!(!cfg.push_to_ledge);
        assert_eq!(cfg.allowed_user.as_deref(), Some("alice@example.com"));
    }

    #[test]
    fn parses_public_url_trimming_trailing_slash() {
        let cfg = AppConfig::parse(
            "public_url = \"http://10.99.0.2:8771/\"\n",
            Path::new("/home/alice"),
        );
        assert_eq!(cfg.public_url.as_deref(), Some("http://10.99.0.2:8771"));

        let empty = AppConfig::parse("public_url = \"\"\n", Path::new("/home/alice"));
        assert_eq!(empty.public_url, None);
    }
}
