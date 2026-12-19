// Purpose: Classify local files, directories, file URLs and other URL schemes for desktop openers.
// Invariants: Keep drive letters out of scheme detection and require ordinary local paths to exist.
// Outbound module/file tree:
// crates/jcode-desktop-open/src/target.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-desktop-open/src/target.rs
// ├── crates/jcode-companion/src/server.rs
// ├── crates/jcode-desktop-open/src/lib.rs
// └── crates/jcode-desktop-open/src/lib_tests.rs
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalTargetKind {
    File,
    Directory,
}

impl LocalTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
        }
    }

    pub fn of(path: &Path) -> Self {
        if path.is_dir() {
            Self::Directory
        } else {
            Self::File
        }
    }
}

#[derive(Debug, Clone)]
pub enum Target {
    Local {
        path: PathBuf,
        kind: LocalTargetKind,
    },
    Url(String),
}

impl Target {
    /// A URL (`scheme:...`) or an existing local path.
    pub fn parse(raw: &str) -> Result<Self> {
        let raw = raw.trim();
        if let Some((scheme, _)) = raw.split_once(':')
            && scheme.len() > 1
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            if scheme.eq_ignore_ascii_case("file") {
                let url = url::Url::parse(raw).context("invalid file URL")?;
                let path = url
                    .to_file_path()
                    .map_err(|_| anyhow::anyhow!("invalid file URL: {raw}"))?;
                let kind = LocalTargetKind::of(&path);
                return Ok(Self::Local { path, kind });
            }
            return Ok(Self::Url(raw.to_string()));
        }
        let path = PathBuf::from(raw);
        if !path.exists() {
            anyhow::bail!("Target path does not exist: {}", path.display());
        }
        let kind = LocalTargetKind::of(&path);
        Ok(Self::Local { path, kind })
    }
}
