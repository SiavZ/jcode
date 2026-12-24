// Purpose: Provide a fake home, curl and jcode for the generated-script tests.
// Invariants: Privilege and service commands fail the test when called.
// Outbound module/file tree:
// src/cli/cloud_managed_tests/shell.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── src/cli/cloud_managed/host_prepare.rs
// ├── src/cli/cloud_managed_tests/shell/development_candidate.rs
// ├── src/cli/cloud_managed_tests/shell/published_release.rs
// └── src/cli/cloud_managed_tests/shell/warm_cache.rs
use super::super::host_prepare::prepare_script_for_paths_with_candidate;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[path = "shell/development_candidate.rs"]
mod development_candidate;
#[path = "shell/published_release.rs"]
mod published_release;
#[path = "shell/warm_cache.rs"]
mod warm_cache;

struct Fixture {
    dir: tempfile::TempDir,
}

fn executable(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn binary(version: &str, credentials: bool, fail_after_switch: bool) -> String {
    format!(
        r#"#!/bin/sh
set -eu
[ -z "${{JCODE_RUNTIME_RELEASE_SEMVER:-}}" ] || exit 97
printf '%s\n' "$*" >> "$HOME/probes"
if [ {fail_after_switch} = true ] && [ "$0" = "$HOME/opt/jcode" ]; then exit 96; fi
case "$*" in
  '--no-update --no-selfdev --version') echo 'jcode {version} (test)' ;;
  '--no-update --no-selfdev cloud receive --help') exit 0 ;;
  '--no-update --no-selfdev cloud cancel-return --help') exit 0 ;;
  '--no-update --no-selfdev cloud replace-receive --help') exit 0 ;;
  '--no-update --no-selfdev cloud group-protocol --help') exit 0 ;;
  '--no-update --no-selfdev cloud credentials --help') {credentials} ;;
  '--no-update --no-selfdev cloud router-credentials --help') {credentials} ;;
  *) exit 95 ;;
esac
"#
    )
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for folder in [".local/bin", "fixtures", "mocks", "payload", "opt"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        executable(
            &dir.path().join("mocks/curl"),
            r#"#!/bin/sh
set -eu
url=
while [ "$#" -gt 0 ]; do
  case "$1" in
    https://*) url=$1 ;;
    -o) shift; dest=$1 ;;
  esac
  shift
done
printf '%s\n' "$url" >> "$HOME/downloads"
if [ "$url" = https://github.com/1jehuang/jcode/releases/latest ]; then
  if [ -f "$HOME/latest-url" ]; then cat "$HOME/latest-url"; else
    printf %s https://github.com/1jehuang/jcode/releases/tag/v0.99.123
  fi
  exit 0
fi
cp "$HOME/fixtures/${url##*/}" "$dest"
"#,
        );
        // All possible privilege/service operations must fail the test.
        for name in ["sudo", "systemctl", "kill", "pkill"] {
            executable(
                &dir.path().join("mocks").join(name),
                "#!/bin/sh\necho forbidden >&2\nexit 99\n",
            );
        }
        Self { dir }
    }

    fn cli(&self) -> PathBuf {
        self.dir.path().join(".local/bin/jcode")
    }

    fn backend(&self) -> PathBuf {
        self.dir.path().join("opt/jcode")
    }

    fn installed(&self, credentials: bool) {
        executable(&self.backend(), &binary("v0.99.1", credentials, false));
        executable(
            &self.cli(),
            "#!/bin/sh\nexport JCODE_SERVER_NAME=preserved-host-config\nexec \"$HOME/opt/jcode\" \"$@\"\n",
        );
    }

    fn artifact(&self, credentials: bool, fail_after_switch: bool, extra: Option<&str>) {
        let payload = self.dir.path().join("payload");
        // Same symlink-resolving wrapper layout as build_linux_compat.sh.
        executable(
            &payload.join("jcode-linux-x86_64"),
            "#!/bin/sh\np=$(readlink -f \"$0\")\nexec \"$p.bin\" \"$@\"\n",
        );
        // For post-switch failure injection, use a direct wrapper because the
        // production wrapper resolves its symlink before launching .bin.
        if fail_after_switch {
            executable(
                &payload.join("jcode-linux-x86_64"),
                &binary("v0.99.123", credentials, true),
            );
        }
        executable(
            &payload.join("jcode-linux-x86_64.bin"),
            &binary("v0.99.123", credentials, false),
        );
        std::fs::write(payload.join("libssl.so.10"), "fixture library").unwrap();
        let asset = self.dir.path().join("fixtures/jcode-linux-x86_64.tar.gz");
        let mut tar = jcode_env::command("tar");
        tar.arg("czf").arg(&asset).arg("-C").arg(&payload).args([
            "jcode-linux-x86_64",
            "jcode-linux-x86_64.bin",
            "libssl.so.10",
        ]);
        if let Some(extra) = extra {
            std::fs::write(payload.join(extra), "unexpected").unwrap();
            tar.arg(extra);
        }
        assert!(tar.status().unwrap().success());
        self.checksum();
    }

    fn checksum(&self) {
        let output = jcode_env::command("sha256sum")
            .current_dir(self.dir.path().join("fixtures"))
            .arg("jcode-linux-x86_64.tar.gz")
            .output()
            .unwrap();
        assert!(output.status.success());
        std::fs::write(self.dir.path().join("fixtures/SHA256SUMS"), output.stdout).unwrap();
    }

    fn run(&self, target: Option<&str>) -> std::process::Output {
        self.run_candidate(target, None)
    }

    fn run_candidate(&self, target: Option<&str>, candidate: Option<&str>) -> std::process::Output {
        let script = prepare_script_for_paths_with_candidate(
            "",
            target,
            self.backend().to_str().unwrap(),
            false,
            candidate,
        );
        let path = self.dir.path().join("prepare.sh");
        std::fs::write(&path, script).unwrap();
        self.prepared_command().output().unwrap()
    }

    fn prepared_command(&self) -> std::process::Command {
        let mut command = jcode_env::command("sh");
        command
            .arg(self.dir.path().join("prepare.sh"))
            .env("HOME", self.dir.path())
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.dir.path().join("mocks").display()),
            )
            .env("JCODE_RUNTIME_RELEASE_SEMVER", "9.9.9")
            .env_remove("JCODE_CLOUD_FORCE_UPGRADE");
        command
    }

    fn assert_old(&self) {
        assert!(!self.backend().is_symlink());
        assert!(
            std::fs::read_to_string(self.backend())
                .unwrap()
                .contains("v0.99.1")
        );
        assert!(
            std::fs::read_to_string(self.cli())
                .unwrap()
                .contains("preserved-host-config")
        );
        assert!(
            !self
                .dir
                .path()
                .join(".local/share/jcode/cloud-releases/.prepare-lock")
                .exists()
        );
    }
}
