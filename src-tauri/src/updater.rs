//! Software update checking (GitHub Releases / Tauri-style `latest.json`),
//! portable vs installed mode detection, and bundled MIT/LGPL license notices.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DEFAULT_UPDATE_FEED_URL: &str =
    "https://github.com/onestepchao/EditMW/releases/latest/download/latest.json";

pub const LICENSE_MIT_TEXT: &str = include_str!("../../LICENSE");
pub const THIRD_PARTY_NOTICES_TEXT: &str = include_str!("../../THIRD_PARTY_NOTICES.txt");
pub const FFMPEG_LGPL_LICENSE_TEXT: &str = include_str!("../../FFMPEG_LGPL_LICENSE.txt");

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub status: String, // "up_to_date" | "update_available" | "error"
    pub current_version: String,
    pub latest_version: Option<String>,
    pub release_notes: Option<String>,
    pub download_url: Option<String>,
    pub portable_url: Option<String>,
    pub sha256: Option<String>,
    pub published_at: Option<String>,
    pub feed_url: String,
    pub checked_at: f64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseBundle {
    pub mit: String,
    pub third_party: String,
    pub ffmpeg_lgpl: String,
}

pub fn bundled_licenses() -> LicenseBundle {
    LicenseBundle {
        mit: LICENSE_MIT_TEXT.to_string(),
        third_party: THIRD_PARTY_NOTICES_TEXT.to_string(),
        ffmpeg_lgpl: FFMPEG_LGPL_LICENSE_TEXT.to_string(),
    }
}

/// Detect whether `editmw.exe` is running from a Portable bundle (`portable.flag`
/// next to the executable) or a standard installation.
pub fn is_portable_install() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join("portable.flag").exists()))
        .unwrap_or(false)
}

/// Root data directory for EditMW:
/// - Portable mode: `<exe_dir>\EditMW-Data` (if writable)
/// - Installed mode: `%APPDATA%\EditMW` (fallback to `%TEMP%\EditMW`)
pub fn app_data_root() -> PathBuf {
    if is_portable_install() {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let candidate = dir.join("EditMW-Data");
                if std::fs::create_dir_all(&candidate).is_ok() {
                    return candidate;
                }
            }
        }
    }
    let primary = dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("EditMW");
    if std::fs::create_dir_all(&primary).is_ok() {
        return primary;
    }
    std::env::temp_dir().join("EditMW")
}

pub fn install_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn resolve_feed_url(override_url: Option<&str>) -> String {
    if let Some(u) = override_url.map(str::trim).filter(|s| !s.is_empty()) {
        return u.to_string();
    }
    if let Ok(env_u) = std::env::var("EDITMW_UPDATE_URL") {
        if !env_u.trim().is_empty() {
            return env_u.trim().to_string();
        }
    }
    DEFAULT_UPDATE_FEED_URL.to_string()
}

pub fn check_for_updates(current_version: &str, feed_override: Option<&str>) -> UpdateCheckResult {
    let feed_url = resolve_feed_url(feed_override);
    let now = unix_now();

    let raw = match fetch_manifest_text(&feed_url, current_version) {
        Ok(text) => text,
        Err(err) => {
            return UpdateCheckResult {
                status: "error".into(),
                current_version: current_version.to_string(),
                latest_version: None,
                release_notes: None,
                download_url: None,
                portable_url: None,
                sha256: None,
                published_at: None,
                feed_url,
                checked_at: now,
                error: Some(err),
            };
        }
    };

    parse_update_manifest(&raw, current_version, &feed_url, now)
}

fn fetch_manifest_text(feed_url: &str, current_version: &str) -> Result<String, String> {
    if let Some(local) = feed_url.strip_prefix("file://") {
        let trimmed = local.trim_start_matches('/');
        let path = if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
            PathBuf::from(trimmed)
        } else {
            PathBuf::from(local)
        };
        return std::fs::read_to_string(&path)
            .map_err(|e| format!("failed to read local update feed {}: {e}", path.display()));
    }
    if Path::new(feed_url).exists() {
        return std::fs::read_to_string(feed_url)
            .map_err(|e| format!("failed to read local update feed {feed_url}: {e}"));
    }

    let mut cmd = Command::new("curl.exe");
    cmd.args([
        "-fsSL",
        "--max-time",
        "10",
        "-H",
        "Accept: application/json",
        "-H",
        &format!("User-Agent: EditMW/{current_version} (Windows)"),
        feed_url,
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("failed to run curl.exe for update check: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("update server returned exit code {:?}", out.status.code())
        } else {
            stderr
        });
    }
    String::from_utf8(out.stdout).map_err(|e| format!("invalid UTF-8 update feed: {e}"))
}

/// Parses either Tauri/EditMW `latest.json` OR GitHub Releases API JSON.
pub fn parse_update_manifest(
    raw: &str,
    current_version: &str,
    feed_url: &str,
    checked_at: f64,
) -> UpdateCheckResult {
    let val: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(e) => {
            return UpdateCheckResult {
                status: "error".into(),
                current_version: current_version.to_string(),
                latest_version: None,
                release_notes: None,
                download_url: None,
                portable_url: None,
                sha256: None,
                published_at: None,
                feed_url: feed_url.to_string(),
                checked_at,
                error: Some(format!("invalid update manifest JSON: {e}")),
            };
        }
    };

    // Detect schema: GitHub Releases API (`tag_name`) vs Tauri/EditMW `latest.json` (`version`).
    let version_raw = val
        .get("version")
        .or_else(|| val.get("tag_name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let latest_version = version_raw.trim_start_matches(['v', 'V']).to_string();

    if latest_version.is_empty() {
        return UpdateCheckResult {
            status: "error".into(),
            current_version: current_version.to_string(),
            latest_version: None,
            release_notes: None,
            download_url: None,
            portable_url: None,
            sha256: None,
            published_at: None,
            feed_url: feed_url.to_string(),
            checked_at,
            error: Some("manifest missing version / tag_name".into()),
        };
    }

    let release_notes = val
        .get("notes")
        .or_else(|| val.get("body"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let published_at = val
        .get("pub_date")
        .or_else(|| val.get("published_at"))
        .and_then(Value::as_str)
        .map(str::to_string);

    // Resolve Windows x64 installer + portable URLs.
    let win_platform = val
        .get("platforms")
        .and_then(|p| p.get("windows-x86_64").or_else(|| p.get("windows-x86_64-nsis")));

    let mut download_url = win_platform
        .and_then(|w| w.get("url"))
        .or_else(|| val.get("url"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut portable_url = win_platform
        .and_then(|w| w.get("portable_url").or_else(|| w.get("portableUrl")))
        .or_else(|| val.get("portable_url").or_else(|| val.get("portableUrl")))
        .and_then(Value::as_str)
        .map(str::to_string);
    let sha256 = win_platform
        .and_then(|w| w.get("sha256"))
        .or_else(|| val.get("sha256"))
        .and_then(Value::as_str)
        .map(str::to_string);

    // GitHub Releases assets fallback.
    if let Some(assets) = val.get("assets").and_then(Value::as_array) {
        for a in assets {
            let name = a
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let dl = a
                .get("browser_download_url")
                .and_then(Value::as_str)
                .map(str::to_string);
            if download_url.is_none() && name.ends_with(".exe") {
                download_url = dl.clone();
            }
            if portable_url.is_none() && name.contains("portable") && name.ends_with(".zip") {
                portable_url = dl;
            }
        }
    }
    if download_url.is_none() {
        download_url = val.get("html_url").and_then(Value::as_str).map(str::to_string);
    }

    let newer = is_newer_version(current_version, &latest_version);
    UpdateCheckResult {
        status: if newer {
            "update_available".into()
        } else {
            "up_to_date".into()
        },
        current_version: current_version.to_string(),
        latest_version: Some(latest_version),
        release_notes,
        download_url,
        portable_url,
        sha256,
        published_at,
        feed_url: feed_url.to_string(),
        checked_at,
        error: None,
    }
}

/// Download an update installer (`.exe`) or portable zip to `%TEMP%\EditMW\updates`,
/// verify optional SHA-256, and open/launch it.
pub fn download_and_open_update(url: &str, expected_sha256: Option<&str>) -> Result<PathBuf, String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("update URL must start with https:// or http://".into());
    }
    let dir = std::env::temp_dir().join("EditMW").join("updates");
    std::fs::create_dir_all(&dir).map_err(|e| format!("failed to create updates dir: {e}"))?;
    let raw_name = url
        .split('/')
        .next_back()
        .unwrap_or("EditMW-update.exe")
        .split('?')
        .next()
        .unwrap_or("EditMW-update.exe");
    let safe_name: String = raw_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dest = dir.join(if safe_name.is_empty() {
        "EditMW-update.exe".to_string()
    } else {
        safe_name
    });

    let mut cmd = Command::new("curl.exe");
    cmd.args(["-fsSL", "--max-time", "180", "-o"])
        .arg(&dest)
        .arg(url);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("failed to download update: {e}"))?;
    if !out.status.success() {
        let _ = std::fs::remove_file(&dest);
        return Err(format!(
            "download failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }

    if let Some(exp) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
        let bytes = std::fs::read(&dest).map_err(|e| e.to_string())?;
        let actual = sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(exp) {
            let _ = std::fs::remove_file(&dest);
            return Err(format!(
                "SHA-256 mismatch: expected {exp}, got {actual}"
            ));
        }
    }

    if dest
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        Command::new(&dest)
            .spawn()
            .map_err(|e| format!("failed to launch installer: {e}"))?;
    } else {
        open_folder_in_explorer(&dir)?;
    }

    Ok(dest)
}

pub fn open_folder_in_explorer(path: &Path) -> Result<(), String> {
    let _ = std::fs::create_dir_all(path);
    Command::new("explorer.exe")
        .arg(path)
        .spawn()
        .map_err(|e| format!("failed to open Explorer: {e}"))?;
    Ok(())
}

pub fn open_external_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("URL must start with https:// or http://".into());
    }
    Command::new("cmd.exe")
        .args(["/C", "start", "", url])
        .spawn()
        .map_err(|e| format!("failed to open URL: {e}"))?;
    Ok(())
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    parse_semver(candidate) > parse_semver(current)
}

fn parse_semver(s: &str) -> (u64, u64, u64) {
    let clean = s
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    let mut parts = clean.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Compact pure-Rust SHA-256 for verifying downloaded update installers.
pub fn sha256_hex(data: &[u8]) -> String {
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
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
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
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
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

    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_and_manifest_parsing() {
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));

        // Tauri / EditMW latest.json format
        let tauri_json = r#"{
          "version": "0.2.0",
          "notes": "Faster export + Codex polish",
          "pub_date": "2026-12-08T12:00:00Z",
          "platforms": {
            "windows-x86_64": {
              "url": "https://example.com/EditMW_0.2.0_x64-setup.exe",
              "portable_url": "https://example.com/EditMW-0.2.0-win64-portable.zip",
              "sha256": "deadbeef"
            }
          }
        }"#;
        let r = parse_update_manifest(tauri_json, "0.1.0", "https://example.com/latest.json", 0.0);
        assert_eq!(r.status, "update_available");
        assert_eq!(r.latest_version.as_deref(), Some("0.2.0"));
        assert_eq!(
            r.download_url.as_deref(),
            Some("https://example.com/EditMW_0.2.0_x64-setup.exe")
        );
        assert_eq!(
            r.portable_url.as_deref(),
            Some("https://example.com/EditMW-0.2.0-win64-portable.zip")
        );
        assert_eq!(r.sha256.as_deref(), Some("deadbeef"));

        // GitHub Releases API format
        let gh_json = r#"{
          "tag_name": "v0.1.0",
          "body": "Initial release",
          "assets": [
            { "name": "EditMW_0.1.0_x64-setup.exe", "browser_download_url": "https://gh/setup.exe" },
            { "name": "EditMW-0.1.0-win64-portable.zip", "browser_download_url": "https://gh/portable.zip" }
          ]
        }"#;
        let r2 = parse_update_manifest(gh_json, "0.1.0", "https://api.github.com/...", 0.0);
        assert_eq!(r2.status, "up_to_date");
        assert_eq!(r2.download_url.as_deref(), Some("https://gh/setup.exe"));
        assert_eq!(r2.portable_url.as_deref(), Some("https://gh/portable.zip"));

        // SHA-256 known vector ("abc")
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn bundled_licenses_include_mit_and_lgpl() {
        let lic = bundled_licenses();
        assert!(lic.mit.contains("Wonder Assembly LLC"));
        assert!(lic.third_party.contains("avcodec-63.dll"));
        assert!(lic.ffmpeg_lgpl.contains("GNU LESSER GENERAL PUBLIC LICENSE"));
    }
}
