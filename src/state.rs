use std::collections::VecDeque;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropKind {
    Photo,
    Video,
    File,
    Url,
    Text,
}

impl DropKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DropKind::Photo => "photo",
            DropKind::Video => "video",
            DropKind::File => "file",
            DropKind::Url => "url",
            DropKind::Text => "text",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropPolicy {
    pub copy_single_image_to_clipboard: bool,
    pub copy_text_to_clipboard: bool,
    pub push_to_ledge: bool,
    pub notify: bool,
    pub max_recent: usize,
    pub max_outbox: usize,
}

impl Default for DropPolicy {
    fn default() -> Self {
        Self {
            copy_single_image_to_clipboard: true,
            copy_text_to_clipboard: true,
            push_to_ledge: true,
            notify: true,
            max_recent: 50,
            max_outbox: 50,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedFile {
    pub filename: String,
    pub path: PathBuf,
    pub size: u64,
    pub mime: String,
    pub kind: DropKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropRecord {
    pub id: u64,
    pub kind: DropKind,
    pub title: String,
    pub path: Option<PathBuf>,
    pub text: Option<String>,
    pub size: u64,
    pub sender: String,
    pub received_unix: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxItem {
    pub id: String,
    pub filename: String,
    pub path: PathBuf,
    pub size: u64,
    pub mime: String,
    pub created_unix: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropEvent {
    FilesReceived {
        sender: String,
        received_unix: u64,
        files: Vec<ReceivedFile>,
    },
    TextReceived {
        sender: String,
        received_unix: u64,
        text: String,
        is_url: bool,
    },
    OutboxAdded(OutboxItem),
    OutboxRemoved {
        id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropEffect {
    CopyImageToClipboard {
        path: PathBuf,
    },
    CopyTextToClipboard {
        text: String,
    },
    PushToLedge {
        paths: Vec<PathBuf>,
    },
    NotifyFiles {
        title: String,
        body: String,
        thumbnail: Option<PathBuf>,
        open_path: PathBuf,
        reveal_path: PathBuf,
    },
    NotifyUrl {
        title: String,
        body: String,
        url: String,
    },
    NotifyText {
        title: String,
        body: String,
    },
}

#[derive(Debug)]
pub struct DropState {
    policy: DropPolicy,
    next_id: u64,
    recent: VecDeque<DropRecord>,
    outbox: Vec<OutboxItem>,
}

impl DropState {
    pub fn new(policy: DropPolicy) -> Self {
        Self {
            policy,
            next_id: 1,
            recent: VecDeque::new(),
            outbox: Vec::new(),
        }
    }

    pub fn recent(&self) -> &VecDeque<DropRecord> {
        &self.recent
    }

    pub fn outbox(&self) -> &[OutboxItem] {
        &self.outbox
    }

    pub fn find_outbox(&self, id: &str) -> Option<&OutboxItem> {
        self.outbox.iter().find(|item| item.id == id)
    }

    pub fn handle(&mut self, event: DropEvent) -> Vec<DropEffect> {
        let mut effects = Vec::new();
        match event {
            DropEvent::FilesReceived {
                sender,
                received_unix,
                files,
            } => {
                if files.is_empty() {
                    return effects;
                }

                for file in &files {
                    let id = self.next_id;
                    self.next_id += 1;
                    self.push_recent(DropRecord {
                        id,
                        kind: file.kind,
                        title: file.filename.clone(),
                        path: Some(file.path.clone()),
                        text: None,
                        size: file.size,
                        sender: sender.clone(),
                        received_unix,
                    });
                }

                let copied_image = if files.len() == 1
                    && files[0].kind == DropKind::Photo
                    && self.policy.copy_single_image_to_clipboard
                {
                    effects.push(DropEffect::CopyImageToClipboard {
                        path: files[0].path.clone(),
                    });
                    true
                } else {
                    false
                };

                if self.policy.push_to_ledge {
                    let paths = files.iter().map(|f| f.path.clone()).collect();
                    effects.push(DropEffect::PushToLedge { paths });
                }

                if self.policy.notify {
                    if files.len() == 1 {
                        let f = &files[0];
                        let title = match f.kind {
                            DropKind::Photo => "Photo received",
                            DropKind::Video => "Video received",
                            _ => "File received",
                        }
                        .to_string();
                        let size = human_size(f.size);
                        let body = if copied_image {
                            format!("{} ({size}) - copied to clipboard", f.filename)
                        } else {
                            format!("{} ({size})", f.filename)
                        };
                        let thumbnail = if f.kind == DropKind::Photo {
                            Some(f.path.clone())
                        } else {
                            None
                        };
                        effects.push(DropEffect::NotifyFiles {
                            title,
                            body,
                            thumbnail,
                            open_path: f.path.clone(),
                            reveal_path: f.path.clone(),
                        });
                    } else {
                        let all_photos = files.iter().all(|f| f.kind == DropKind::Photo);
                        let all_videos = files.iter().all(|f| f.kind == DropKind::Video);
                        let noun = if all_photos {
                            "photos"
                        } else if all_videos {
                            "videos"
                        } else {
                            "files"
                        };
                        let title = format!("{} {noun} received", files.len());
                        let total_size: u64 = files.iter().map(|f| f.size).sum();
                        let preview_names: Vec<&str> =
                            files.iter().take(3).map(|f| f.filename.as_str()).collect();
                        let suffix = if files.len() > 3 {
                            format!(", +{} more", files.len() - 3)
                        } else {
                            String::new()
                        };
                        let body = format!(
                            "{}{suffix} ({})",
                            preview_names.join(", "),
                            human_size(total_size)
                        );
                        let thumbnail = files
                            .iter()
                            .find(|f| f.kind == DropKind::Photo)
                            .map(|f| f.path.clone());
                        let open_path = files[0]
                            .path
                            .parent()
                            .map(Path::to_path_buf)
                            .unwrap_or_else(|| files[0].path.clone());
                        effects.push(DropEffect::NotifyFiles {
                            title,
                            body,
                            thumbnail,
                            open_path,
                            reveal_path: files[0].path.clone(),
                        });
                    }
                }
            }
            DropEvent::TextReceived {
                sender,
                received_unix,
                text,
                is_url,
            } => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    return effects;
                }
                let kind = if is_url {
                    DropKind::Url
                } else {
                    DropKind::Text
                };
                let preview = truncate_preview(trimmed, 120);
                let id = self.next_id;
                self.next_id += 1;
                self.push_recent(DropRecord {
                    id,
                    kind,
                    title: preview.clone(),
                    path: None,
                    text: Some(trimmed.to_string()),
                    size: trimmed.len() as u64,
                    sender,
                    received_unix,
                });

                if self.policy.copy_text_to_clipboard {
                    effects.push(DropEffect::CopyTextToClipboard {
                        text: trimmed.to_string(),
                    });
                }
                if self.policy.notify {
                    if is_url {
                        effects.push(DropEffect::NotifyUrl {
                            title: "Link received".to_string(),
                            body: preview,
                            url: trimmed.to_string(),
                        });
                    } else {
                        effects.push(DropEffect::NotifyText {
                            title: "Text copied to clipboard".to_string(),
                            body: preview,
                        });
                    }
                }
            }
            DropEvent::OutboxAdded(item) => {
                self.outbox.retain(|existing| existing.id != item.id);
                self.outbox.insert(0, item);
                while self.outbox.len() > self.policy.max_outbox {
                    self.outbox.pop();
                }
            }
            DropEvent::OutboxRemoved { id } => {
                self.outbox.retain(|existing| existing.id != id);
            }
        }
        effects
    }

    fn push_recent(&mut self, record: DropRecord) {
        self.recent.push_front(record);
        while self.recent.len() > self.policy.max_recent {
            self.recent.pop_back();
        }
    }
}

pub fn classify_file_kind(ext: &str, mime: &str) -> DropKind {
    let ext_lower = ext.to_ascii_lowercase();
    let mime_lower = mime.to_ascii_lowercase();
    if mime_lower.starts_with("image/")
        || matches!(
            ext_lower.as_str(),
            "jpg"
                | "jpeg"
                | "png"
                | "heic"
                | "heif"
                | "webp"
                | "gif"
                | "avif"
                | "bmp"
                | "tif"
                | "tiff"
                | "jxl"
        )
    {
        return DropKind::Photo;
    }
    if mime_lower.starts_with("video/")
        || matches!(
            ext_lower.as_str(),
            "mov" | "mp4" | "m4v" | "webm" | "mkv" | "avi"
        )
    {
        return DropKind::Video;
    }
    DropKind::File
}

pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn truncate_preview(s: &str, max_chars: usize) -> String {
    let single_line: String = s
        .chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let count = single_line.chars().count();
    if count <= max_chars {
        single_line
    } else {
        let prefix: String = single_line
            .chars()
            .take(max_chars.saturating_sub(3))
            .collect();
        format!("{prefix}...")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_photo_copies_to_clipboard_pushes_to_ledge_and_notifies() {
        let mut st = DropState::new(DropPolicy::default());
        let effects = st.handle(DropEvent::FilesReceived {
            sender: "iphone".to_string(),
            received_unix: 1000,
            files: vec![ReceivedFile {
                filename: "IMG_1234.jpg".to_string(),
                path: PathBuf::from("/home/alice/Downloads/IMG_1234.jpg"),
                size: 2_500_000,
                mime: "image/jpeg".to_string(),
                kind: DropKind::Photo,
            }],
        });

        assert_eq!(effects.len(), 3);
        assert!(matches!(
            &effects[0],
            DropEffect::CopyImageToClipboard { path } if path == Path::new("/home/alice/Downloads/IMG_1234.jpg")
        ));
        assert!(matches!(
            &effects[1],
            DropEffect::PushToLedge { paths } if paths.len() == 1
        ));
        assert!(matches!(
            &effects[2],
            DropEffect::NotifyFiles { title, thumbnail: Some(_), .. } if title == "Photo received"
        ));
        assert_eq!(st.recent().len(), 1);
    }

    #[test]
    fn multiple_photos_skip_clipboard_and_send_one_summary_notification() {
        let mut st = DropState::new(DropPolicy::default());
        let effects = st.handle(DropEvent::FilesReceived {
            sender: "iphone".to_string(),
            received_unix: 1000,
            files: vec![
                ReceivedFile {
                    filename: "a.jpg".to_string(),
                    path: PathBuf::from("/tmp/a.jpg"),
                    size: 1000,
                    mime: "image/jpeg".to_string(),
                    kind: DropKind::Photo,
                },
                ReceivedFile {
                    filename: "b.jpg".to_string(),
                    path: PathBuf::from("/tmp/b.jpg"),
                    size: 2000,
                    mime: "image/jpeg".to_string(),
                    kind: DropKind::Photo,
                },
            ],
        });

        assert_eq!(effects.len(), 2);
        assert!(matches!(&effects[0], DropEffect::PushToLedge { paths } if paths.len() == 2));
        assert!(matches!(
            &effects[1],
            DropEffect::NotifyFiles { title, open_path, .. }
            if title == "2 photos received" && open_path == Path::new("/tmp")
        ));
        assert_eq!(st.recent().len(), 2);
    }

    #[test]
    fn url_drop_copies_and_emits_url_notification() {
        let mut st = DropState::new(DropPolicy::default());
        let effects = st.handle(DropEvent::TextReceived {
            sender: "iphone".to_string(),
            received_unix: 2000,
            text: "  https://example.com/test  ".to_string(),
            is_url: true,
        });
        assert_eq!(effects.len(), 2);
        assert_eq!(
            effects[0],
            DropEffect::CopyTextToClipboard {
                text: "https://example.com/test".to_string()
            }
        );
        assert!(matches!(
            &effects[1],
            DropEffect::NotifyUrl { url, .. } if url == "https://example.com/test"
        ));
    }

    #[test]
    fn outbox_add_and_remove_works() {
        let mut st = DropState::new(DropPolicy {
            max_outbox: 2,
            ..Default::default()
        });
        for i in 1..=3 {
            st.handle(DropEvent::OutboxAdded(OutboxItem {
                id: format!("id-{i}"),
                filename: format!("f{i}.png"),
                path: PathBuf::from(format!("/tmp/f{i}.png")),
                size: 100,
                mime: "image/png".to_string(),
                created_unix: i,
            }));
        }
        assert_eq!(st.outbox().len(), 2);
        assert_eq!(st.outbox()[0].id, "id-3");
        st.handle(DropEvent::OutboxRemoved {
            id: "id-3".to_string(),
        });
        assert_eq!(st.outbox().len(), 1);
        assert_eq!(st.outbox()[0].id, "id-2");
    }
}
