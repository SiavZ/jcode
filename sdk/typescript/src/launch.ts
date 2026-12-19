// Purpose: Prepare a private home and runtime directory, optionally inherit logins and start the bridge.
// Invariants: Reject identical inheritance roots, link individual login files, copy config.toml and clear stale sockets before startup.
// Outbound module/file tree:
// sdk/typescript/src/launch.ts
// ├── external: node:fs [runtime]
// ├── external: node:os [runtime]
// ├── external: node:path [runtime]
// ├── sdk/typescript/src/binary.ts
// ├── sdk/typescript/src/errors.ts
// └── sdk/typescript/src/instance-process.ts
// Inbound consuming file tree:
// sdk/typescript/src/launch.ts
// ├── crates/jcode-harness-api/src/harness_api_tests/credential_paths.rs
// ├── sdk/typescript/src/client.ts
// ├── sdk/typescript/src/index.ts
// ├── sdk/typescript/test/error-docs.test.ts
// └── sdk/typescript/test/launch.test.ts
/**
 * Launching a private jcode instance.
 *
 * `JcodeClient.connect()` attaches to whatever jcode is already running on the
 * machine, which is right for a tool that automates *your* jcode (an editor
 * plugin, a dashboard) and wrong for everything else. An application embedding
 * jcode as an agent engine wants its own instance: its own sessions, its own
 * state, and no way to disturb the user's live work by accident.
 *
 * `launch()` gives it one. It starts a private daemon and bridge under a
 * dedicated `JCODE_HOME` and runtime directory, and shuts them down on
 * `close()`.
 */

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { HarnessError } from "./errors.js";
import { bundledJcodeBinary } from "./binary.js";
import { startInstanceProcess, type LaunchOptions, type LaunchedInstance } from "./instance-process.js";

export type { LaunchOptions, LaunchedInstance, WakeMode } from "./instance-process.js";
export { removeInstanceHomeForTest, waitForDaemonPidForTest } from "./instance-process.js";

/**
 * Files inherited from the user's jcode home when logins are inherited.
 *
 * Deliberately *not* included: `auth-refresh-state.json` and
 * `auth-validation.json`, which are derived records of past auth failures.
 * Copying them imports another jcode's bad day, and a stale
 * `rejected_refresh_fingerprint` makes a fresh instance refuse to even attempt
 * a refresh with credentials that work.
 */
const CREDENTIAL_FILES = [
  "auth.json",
  "openai-auth.json",
  "antigravity_oauth.json",
  "gemini_oauth.json",
  "google_oauth.json",
  "google_credentials.json",
  "config.toml",
];

/**
 * Credentials that must be *shared* with the user's home, not copied.
 *
 * OAuth refresh tokens rotate: redeeming one issues a new one and invalidates
 * the old. Two homes holding copies of the same token therefore fight, and
 * whichever refreshes second is logged out. A copy also goes stale on its own,
 * since the access token it holds expires in hours while an instance may run
 * for days. Sharing the file keeps one rotation record for one set of
 * credentials, which is what the tokens themselves already assume.
 */
const SHARED_FILES = new Set(CREDENTIAL_FILES.filter((name) => name !== "config.toml"));

/**
 * Where jcode looks for *other* tools' credentials, relative to `$HOME`.
 *
 * jcode can log in by reusing an existing CLI's OAuth store, so a large share
 * of real users have no usable `~/.jcode/auth.json` at all: the working
 * credentials live in files under `~/.claude/` or
 * `~/.config/github-copilot/`. Under
 * `JCODE_HOME` these lookups are sandboxed to `$JCODE_HOME/external/`, so an
 * instance that inherits only `auth.json` silently has no credentials and
 * fails on the first turn. Linking the recognized credential files makes
 * inheritance mean what it says without exposing either directory wholesale.
 */
/**
 * jcode's own config directory, relative to the platform config root.
 *
 * `app_config_dir()` is where provider env files live (`anthropic.env`,
 * `n.env` for the jcode subscription), and `JCODE_HOME` redirects it to
 * `$JCODE_HOME/config/jcode`. It is easy to miss because it is not under
 * `~/.jcode` at all, and missing it is not a subtle failure: on a machine
 * whose working credential is a jcode subscription, `auth.json` holds only a
 * stale OAuth token, so the instance inherits exactly the credential that does
 * not work and none of the ones that do.
 */
const APP_CONFIG_DIRNAME = "jcode";

const EXTERNAL_CREDENTIAL_FILES = [
  ".claude/.credentials.json",
  ".codex/auth.json",
  ".gemini/oauth_creds.json",
  ".cursor/auth.json",
  ".config/cursor/auth.json",
  "AppData/Roaming/Cursor/auth.json",
  ".config/Cursor/User/globalStorage/state.vscdb",
  ".config/cursor/User/globalStorage/state.vscdb",
  "Library/Application Support/Cursor/User/globalStorage/state.vscdb",
  "Library/Application Support/cursor/User/globalStorage/state.vscdb",
  "AppData/Roaming/Cursor/User/globalStorage/state.vscdb",
  "AppData/Roaming/cursor/User/globalStorage/state.vscdb",
  ".config/github-copilot/hosts.json",
  ".config/github-copilot/apps.json",
  ".copilot/config.json",
  ".hermes/auth.json",
  ".pi/agent/auth.json",
  ".openclaw/agent/auth.json",
  ".openclaw/credentials/oauth.json",
  ".local/share/opencode/auth.json",
];

/** Ensure a directory below an instance root contains no symlink components. */
function ensureInstanceDirectory(root: string, relative: string): string {
  if (path.isAbsolute(relative) || relative.split(/[\\/]+/u).includes("..")) {
    throw new HarnessError("invalid_instance_home", `unsafe instance path: ${relative}`);
  }

  let current = root;
  for (const part of relative.split(/[\\/]+/u).filter(Boolean)) {
    current = path.join(current, part);
    try {
      const stats = fs.lstatSync(current);
      if (stats.isSymbolicLink()) {
        // Migrate homes made by SDK versions that linked whole credential
        // directories. unlinkSync removes the link itself, never its target.
        fs.unlinkSync(current);
        fs.mkdirSync(current, { mode: 0o700 });
      } else if (!stats.isDirectory()) {
        throw new HarnessError(
          "invalid_instance_home",
          `instance credential path is not a directory: ${current}`,
        );
      }
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
      fs.mkdirSync(current, { mode: 0o700 });
    }
  }
  return current;
}

/** Replace an instance-relative path with a link to one credential file. */
function linkCredentialFile(source: string, root: string, relative: string): boolean {
  let sourceStats;
  try {
    sourceStats = fs.statSync(source);
  } catch {
    return false;
  }
  if (!sourceStats.isFile()) return false;

  const parent = ensureInstanceDirectory(root, path.dirname(relative));
  const destination = path.join(parent, path.basename(relative));
  try {
    fs.unlinkSync(destination);
  } catch {
    // Absent, which is the common case.
  }
  fs.symlinkSync(source, destination);
  return true;
}

/** Resolve the user's real jcode home, ignoring any instance override. */
export function userJcodeHome(): string {
  return process.env.JCODE_HOME ?? path.join(os.homedir(), ".jcode");
}

/** The user's jcode config directory, mirroring `storage::app_config_dir`. */
export function userAppConfigDir(): string {
  if (process.platform === "darwin") {
    return path.join(os.homedir(), "Library", "Application Support", APP_CONFIG_DIRNAME);
  }
  if (process.platform === "win32") {
    const appData = process.env.APPDATA ?? path.join(os.homedir(), "AppData", "Roaming");
    return path.join(appData, APP_CONFIG_DIRNAME);
  }
  const xdg = process.env.XDG_CONFIG_HOME ?? path.join(os.homedir(), ".config");
  return path.join(xdg, APP_CONFIG_DIRNAME);
}

/**
 * Give a launched instance the user's provider logins.
 *
 * Credential files are symlinked so token rotation stays coherent (see
 * {@link SHARED_FILES}); everything else is copied, so the instance can edit
 * its own configuration without touching the user's. Copies are owner-only.
 *
 * Returns the names actually inherited, so a caller can tell "inherited
 * nothing" from "inherited something".
 */
export function inheritCredentials(fromHome: string, toHome: string): string[] {
  fs.mkdirSync(toHome, { recursive: true, mode: 0o700 });
  const toStats = fs.lstatSync(toHome);
  if (toStats.isSymbolicLink() || !toStats.isDirectory()) {
    throw new HarnessError(
      "invalid_instance_home",
      `instance home must be a real directory, not a link or file: ${toHome}`,
    );
  }
  if (
    fs.existsSync(fromHome) &&
    fs.realpathSync(fromHome) === fs.realpathSync(toHome)
  ) {
    throw new HarnessError(
      "invalid_instance_home",
      "instance home must be different from the user's jcode home",
    );
  }

  const inherited: string[] = [];
  for (const name of CREDENTIAL_FILES) {
    const source = path.join(fromHome, name);
    if (!fs.existsSync(source)) continue;
    const destination = path.join(toHome, name);
    if (SHARED_FILES.has(name)) {
      // A reused `jcodeHome` already has these links, and symlinkSync throws
      // EEXIST rather than replacing. Relinking also repoints a stale link
      // from an older run, so replace rather than skip.
      linkCredentialFile(source, toHome, name);
    } else {
      fs.copyFileSync(source, destination);
      fs.chmodSync(destination, 0o600);
    }
    inherited.push(name);
  }

  // jcode's provider env files live in its platform config directory, which
  // `JCODE_HOME` moves to `$JCODE_HOME/config/jcode`. Link only the env files:
  // caches and usage data are not credentials and must stay instance-private.
  // Most importantly, never link the directory itself. A buggy recursive
  // cleanup can descend through a directory link and delete the user's files;
  // a file link can only ever be unlinked at the instance-side path.
  const userConfig = userAppConfigDir();
  try {
    for (const entry of fs.readdirSync(userConfig, { withFileTypes: true })) {
      if ((!entry.isFile() && !entry.isSymbolicLink()) || !entry.name.endsWith(".env")) continue;
      const relative = `config/${APP_CONFIG_DIRNAME}/${entry.name}`;
      if (linkCredentialFile(path.join(userConfig, entry.name), toHome, relative)) {
        inherited.push(relative);
      }
    }
  } catch {
    // No app config directory is a normal fresh-install state.
  }

  // Other CLIs' credential stores, which jcode reads directly and which
  // `JCODE_HOME` redirects to `$JCODE_HOME/external/`. Share only the exact
  // credential files. Linking whole directories would also expose transcripts,
  // configuration, and anything those tools add in the future.
  for (const relative of EXTERNAL_CREDENTIAL_FILES) {
    const source = path.join(os.homedir(), relative);
    const instanceRelative = path.join("external", relative);
    if (linkCredentialFile(source, toHome, instanceRelative)) {
      inherited.push(`external/${relative}`);
    }
  }

  // OpenClaw's current store is per-agent. Enumerate one level of agent IDs,
  // then link only the two credential filenames its loader recognizes.
  const openclawAgents = path.join(os.homedir(), ".openclaw", "agents");
  try {
    for (const agent of fs.readdirSync(openclawAgents, { withFileTypes: true })) {
      if (!agent.isDirectory()) continue;
      for (const name of ["auth-profiles.json", "auth.json"]) {
        const relative = path.join(".openclaw", "agents", agent.name, "agent", name);
        if (
          linkCredentialFile(
            path.join(os.homedir(), relative),
            toHome,
            path.join("external", relative),
          )
        ) {
          inherited.push(`external/${relative}`);
        }
      }
    }
  } catch {
    // OpenClaw is optional.
  }
  return inherited;
}

/**
 * Start a private jcode instance and return once its API socket is accepting
 * connections.
 * Private instances never auto-update: they run the binary that launched them.
 */
export async function launchInstance(options: LaunchOptions = {}): Promise<LaunchedInstance> {
  const binary = options.binary ?? bundledJcodeBinary() ?? "jcode";
  const ephemeral = options.jcodeHome === undefined;
  const jcodeHome =
    options.jcodeHome ??
    fs.mkdtempSync(path.join(os.tmpdir(), "jcode-sdk-instance-"));
  fs.mkdirSync(jcodeHome, { recursive: true, mode: 0o700 });

  // The runtime directory holds the sockets. Keeping it inside the instance
  // home is what makes the instance private: the daemon binds its socket
  // there rather than in the shared $XDG_RUNTIME_DIR, so a launched instance
  // and the user's own jcode cannot collide or find each other.
  const runtimeDir = path.join(jcodeHome, "run");
  fs.mkdirSync(runtimeDir, { recursive: true, mode: 0o700 });

  // A reused `jcodeHome` still holds the previous run's socket files. The
  // startup loop waits for the API socket to *appear*, so a leftover one makes
  // launch() return immediately against a socket nothing is listening on, and
  // the first request fails with ECONNREFUSED. Clearing them is safe: a live
  // instance on this home would mean two daemons sharing one state directory,
  // which is already unsupported.
  for (const stale of ["jcode-api.sock", "jcode.sock", "jcode-debug.sock", "jcode.sock.hash"]) {
    try {
      fs.unlinkSync(path.join(runtimeDir, stale));
    } catch {
      // Absent, which is the normal case for a fresh home.
    }
  }

  if (options.inheritLogins ?? true) {
    inheritCredentials(userJcodeHome(), jcodeHome);
  }

  return startInstanceProcess(options, binary, ephemeral, jcodeHome, runtimeDir);
}
