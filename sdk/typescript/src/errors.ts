// Purpose: Expose stable error codes to the client and launcher without coupling those modules.
// Invariants: HarnessError stores the code separately and prefixes the message with the same code.
// Outbound module/file tree:
// sdk/typescript/src/errors.ts
// └── none
// Inbound consuming file tree:
// sdk/typescript/src/errors.ts
// ├── sdk/typescript/src/client-events.ts
// ├── sdk/typescript/src/client.ts
// ├── sdk/typescript/src/connection.ts
// ├── sdk/typescript/src/index.ts
// ├── sdk/typescript/src/instance-process.ts
// ├── sdk/typescript/src/launch.ts
// ├── sdk/typescript/src/session-payloads.ts
// ├── sdk/typescript/src/structured.ts
// ├── sdk/typescript/src/tools.ts
// └── sdk/typescript/src/turn.ts
/**
 * The SDK's error type.
 *
 * Lives in its own module because both the client and the launcher raise it,
 * and importing it from the client would make `launch` and `client` circular.
 */

/** A failure with a stable `code`, so callers branch on cause not message text. */
export class HarnessError extends Error {
  readonly code: string;
  constructor(code: string, message: string) {
    super(`${code}: ${message}`);
    this.code = code;
    this.name = "HarnessError";
  }
}
