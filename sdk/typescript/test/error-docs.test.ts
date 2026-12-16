// Purpose: Compare documented error codes with literal SDK failures and the Rust ErrorCode variants.
// Invariants: Convert Rust variants to snake case and require each discovered code in backticks in the SDK README.
// Outbound module/file tree:
// sdk/typescript/test/error-docs.test.ts
// ├── crates/jcode-harness-api/src/events.rs
// ├── external: node:assert/strict [test]
// ├── external: node:fs [test]
// ├── external: node:path [test]
// ├── external: node:test [test]
// ├── external: node:url [test]
// ├── sdk/typescript/README.md
// ├── sdk/typescript/src/client-events.ts
// ├── sdk/typescript/src/client.ts
// ├── sdk/typescript/src/connection.ts
// ├── sdk/typescript/src/instance-process.ts
// ├── sdk/typescript/src/launch.ts
// ├── sdk/typescript/src/session-payloads.ts
// ├── sdk/typescript/src/structured.ts
// └── sdk/typescript/src/turn.ts
/** Keep the public error reference in sync with client and server code. */

import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const sdkRoot = path.resolve(here, "..");
const rustEvents = path.resolve(here, "../../../crates/jcode-harness-api/src/events.rs");

function snakeCase(variant: string): string {
  return variant.replace(/([a-z0-9])([A-Z])/g, "$1_$2").toLowerCase();
}

function clientErrorCodes(): string[] {
  const source = [
    "client.ts", "connection.ts", "client-events.ts", "session-payloads.ts", "turn.ts",
    "launch.ts", "instance-process.ts", "structured.ts",
  ]
    .map((file) => fs.readFileSync(path.join(sdkRoot, "src", file), "utf8"))
    .join("\n");
  const codes = new Set<string>();
  for (const match of source.matchAll(/(?:new HarnessError|super)\(\s*"([a-z_]+)"/g)) {
    codes.add(match[1]!);
  }
  return [...codes];
}

function serverErrorCodes(): string[] {
  const source = fs.readFileSync(rustEvents, "utf8");
  const start = source.indexOf("pub enum ErrorCode {");
  assert.notEqual(start, -1, "Rust ErrorCode enum not found");
  const body = source.slice(start).split("\n}", 1)[0]!;
  return [...body.matchAll(/^ {4}([A-Z][A-Za-z0-9]*),$/gm)].map((match) =>
    snakeCase(match[1]!),
  );
}

test("README documents every stable SDK and server error code", () => {
  const readme = fs.readFileSync(path.join(sdkRoot, "README.md"), "utf8");
  const missing = [...new Set([...clientErrorCodes(), ...serverErrorCodes()])]
    .sort()
    .filter((code) => !readme.includes(`\`${code}\``));
  assert.deepEqual(missing, [], `undocumented error codes: ${missing.join(", ")}`);
});
