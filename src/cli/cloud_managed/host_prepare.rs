// Purpose: Choose the release and build the shell script that installs jcode on a host.
// Invariants: An install is verified before and after the switch, and a failed switch restores the previous binary.
// Outbound module/file tree:
// src/cli/cloud_managed/host_prepare.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: anyhow [runtime]
use anyhow::{Result, bail};

/// Select an exact published tag, never a guessed fallback for a development build.
/// The override is read locally, not from the remote host's environment.
pub(super) fn release_target(
    release_build: bool,
    semver: &str,
    override_tag: Option<&str>,
) -> Result<Option<String>> {
    let value = match override_tag {
        Some(value) => value,
        None if release_build => semver,
        None => return Ok(None),
    };
    let version = value.strip_prefix('v').unwrap_or(value);
    let parts: Vec<_> = version.split('.').collect();
    if parts.len() != 3
        || parts.iter().any(|part| {
            part.is_empty()
                || !part.bytes().all(|b| b.is_ascii_digit())
                || (part.len() > 1 && part.starts_with('0'))
                || part.parse::<u64>().is_err()
        })
    {
        bail!("JCODE_CLOUD_RELEASE must be an exact release tag such as v0.99.123 (got {value:?})");
    }
    Ok(Some(format!("v{version}")))
}

pub(super) fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Preflight runs before secrets are transferred. Published clients pin their
/// release identity. Development clients keep capable hosts, otherwise resolve
/// the latest published release and verify its capabilities before installation.
/// Existing daemons/sessions are never restarted.
pub(crate) fn prepare_script(home: &str) -> Result<String> {
    prepare_script_with_candidate(home, None)
}

pub(crate) fn prepare_script_with_candidate(home: &str, candidate: Option<&str>) -> Result<String> {
    let override_tag = jcode_env::var("JCODE_CLOUD_RELEASE").ok();
    let target = release_target(
        jcode_build_meta::is_release_build(),
        jcode_build_meta::semver(),
        override_tag.as_deref(),
    )?;
    Ok(prepare_script_for_paths_with_candidate(
        home,
        target.as_deref(),
        "/opt/jcode-cloud/jcode",
        true,
        candidate,
    ))
}

#[cfg(test)]
pub(super) fn prepare_script_for_paths(
    home: &str,
    target: Option<&str>,
    backend: &str,
    elevate: bool,
) -> String {
    prepare_script_for_paths_with_candidate(home, target, backend, elevate, None)
}

pub(super) fn prepare_script_for_paths_with_candidate(
    home: &str,
    target: Option<&str>,
    backend: &str,
    elevate: bool,
    candidate: Option<&str>,
) -> String {
    let development_candidate = shell_quote(candidate.unwrap_or(""));
    let backend = shell_quote(backend);
    let privilege = if elevate { "sudo -n " } else { "" };
    let home = shell_quote(home);
    let want = shell_quote(target.unwrap_or(""));
    let capability_schema = shell_quote(&format!(
        "handoff-capabilities-v1:{}:{}",
        jcode_build_meta::VERSION,
        jcode_build_meta::GIT_HASH,
    ));
    format!(
        r#"set -eu
want={want}
development_candidate={development_candidate}
export PATH="$HOME/.local/bin:$PATH"
cli="$HOME/.local/bin/jcode"
# Preserve the VM's CLI/service wrappers and their host-specific environment.
# Both wrappers delegate to this stable backend, which also affects the next
# natural daemon start without disrupting the current daemon or live sessions.
backend={backend}
root="$HOME/.local/share/jcode/cloud-releases"
mkdir -p "$HOME/.local/bin" "$root"
stage_started=$(date +%s%N)
stage_timing() {{
  stage_now=$(date +%s%N)
  echo "[cloud prepare timing] $1 $(( (stage_now - stage_started) / 1000000 ))ms" >&2
  stage_started=$stage_now
}}
# Serialize cooperating preflights without terminating any running process.
# Wait briefly for a concurrent prepare instead of failing the move, and
# reclaim a lock left behind by a prepare that was killed mid-run.
lock="$root/.prepare-lock"
waited=0
until mkdir "$lock" 2>/dev/null; do
  if [ -n "$(find "$lock" -maxdepth 0 -mmin +10 2>/dev/null)" ]; then
    echo '[cloud prepare] reclaiming a stale upgrade lock' >&2
    rmdir "$lock" 2>/dev/null || rm -rf "$lock"
    continue
  fi
  if [ "$waited" -ge 120 ]; then
    echo '[cloud prepare] another upgrade is still running after 2 minutes; retry after it finishes' >&2
    exit 1
  fi
  [ "$waited" -eq 0 ] && echo '[cloud prepare] waiting for another upgrade to finish' >&2
  sleep 2
  waited=$((waited + 2))
done
stage_timing lock_wait
stage=
backup=
next=
switched=0
had_previous=0
committed=0
cleanup() {{
  rc=$?
  trap - EXIT HUP INT TERM
  if [ "$rc" != 0 ]; then rm -f "$root/.capabilities-ok"; fi
  if [ "$switched" = 1 ] && [ "$committed" = 0 ]; then
    rollback_ok=1
    if [ "$had_previous" = 1 ]; then
      if ! {privilege}mv -Tf "$backup" "$backend"; then
        echo "[cloud prepare] rollback failed; recovery files retained in $stage and $backup" >&2
        stage=
        rollback_ok=0
        rc=1
      fi
    else
      if ! {privilege}rm -f "$backend"; then
        echo "[cloud prepare] rollback failed; installed files retained in $stage" >&2
        stage=
        rollback_ok=0
        rc=1
      fi
    fi
    if [ "$rollback_ok" = 1 ]; then
      echo '[cloud prepare] verification failed; restored previous CLI' >&2
    fi
  fi
  if [ -n "$next" ]; then {privilege}rm -f "$next" || true; fi
  # Keep installed releases and the previous binary for rollback/recovery.
  if [ -n "$stage" ] && [ "$committed" = 0 ]; then rm -rf "$stage"; fi
  rmdir "$lock" || true
  exit "$rc"
}}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
# Cache only successful protocol probes, not release or managed runtime policy.
# Include wrapper, backend, symlink targets and adjacent loader/library files.
# A changed install (including an atomic replacement) must be probed again.
capability_snapshot() {{
  [ -f "$cli" ] && [ -f "$backend" ] || return 1
  resolved=$(readlink -f "$backend") || return 1
  printf '%s\n' {capability_schema}
  stat -c '%n %d %i %s %y %z %a' "$cli" "$backend" || return 1
  stat -Lc '%n %d %i %s %y %z %a' "$cli" "$backend" || return 1
  files=$(find -L "$(dirname "$resolved")" -maxdepth 1 -type f \
    -exec stat -Lc '%n %d %i %s %y %z %a' {{}} +) || return 1
  printf '%s\n' "$files" | LC_ALL=C sort
}}
capability_cache="$root/.capabilities-ok"
snapshot=$(capability_snapshot) || snapshot=
warm=0
now=$(date +%s)
if [ -n "$snapshot" ] && [ -z "$development_candidate" ] && [ "${{JCODE_CLOUD_FORCE_UPGRADE:-}}" != 1 ] && [ -f "$capability_cache" ]; then
  stamp=$(head -n 1 "$capability_cache")
  case "$stamp" in ''|*[!0-9]*) stamp=0 ;; esac
  # Longer than the local 120s handoff marker: every reuse verifies this
  # installation snapshot and still evaluates version/runtime policy below.
  if [ "$stamp" -le "$now" ] && [ "$((now - stamp))" -le 600 ] && [ "$(tail -n +2 "$capability_cache")" = "$snapshot" ]; then
    warm=1
  fi
fi
echo "[cloud prepare] capability cache warm=$warm" >&2
stage_timing cache_verification
probe() {{
  # Do not let a fast-release parent identity mask the candidate's real version.
  env -u JCODE_RUNTIME_RELEASE_SEMVER -u JCODE_RUNTIME_RELEASE_GIT_HASH \
    -u JCODE_RUNTIME_RELEASE_GIT_DATE -u JCODE_RUNTIME_RELEASE_GIT_TAG \
    "$1" --no-update --no-selfdev "$2" "${{3:-}}" "${{4:-}}"
}}
capable() {{
  if [ "$warm" = 1 ] && {{ [ "$1" = "$cli" ] || [ "$1" = "$backend" ]; }}; then return 0; fi
  probe "$1" cloud receive --help >/dev/null 2>&1 &&
    probe "$1" cloud credentials --help >/dev/null 2>&1 &&
    probe "$1" cloud router-credentials --help >/dev/null 2>&1 &&
    probe "$1" cloud cancel-return --help >/dev/null 2>&1 &&
    probe "$1" cloud replace-receive --help >/dev/null 2>&1 &&
    probe "$1" cloud group-protocol --help >/dev/null 2>&1
}}
version_output() {{
  env -u JCODE_RUNTIME_RELEASE_SEMVER -u JCODE_RUNTIME_RELEASE_GIT_HASH \
    -u JCODE_RUNTIME_RELEASE_GIT_DATE -u JCODE_RUNTIME_RELEASE_GIT_TAG \
    "$1" --no-update --no-selfdev --version 2>/dev/null
}}
version_matches() {{
  # Development candidates are byte-verified by the sender and capability-tested
  # before and after switching. They do not have a published release identity.
  [ -z "$development_candidate" ] || return 0
  version=$(version_output "$1") || return 1
  case "$version" in
    "jcode $want"|"jcode $want "*|"$want"|"$want "*) return 0 ;;
    *) return 1 ;;
  esac
}}
version_at_least() {{
  version=$(version_output "$1") || return 1
  # A newer compatible stable release need not be downgraded. Compare decimal
  # components as strings to avoid floating-point/lexicographic version errors.
  printf '%s\n' "$version" | awk -v want="$want" '
    NR == 1 {{ version = ($1 == "jcode" ? $2 : $1) }}
    END {{
      if (NR != 1 || version !~ /^v[0-9]+\.[0-9]+\.[0-9]+$/) exit 1;
      sub(/^v/, "", version); sub(/^v/, "", want);
      split(version, a, /[.]/); split(want, b, /[.]/);
      for (i=1; i<=3; i++) {{
        sub(/^0+/, "", a[i]); sub(/^0+/, "", b[i]);
        if (length(a[i]) != length(b[i])) exit (length(a[i]) > length(b[i]) ? 0 : 1);
        if ("x" a[i] != "x" b[i]) exit ("x" a[i] > "x" b[i] ? 0 : 1);
      }}
      exit 0;
    }}'
}}
managed_updater="$(dirname "$backend")/runtime-update"
if [ -x "$managed_updater" ]; then
  # Once migrated, the host owns release policy and the shared install lock.
  # Never let a client preflight silently replace a dev/pinned runtime, even
  # when this client's release number is newer or a fallback upload was built.
  [ -z "$development_candidate" ] || {{
    echo '[cloud prepare] this host has managed runtime policy; explicitly select a compatible package with jcode cloud runtime push --artifact PATH' >&2
    exit 1
  }}
  if ! capable "$cli" || ! capable "$backend"; then
    {privilege}"$managed_updater" check >/dev/null || {{
      echo '[cloud prepare] managed runtime check failed; preserving the current policy and installation' >&2
      exit 1
    }}
  fi
  capable "$cli" && capable "$backend" || {{
    echo '[cloud prepare] selected cloud runtime lacks required handoff capabilities; use jcode cloud runtime push --artifact PATH or explicitly change its runtime policy' >&2
    exit 1
  }}
elif ! capable "$cli" || ! capable "$backend" || {{ [ -n "$want" ] && {{ ! version_at_least "$cli" || ! version_at_least "$backend"; }}; }} || [ "${{JCODE_CLOUD_FORCE_UPGRADE:-}}" = 1 ]; then
  # Cached evidence describes the old install, never the candidate.
  warm=0
  if [ -z "$want" ] && [ -z "$development_candidate" ]; then
    # Development builds have no corresponding published tag. Resolve the
    # canonical latest redirect, then pin and validate that exact release.
    latest=$(curl --proto '=https' --proto-redir '=https' --tlsv1.2 -fsSLI --retry 3 \
      -o /dev/null -w '%{{url_effective}}' https://github.com/1jehuang/jcode/releases/latest)
    want=${{latest#https://github.com/1jehuang/jcode/releases/tag/}}
    printf '%s\n' "$want" | LC_ALL=C awk '
      NR != 1 || $0 !~ /^v(0|[1-9][0-9]*)[.](0|[1-9][0-9]*)[.](0|[1-9][0-9]*)$/ {{ bad=1 }}
      END {{ exit (bad || NR != 1) }}' || {{
      echo '[cloud prepare] cannot resolve an exact published release; set JCODE_CLOUD_RELEASE to a compatible published tag' >&2
      exit 1
    }}
  fi
  [ "$(uname -s)" = Linux ] && [ "$(uname -m)" = x86_64 ] || {{
    echo '[cloud prepare] release requires Linux x86_64' >&2; exit 1;
  }}
  stage=$(mktemp -d "$root/${{want:-development}}.XXXXXXXX")
  if [ -n "$development_candidate" ]; then
    echo '[cloud prepare] installing verified local development CLI (live sessions are unchanged)' >&2
    mkdir "$stage/bin"
    cp "$development_candidate" "$stage/bin/jcode-linux-x86_64"
    # A native development build can require a newer loader/libc than the
    # managed image. Its verified private bundle carries those dependencies.
    if [ -f "$development_candidate.bin" ]; then
      cp "$development_candidate.bin" "$stage/bin/jcode-linux-x86_64.bin"
      source_dir=$(dirname "$development_candidate")
      for library in "$source_dir"/lib*.so* "$source_dir"/ld-linux*.so*; do
        [ ! -f "$library" ] || cp "$library" "$stage/bin/"
      done
      chmod 755 "$stage/bin/jcode-linux-x86_64.bin"
    fi
    candidate="$stage/bin/jcode-linux-x86_64"
    chmod 755 "$candidate"
  else
  echo "[cloud prepare] installing verified $want CLI (live sessions are unchanged)" >&2
  base="https://github.com/1jehuang/jcode/releases/download/$want"
  asset=jcode-linux-x86_64.tar.gz
  curl --proto '=https' --tlsv1.2 -fsSL --retry 3 "$base/$asset" -o "$stage/$asset"
  curl --proto '=https' --tlsv1.2 -fsSL --retry 3 "$base/SHA256SUMS" -o "$stage/SHA256SUMS"
  # Accept exactly one checksum for exactly this asset, never arbitrary paths.
  awk -v asset="$asset" '
    $2 == asset || $2 == "*" asset {{
      if (length($1) != 64 || $1 ~ /[^0-9a-fA-F]/) exit 1;
      hash=$1; count++
    }}
    END {{ if (count != 1) exit 1; print hash "  " asset }}
  ' "$stage/SHA256SUMS" > "$stage/checksum"
  (cd "$stage" && sha256sum --check --status checksum)
  # The manylinux artifact is flat: wrapper, real executable, optional OpenSSL
  # libraries. Reject directories, links, devices and unexpected/traversal names.
  tar tzf "$stage/$asset" > "$stage/members"
  awk '
    $0 !~ /^(jcode-linux-x86_64(\.bin)?|lib(ssl|crypto)\.so[.0-9A-Za-z_-]*)$/ {{ exit 1 }}
    seen[$0]++ {{ exit 1 }}
    END {{ if (!seen["jcode-linux-x86_64"] || !seen["jcode-linux-x86_64.bin"]) exit 1 }}
  ' "$stage/members"
  tar tvzf "$stage/$asset" > "$stage/types"
  awk 'substr($0,1,1) != "-" {{ exit 1 }}' "$stage/types"
  mkdir "$stage/bin"
  tar xzf "$stage/$asset" --no-same-owner --no-same-permissions -C "$stage/bin"
  candidate="$stage/bin/jcode-linux-x86_64"
  [ -f "$candidate" ] && [ -f "$candidate.bin" ]
  chmod 755 "$candidate" "$candidate.bin"
  fi
  capable "$candidate" && version_matches "$candidate" || {{
    version_output "$candidate" >&2 || true
    echo '[cloud prepare] candidate CLI lacks required protocol capabilities or exact version' >&2; exit 1;
  }}
  # Save regular files as well as symlinks, without changing their original target.
  if [ -e "$backend" ] || [ -L "$backend" ]; then
    [ ! -d "$backend" ] || {{ echo '[cloud prepare] backend path is a directory' >&2; exit 1; }}
    backup="$backend.previous.$(basename "$stage")"
    {privilege}cp -Pp "$backend" "$backup"
    had_previous=1
  fi
  {privilege}install -d -m 755 "$(dirname "$backend")"
  # Stage the new symlink beside its destination so rename is atomic even when
  # /opt and the user's home directory live on different filesystems.
  next="$backend.next.$(basename "$stage")"
  {privilege}ln -s "$candidate" "$next"
  # Arm rollback before rename, including interruption immediately after rename.
  switched=1
  {privilege}mv -Tf "$next" "$backend"
  capable "$backend" && version_matches "$backend" && capable "$cli" && version_matches "$cli" || exit 1
fi
stage_timing runtime_policy_and_preparation
# All handoff protocols are mandatory even when credentials are not needed yet.
capable "$cli" || {{ echo '[cloud prepare] cloud handoff, replacement and group protocols are required' >&2; exit 1; }}
committed=1
if [ -n {home} ] && [ ! -d {home} ]; then
  sudo -n install -d -o "$(id -un)" -g "$(id -gn)" -m 755 {home}
fi
command -v git >/dev/null || sudo -n dnf install -y git >/dev/null
# Never renew the lifetime of cached evidence without actually probing again.
final_snapshot=$(capability_snapshot) || final_snapshot=
if [ "$warm" = 1 ] && [ "$final_snapshot" != "$snapshot" ]; then
  echo '[cloud prepare] runtime changed during verification; retry preparation' >&2
  exit 1
fi
if [ "$warm" = 0 ] && [ -z "$development_candidate" ]; then
  rm -f "$capability_cache"
  if [ -n "$snapshot" ] && [ "$final_snapshot" = "$snapshot" ]; then
    (umask 077; printf '%s\n%s\n' "$now" "$snapshot" > "$capability_cache")
  fi
fi
stage_timing final_verification
"#
    )
}
