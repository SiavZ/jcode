// Purpose: Expose the harness protocol, transport, launch helpers and client through one SDK entry point.
// Invariants: Re-export the shared error classes and expose tool callback contracts as types only.
// Outbound module/file tree:
// sdk/typescript/src/index.ts
// ├── sdk/typescript/src/binary.ts
// ├── sdk/typescript/src/client.ts
// ├── sdk/typescript/src/errors.ts
// ├── sdk/typescript/src/framing.ts
// ├── sdk/typescript/src/launch.ts
// ├── sdk/typescript/src/protocol.ts
// ├── sdk/typescript/src/sockets.ts
// ├── sdk/typescript/src/structured.ts
// └── sdk/typescript/src/tools.ts
// Inbound consuming file tree:
// sdk/typescript/src/index.ts
// ├── sdk/typescript/examples/stream-chat.mjs
// ├── sdk/typescript/test/client-sessions.test.ts
// ├── sdk/typescript/test/client-turns.test.ts
// ├── sdk/typescript/test/client.test.ts
// ├── sdk/typescript/test/launch.test.ts
// ├── sdk/typescript/test/live-capabilities.mjs
// ├── sdk/typescript/test/live-control.mjs
// ├── sdk/typescript/test/live-isolation.mjs
// ├── sdk/typescript/test/live-launch.mjs
// ├── sdk/typescript/test/live-options.mjs
// ├── sdk/typescript/test/live-session-env.mjs
// ├── sdk/typescript/test/live-soft-interrupt-ids.mjs
// ├── sdk/typescript/test/live-text-framing.mjs
// ├── sdk/typescript/test/live-tools.mjs
// ├── sdk/typescript/test/live-turn.mjs
// ├── sdk/typescript/test/mock-harness.ts
// ├── sdk/typescript/test/model-usage.test.ts
// ├── sdk/typescript/test/pipe-name.test.ts
// ├── sdk/typescript/test/runtime-commands.test.ts
// ├── sdk/typescript/test/schema-parity.test.ts
// ├── sdk/typescript/test/session-env.test.ts
// ├── sdk/typescript/test/session-presence.test.ts
// ├── sdk/typescript/test/structured.test.ts
// ├── sdk/typescript/test/system-prompt.test.ts
// ├── sdk/typescript/test/text-framing.test.ts
// ├── sdk/typescript/test/tools.test.ts
// ├── sdk/typescript/test/turn-parity.test.ts
// └── sdk/typescript/test/user-response-capability.test.ts
/**
 * TypeScript SDK for the jcode harness API.
 *
 * ```ts
 * import { JcodeClient } from "@1jehuang/jcode-sdk";
 * const client = await JcodeClient.connect({ clientName: "my-app/1.0" });
 * const session = await client.createSession(process.cwd());
 * const turn = await client.run(session.session_id, "hello");
 * console.log(turn.text);
 * client.close();
 * ```
 */

export * from "./protocol.js";
export * from "./sockets.js";
export * from "./framing.js";
export { HarnessError } from "./errors.js";
export {
  launchInstance,
  inheritCredentials,
  userJcodeHome,
  userAppConfigDir,
} from "./launch.js";
export type { LaunchOptions, LaunchedInstance } from "./launch.js";
export { bundledJcodeBinary, platformBinaryPackage } from "./binary.js";
export { JcodeClient, unixSocketTransport } from "./client.js";
export type { SdkTool, SessionToolsOptions, ToolExecutionContext, ToolResult } from "./tools.js";
export type {
  AssistantTextMessage,
  ConnectOptions,
  CreateSessionOptions,
  FileContent,
  FileStatus,
  GlobalEventsOptions,
  RunOptions,
  RunStructuredOptions,
  RuntimeInfo,
  SendMessageOptions,
  StructuredTurnResult,
  Transport,
  TurnResult,
} from "./client.js";
export { StructuredOutputError } from "./structured.js";
export type {
  StructuredOutputAttempt,
  StructuredOutputSchema,
  StructuredValidationIssue,
} from "./structured.js";
