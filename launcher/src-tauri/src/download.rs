use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use ureq::ResponseExt;

pub const STREAMLINE_TAG: &str = "v2.14.16";
pub const STREAMLINE_ARCHIVE_SIZE: u64 = 276_016_170;
pub const STREAMLINE_FILES: [&str; 8] = [
    "sl.interposer.dll",
    "sl.common.dll",
    "sl.dlss.dll",
    "sl.dlss_g.dll",
    "sl.reflex.dll",
    "sl.pcl.dll",
    "nvngx_dlss.dll",
    "nvngx_dlssg.dll",
];
pub const VC_REDIST: &str = "https://aka.ms/vs/17/release/vc_redist.x64.exe";

const CHUNK: u64 = 4 * 1024 * 1024;

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent("Leila")
        .timeout_global(Some(std::time::Duration::from_secs(120)))
        .build()
        .into()
}

struct Remote<'a> {
    agent: ureq::Agent,
    url: String,
    len: u64,
    pos: u64,
    buf_start: u64,
    buf: Vec<u8>,
    fetched: u64,
    progress: &'a mut dyn FnMut(u64),
}

fn parse_content_range(value: &str) -> Option<(u64, u64, u64)> {
    let value = value.strip_prefix("bytes ")?;
    let (range, total) = value.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let (start, end, total) = (start.parse().ok()?, end.parse().ok()?, total.parse().ok()?);
    if start > end || end >= total {
        return None;
    }
    Some((start, end, total))
}

impl<'a> Remote<'a> {
    fn open(url: &str, progress: &'a mut dyn FnMut(u64)) -> Result<Remote<'a>, String> {
        let agent = agent();
        let head = agent.head(url).call().map_err(|e| e.to_string())?;
        let len = head
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|len| *len > 0)
            .ok_or("the server did not return a valid file size")?;
        if len != STREAMLINE_ARCHIVE_SIZE {
            return Err(format!(
                "NVIDIA Streamline {STREAMLINE_TAG} archive size mismatch: expected {STREAMLINE_ARCHIVE_SIZE} bytes, received {len}."
            ));
        }
        let url = head.get_uri().to_string();
        Ok(Remote { agent, url, len, pos: 0, buf_start: 0, buf: Vec::new(), fetched: 0, progress })
    }

    fn fill(&mut self) -> std::io::Result<()> {
        let end = self.pos.saturating_add(CHUNK).min(self.len) - 1;
        let expected = end - self.pos + 1;
        let mut response = self
            .agent
            .get(&self.url)
            .header("Range", &format!("bytes={}-{}", self.pos, end))
            .call()
            .map_err(std::io::Error::other)?;

        // ZIP readers seek around the archive. Never accept a server that ignores Range and
        // returns the entire archive: that can turn a small window read into a large allocation.
        let content_range = response
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range);
        if content_range != Some((self.pos, end, self.len)) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "the server returned an invalid byte range",
            ));
        }

        if let Some(content_len) = response
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
        {
            if content_len != expected {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "the server returned an unexpected range length",
                ));
            }
        }

        let capacity = usize::try_from(expected).map_err(std::io::Error::other)?;
        let mut data = Vec::with_capacity(capacity);
        response
            .body_mut()
            .as_reader()
            .take(expected + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 != expected {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "the server returned an incomplete byte range",
            ));
        }

        self.buf_start = self.pos;
        self.fetched = self.fetched.saturating_add(expected);
        (self.progress)(self.fetched);
        self.buf = data;
        Ok(())
    }
}

impl Read for Remote<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() || self.pos >= self.len {
            return Ok(0);
        }
        let inside = self.pos >= self.buf_start && self.pos < self.buf_start + self.buf.len() as u64;
        if !inside {
            self.fill()?;
        }
        let at = (self.pos - self.buf_start) as usize;
        let n = out.len().min(self.buf.len() - at);
        out[..n].copy_from_slice(&self.buf[at..at + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Remote<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let next = match to {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::End(n) => i128::from(self.len) + i128::from(n),
            SeekFrom::Current(n) => i128::from(self.pos) + i128::from(n),
        };
        // Match std::fs::File semantics: seeking past EOF is valid and the next read returns 0.
        // ZIP parsers may probe offsets before deciding which part of an archive to read.
        if next < 0 || next > i128::from(u64::MAX) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "seek is outside the supported offset range",
            ));
        }
        self.pos = u64::try_from(next).map_err(std::io::Error::other)?;
        Ok(self.pos)
    }
}

fn wanted(name: &str) -> Option<String> {
    let lower = name.to_lowercase().replace('\\', "/");
    if lower.contains("/development/") || lower.contains("/debug/") {
        return None;
    }
    let file = lower.rsplit('/').next()?.to_string();
    let in_bin = lower.contains("bin/x64/");
    if in_bin && (STREAMLINE_FILES.contains(&file.as_str()) || (file.contains("license") && file.ends_with(".txt"))) {
        return Some(file);
    }
    if file == "license.txt" && lower.matches('/').count() <= 1 {
        return Some("streamline.license.txt".into());
    }
    None
}

fn valid_pe64_dll(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};

    let Ok(mut file) = std::fs::File::open(path) else { return false };
    let Ok(meta) = file.metadata() else { return false };
    if meta.len() < 128 { return false; }

    let mut dos = [0u8; 64];
    if file.read_exact(&mut dos).is_err() || &dos[..2] != b"MZ" { return false; }
    let pe_offset = u32::from_le_bytes([dos[0x3c], dos[0x3d], dos[0x3e], dos[0x3f]]) as u64;
    if pe_offset > meta.len().saturating_sub(26) || file.seek(SeekFrom::Start(pe_offset)).is_err() {
        return false;
    }

    let mut header = [0u8; 26];
    if file.read_exact(&mut header).is_err() || &header[..4] != b"PE\0\0" {
        return false;
    }
    let machine = u16::from_le_bytes([header[4], header[5]]);
    let characteristics = u16::from_le_bytes([header[22], header[23]]);
    let optional_magic = u16::from_le_bytes([header[24], header[25]]);
    machine == 0x8664 && optional_magic == 0x20b && (characteristics & 0x2000) != 0
}

pub fn streamline(into: &Path, report: &mut dyn FnMut(u64, u64)) -> Result<(), String> {
    let url = format!("https://github.com/NVIDIA-RTX/Streamline/releases/download/{STREAMLINE_TAG}/streamline-sdk-{STREAMLINE_TAG}.zip");
    std::fs::create_dir_all(into).map_err(|e| e.to_string())?;
    let staging = into.join(".streamline-staging");
    if staging.exists() {
        std::fs::remove_dir_all(&staging).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

    let result = (|| -> Result<(), String> {
        let total = std::cell::Cell::new(0u64);
        let mut seen = |fetched: u64| report(fetched, total.get().max(fetched));
        let remote = Remote::open(&url, &mut seen)?;
        let mut archive = zip::ZipArchive::new(remote).map_err(|e| e.to_string())?;
        let mut picks = Vec::new();
        let mut size = 0u64;
        for i in 0..archive.len() {
            let entry = archive.by_index_raw(i).map_err(|e| e.to_string())?;
            if entry.is_dir() { continue; }
            if let Some(target) = wanted(entry.name()) {
                if picks.iter().any(|(_, name): &(usize, String)| name == &target) {
                    return Err(format!("NVIDIA's archive contains duplicate runtime file: {target}"));
                }
                size = size.saturating_add(entry.compressed_size()).saturating_add(512);
                picks.push((i, target));
            }
        }
        total.set(size.saturating_add(65536));

        for (i, target) in picks {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            let path = staging.join(&target);
            let part = staging.join(format!("{target}.part"));
            let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
            let write_result = std::io::copy(&mut entry, &mut out)
                .and_then(|_| out.flush())
                .map_err(|e| e.to_string());
            drop(out);
            if let Err(error) = write_result {
                let _ = std::fs::remove_file(&part);
                return Err(error);
            }
            std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
        }

        for name in STREAMLINE_FILES {
            let path = staging.join(name);
            if !valid_pe64_dll(&path) {
                return Err(format!("NVIDIA Streamline runtime is missing or is not a valid 64-bit Windows DLL: {name}"));
            }
        }

        for entry in std::fs::read_dir(&staging).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_type().map_err(|e| e.to_string())?.is_file() {
                let name = entry.file_name();
                let to = into.join(name);
                replace_file(&entry.path(), &to)?;
            }
        }
        Ok(())
    })();

    let _ = std::fs::remove_dir_all(&staging);
    result
}

pub fn streamline_ready(dir: &Path) -> bool {
    STREAMLINE_FILES.iter().all(|name| valid_pe64_dll(&dir.join(name)))
}

/// Replace a downloaded file without discarding the previous copy if the final rename fails.
/// This also supports Windows, where rename does not replace an existing destination.
fn replace_file(part: &Path, to: &Path) -> Result<(), String> {
    if !to.exists() {
        return std::fs::rename(part, to).map_err(|e| e.to_string());
    }

    let backup = to.with_extension("previous");
    if backup.exists() {
        std::fs::remove_file(&backup).map_err(|e| e.to_string())?;
    }
    std::fs::rename(to, &backup).map_err(|e| e.to_string())?;

    match std::fs::rename(part, to) {
        Ok(()) => {
            let _ = std::fs::remove_file(backup);
            Ok(())
        }
        Err(error) => {
            let _ = std::fs::rename(&backup, to);
            Err(error.to_string())
        }
    }
}

pub fn file(url: &str, to: &Path, report: &mut dyn FnMut(u64, u64)) -> Result<(), String> {
    let mut response = agent().get(url).call().map_err(|e| e.to_string())?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let part = to.with_extension("part");
    let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut reader = response.body_mut().as_reader();
    let mut buf = vec![0u8; 256 * 1024];
    let mut got = 0u64;
    let transfer = (|| -> Result<(), String> {
        loop {
            let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            got = got.saturating_add(n as u64);
            report(got, total.max(got));
        }
        out.flush().map_err(|e| e.to_string())?;
        if got == 0 || (total > 0 && got != total) {
            return Err("the downloaded file was empty or incomplete".into());
        }
        Ok(())
    })();
    drop(out);

    if let Err(error) = transfer {
        let _ = std::fs::remove_file(&part);
        return Err(error);
    }
    if let Err(error) = replace_file(&part, to) {
        let _ = std::fs::remove_file(&part);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_runtime_files() {
        assert_eq!(wanted("streamline-sdk/bin/x64/sl.interposer.dll").as_deref(), Some("sl.interposer.dll"));
        assert_eq!(wanted("bin/x64/nvngx_dlss.dll").as_deref(), Some("nvngx_dlss.dll"));
        assert_eq!(wanted("bin/x64/development/sl.interposer.dll"), None);
        assert_eq!(wanted("bin/x64/sl.imgui.dll"), None);
        assert_eq!(wanted("license.txt").as_deref(), Some("streamline.license.txt"));
        assert_eq!(wanted("bin/x64/nvngx_dlss.license.txt").as_deref(), Some("nvngx_dlss.license.txt"));
    }

    #[test]
    fn accepts_only_x64_pe_dlls() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("nexora-pe-test-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dll = dir.join("runtime.dll");
        let mut bytes = vec![0u8; 160];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&(64u32).to_le_bytes());
        bytes[64..68].copy_from_slice(b"PE\0\0");
        bytes[68..70].copy_from_slice(&0x8664u16.to_le_bytes());
        bytes[86..88].copy_from_slice(&0x2000u16.to_le_bytes());
        bytes[88..90].copy_from_slice(&0x20bu16.to_le_bytes());
        std::fs::write(&dll, &bytes).unwrap();
        assert!(valid_pe64_dll(&dll));
        bytes[68..70].copy_from_slice(&0x014cu16.to_le_bytes());
        std::fs::write(&dll, &bytes).unwrap();
        assert!(!valid_pe64_dll(&dll));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn replaces_existing_download_atomically() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("nexora-download-test-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("runtime.dll");
        let part = dir.join("runtime.part");
        std::fs::write(&target, b"old runtime").unwrap();
        std::fs::write(&part, b"new runtime").unwrap();

        replace_file(&part, &target).unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"new runtime");
        assert!(!part.exists());
        assert!(!target.with_extension("previous").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parses_only_valid_content_ranges() {
        assert_eq!(parse_content_range("bytes 0-4194303/10000000"), Some((0, 4_194_303, 10_000_000)));
        assert_eq!(parse_content_range("bytes 4194304-5000000/10000000"), Some((4_194_304, 5_000_000, 10_000_000)));
        assert_eq!(parse_content_range("bytes */10000000"), None);
        assert_eq!(parse_content_range("0-10/100"), None);
        assert_eq!(parse_content_range("bytes 10-2/100"), None);
        assert_eq!(parse_content_range("bytes 0-100/100"), None);
        assert_eq!(parse_content_range("bytes 0-0/0"), None);
        assert_eq!(parse_content_range("bytes 0-10/*"), None);
        assert_eq!(parse_content_range("bytes x-y/z"), None);
    }

    #[test]
    #[ignore]
    fn downloads_streamline() {
        let dir = std::path::PathBuf::from(std::env::var("LEILA_TEST_DIR").expect("LEILA_TEST_DIR"));
        let mut last = (0, 0);
        streamline(&dir, &mut |got, total| last = (got, total)).unwrap();
        assert!(streamline_ready(&dir));
        assert!(last.0 < 200 * 1024 * 1024);
        println!("fetched {} of {} bytes", last.0, last.1);
    }
}
