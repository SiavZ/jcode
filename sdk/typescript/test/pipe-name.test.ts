// Purpose: Check the SDK's Windows endpoint derivation against the Rust transport's pipe names.
// Invariants: Exercise win32 semantics on every host and restore the original process platform after the tests.
// Outbound module/file tree:
// sdk/typescript/test/pipe-name.test.ts
// ├── external: node:assert/strict [test]
// ├── external: node:test [test]
// └── sdk/typescript/src/index.ts
import { test } from "node:test";
import assert from "node:assert/strict";
import { transportEndpoint } from "../dist/index.js";

/**
 * The SDK derives the Windows pipe name independently of `jcode-transport`,
 * because one is Rust and one is TypeScript. A drift between them is invisible
 * on Unix and total on Windows: the client dials a pipe nobody is listening on,
 * so nothing connects at all.
 *
 * `jcode-transport`'s `pipe_name_matches_the_typescript_sdk` asserts the same
 * literal strings from the other side.
 */

// Exercise the real endpoint function on Unix CI too.
const platform = process.platform;
test.before(() => { Object.defineProperty(process, "platform", { value: "win32" }); });
test.after(() => { Object.defineProperty(process, "platform", { value: platform }); });

test("the Windows pipe name matches jcode-transport exactly", () => {
  // Parsed with win32 semantics regardless of the host, so the check runs in
  // CI on Linux rather than only on a Windows runner.
  for (const [socketPath, expected] of [
    [
      "C:\\Users\\jeremy\\AppData\\Local\\jcode\\run\\jcode-api.sock",
      "\\\\.\\pipe\\jcode-api-5e00c01702e8cfe4",
    ],
    ["C:\\a\\b\\jcode.sock", "\\\\.\\pipe\\jcode-52dfdb00b2f35a71"],
    ["C:/Users/Éva/jcode-api.sock", "\\\\.\\pipe\\jcode-api-5e1dbcc787623daf"],
  ] as const) {
    assert.equal(
      transportEndpoint(socketPath),
      expected,
      `pipe name for ${socketPath} drifted from jcode-transport`,
    );
  }
});

test("case and separators normalize the same way", () => {
  assert.equal(
    transportEndpoint("C:\\Temp\\Jcode\\server.sock"),
    transportEndpoint("c:/temp/jcode/server.sock"),
    "the pipe name must not depend on case or separator style",
  );
});

test("a path with no usable characters still yields a name", () => {
  const derived = transportEndpoint("/tmp/!!!.sock");
  assert.match(derived, /^\\\\\.\\pipe\\jcode-[0-9a-f]{16}$/);
});
