// Purpose: Describe the data carried by session, history, model, tool and applet frames and rank model usage.
// Invariants: Preserve optional fields for older bridges. Rank turns by count and recency before using selection count and recency.
// Outbound module/file tree:
// sdk/typescript/src/protocol-payloads.ts
// └── none
// Inbound consuming file tree:
// sdk/typescript/src/protocol-payloads.ts
// └── sdk/typescript/src/protocol.ts
export type RewindMode = "conversation_and_files" | "conversation_only" | "files_only";

/** User targets restore before the prompt; assistant targets restore after the message. */
export type RewindTargetKind = "user_prompt" | "assistant_message";

export interface RewindCheckpoint {
  /** Omitted means user_prompt. Assistant targets retain the selected assistant message. */
  target_kind?: RewindTargetKind;
  id: string;
  /** Stored boundary: before the user prompt or immediately after the assistant message. */
  message_index: number;
  /** Original user prompt or selected assistant message excerpt. */
  prompt: string;
  timestamp?: string;
  can_restore_files: boolean;
  changed_file_count: number;
}

export interface RewindResult {
  /** Omitted means user_prompt. Assistant restores leave the client's draft untouched. */
  target_kind?: RewindTargetKind;
  mode: RewindMode;
  /** User input to restore to the editor. Empty for assistant targets; keep the draft untouched. */
  prompt: string;
  removed_messages: number;
  restored_files: number;
  skipped_files?: string[];
  /** Original user prompt attachments, as [media type, base64 data]. Absent for files-only and assistant restores. */
  images?: [string, string][];
}

/** Cumulative built-in file-tool changes, not net worktree diff. */
export interface SessionEditStats {
  added: number;
  removed: number;
  approximate: boolean;
}

export interface SessionInfo {
  edit_stats?: SessionEditStats;
  session_id: string;
  /** Swarm owner, never the transcript's ordinary fork parent. */
  parent_session_id?: string;
  /** Stable task/role label, separate from the canonical display title. */
  agent_label?: string;
  /** Last persisted swarm lifecycle status, not connection status. */
  swarm_status?: string;
  working_dir?: string;
  title?: string;
  status: string;
  /** Whether a user client is attached. Omitted by older servers, meaning false. */
  user_connected?: boolean;
  /** Approximate size of the stored transcript, in bytes. */
  transcript_bytes?: number;
  saved?: boolean;
  save_label?: string;
  updated_at_ms?: number;
  last_active_at_ms?: number;
  archived?: boolean;
  archived_at_ms?: number;
}

/** Tracked turns with a persisted response, separate from historical picker selections. */
export interface ModelUsage {
  count: number;
  last_used_unix_secs?: number | null;
  tracking_started_unix_secs?: number | null;
  selection_count: number;
  last_selected_unix_secs?: number | null;
}

/** Best-first usage ordering. Apply search relevance first and stable identity last. */
export function compareModelUsage(a?: ModelUsage | null, b?: ModelUsage | null): number {
  if (!a || !b) return a ? -1 : b ? 1 : 0;
  return b.count - a.count
    || (b.last_used_unix_secs ?? -1) - (a.last_used_unix_secs ?? -1)
    || b.selection_count - a.selection_count
    || (b.last_selected_unix_secs ?? -1) - (a.last_selected_unix_secs ?? -1);
}

export interface ModelRouteInfo {
  model: string;
  provider: string;
  api_method: string;
  available: boolean;
  detail: string;
  usage?: ModelUsage;
}

export interface TextMatch {
  path: string;
  line: number;
  column: number;
  preview: string;
}

/** A session's persisted todo state, as read by the follow-up policy.
 * Todos, plan, goals, and observations use the runtime's todo schema. */
export interface TodoSnapshot {
  todos: Array<Record<string, unknown>>;
  plan: Record<string, unknown>;
  goals: Array<Record<string, unknown>>;
  gate_observations: Array<Record<string, unknown>>;
  long_session_review_due: boolean;
  /** Session-scoped background task IDs still running. Absent on older servers. */
  running_background_tasks?: string[];
  /** Assigned worker sessions confirmed to own a live turn by the daemon. */
  running_workers?: string[];
}

/** Persistent effects of a follow-up decision. */
export interface TodoEffects {
  clear_gate_observations?: boolean;
  mark_long_session_review_delivered?: boolean;
}

/** Provider-reported portions of cache_creation_input, not additional tokens. */
export interface CacheWriteTtls {
  five_minutes: number;
  one_hour: number;
}

/** API-equivalent estimate for one provider response, not a bill. `nanos` is a
 * decimal u64 string (billionths of a US dollar), never a JS number. */
export type UsagePricingStatus =
  | { status: "metered"; nanos: string }
  | { status: "unpriced" }
  | { status: "partial" };

/** Durable usage summed over all assistant rounds in one completed user turn.
 * Missing metrics are unknown, not zero. Cache accounting differs by provider.
 * Restored duration is currently unavailable. */
export interface ResponseStats {
  duration_secs?: number;
  input_tokens?: number;
  output_tokens?: number;
  /** Complete sum of normalized prompts, already including cache reads and writes. */
  prompt_tokens?: number;
  /** Complete sum of stored API-equivalent estimates, decimal u64 in billionths of a US dollar. */
  metered_cost_nanos?: string;
  cache_read_tokens?: number;
  cache_creation_tokens?: number;
}

export interface HistoryMessage {
  /** Only on the final assistant row. Preview/old-server history may omit it. */
  response_stats?: ResponseStats;
  /** "user" | "assistant" | "tool" */
  role: string;
  content: string;
  tool?: HistoryTool;
}

export interface HistoryTool {
  id: string;
  name: string;
  input?: unknown;
}

export type RenderedImageSource =
  | { kind: "user_input" }
  | { kind: "tool_result"; tool_name: string }
  | { kind: "other"; role: string };

export type RenderedImageAnchor =
  | { kind: "tool_call"; id: string }
  | { kind: "user_prompt"; ordinal: number };

export interface RenderedImage {
  media_type: string;
  data: string;
  label?: string;
  source: RenderedImageSource;
  anchor?: RenderedImageAnchor;
  /** Insert before this History.messages index (including hidden rows). Length means append. */
  history_message_index?: number;
}

/** Image or video bytes encoded with standard base64, without a data URL prefix. */
export type MediaAttachment = [mediaType: string, base64Data: string];

/** Original name retained for compatibility. */
export type ImageAttachment = MediaAttachment;

/** A tool definition exposed to the model. */
export interface SessionToolDefinition {
  name: string;
  description: string;
  parameters: Record<string, unknown>;
}

/** Wire-level session tool policy. Callback functions never cross the wire. */
export interface ToolConfiguration {
  enabled?: string[] | null;
  disabled?: string[];
  custom?: SessionToolDefinition[];
}

/** Markdown/PDF panel state, shared with the native runtime. */
export type SidePanelPageFormat = "markdown" | "pdf";
export type SidePanelPageSource = "managed" | "linked_file" | "ephemeral";
export interface SidePanelPage {
  id: string;
  title: string;
  file_path: string;
  format: SidePanelPageFormat;
  source: SidePanelPageSource;
  content: string;
  /** Base64 PDF bytes, separate from the human-readable Markdown fallback. */
  pdf_data?: string;
  updated_at_ms: number;
}
/** A user intent from an applet node (`jcode.applet/1`). */
export interface AppletAction {
  action: string;
  args?: unknown;
}

/** One mounted applet instance. `document` follows the `jcode.applet/1` schema. */
export interface AppletInstance {
  id: string;
  applet: string;
  placement: { kind: string; [key: string]: unknown };
  scope?: { kind: string; [key: string]: unknown };
  lifetime?: "ephemeral" | "session" | "persistent";
  document: {
    revision: number;
    title: string;
    view: { type: string; [key: string]: unknown };
    state?: Record<string, unknown>;
    assets?: unknown[];
  };
}

/** All agent-mounted applet instances for one session, in mount order. */
export interface AgentApplets {
  instances: AppletInstance[];
}

export interface SidePanelSnapshot {
  /** Monotonic explicit-focus intent. Absent on older servers. */
  focus_revision?: number;
  focused_page_id: string | null;
  /** Omitted by the runtime when empty. */
  pages?: SidePanelPage[];
}
