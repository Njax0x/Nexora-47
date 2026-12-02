use crate::download;
use crate::launch::emit_progress;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use tauri::AppHandle;

const REPO: &str = "Njax0x/Nexora-47";
const ASSET: &str = "leila.exe";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub version: String,
    pub notes: String,
    pub url: String,
    pub size: u64,
    pub digest: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn parts(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split(['.', '-']).map_while(|p| p.parse().ok()).collect()
}

pub fn newer(remote: &str, local: &str) -> bool {
    let (r, l) = (parts(remote), parts(local));
    if r.is_empty() {
        return false;
    }
    for i in 0..r.len().max(l.len()) {
        let (a, b) = (r.get(i).copied().unwrap_or(0), l.get(i).copied().unwrap_or(0));
        if a != b {
            return a > b;
        }
    }
    false
}

pub fn check() -> Option<Update> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut response = download::agent()
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .ok()?;
    let release: Release = response.body_mut().read_json().ok()?;
    if release.draft || release.prerelease || !newer(&release.tag_name, current()) {
        return None;
    }
    let asset = release.assets.into_iter().find(|a| a.name.eq_ignore_ascii_case(ASSET))?;
    let prefix = format!("https://github.com/{REPO}/releases/download/");
    if !asset.browser_download_url.starts_with(&prefix) || asset.size == 0 {
        return None;
    }
    // A release is only offered with GitHub's SHA-256 of its exe: without it a broken or swapped
    // download could not be told from the real one.
    let digest = asset.digest.as_deref().and_then(sha256_hex)?;
    Some(Update {
        version: release.tag_name.trim_start_matches(['v', 'V']).to_string(),
        notes: release.body.unwrap_or_default().trim().to_string(),
        url: asset.browser_download_url,
        size: asset.size,
        digest,
    })
}

/// GitHub's `sha256:<64 hex>` digest as lowercase hex, or `None` if it is not one.
fn sha256_hex(digest: &str) -> Option<String> {
    let hex = digest.trim().strip_prefix("sha256:")?.to_ascii_lowercase();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

fn sha256(path: &Path) -> Result<String, String> {
    // Hash large release binaries incrementally instead of loading the whole executable into RAM.
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 128 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn old_copy(exe: &Path) -> PathBuf {
    exe.with_extension("old.exe")
}

/// Removes the copy an update left behind, and a half-downloaded one. The old process may still be
/// closing when the new one starts, so the old copy is tried for a few seconds.
pub fn clean_up() {
    let Ok(exe) = std::env::current_exe() else { return };
    let _ = std::fs::remove_file(exe.with_extension("new.exe"));
    let old = old_copy(&exe);
    for _ in 0..20 {
        if !old.exists() || std::fs::remove_file(&old).is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

pub fn install(app: &AppHandle) -> Result<PathBuf, String> {
    let update = check().ok_or("No update found.")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let fresh = exe.with_extension("new.exe");
    let label = format!("Downloading Leila {}", update.version);
    let mut report = |got: u64, total: u64| {
        emit_progress(app, "update", &label, format!("{:.1} of {:.1} MB", got as f64 / 1_048_576.0, total as f64 / 1_048_576.0), got, total);
    };
    download::file(&update.url, &fresh, &mut report)?;
    let size = std::fs::metadata(&fresh).map(|m| m.len()).unwrap_or(0);
    if size != update.size {
        let _ = std::fs::remove_file(&fresh);
        return Err("The download was incomplete. Try again.".into());
    }
    let downloaded_digest = match sha256(&fresh) {
        Ok(digest) => digest,
        Err(error) => {
            let _ = std::fs::remove_file(&fresh);
            return Err(format!("could not verify the downloaded file: {error}"));
        }
    };
    if downloaded_digest != update.digest {
        let _ = std::fs::remove_file(&fresh);
        return Err("The download did not match the release. Try again.".into());
    }
    let old = old_copy(&exe);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| format!("could not replace Leila: {e}"))?;
    if let Err(e) = std::fs::rename(&fresh, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("could not replace Leila: {e}"));
    }
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("v0.2.0", "0.1.0"));
        assert!(newer("0.1.1", "0.1.0"));
        assert!(newer("v1.0", "0.9.9"));
        assert!(!newer("v0.1.0", "0.1.0"));
        assert!(!newer("0.0.9", "0.1.0"));
        assert!(!newer("latest", "0.1.0"));
        assert!(newer("v0.2.0-beta", "0.1.9"));
        assert!(!newer("v0.1.0-rc1", "0.1.0"));
    }

    #[test]
    fn hashes_files_incrementally() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("nexora-hash-test-{}-{unique}", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();

        assert_eq!(
            sha256(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn digests_must_be_sha256() {
        let hex = "a".repeat(64);
        assert_eq!(sha256_hex(&format!("sha256:{}", hex.to_uppercase())), Some(hex.clone()));
        assert_eq!(sha256_hex(&hex), None);
        assert_eq!(sha256_hex("sha256:abc"), None);
        assert_eq!(sha256_hex(&format!("sha1:{hex}")), None);
        assert_eq!(sha256_hex(&format!("sha256:{}", "g".repeat(64))), None);
    }
}
