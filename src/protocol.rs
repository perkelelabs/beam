use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

pub const MAX_HEADER_BYTES: usize = 64 * 1024;
pub const MAX_MULTIPART_PARTS: usize = 200;

#[derive(Debug, Clone)]
pub struct HttpRequestHead {
    pub method: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub content_length: Option<u64>,
    pub chunked: bool,
    pub expect_continue: bool,
}

impl HttpRequestHead {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn bearer_token(&self) -> Option<&str> {
        let auth = self.header("authorization")?;
        let mut parts = auth.splitn(2, ' ');
        let scheme = parts.next()?;
        let val = parts.next()?.trim();
        if scheme.eq_ignore_ascii_case("bearer") && !val.is_empty() {
            Some(val)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseHeadError {
    Eof,
    TooLarge,
    BadRequest(String),
    Io(String),
}

pub fn read_request_head<R: Read>(
    reader: &mut BufReader<R>,
) -> Result<HttpRequestHead, ParseHeadError> {
    let mut raw = Vec::new();
    let mut line = Vec::new();

    loop {
        line.clear();
        let n = read_line_capped(
            reader,
            &mut line,
            MAX_HEADER_BYTES.saturating_sub(raw.len()),
        )
        .map_err(|e| match e.kind() {
            io::ErrorKind::InvalidData => ParseHeadError::TooLarge,
            _ => ParseHeadError::Io(e.to_string()),
        })?;
        if n == 0 {
            if raw.is_empty() {
                return Err(ParseHeadError::Eof);
            }
            return Err(ParseHeadError::BadRequest(
                "unexpected eof inside headers".to_string(),
            ));
        }
        raw.extend_from_slice(&line);
        if raw.len() > MAX_HEADER_BYTES {
            return Err(ParseHeadError::TooLarge);
        }
        if line == b"\r\n" || line == b"\n" {
            break;
        }
    }

    parse_request_head_bytes(&raw)
}

fn read_line_capped<R: BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    max_len: usize,
) -> io::Result<usize> {
    let mut total = 0;
    loop {
        let avail = reader.fill_buf()?;
        if avail.is_empty() {
            return Ok(total);
        }
        let newline_pos = avail.iter().position(|&b| b == b'\n');
        let take = match newline_pos {
            Some(idx) => idx + 1,
            None => avail.len(),
        };
        if total + take > max_len + 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "header too large",
            ));
        }
        out.extend_from_slice(&avail[..take]);
        reader.consume(take);
        total += take;
        if newline_pos.is_some() {
            return Ok(total);
        }
    }
}

pub fn parse_request_head_bytes(raw: &[u8]) -> Result<HttpRequestHead, ParseHeadError> {
    let text = std::str::from_utf8(raw)
        .map_err(|_| ParseHeadError::BadRequest("headers must be valid utf-8".to_string()))?;
    let mut lines = text.split('\n');
    let first = lines
        .next()
        .ok_or_else(|| ParseHeadError::BadRequest("missing request line".to_string()))?
        .trim_end_matches('\r');
    let mut parts = first.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| ParseHeadError::BadRequest("missing method".to_string()))?
        .to_string();
    let target = parts
        .next()
        .ok_or_else(|| ParseHeadError::BadRequest("missing target".to_string()))?;
    let version = parts
        .next()
        .ok_or_else(|| ParseHeadError::BadRequest("missing http version".to_string()))?;
    if !version.starts_with("HTTP/1.") {
        return Err(ParseHeadError::BadRequest(format!(
            "unsupported http version: {version}"
        )));
    }

    let (raw_path, raw_query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (target, None),
    };
    let path = percent_decode(raw_path).unwrap_or_else(|_| raw_path.to_string());
    let mut query = BTreeMap::new();
    if let Some(qs) = raw_query {
        for pair in qs.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = match pair.split_once('=') {
                Some((k, v)) => (k, v),
                None => (pair, ""),
            };
            let dk = percent_decode(k).unwrap_or_else(|_| k.to_string());
            let dv = percent_decode(v).unwrap_or_else(|_| v.to_string());
            query.insert(dk, dv);
        }
    }

    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    for raw_line in lines {
        let line = raw_line.trim_end_matches('\r');
        if line.is_empty() {
            break;
        }
        let (name, val) = line
            .split_once(':')
            .ok_or_else(|| ParseHeadError::BadRequest("malformed header line".to_string()))?;
        let key = name.trim().to_ascii_lowercase();
        let value = val.trim().to_string();
        if let Some(existing) = headers.get_mut(&key) {
            if !existing.is_empty() {
                existing.push_str(", ");
            }
            existing.push_str(&value);
        } else {
            headers.insert(key, value);
        }
    }

    let chunked = headers
        .get("transfer-encoding")
        .map(|te| {
            te.split(',')
                .any(|tok| tok.trim().eq_ignore_ascii_case("chunked"))
        })
        .unwrap_or(false);

    let content_length = match headers.get("content-length") {
        Some(raw_cl) => {
            let trimmed = raw_cl.trim();
            let parsed = trimmed
                .parse::<u64>()
                .map_err(|_| ParseHeadError::BadRequest("invalid content-length".to_string()))?;
            Some(parsed)
        }
        None => None,
    };

    if chunked && content_length.is_some() {
        return Err(ParseHeadError::BadRequest(
            "conflicting transfer-encoding and content-length".to_string(),
        ));
    }

    let expect_continue = headers
        .get("expect")
        .map(|e| e.trim().eq_ignore_ascii_case("100-continue"))
        .unwrap_or(false);

    Ok(HttpRequestHead {
        method,
        path,
        query,
        headers,
        content_length,
        chunked,
        expect_continue,
    })
}

pub fn percent_decode(input: &str) -> Result<String, ()> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(());
            }
            let hi = from_hex(bytes[i + 1]).ok_or(())?;
            let lo = from_hex(bytes[i + 2]).ok_or(())?;
            out.push((hi << 4) | lo);
            i += 3;
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub struct BodyReader<'a, R: Read> {
    inner: BodyInner<'a, R>,
}

enum BodyInner<'a, R: Read> {
    Empty,
    Fixed {
        reader: &'a mut BufReader<R>,
        remaining: u64,
    },
    Chunked(ChunkedReader<'a, R>),
}

impl<'a, R: Read> BodyReader<'a, R> {
    pub fn from_head(
        reader: &'a mut BufReader<R>,
        head: &HttpRequestHead,
        max_bytes: u64,
    ) -> Result<Self, String> {
        if head.chunked {
            Ok(Self {
                inner: BodyInner::Chunked(ChunkedReader::new(reader, max_bytes)),
            })
        } else if let Some(len) = head.content_length {
            if len > max_bytes {
                return Err(format!("payload exceeds max size ({max_bytes} bytes)"));
            }
            Ok(Self {
                inner: BodyInner::Fixed {
                    reader,
                    remaining: len,
                },
            })
        } else {
            Ok(Self {
                inner: BodyInner::Empty,
            })
        }
    }
}

impl<R: Read> Read for BodyReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &mut self.inner {
            BodyInner::Empty => Ok(0),
            BodyInner::Fixed { reader, remaining } => {
                if *remaining == 0 || buf.is_empty() {
                    return Ok(0);
                }
                let to_read = (*remaining).min(buf.len() as u64) as usize;
                let n = reader.read(&mut buf[..to_read])?;
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "truncated fixed-length body",
                    ));
                }
                *remaining -= n as u64;
                Ok(n)
            }
            BodyInner::Chunked(c) => c.read(buf),
        }
    }
}

pub struct ChunkedReader<'a, R: Read> {
    reader: &'a mut BufReader<R>,
    chunk_remaining: u64,
    done: bool,
    total_read: u64,
    max_bytes: u64,
}

impl<'a, R: Read> ChunkedReader<'a, R> {
    pub fn new(reader: &'a mut BufReader<R>, max_bytes: u64) -> Self {
        Self {
            reader,
            chunk_remaining: 0,
            done: false,
            total_read: 0,
            max_bytes,
        }
    }

    fn read_next_chunk_size(&mut self) -> io::Result<u64> {
        let mut line = Vec::new();
        let n = read_line_capped(self.reader, &mut line, 4096)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected eof reading chunk size",
            ));
        }
        let s = std::str::from_utf8(&line)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid chunk size utf-8"))?
            .trim();
        let hex_part = s.split(';').next().unwrap_or("").trim();
        u64::from_str_radix(hex_part, 16)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid hex chunk size"))
    }

    fn expect_crlf(&mut self) -> io::Result<()> {
        let mut crlf = [0u8; 2];
        self.reader.read_exact(&mut crlf)?;
        if crlf != *b"\r\n" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "missing crlf after chunk",
            ));
        }
        Ok(())
    }

    fn consume_trailers(&mut self) -> io::Result<()> {
        let mut line = Vec::new();
        for _ in 0..64 {
            line.clear();
            let n = read_line_capped(self.reader, &mut line, 4096)?;
            if n == 0 || line == b"\r\n" || line == b"\n" {
                return Ok(());
            }
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "too many chunked trailers",
        ))
    }
}

impl<R: Read> Read for ChunkedReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.chunk_remaining == 0 {
            let size = self.read_next_chunk_size()?;
            if size == 0 {
                self.consume_trailers()?;
                self.done = true;
                return Ok(0);
            }
            self.chunk_remaining = size;
        }
        let to_read = self.chunk_remaining.min(buf.len() as u64) as usize;
        let n = self.reader.read(&mut buf[..to_read])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated chunk body",
            ));
        }
        self.total_read = self.total_read.saturating_add(n as u64);
        if self.total_read > self.max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "chunked body exceeds max size",
            ));
        }
        self.chunk_remaining -= n as u64;
        if self.chunk_remaining == 0 {
            self.expect_crlf()?;
        }
        Ok(n)
    }
}

pub fn extract_multipart_boundary(content_type: &str) -> Option<String> {
    let mut parts = content_type.split(';');
    let media = parts.next()?.trim();
    if !media.eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    for param in parts {
        let (k, v) = param.trim().split_once('=')?;
        if k.trim().eq_ignore_ascii_case("boundary") {
            let unquoted = v.trim().trim_matches('"');
            if !unquoted.is_empty() && unquoted.len() <= 200 {
                return Some(unquoted.to_string());
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
pub struct ParsedPartMeta {
    pub field_name: String,
    pub filename: Option<String>,
    pub content_type: Option<String>,
}

#[derive(Debug)]
pub struct SavedPart {
    pub meta: ParsedPartMeta,
    pub temp_path: PathBuf,
    pub size: u64,
    pub prefix: Vec<u8>,
}

pub fn parse_multipart_to_dir<R: Read>(
    mut reader: R,
    boundary: &str,
    tmp_dir: &Path,
    max_total_bytes: u64,
) -> Result<Vec<SavedPart>, String> {
    let first_marker = format!("--{boundary}").into_bytes();
    let next_marker = format!("\r\n--{boundary}").into_bytes();

    let mut buf: Vec<u8> = Vec::with_capacity(128 * 1024);
    let mut scratch = [0u8; 64 * 1024];
    let mut eof = false;

    // Locate the initial boundary.
    loop {
        if let Some(pos) = find_subslice(&buf, &first_marker) {
            buf.drain(..pos + first_marker.len());
            break;
        }
        if buf.len() > 64 * 1024 {
            return Err("multipart preamble too large".to_string());
        }
        let n = reader
            .read(&mut scratch)
            .map_err(|e| format!("read multipart preamble: {e}"))?;
        if n == 0 {
            return Err("missing opening multipart boundary".to_string());
        }
        buf.extend_from_slice(&scratch[..n]);
    }

    let mut parts: Vec<SavedPart> = Vec::new();
    let mut total_written: u64 = 0;

    loop {
        // Ensure we have at least 2 bytes after boundary (-- or optional LWSP + \r\n).
        while buf.len() < 2 && !eof {
            let n = reader
                .read(&mut scratch)
                .map_err(|e| format!("read multipart delimiter: {e}"))?;
            if n == 0 {
                eof = true;
            } else {
                buf.extend_from_slice(&scratch[..n]);
            }
        }
        if buf.starts_with(b"--") {
            break;
        }
        while buf.first().is_some_and(|&b| b == b' ' || b == b'\t') {
            buf.drain(..1);
            if buf.len() < 2 && !eof {
                let n = reader
                    .read(&mut scratch)
                    .map_err(|e| format!("read multipart delimiter: {e}"))?;
                if n == 0 {
                    eof = true;
                } else {
                    buf.extend_from_slice(&scratch[..n]);
                }
            }
        }
        if buf.starts_with(b"\r\n") {
            buf.drain(..2);
        } else if buf.starts_with(b"\n") {
            buf.drain(..1);
        } else {
            return Err("malformed multipart boundary terminator".to_string());
        }

        if parts.len() >= MAX_MULTIPART_PARTS {
            return Err("too many multipart parts".to_string());
        }

        // Read part headers up to \r\n\r\n.
        let header_end = loop {
            if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
                break pos;
            }
            if buf.len() > MAX_HEADER_BYTES {
                return Err("multipart part headers too large".to_string());
            }
            let n = reader
                .read(&mut scratch)
                .map_err(|e| format!("read part headers: {e}"))?;
            if n == 0 {
                return Err("unexpected eof inside part headers".to_string());
            }
            buf.extend_from_slice(&scratch[..n]);
        };

        let header_bytes = buf[..header_end].to_vec();
        buf.drain(..header_end + 4);
        let meta = parse_part_headers(&header_bytes)?;

        let (temp_path, mut file) = create_temp_file(tmp_dir, parts.len())?;
        let mut part_size: u64 = 0;
        let mut prefix = Vec::with_capacity(64);
        let keep_tail = next_marker.len();

        let write_result: Result<(), String> = loop {
            if let Some(pos) = find_subslice(&buf, &next_marker) {
                let chunk = &buf[..pos];
                if let Err(e) = append_chunk(
                    &mut file,
                    chunk,
                    &mut prefix,
                    &mut part_size,
                    &mut total_written,
                    max_total_bytes,
                ) {
                    break Err(e);
                }
                buf.drain(..pos + next_marker.len());
                break Ok(());
            }

            if buf.len() > keep_tail {
                let safe = buf.len() - keep_tail;
                if let Err(e) = append_chunk(
                    &mut file,
                    &buf[..safe],
                    &mut prefix,
                    &mut part_size,
                    &mut total_written,
                    max_total_bytes,
                ) {
                    break Err(e);
                }
                buf.drain(..safe);
            }

            if eof {
                break Err("unexpected eof before closing multipart boundary".to_string());
            }
            let n = match reader.read(&mut scratch) {
                Ok(n) => n,
                Err(e) => break Err(format!("read multipart body: {e}")),
            };
            if n == 0 {
                eof = true;
            } else {
                buf.extend_from_slice(&scratch[..n]);
            }
        };

        if let Err(err) = write_result {
            drop(file);
            let _ = fs::remove_file(&temp_path);
            for p in &parts {
                let _ = fs::remove_file(&p.temp_path);
            }
            return Err(err);
        }

        let _ = file.flush();
        parts.push(SavedPart {
            meta,
            temp_path,
            size: part_size,
            prefix,
        });
    }

    Ok(parts)
}

fn append_chunk(
    file: &mut File,
    chunk: &[u8],
    prefix: &mut Vec<u8>,
    part_size: &mut u64,
    total_written: &mut u64,
    max_total_bytes: u64,
) -> Result<(), String> {
    if chunk.is_empty() {
        return Ok(());
    }
    *total_written = total_written.saturating_add(chunk.len() as u64);
    if *total_written > max_total_bytes {
        return Err(format!("upload exceeds max size ({max_total_bytes} bytes)"));
    }
    if prefix.len() < 64 {
        let need = 64 - prefix.len();
        prefix.extend_from_slice(&chunk[..chunk.len().min(need)]);
    }
    file.write_all(chunk)
        .map_err(|e| format!("write temp file: {e}"))?;
    *part_size += chunk.len() as u64;
    Ok(())
}

pub fn create_temp_file(dir: &Path, seq: usize) -> Result<(PathBuf, File), String> {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for attempt in 0..32u32 {
        let name = format!(".beam-{pid}-{nanos}-{seq}-{attempt}.tmp");
        let path = dir.join(name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("create temp file in {}: {e}", dir.display())),
        }
    }
    Err("could not allocate unique temp file".to_string())
}

fn parse_part_headers(raw: &[u8]) -> Result<ParsedPartMeta, String> {
    let text = std::str::from_utf8(raw).map_err(|_| "invalid utf-8 in part headers".to_string())?;
    let mut field_name = String::new();
    let mut filename = None;
    let mut filename_ext = None;
    let mut content_type = None;

    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if key.eq_ignore_ascii_case("content-disposition") {
            for param in split_header_params(val).into_iter().skip(1) {
                let Some((pk, pv)) = param.trim().split_once('=') else {
                    continue;
                };
                let pk = pk.trim();
                let pv = pv.trim();
                if pk.eq_ignore_ascii_case("name") {
                    field_name = unquote_param(pv);
                } else if pk.eq_ignore_ascii_case("filename") {
                    let s = unquote_param(pv);
                    if !s.is_empty() {
                        filename = Some(s);
                    }
                } else if pk.eq_ignore_ascii_case("filename*")
                    && let Some(decoded) = decode_rfc5987(pv)
                {
                    filename_ext = Some(decoded);
                }
            }
        } else if key.eq_ignore_ascii_case("content-type") {
            content_type = Some(val.to_string());
        }
    }

    Ok(ParsedPartMeta {
        field_name,
        filename: filename_ext.or(filename),
        content_type,
    })
}

fn split_header_params(val: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = val.as_bytes();
    let mut start = 0;
    let mut in_quotes = false;
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if b == b'\\' && in_quotes {
            escaped = true;
            continue;
        }
        if b == b'"' {
            in_quotes = !in_quotes;
        } else if b == b';' && !in_quotes {
            parts.push(&val[start..i]);
            start = i + 1;
        }
    }
    parts.push(&val[start..]);
    parts
}

fn unquote_param(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        trimmed.to_string()
    }
}

fn decode_rfc5987(raw: &str) -> Option<String> {
    let stripped = raw.trim().trim_matches('"');
    let (_, rest) = stripped.split_once("''")?;
    percent_decode_strict(rest).ok()
}

fn percent_decode_strict(input: &str) -> Result<String, ()> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(());
            }
            let hi = from_hex(bytes[i + 1]).ok_or(())?;
            let lo = from_hex(bytes[i + 2]).ok_or(())?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ())
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    let first = needle[0];
    let mut i = 0;
    let limit = haystack.len() - needle.len();
    while i <= limit {
        if haystack[i] == first && &haystack[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SniffedPayload {
    Binary {
        ext: &'static str,
        mime: &'static str,
    },
    Url,
    Text,
}

pub fn sniff_payload(prefix: &[u8], content_type: Option<&str>, total_size: u64) -> SniffedPayload {
    if prefix.len() >= 3 && prefix[0] == 0xFF && prefix[1] == 0xD8 && prefix[2] == 0xFF {
        return SniffedPayload::Binary {
            ext: "jpg",
            mime: "image/jpeg",
        };
    }
    if prefix.len() >= 8 && &prefix[..8] == b"\x89PNG\r\n\x1a\n" {
        return SniffedPayload::Binary {
            ext: "png",
            mime: "image/png",
        };
    }
    if prefix.len() >= 12 && &prefix[..4] == b"RIFF" && &prefix[8..12] == b"WEBP" {
        return SniffedPayload::Binary {
            ext: "webp",
            mime: "image/webp",
        };
    }
    if prefix.len() >= 6 && (&prefix[..6] == b"GIF87a" || &prefix[..6] == b"GIF89a") {
        return SniffedPayload::Binary {
            ext: "gif",
            mime: "image/gif",
        };
    }
    if prefix.len() >= 12 && &prefix[4..8] == b"ftyp" {
        let brand = &prefix[8..12];
        let compat = if prefix.len() >= 16 {
            &prefix[16..]
        } else {
            &[]
        };
        if is_heic_brand(brand) || has_brand(compat, is_heic_brand) {
            return SniffedPayload::Binary {
                ext: "heic",
                mime: "image/heic",
            };
        }
        if brand == b"avif"
            || brand == b"avis"
            || has_brand(compat, |b| b == b"avif" || b == b"avis")
        {
            return SniffedPayload::Binary {
                ext: "avif",
                mime: "image/avif",
            };
        }
        if brand == b"qt  " {
            return SniffedPayload::Binary {
                ext: "mov",
                mime: "video/quicktime",
            };
        }
        if brand == b"M4A " {
            return SniffedPayload::Binary {
                ext: "m4a",
                mime: "audio/mp4",
            };
        }
        return SniffedPayload::Binary {
            ext: "mp4",
            mime: "video/mp4",
        };
    }
    if prefix.len() >= 5 && &prefix[..5] == b"%PDF-" {
        return SniffedPayload::Binary {
            ext: "pdf",
            mime: "application/pdf",
        };
    }
    if prefix.len() >= 4 && &prefix[..4] == b"PK\x03\x04" {
        return SniffedPayload::Binary {
            ext: "zip",
            mime: "application/zip",
        };
    }

    if let Some(ct) = content_type {
        let media = ct
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match media.as_str() {
            "image/heic" | "image/heif" => {
                return SniffedPayload::Binary {
                    ext: "heic",
                    mime: "image/heic",
                };
            }
            "image/jpeg" | "image/jpg" => {
                return SniffedPayload::Binary {
                    ext: "jpg",
                    mime: "image/jpeg",
                };
            }
            "image/png" => {
                return SniffedPayload::Binary {
                    ext: "png",
                    mime: "image/png",
                };
            }
            "image/webp" => {
                return SniffedPayload::Binary {
                    ext: "webp",
                    mime: "image/webp",
                };
            }
            "image/gif" => {
                return SniffedPayload::Binary {
                    ext: "gif",
                    mime: "image/gif",
                };
            }
            "video/quicktime" => {
                return SniffedPayload::Binary {
                    ext: "mov",
                    mime: "video/quicktime",
                };
            }
            "video/mp4" => {
                return SniffedPayload::Binary {
                    ext: "mp4",
                    mime: "video/mp4",
                };
            }
            "application/pdf" => {
                return SniffedPayload::Binary {
                    ext: "pdf",
                    mime: "application/pdf",
                };
            }
            _ => {}
        }
    }

    if total_size > 0
        && total_size <= 64 * 1024
        && !prefix.contains(&0)
        && let Ok(s) = std::str::from_utf8(prefix)
    {
        let trimmed = s.trim();
        if is_single_url(trimmed) {
            return SniffedPayload::Url;
        }
        let ct_is_text = content_type
            .map(|c| c.to_ascii_lowercase().starts_with("text/"))
            .unwrap_or(false);
        let printable = trimmed
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'));
        if ct_is_text || (!trimmed.is_empty() && printable) {
            return SniffedPayload::Text;
        }
    }

    SniffedPayload::Binary {
        ext: "bin",
        mime: "application/octet-stream",
    }
}

pub fn is_single_url(s: &str) -> bool {
    let trimmed = s.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return false;
    }
    if trimmed.len() > 4096 || trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    trimmed.len() > "https://a".len()
}

fn is_heic_brand(b: &[u8]) -> bool {
    matches!(
        b,
        b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" | b"heif"
    )
}

fn has_brand(compat: &[u8], pred: fn(&[u8]) -> bool) -> bool {
    compat.as_chunks::<4>().0.iter().any(|b| pred(b))
}

pub fn sanitize_filename(raw: &str) -> Option<String> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if base.is_empty() || base == "." || base == ".." {
        return None;
    }

    let mut cleaned = String::with_capacity(base.len());
    for ch in base.chars() {
        if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    let cleaned = cleaned.trim_start_matches(['.', ' ']).trim();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        return None;
    }

    let (stem, ext) = match cleaned.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() && e.len() <= 16 => (s, Some(e)),
        _ => (cleaned, None),
    };

    let stem_capped = cap_utf8(stem, 120);
    if stem_capped.is_empty() {
        return None;
    }

    match ext {
        Some(e) => Some(format!("{stem_capped}.{e}")),
        None => Some(stem_capped.to_string()),
    }
}

fn cap_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

pub fn mime_from_extension(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "heic" | "heif" => "image/heic",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "mov" => "video/quicktime",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" | "md" => "text/plain; charset=utf-8",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

pub fn reserve_unique_path(dir: &Path, desired: &str) -> Result<PathBuf, String> {
    let safe = sanitize_filename(desired).unwrap_or_else(|| "drop.bin".to_string());
    let (stem, ext) = match safe.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s.to_string(), Some(e.to_string())),
        _ => (safe.clone(), None),
    };

    for idx in 0..10_000u32 {
        let candidate_name = if idx == 0 {
            safe.clone()
        } else if let Some(ref e) = ext {
            format!("{stem} ({idx}).{e}")
        } else {
            format!("{stem} ({idx})")
        };
        let path = dir.join(candidate_name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("reserve path {}: {e}", path.display())),
        }
    }
    Err("too many duplicate filenames".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct TinyReader<'a> {
        data: &'a [u8],
        pos: usize,
        step: usize,
    }

    impl Read for TinyReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.pos >= self.data.len() {
                return Ok(0);
            }
            let n = self.step.min(buf.len()).min(self.data.len() - self.pos);
            buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    #[test]
    fn parses_request_head_with_query_and_bearer() {
        let raw = b"POST /drop/tok123?foo=bar%20baz HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer abc\r\nContent-Length: 42\r\nExpect: 100-continue\r\n\r\n";
        let mut r = BufReader::new(Cursor::new(raw.as_slice()));
        let h = read_request_head(&mut r).unwrap();
        assert_eq!(h.method, "POST");
        assert_eq!(h.path, "/drop/tok123");
        assert_eq!(h.query.get("foo").map(String::as_str), Some("bar baz"));
        assert_eq!(h.bearer_token(), Some("abc"));
        assert_eq!(h.content_length, Some(42));
        assert!(h.expect_continue);
        assert!(!h.chunked);
    }

    #[test]
    fn chunked_reader_reassembles_chunks() {
        let raw = b"5;ext=1\r\nhello\r\n6\r\n world\r\n0\r\nX-Trailer: ok\r\n\r\n";
        let mut br = BufReader::new(Cursor::new(raw.as_slice()));
        let mut cr = ChunkedReader::new(&mut br, 1024);
        let mut out = String::new();
        cr.read_to_string(&mut out).unwrap();
        assert_eq!(out, "hello world");
    }

    #[test]
    fn multipart_handles_arbitrary_tiny_chunk_splits() {
        let boundary = "----WebKitFormBoundaryABC123";
        let payload = concat!(
            "------WebKitFormBoundaryABC123\r\n",
            "Content-Disposition: form-data; name=\"file\"; filename=\"Kuva.jpg\"\r\n",
            "Content-Type: image/jpeg\r\n\r\n",
            "\x01\x02\x03hello-jpg\r\n",
            "------WebKitFormBoundaryABC123\r\n",
            "Content-Disposition: form-data; name=\"file\"; filename*=UTF-8''K%C3%A4vely%20%C3%A4%C3%B6.png\r\n",
            "Content-Type: image/png\r\n\r\n",
            "second-part-bytes\r\n",
            "------WebKitFormBoundaryABC123--\r\n"
        );
        let tmp = std::env::temp_dir().join(format!("beam-mp-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp);

        for step in [1usize, 3, 7, 13, 64] {
            let reader = TinyReader {
                data: payload.as_bytes(),
                pos: 0,
                step,
            };
            let parts = parse_multipart_to_dir(reader, boundary, &tmp, 1024 * 1024).unwrap();
            assert_eq!(parts.len(), 2, "failed at step={step}");
            assert_eq!(parts[0].meta.filename.as_deref(), Some("Kuva.jpg"));
            assert_eq!(
                fs::read(&parts[0].temp_path).unwrap(),
                b"\x01\x02\x03hello-jpg"
            );
            assert_eq!(parts[1].meta.filename.as_deref(), Some("Kävely äö.png"));
            assert_eq!(fs::read(&parts[1].temp_path).unwrap(), b"second-part-bytes");
            for p in parts {
                let _ = fs::remove_file(p.temp_path);
            }
        }
        let _ = fs::remove_dir(&tmp);
    }

    #[test]
    fn sniffs_heic_jpg_png_mov_and_url() {
        let heic = b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00mif1heic";
        assert_eq!(
            sniff_payload(heic, None, 50000),
            SniffedPayload::Binary {
                ext: "heic",
                mime: "image/heic"
            }
        );
        let jpg = b"\xFF\xD8\xFF\xE1someexif";
        assert_eq!(
            sniff_payload(jpg, None, 50000),
            SniffedPayload::Binary {
                ext: "jpg",
                mime: "image/jpeg"
            }
        );
        let mov = b"\x00\x00\x00\x14ftypqt  \x00\x00\x00\x00qt  ";
        assert_eq!(
            sniff_payload(mov, None, 50000),
            SniffedPayload::Binary {
                ext: "mov",
                mime: "video/quicktime"
            }
        );
        let url = b"https://perkelelabs.com/test?x=1";
        assert_eq!(
            sniff_payload(url, Some("text/plain"), url.len() as u64),
            SniffedPayload::Url
        );
    }

    #[test]
    fn parses_quoted_filename_with_semicolon() {
        let meta = parse_part_headers(
            b"Content-Disposition: form-data; name=\"file\"; filename=\"a;b.jpg\"\r\nContent-Type: image/jpeg",
        )
        .unwrap();
        assert_eq!(meta.filename.as_deref(), Some("a;b.jpg"));
    }

    #[test]
    fn sanitizes_traversal_and_hidden_filenames() {
        assert_eq!(
            sanitize_filename("../../etc/passwd"),
            Some("passwd".to_string())
        );
        assert_eq!(
            sanitize_filename("..hidden.jpg"),
            Some("hidden.jpg".to_string())
        );
        assert_eq!(sanitize_filename(".."), None);
        assert_eq!(
            sanitize_filename("Kesäkuva 2026.HEIC"),
            Some("Kesäkuva 2026.HEIC".to_string())
        );
    }
}
