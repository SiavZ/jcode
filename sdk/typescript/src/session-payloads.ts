// Purpose: Validate session creation options and map harness replies to runtime, file status and background tool results.
// Invariants: Validate tool policy before creating a session. Preserve optional file metadata and report legacy background acknowledgements as moved false.
// Outbound module/file tree:
// sdk/typescript/src/session-payloads.ts
// ├── sdk/typescript/src/errors.ts
// ├── sdk/typescript/src/protocol.ts
// └── sdk/typescript/src/tools.ts
// Inbound consuming file tree:
// sdk/typescript/src/session-payloads.ts
// ├── sdk/typescript/src/client.ts
// └── sdk/typescript/test/error-docs.test.ts
import { API_VERSION_MAJOR, type ApiEvent, type ApiRequest, type ModelRouteInfo, type ServerFrame } from "./protocol.js";
import { HarnessError } from "./errors.js";
import { prepareTools, type SessionToolsOptions } from "./tools.js";

export interface RuntimeInfo {
  server: string;
  protocolVersion: number;
  capabilities: string[];
  healthy: true;
  sessionId: string;
  provider?: string;
  model?: string;
  providers: string[];
  routes: ModelRouteInfo[];
}

export interface FileContent {
  path: string;
  content: string;
  size: number;
  truncated: boolean;
}

export interface FileStatus {
  path: string;
  exists: boolean;
  kind: string;
  size?: number;
  modifiedMs?: number;
}

export interface CreateSessionOptions {
  /** Permit only trusted local inspection tools. */
  readOnly?: boolean;
  /** Exact names. An empty list disables all tools. */
  toolAllowlist?: string[];
  workingDir?: string;
  /**
   * Replace the entire assembled system prompt, not just its base text.
   * Default instructions and assembled instruction/context additions are not appended.
   * Immutable after creation and persisted by the runtime for resume.
   * Omit for normal prompt assembly. An empty string explicitly overrides with no text.
   */
  systemPrompt?: string;
  /** Configured before createSession resolves, before any model turn starts. */
  tools?: SessionToolsOptions;
}

export function runtimeInfo(
  server: string, capabilities: string[], frame: Extract<ApiEvent, { ev: "runtime_info" }>,
): RuntimeInfo {
  const routes = frame.routes ?? [];
  return {
    server,
    protocolVersion: API_VERSION_MAJOR,
    capabilities: [...capabilities],
    healthy: true,
    sessionId: frame.session_id,
    provider: frame.provider,
    model: frame.model,
    providers: [
      ...new Set(
        [frame.provider, ...routes.map((route) => route.provider)].filter(
          (provider): provider is string => provider !== undefined,
        ),
      ),
    ],
    routes,
  };
}

export function backgroundResult(frame: ServerFrame) {
  if (frame.ev !== "background_tool_result") return { moved: false };
  const result: { moved: boolean; toolCallId?: string; toolName?: string } = {
    moved: frame.moved === true,
  };
  if (typeof frame.tool_call_id === "string") result.toolCallId = frame.tool_call_id;
  if (typeof frame.tool_name === "string") result.toolName = frame.tool_name;
  return result;
}

interface Capabilities {
  supports(capability: string): boolean;
}

export function requireSessionTools(client: Capabilities): void {
  if (!client.supports("session_tools")) {
    throw new HarnessError("unsupported", "This harness does not support session_tools. Update the jcode runtime and API bridge.");
  }
}

export function sessionRequest(
  options: string | CreateSessionOptions | undefined,
  client: Capabilities,
) {
  const { workingDir, systemPrompt, tools, readOnly, toolAllowlist } =
    typeof options === "string" ? { workingDir: options } : (options ?? {});
  if ((readOnly || toolAllowlist !== undefined) && !client.supports("session_tool_policy")) {
    throw new HarnessError("unsupported", "This harness does not support session_tool_policy");
  }
  if (tools) {
    requireSessionTools(client);
    prepareTools(tools);
  }
  const request: ApiRequest = {
    req: "create_session",
    working_dir: workingDir,
    system_prompt: systemPrompt,
    read_only: readOnly,
    tool_allowlist: toolAllowlist,
  };
  return { request, tools };
}

export function fileStatus(frame: Extract<ApiEvent, { ev: "file_status" }>): FileStatus {
  return {
    path: frame.path,
    exists: frame.exists,
    kind: frame.kind,
    size: frame.size,
    modifiedMs: frame.modified_ms,
  };
}
