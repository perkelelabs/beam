use std::env;
use std::fs;
use std::net::{IpAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::config::home_dir;

pub const NAN_SERVICE_NAME: &str = "_beam._tcp";
pub const DEFAULT_NAN_CTRL_DIR: &str = "/run/beam-nan";

/// Pure SHA-256 implementation (FIPS 180-4) with zero external dependencies.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in padded.as_chunks::<64>().0 {
        for (i, slot) in w.iter_mut().take(16).enumerate() {
            let b = &chunk[i * 4..i * 4 + 4];
            *slot = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Wi-Fi Aware Service ID (first 6 bytes of SHA-256 of lowercase service name).
pub fn nan_service_id(service_name: &str) -> [u8; 6] {
    let lower = service_name.to_ascii_lowercase();
    let digest = sha256(lower.as_bytes());
    let mut id = [0u8; 6];
    id.copy_from_slice(&digest[..6]);
    id
}

/// Encodes Beam SDEA/SSI TLVs: Transport Port (0x00), TCP Protocol (0x01), Host Label (0x02).
pub fn encode_service_ssi(port: u16, host_label: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(48);
    // TLV 0x00: Transport Port (big-endian u16)
    out.push(0x00);
    out.push(2);
    out.extend_from_slice(&port.to_be_bytes());
    // TLV 0x01: Transport Protocol (TCP = 0x06)
    out.push(0x01);
    out.push(1);
    out.push(0x06);
    // TLV 0x02: Host Label (capped to 32 bytes)
    let host_bytes = host_label.as_bytes();
    let capped_len = host_bytes.len().min(32);
    if capped_len > 0 {
        out.push(0x02);
        out.push(capped_len as u8);
        out.extend_from_slice(&host_bytes[..capped_len]);
    }
    out
}

pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Allows only IPv6 link-local (fe80::/10) or loopback peers on the NAN listener.
pub fn is_nan_peer_allowed(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return mapped.is_loopback();
            }
            let seg0 = v6.segments()[0];
            (seg0 & 0xffc0) == 0xfe80
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NanHardwareCaps {
    pub supports_nan: bool,
    pub supports_nan_data: bool,
    pub concurrent_managed_nan: bool,
}

pub fn parse_iw_phy_nan_capabilities(iw_phy_output: &str) -> NanHardwareCaps {
    let mut caps = NanHardwareCaps::default();
    let mut in_modes = false;
    let mut in_combos = false;

    for raw_line in iw_phy_output.lines() {
        let line = raw_line.trim();
        if line.starts_with("Supported interface modes:") {
            in_modes = true;
            in_combos = false;
            continue;
        }
        if line.starts_with("valid interface combinations:") {
            in_combos = true;
            in_modes = false;
            continue;
        }
        if in_modes {
            if !line.starts_with('*') && !line.is_empty() {
                in_modes = false;
            } else {
                let mode = line.trim_start_matches('*').trim();
                if mode == "NAN" {
                    caps.supports_nan = true;
                } else if mode == "Unknown mode (13)"
                    || mode.eq_ignore_ascii_case("NAN-data")
                    || mode.eq_ignore_ascii_case("NAN_DATA")
                {
                    caps.supports_nan_data = true;
                }
            }
        }
        if in_combos {
            if !line.starts_with('*')
                && !line.starts_with("total ")
                && !line.is_empty()
                && !line.starts_with('#')
            {
                in_combos = false;
            } else if line.contains("managed") && line.contains("NAN") {
                caps.concurrent_managed_nan = true;
            }
        }
    }
    caps
}

pub fn parse_iw_dev_nan_interfaces(iw_dev_output: &str) -> Vec<String> {
    let mut ifaces = Vec::new();
    let mut current: Option<String> = None;
    let mut is_named = false;

    for raw_line in iw_dev_output.lines() {
        let line = raw_line.trim();
        if line == "Unnamed/non-netdev interface" {
            current = None;
            is_named = false;
        } else if let Some(name) = line.strip_prefix("Interface ") {
            current = Some(name.trim().to_string());
            is_named = true;
        } else if let Some(wdev) = line.strip_prefix("wdev ") {
            if !is_named {
                current = Some(format!("wdev {}", wdev.trim()));
            }
        } else if let Some(kind) = line.strip_prefix("type ") {
            let k = kind.trim();
            if (k.eq_ignore_ascii_case("NAN")
                || k.eq_ignore_ascii_case("NAN-data")
                || k.eq_ignore_ascii_case("NAN_DATA")
                || k == "Unknown mode (13)")
                && let Some(name) = current.take()
            {
                if name.starts_with("wdev ") {
                    ifaces.push(format!("{name} ({k})"));
                } else {
                    ifaces.push(name);
                }
            }
            current = None;
            is_named = false;
        }
    }
    ifaces
}

pub fn detect_nan_supplicant_bin() -> Option<PathBuf> {
    let candidates = [
        home_dir().join(".local/lib/beam/beam-wpa-supplicant"),
        PathBuf::from("/usr/local/libexec/beam-wpa-supplicant"),
        PathBuf::from("/usr/sbin/wpa_supplicant"),
    ];
    candidates
        .into_iter()
        .find(|path| path.is_file() && binary_supports_nan_publish(path))
}

pub fn detect_nan_wpa_cli_bin() -> Option<PathBuf> {
    let candidates = [
        home_dir().join(".local/lib/beam/beam-wpa-cli"),
        PathBuf::from("/usr/local/libexec/beam-wpa-cli"),
        PathBuf::from("/usr/sbin/wpa_cli"),
        PathBuf::from("/usr/bin/wpa_cli"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

fn binary_supports_nan_publish(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    contains_bytes(&bytes, b"NAN_PUBLISH") && contains_bytes(&bytes, b"NAN_START")
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

pub fn probe_hardware_caps() -> NanHardwareCaps {
    let output = Command::new("iw")
        .args(["phy0", "info"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match output {
        Ok(out) if out.status.success() => {
            parse_iw_phy_nan_capabilities(&String::from_utf8_lossy(&out.stdout))
        }
        _ => NanHardwareCaps::default(),
    }
}

pub fn probe_active_nan_interfaces() -> Vec<String> {
    let output = Command::new("iw")
        .arg("dev")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match output {
        Ok(out) if out.status.success() => {
            parse_iw_dev_nan_interfaces(&String::from_utf8_lossy(&out.stdout))
        }
        _ => Vec::new(),
    }
}

fn nan_listener_reachable(port: u16) -> bool {
    TcpStream::connect_timeout(
        &format!("[::1]:{port}").parse().unwrap(),
        Duration::from_millis(250),
    )
    .is_ok()
}

pub fn print_nan_status(nan_enabled: bool, nan_port: u16, host_label: &str) {
    let caps = probe_hardware_caps();
    let ifaces = probe_active_nan_interfaces();
    let svc_id = nan_service_id(NAN_SERVICE_NAME);
    let ssi = encode_service_ssi(nan_port, host_label);
    let supplicant = detect_nan_supplicant_bin();
    let listener_up = nan_listener_reachable(nan_port);

    println!("=== Beam Wi-Fi Aware (NAN) Status ===");
    println!("Service name:   {NAN_SERVICE_NAME}");
    println!("Service ID:     {}", hex_encode(&svc_id));
    println!("SSI payload:    {}", hex_encode(&ssi));
    println!(
        "Daemon port:    [::]:{nan_port} ({})",
        if !nan_enabled {
            "disabled in config"
        } else if listener_up {
            "listening"
        } else {
            "not listening"
        }
    );
    println!(
        "HW NAN mode:    {}",
        if caps.supports_nan { "yes" } else { "no" }
    );
    println!(
        "HW NAN Data:    {}",
        if caps.supports_nan_data { "yes" } else { "no" }
    );
    println!(
        "Concurrent:     {}",
        if caps.concurrent_managed_nan {
            "yes (managed + NAN)"
        } else {
            "no"
        }
    );
    println!(
        "NAN supplicant: {}",
        supplicant
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "not installed (run scripts/build-nan-supplicant.sh)".to_string())
    );
    println!(
        "Active ifaces:  {}",
        if ifaces.is_empty() {
            "none".to_string()
        } else {
            ifaces.join(", ")
        }
    );
}

pub fn cmd_nan_publish(args: &[String], nan_port: u16, host_label: &str) -> Result<(), String> {
    let mut ctrl_dir = PathBuf::from(DEFAULT_NAN_CTRL_DIR);
    let mut iface = "nan0".to_string();
    let mut pbm: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ctrl" => {
                i += 1;
                ctrl_dir = PathBuf::from(args.get(i).ok_or("--ctrl requires a path")?);
            }
            "--iface" => {
                i += 1;
                iface = args.get(i).ok_or("--iface requires a name")?.clone();
            }
            "--pbm" => {
                i += 1;
                pbm = Some(args.get(i).ok_or("--pbm requires a value")?.clone());
            }
            other => return Err(format!("unknown nan publish option: {other}")),
        }
        i += 1;
    }

    let sock = ctrl_dir.join(&iface);
    let ssi_hex = hex_encode(&encode_service_ssi(nan_port, host_label));
    if !sock.exists() {
        let cli_hint = env::current_exe()
            .ok()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "beam".to_string());
        return Err(format!(
            "NAN control socket {} not found.\nStart the NAN supplicant first (e.g. sudo /tmp/beam-nan-start.sh or systemctl start beam-nan.service),\nthen re-run: {cli_hint} nan publish",
            sock.display()
        ));
    }

    let wpa_cli = detect_nan_wpa_cli_bin()
        .ok_or("beam-wpa-cli not found; run scripts/build-nan-supplicant.sh")?;
    let ctrl_str = ctrl_dir.to_string_lossy().into_owned();

    let run_cli = |cmd_args: &[&str]| -> Result<String, String> {
        let out = Command::new(&wpa_cli)
            .args(["-p", &ctrl_str, "-i", &iface])
            .args(cmd_args)
            .output()
            .map_err(|e| format!("run wpa_cli {}: {e}", cmd_args.join(" ")))?;
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if !out.status.success() {
            return Err(format!(
                "wpa_cli {} failed: {}",
                cmd_args.join(" "),
                if stderr.is_empty() { &stdout } else { &stderr }
            ));
        }
        Ok(stdout)
    };

    // Pre-start config (ignore non-fatal failure if already started).
    let _ = run_cli(&["NAN_SET", "master_pref", "10"]);
    let _ = run_cli(&["NAN_SET", "dual_band", "0"]);

    let start_resp = run_cli(&["NAN_START"])?;
    if start_resp == "FAIL" {
        return Err("NAN_START returned FAIL (check supplicant log)".to_string());
    }

    // Brief pause for cluster formation before publishing.
    std::thread::sleep(Duration::from_millis(1000));

    let service_arg = format!("service_name={NAN_SERVICE_NAME}");
    let ssi_arg = format!("ssi={ssi_hex}");
    let mut pub_args = vec![
        "NAN_PUBLISH".to_string(),
        service_arg,
        "sync=1".to_string(),
        "srv_proto_type=2".to_string(),
        "fsd=0".to_string(),
        ssi_arg,
        "data_path=1".to_string(),
    ];
    if let Some(pbm_val) = pbm {
        pub_args.push(format!("pbm={pbm_val}"));
    }
    let pub_refs: Vec<&str> = pub_args.iter().map(String::as_str).collect();
    let resp = run_cli(&pub_refs)?;
    if resp == "FAIL" || resp.is_empty() {
        return Err(format!(
            "NAN_PUBLISH returned '{resp}' (check supplicant log)"
        ));
    }

    println!("Published {NAN_SERVICE_NAME} on {iface} (port {nan_port}, publish_id: {resp})");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            hex_encode(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex_encode(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let id = nan_service_id("_beam._tcp");
        assert_eq!(id.len(), 6);
        assert_eq!(nan_service_id("_BEAM._TCP"), id);
    }

    #[test]
    fn encodes_service_ssi_tlvs() {
        let ssi = encode_service_ssi(8772, "alice");
        // Transport Port: 0x00, len 2, 8772 (0x2244)
        assert_eq!(&ssi[0..4], &[0x00, 0x02, 0x22, 0x44]);
        // Transport Protocol: 0x01, len 1, TCP (0x06)
        assert_eq!(&ssi[4..7], &[0x01, 0x01, 0x06]);
        // Host label: 0x02, len 5, "alice"
        assert_eq!(&ssi[7..9], &[0x02, 0x05]);
        assert_eq!(&ssi[9..14], b"alice");
    }

    #[test]
    fn nan_peer_filter_allows_only_link_local_and_loopback() {
        assert!(is_nan_peer_allowed("fe80::1".parse().unwrap()));
        assert!(is_nan_peer_allowed("febf::abcd".parse().unwrap()));
        assert!(is_nan_peer_allowed("::1".parse().unwrap()));
        assert!(is_nan_peer_allowed("127.0.0.1".parse().unwrap()));
        assert!(!is_nan_peer_allowed("2001:db8::1".parse().unwrap()));
        assert!(!is_nan_peer_allowed("fd7a:115c::1".parse().unwrap()));
        assert!(!is_nan_peer_allowed("192.168.1.50".parse().unwrap()));
    }

    #[test]
    fn parses_fedora_intel_iw_phy_capabilities() {
        let sample = r#"
	Supported interface modes:
		 * IBSS
		 * managed
		 * AP
		 * P2P-device
		 * NAN
		 * Unknown mode (13)
	Band 1:
		Capabilities: 0x19ef
	valid interface combinations:
		 * #{ managed } <= 2, #{ P2P-client, P2P-GO } <= 1, #{ P2P-device } <= 1,
		   total <= 4, #channels <= 2
		 * #{ managed } <= 1, #{ NAN } <= 1, #{ Unknown mode (13) } <= 2,
		   total <= 4, #channels <= 3
	HT Capability overrides:
"#;
        let caps = parse_iw_phy_nan_capabilities(sample);
        assert!(caps.supports_nan);
        assert!(caps.supports_nan_data);
        assert!(caps.concurrent_managed_nan);
    }

    #[test]
    fn parses_iw_dev_named_and_unnamed_nan_interfaces() {
        let sample = r#"
phy#0
	Unnamed/non-netdev interface
		wdev 0x7
		addr 64:57:ba:b9:07:12
		type NAN
	Unnamed/non-netdev interface
		wdev 0x6
		addr 64:57:ba:b9:07:13
		type P2P-device
	Interface beam-ndp0
		ifindex 8
		wdev 0x8
		addr 64:57:ba:b9:07:14
		type Unknown mode (13)
	Interface wlp0s20f3
		ifindex 3
		wdev 0x1
		addr 9e:06:da:b3:fd:b9
		type managed
"#;
        assert_eq!(
            parse_iw_dev_nan_interfaces(sample),
            vec!["wdev 0x7 (NAN)", "beam-ndp0"]
        );
    }
}
