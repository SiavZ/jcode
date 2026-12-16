// Purpose: Start the private API bridge, wait for its socket and manage daemon and bridge shutdown.
// Invariants: Look up the daemon by its instance socket. Recursive cleanup accepts only temporary SDK homes and unlinks symlinks without descending into them.
// Outbound module/file tree:
// sdk/typescript/src/instance-process.ts
// ├── external: jcode api-bridge [runtime]
// ├── external: node:child_process [runtime]
// ├── external: node:fs [runtime]
// ├── external: node:os [runtime]
// ├── external: node:path [runtime]
// ├── sdk/typescript/src/binary.ts
// └── sdk/typescript/src/errors.ts
// Inbound consuming file tree:
// sdk/typescript/src/instance-process.ts
// ├── sdk/typescript/src/launch.ts
// └── sdk/typescript/test/error-docs.test.ts
import { spawn, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { HarnessError } from "./errors.js";
import { platformBinaryPackage } from "./binary.js";

export type WakeMode = "internal" | "external";

export interface LaunchOptions {
  /**
   * Directory holding the instance's state (sessions, logs, credentials).
   *
   * Defaults to a fresh temporary directory that is removed on `close()`.
   * Pass a stable path to keep sessions across runs.
   */
  jcodeHome?: string;
  /** Working directory for sessions created in this instance. */
  workingDir?: string;
  /**
   * Share the user's provider logins with the instance. Defaults to `true`.
   *
   * Without credentials a fresh instance cannot talk to any model, so the
   * default is the one that works. It does mean the embedding application
   * spends the user's provider quota, so pass `false` to start empty and
   * supply credentials yourself.
   */
  inheritLogins?: boolean;
  /** Path to the jcode binary. Defaults to the npm-bundled runtime, then `jcode` on PATH. */
  binary?: string;
  /** Extra environment variables for the instance. */
  env?: Record<string, string>;
  /**
   * Default model for spawned swarm workers, unless overridden per spawn.
   * Use `inherit` to default to the coordinator's model and auth route. This setting takes
   * precedence over `env.JCODE_SWARM_MODEL`.
   */
  swarmModel?: string;
  /**
   * Who executes autonomous wake requests. This operator-level setting takes
   * precedence over `env.JCODE_WAKE_MODE`.
   */
  wakeMode?: WakeMode;
  /** Milliseconds to wait for the socket to appear. Defaults to 30000. */
  startupTimeoutMs?: number;
  /** Forward the instance's stderr to this process. Defaults to false. */
  inheritStderr?: boolean;
  /**
   * Milliseconds `close()` will spend removing an ephemeral instance home.
   *
   * Background work started before shutdown can keep writing for seconds after
   * the daemon is asked to stop, recreating the directory behind a delete.
   * Defaults to 30000; lower it if a caller would rather leak than wait.
   */
  cleanupTimeoutMs?: number;
}

/** A running private jcode instance. */
export interface LaunchedInstance {
  /** API socket path to connect to. */
  socketPath: string;
  /** The instance's `JCODE_HOME`. */
  jcodeHome: string;
  /** The bridge process. */
  process: ChildProcess;
  /** Stop the instance and clean up anything it created. */
  shutdown(): Promise<void>;
}

/**
 * Pid of the daemon serving an instance, read from its own server registry.
 *
 * Synchronous on purpose: the only caller is a process "exit" handler, which
 * cannot await, so shelling out to the CLI is not available. jcode records
 * every server in `$JCODE_HOME/servers.json` keyed by socket path, and an
 * instance's registry lists only that instance's daemon, so this can never
 * resolve to the server the user is running themselves.
 */
function readDaemonPidSync(jcodeHome: string, runtimeDir: string): number | undefined {
  let raw: string;
  try {
    raw = fs.readFileSync(path.join(jcodeHome, "servers.json"), "utf8");
  } catch {
    return undefined;
  }
  let registry: Record<string, { socket?: string; pid?: number }>;
  try {
    registry = JSON.parse(raw) as Record<string, { socket?: string; pid?: number }>;
  } catch {
    return undefined;
  }
  const socket = path.join(runtimeDir, "jcode.sock");
  for (const entry of Object.values(registry)) {
    if (entry?.socket === socket && typeof entry.pid === "number" && entry.pid > 1) {
      return entry.pid;
    }
  }
  return undefined;
}

/** Wait briefly for a newly started daemon to publish its registry entry. */
async function waitForDaemonPid(
  jcodeHome: string,
  runtimeDir: string,
  timeoutMs = 2000,
): Promise<number | undefined> {
  const deadline = Date.now() + timeoutMs;
  do {
    const pid = readDaemonPidSync(jcodeHome, runtimeDir);
    if (pid !== undefined) return pid;
    await new Promise((resolve) => setTimeout(resolve, 50));
  } while (Date.now() < deadline);
  return undefined;
}

export async function waitForDaemonPidForTest(
  jcodeHome: string,
  runtimeDir: string,
  timeoutMs?: number,
): Promise<number | undefined> {
  return waitForDaemonPid(jcodeHome, runtimeDir, timeoutMs);
}

/**
 * Stop an instance's daemon and wait for it to actually be gone.
 *
 * The pid comes from the instance's own `servers.json` rather than from
 * `jcode server stop`: spawning a second jcode binary to read a pid out of a
 * JSON file costs five seconds of process startup, and `close()` blocking that
 * long makes the SDK feel broken. The registry is scoped to this instance's
 * socket path, so this can never signal the server the user is running.
 */
async function stopInstanceDaemon(
  _binary: string,
  jcodeHome: string,
  runtimeDir: string,
): Promise<void> {
  // The API socket can become connectable just before the daemon writes its
  // servers.json entry. close() may therefore run during this small startup
  // window, so do not silently give up after a single registry read.
  const pid = await waitForDaemonPid(jcodeHome, runtimeDir);
  if (pid === undefined) return;

  const signal = (sig: NodeJS.Signals) => {
    try {
      // Negative pid: the daemon leads its own group after setsid(), and its
      // helper children have to go too or they keep writing into the home.
      process.kill(-pid, sig);
    } catch {
      try {
        process.kill(pid, sig);
      } catch {
        // Already gone.
      }
    }
  };

  signal("SIGTERM");

  // Wait for a clean exit, but not for long. The daemon's own shutdown does
  // background work (flushing a multi-megabyte search index, among other
  // things) that can take fifteen seconds. Nothing there is worth preserving:
  // the instance is ephemeral and about to be deleted, so a short graceful
  // window followed by SIGKILL is both faster and more predictable.
  const gracePeriod = Date.now() + 2000;
  while (Date.now() < gracePeriod) {
    if (!processExists(pid)) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }

  signal("SIGKILL");

  // SIGKILL is not instant: the kernel still has to tear the process down, and
  // returning before it is gone races the delete that follows.
  const hardDeadline = Date.now() + 5000;
  while (Date.now() < hardDeadline) {
    if (!processExists(pid)) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
}

/** True while `pid` is still a live process. */
function processExists(pid: number): boolean {
  try {
    // Signal 0 tests for existence without touching the process.
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

/**
 * Delete an ephemeral instance home, refusing to follow symlinks out of it.
 *
 * The home contains symlinks that point at the user's real credential files.
 * Production inheritance never links directories, but cleanup still treats an
 * injected or legacy directory link as hostile: links are unlinked and never
 * descended into, and anything unexpected is left in place rather than
 * force-removed.
 */
export function removeInstanceHomeForTest(home: string): void {
  removeInstanceHome(home);
}

function removeInstanceHome(home: string): void {
  // Only homes created by this module are eligible for recursive cleanup.
  // Persistent caller-supplied homes are never passed here, but keep the guard
  // local to the destructive primitive so a future call site cannot turn a
  // lifecycle bug into deletion of an arbitrary directory.
  const resolvedHome = path.resolve(home);
  const tempRoot = path.resolve(os.tmpdir());
  if (
    path.dirname(resolvedHome) !== tempRoot ||
    !path.basename(resolvedHome).startsWith("jcode-sdk-instance-")
  ) {
    return;
  }

  const walk = (target: string): void => {
    let stats;
    try {
      stats = fs.lstatSync(target);
    } catch {
      return;
    }

    // `lstat`, not `stat`: a symlink must be reported as a link so it is
    // unlinked rather than descended into. Swapping in `stat` here deletes the
    // user's real credential store.
    if (stats.isSymbolicLink()) {
      fs.unlinkSync(target);
      return;
    }

    if (stats.isDirectory()) {
      for (const entry of fs.readdirSync(target)) {
        walk(path.join(target, entry));
      }
      fs.rmdirSync(target);
      return;
    }
    fs.unlinkSync(target);
  };
  try {
    walk(home);
  } catch {
    // A stray file is a leaked temp directory; deleting the wrong thing is
    // unrecoverable. Prefer the leak.
  }
}

export async function startInstanceProcess(
  options: LaunchOptions,
  binary: string,
  ephemeral: boolean,
  jcodeHome: string,
  runtimeDir: string,
): Promise<LaunchedInstance> {
  const socketPath = path.join(runtimeDir, "jcode-api.sock");
  const child = spawn(
    binary,
    // `--no-update` turns off the bridge's own update check, which also runs for
    // source builds.
    ["--no-update", "api-bridge", "--api-socket", socketPath],
    {
      cwd: options.workingDir ?? process.cwd(),
      env: {
        ...process.env,
        JCODE_HOME: jcodeHome,
        JCODE_RUNTIME_DIR: runtimeDir,
        JCODE_API_SOCKET: socketPath,
        JCODE_SOCKET: path.join(runtimeDir, "jcode.sock"),
        // An empty private home always looks out of date, so the release updater
        // would replace and restart the runtime mid-session: the client's turn fails
        // and the restarted server is orphaned. The variable is inherited by every
        // jcode process the instance spawns (argv is not), so it keeps the release
        // auto-installer off in those too. The shared runtime still updates.
        JCODE_NO_AUTO_UPDATE: "1",
        ...options.env,
        ...(options.swarmModel === undefined
          ? {}
          : { JCODE_SWARM_MODEL: options.swarmModel }),
        ...(options.wakeMode === undefined ? {} : { JCODE_WAKE_MODE: options.wakeMode }),
      },
      stdio: ["ignore", "ignore", options.inheritStderr ? "inherit" : "pipe"],
      detached: false,
    },
  );

  // Keep the last of stderr: when startup fails, the reason is in there, and
  // "timed out" alone sends the caller looking in the wrong place.
  let stderr = "";
  child.stderr?.on("data", (chunk: Buffer) => {
    stderr = (stderr + chunk.toString()).slice(-4000);
  });

  let exited: { code: number | null; signal: string | null } | undefined;
  child.once("exit", (code, signal) => {
    exited = { code, signal };
  });

  // A spawn failure (jcode not installed, which is the most likely first-run
  // problem) emits "error" on the child. Node treats an unlistened "error" as
  // a fatal throw from deep inside child_process, so without this the caller
  // cannot catch it at all: their process dies with a raw ENOENT stack instead
  // of being told to install jcode.
  let spawnError: NodeJS.ErrnoException | undefined;
  child.once("error", (error: NodeJS.ErrnoException) => {
    spawnError = error;
    exited = { code: null, signal: null };
  });


  const shutdown = async (): Promise<void> => {
    // A spawn that never started has no daemon to stop and nothing to wait
    // for. Running the full shutdown here would spend its whole budget trying
    // to talk to a daemon that does not exist, and the instance home would be
    // left behind by the very error path that is supposed to clean it up.
    if (spawnError) {
      if (ephemeral) removeInstanceHome(jcodeHome);
      return;
    }

    // Stop the daemon *before* the bridge, not after.
    //
    // The instance's daemon is a separate process that the bridge spawned, so
    // killing the bridge does not stop it: it keeps running, keeps writing
    // sessions and caches into the instance home, and outlives close(). It is
    // asked to stop over its own socket, and that socket goes away when the
    // daemon starts shutting down, so doing this after the bridge dies races
    // a window where `server stop` reports "no running server found" and the
    // daemon is simply leaked.
    await stopInstanceDaemon(binary, jcodeHome, runtimeDir);

    if (exited === undefined) {
      child.kill("SIGTERM");
      // Give it a moment to unwind before insisting.
      await new Promise<void>((resolve) => {
        const timer = setTimeout(() => {
          child.kill("SIGKILL");
          resolve();
        }, 3000);
        timer.unref?.();
        child.once("exit", () => {
          clearTimeout(timer);
          resolve();
        });
      });
    }

    if (ephemeral) {
      // Even after the daemon is asked to stop, work it already started can
      // land after the first delete: the session-search indexer writes a
      // multi-megabyte file, and that write finishes seconds later, recreating
      // the directory behind a delete that had already succeeded. So deleting
      // once and seeing an empty result proves nothing. Require the home to
      // stay gone across a settle window, and keep trying for long enough to
      // outlast a slow flush.
      const deadline = Date.now() + (options.cleanupTimeoutMs ?? 30_000);
      while (Date.now() < deadline) {
        removeInstanceHome(jcodeHome);
        await new Promise((resolve) => setTimeout(resolve, 250));
        if (fs.existsSync(jcodeHome)) continue;
        await new Promise((resolve) => setTimeout(resolve, 750));
        if (!fs.existsSync(jcodeHome)) return;
      }
      // Out of time. A leaked temp directory is a much smaller problem than a
      // close() that never returns, but it should not be silent.
      if (fs.existsSync(jcodeHome)) {
        process.emitWarning(
          `jcode instance home was still being written to and could not be removed: ${jcodeHome}`,
        );
      }
    }
  };

  // A consumer who crashes, or simply forgets close(), would otherwise leave
  // the daemon running forever: a server embedding jcode would accumulate one
  // instance per restart, each holding a temp directory and a model
  // connection. Node runs "exit" handlers on a normal exit and after an
  // uncaught exception, which covers everything short of SIGKILL.
  const reapOnExit = () => {
    try {
      if (exited === undefined) child.kill("SIGTERM");
    } catch {
      // Already gone.
    }
    // The daemon calls setsid(), so it leads its own session and no signal
    // aimed at the bridge can reach it. Killing the bridge alone is exactly
    // the leak this handler exists to prevent.
    const pid = readDaemonPidSync(jcodeHome, runtimeDir);
    if (pid !== undefined) {
      // SIGKILL, not SIGTERM: an exit handler cannot await, so there is no
      // chance to wait for a graceful shutdown, and a SIGTERM'd daemon would
      // still be flushing when this process is gone, recreating the very
      // directory being removed below.
      try {
        // Negative pid: the daemon leads a group, so its helpers go with it.
        process.kill(-pid, "SIGKILL");
      } catch {
        try {
          process.kill(pid, "SIGKILL");
        } catch {
          // Already gone.
        }
      }
    }

    // Remove the home too. Reaping the daemon alone still leaves a temp
    // directory per crash, which for a server that restarts is the same
    // unbounded growth in a different resource.
    if (ephemeral) {
      try {
        removeInstanceHome(jcodeHome);
      } catch {
        // Best-effort: an exit handler must not throw.
      }
    }
  };
  process.once("exit", reapOnExit);

  const deadline = Date.now() + (options.startupTimeoutMs ?? 30_000);
  while (Date.now() < deadline) {
    if (spawnError) {
      process.removeListener("exit", reapOnExit);
      await shutdown();
      const binaryName = binary;
      const platformPackage = platformBinaryPackage();
      throw new HarnessError(
        "jcode_not_found",
        spawnError.code === "ENOENT"
          ? `could not run \`${binaryName}\`: jcode is not installed, or not on PATH. ` +
            (platformPackage
              ? `The bundled runtime package (${platformPackage}) is missing. Reinstall without ` +
                "--omit=optional, install jcode from https://jcode.sh, or pass `binary` with its full path."
              : "Install jcode from https://jcode.sh, or pass `binary` with its full path.")
          : `could not run \`${binaryName}\`: ${spawnError.message}`,
      );
    }
    if (exited) {
      process.removeListener("exit", reapOnExit);
      await shutdown();
      throw new HarnessError(
        "startup_failed",
        `jcode exited during startup (code ${exited.code}, signal ${exited.signal})` +
          (stderr ? `:\n${stderr.trim()}` : ""),
      );
    }
    if (fs.existsSync(socketPath)) {
      return {
        socketPath,
        jcodeHome,
        process: child,
        shutdown: async () => {
          process.removeListener("exit", reapOnExit);
          await shutdown();
        },
      };
    }
    await new Promise((resolve) => setTimeout(resolve, 50));
  }

  process.removeListener("exit", reapOnExit);
  await shutdown();
  throw new HarnessError(
    "startup_timeout",
    `jcode did not create its API socket at ${socketPath} within the startup timeout` +
      (stderr ? `:\n${stderr.trim()}` : ""),
  );
}
