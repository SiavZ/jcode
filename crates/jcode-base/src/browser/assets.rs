// Purpose: Publish bridge files, unpack extension archives and repair Chromium browser identity detection.
// Invariants: Reject unsafe archive paths and unknown detector variants before replacing installed contents.
// Outbound module/file tree:
// crates/jcode-base/src/browser/assets.rs
// ├── crates/jcode-base/src/browser.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: flate2 [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser/assets.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/setup.rs
// ├── crates/jcode-base/src/browser_attestation_tests.rs
// ├── crates/jcode-base/src/browser_tests.rs
// ├── crates/jcode-base/src/browser_tests/installation.rs
// ├── crates/jcode-base/src/browser_tests/launch.rs
// └── crates/jcode-base/src/browser_update.rs
use super::*;

pub(super) fn write_file_atomically(path: &PathBuf, bytes: &[u8], _executable: bool) -> Result<()> {
    let parent = path
        .parent()
        .context("Target file has no parent directory")?;
    std::fs::create_dir_all(parent)?;

    let ts = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let pid = std::process::id();
    let tmp_path = parent.join(format!(
        ".{}.tmp-{}-{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("download"),
        pid,
        ts
    ));

    std::fs::write(&tmp_path, bytes)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if _executable { 0o755 } else { 0o644 };
        std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(mode))?;
    }

    std::fs::rename(&tmp_path, path)?;
    Ok(())
}

/// Extract `bytes` (a zip archive) into `dir`, replacing its previous
/// contents. The directory path stays stable so a browser that loaded the
/// unpacked extension from it picks up the update on reload.
pub(super) fn replace_dir_with_zip(
    dir: &std::path::Path,
    bytes: &[u8],
    chromium: bool,
) -> Result<()> {
    let parent = dir.parent().context("extension dir has no parent")?;
    std::fs::create_dir_all(parent)?;
    let staging = parent.join(format!(
        ".{}.staging-{}",
        dir.file_name().and_then(|n| n.to_str()).unwrap_or("ext"),
        std::process::id()
    ));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    extract_zip(bytes, &staging)?;
    if chromium {
        repair_chromium_browser_identity(&staging)?;
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::rename(&staging, dir)?;
    Ok(())
}

pub(super) fn opera_aware_chromium_browser_detector() -> String {
    LEGACY_CHROMIUM_BROWSER_DETECTOR.replace(
        "  if (/Chrome\\//.test(ua)) return \"chrome\";",
        "  if (/OPR\\//.test(ua)) return \"opera\";\n  if (/Chrome\\//.test(ua)) return \"chrome\";",
    )
}

pub(super) fn patch_chromium_browser_identity_source(source: &str) -> Result<Option<String>> {
    anyhow::ensure!(
        source.matches("function detectBrowserName() {").count() == 1,
        "Chromium bridge has an unknown or ambiguous browser identity detector; refusing to overwrite it. Install a supported Browser Agent Bridge release."
    );
    let repaired = opera_aware_chromium_browser_detector();
    if source.contains(&repaired) {
        return Ok(None);
    }
    anyhow::ensure!(
        source.contains(LEGACY_CHROMIUM_BROWSER_DETECTOR),
        "Chromium bridge browser identity detector does not match the supported v0.10.1 source; refusing an unsafe Opera compatibility patch."
    );
    Ok(Some(source.replacen(
        LEGACY_CHROMIUM_BROWSER_DETECTOR,
        &repaired,
        1,
    )))
}

pub(super) fn repair_chromium_browser_identity(dir: &std::path::Path) -> Result<bool> {
    let path = dir.join("background.js");
    let source = std::fs::read_to_string(&path).with_context(|| {
        format!(
            "Cannot inspect Chromium bridge browser identity at {}",
            path.display()
        )
    })?;
    match patch_chromium_browser_identity_source(&source)
        .with_context(|| format!("Cannot safely repair Chromium bridge at {}", path.display()))?
    {
        Some(repaired) => {
            write_file_atomically(&path, repaired.as_bytes(), false)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Minimal zip reader (stored and deflate entries) using the central
/// directory. Rejects absolute paths and `..` components.
pub(crate) fn extract_zip(bytes: &[u8], dest: &std::path::Path) -> Result<()> {
    use std::io::Read;
    let u16_at = |o: usize| -> Result<usize> {
        bytes
            .get(o..o + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
            .context("truncated zip")
    };
    let u32_at = |o: usize| -> Result<usize> {
        bytes
            .get(o..o + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
            .context("truncated zip")
    };
    let eocd = (0..bytes.len().saturating_sub(21))
        .rev()
        .find(|&i| bytes[i..].starts_with(&[0x50, 0x4b, 0x05, 0x06]))
        .context("not a zip archive")?;
    let entries = u16_at(eocd + 10)?;
    let mut offset = u32_at(eocd + 16)?;
    std::fs::create_dir_all(dest)?;
    for _ in 0..entries {
        anyhow::ensure!(
            bytes.get(offset..offset + 4) == Some(&[0x50, 0x4b, 0x01, 0x02][..]),
            "corrupt zip central directory"
        );
        let method = u16_at(offset + 10)?;
        let compressed = u32_at(offset + 20)?;
        let name_len = u16_at(offset + 28)?;
        let extra_len = u16_at(offset + 30)?;
        let comment_len = u16_at(offset + 32)?;
        let local = u32_at(offset + 42)?;
        let name_bytes = bytes
            .get(offset + 46..offset + 46 + name_len)
            .context("truncated zip")?;
        let name = String::from_utf8_lossy(name_bytes).replace('\\', "/");
        offset += 46 + name_len + extra_len + comment_len;

        let rel = std::path::Path::new(&name);
        anyhow::ensure!(
            !rel.is_absolute()
                && rel
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
            "unsafe path in zip: {}",
            name
        );
        let out = dest.join(rel);
        if name.ends_with('/') {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        let data_start = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
        let data = bytes
            .get(data_start..data_start + compressed)
            .context("truncated zip entry")?;
        let contents = match method {
            0 => data.to_vec(),
            8 => {
                let mut buf = Vec::new();
                flate2::read::DeflateDecoder::new(data).read_to_end(&mut buf)?;
                buf
            }
            other => anyhow::bail!("unsupported zip compression method {}", other),
        };
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&out, contents)?;
    }
    Ok(())
}

pub(super) fn get_platform_asset_name() -> String {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "browser-linux-x64".to_string()
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "browser-linux-arm64".to_string()
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "browser-macos-arm64".to_string()
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "browser-macos-x64".to_string()
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "browser-windows-x64.exe".to_string()
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
    )))]
    {
        format!(
            "browser-{}-{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    }
}

pub(super) fn get_host_asset_name() -> String {
    let base = get_platform_asset_name();
    base.replace("browser-", "host-")
}
