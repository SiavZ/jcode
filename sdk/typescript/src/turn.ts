// Purpose: Collect text, reasoning, tool output and usage and validate structured replies across bounded retries.
// Invariants: Keep message corrections keyed by ID and fall back to aggregate text without framing. Stopped structured turns fail before validation or retry.
// Outbound module/file tree:
// sdk/typescript/src/turn.ts
// ├── sdk/typescript/src/errors.ts
// ├── sdk/typescript/src/protocol.ts
// └── sdk/typescript/src/structured.ts
// Inbound consuming file tree:
// sdk/typescript/src/turn.ts
// ├── sdk/typescript/src/client.ts
// └── sdk/typescript/test/error-docs.test.ts
import { HarnessError } from "./errors.js";
import type { ApiEvent, MediaAttachment, TurnStopReason, UsagePricingStatus } from "./protocol.js";
import {
  assertRetryCount,
  buildStructuredCorrectionPrompt,
  buildStructuredPrompt,
  compileStructuredSchema,
  StructuredOutputError,
  validateStructuredText,
  type StructuredOutputAttempt,
  type StructuredOutputSchema,
} from "./structured.js";

export interface RunOptions {
  /** Image or video attachments as [MIME type, standard base64] pairs. */
  images?: MediaAttachment[];
  onEvent?: (event: ApiEvent) => void;
  /**
   * Auto-answer permission prompts.
   *
   * Only meaningful when the server advertises the `permissions` capability;
   * otherwise no prompt is ever issued and this is a no-op.
   */
  autoApprove?: boolean;
}

export interface RunStructuredOptions<T = unknown> extends RunOptions {
  /** JSON Schema the assistant's JSON response must satisfy. */
  schema: StructuredOutputSchema<T>;
  /** Corrective retries after the first invalid response. Defaults to 2. */
  maxRetries?: number;
}

export interface TurnResult {
  /** Absent for natural completion. Failures still throw after onEvent. */
  stopReason?: TurnStopReason;
  stopMessage?: string;
  /** All assistant text deltas in the turn, including process narration. */
  text: string;
  /** Last completed assistant message, or whole-turn text on older bridges. */
  finalText: string;
  /** Completed text messages. Empty when the bridge does not support framing. */
  messages: AssistantTextMessage[];
  reasoning: string;
  toolCalls: Array<{ callId: string; name: string; output: string; error?: string }>;
  /** Latest provider request in this turn, not a sum of calls. Missing counts are unknown. */
  usage?: {
    input: number;
    output: number;
    /** Full prompt, already including cache hits and writes. Absent if unknown. */
    promptTokens?: number;
    cacheReadInput?: number;
    cacheCreationInput?: number;
    /** Parts of cacheCreationInput, not additional tokens. */
    cacheWriteTtls?: { fiveMinutes: number; oneHour: number };
    /** This response only. Partial or absent coverage does not mean free. */
    pricing?: UsagePricingStatus;
    effectiveBudget?: number;
  };
}

export interface AssistantTextMessage {
  /** Stream-local correlation id, not a persisted history message id. */
  messageId?: string;
  text: string;
}

export interface StructuredTurnResult<T> extends TurnResult {
  /** Parsed JSON value validated against the caller's schema. */
  data: T;
  /** All attempts, including invalid retries and the final successful response. */
  attempts: StructuredOutputAttempt[];
}

export async function collectTurn(
  stream: AsyncIterableIterator<ApiEvent>,
  options: RunOptions,
  approve: (requestId: string) => Promise<void>,
  closeError: () => Error | undefined,
): Promise<TurnResult> {
  const result: TurnResult = {
    text: "", finalText: "", messages: [], reasoning: "", toolCalls: [], usage: undefined,
  };
  const toolOutput = new Map<string, string>();
  const parts: AssistantTextMessage[] = [];
  const messagesById = new Map<string, AssistantTextMessage>();
  const completed = new Set<AssistantTextMessage>();
  const messageFor = (id?: string): AssistantTextMessage => {
    const key = id ?? "";
    let message = messagesById.get(key);
    if (!message) {
      message = { text: "", ...(id === undefined ? {} : { messageId: id }) };
      messagesById.set(key, message);
      parts.push(message);
    }
    return message;
  };
  const finish = (): TurnResult => {
    result.messages = parts.filter((message) => completed.has(message) && message.text.length > 0);
    // Older bridges have no text_done. Do not guess boundaries from
    // reasoning or tools: retain the historical whole-turn result.
    result.finalText = result.messages.at(-1)?.text ?? result.text;
    return result;
  };
  for await (const event of stream) {
    options.onEvent?.(event);
    switch (event.ev) {
      // No casts here: the event union narrows on `ev`. That is the point
      // of keeping the unknown-kind catch-all out of `ApiEvent`, and it is
      // also what stops a renamed wire field from compiling.
      case "text_delta":
        result.text += event.text;
        messageFor(event.message_id).text += event.text;
        break;
      case "text_replace":
        messageFor(event.message_id).text = event.text;
        result.text = parts.map((message) => message.text).join("");
        break;
      case "text_done": {
        const key = event.message_id ?? "";
        const message = messagesById.get(key);
        if (message) completed.add(message);
        // Id-less framing still separates sequential messages. Keep keyed
        // messages addressable for authoritative corrections after completion.
        if (event.message_id === undefined) messagesById.delete(key);
        break;
      }
      case "reasoning_delta":
        result.reasoning += event.text;
        break;
      case "tool_output_delta":
        toolOutput.set(event.call_id, (toolOutput.get(event.call_id) ?? "") + event.delta);
        break;
      case "tool_done":
        result.toolCalls.push({
          callId: event.call_id,
          name: event.name,
          output: (toolOutput.get(event.call_id) ?? "") + event.output,
          error: event.error,
        });
        toolOutput.delete(event.call_id);
        break;
      case "token_usage":
        result.usage = {
          input: event.input,
          output: event.output,
          cacheReadInput: event.cache_read_input,
          cacheCreationInput: event.cache_creation_input,
          effectiveBudget: event.effective_budget,
        };
        if (event.prompt_tokens !== undefined) result.usage.promptTokens = event.prompt_tokens;
        if (event.cache_write_ttls) {
          result.usage.cacheWriteTtls = {
            fiveMinutes: event.cache_write_ttls.five_minutes,
            oneHour: event.cache_write_ttls.one_hour,
          };
        }
        if (event.pricing !== undefined) result.usage.pricing = event.pricing;
        break;
      case "permission_request":
        if (options.autoApprove) {
          await approve(event.request_id);
        }
        break;
      case "turn_stopped":
        result.stopReason = event.reason || "unknown";
        result.stopMessage = event.message;
        break;
      case "turn_done":
        if (event.stop_reason != null || event.success === false) {
          result.stopReason ??= event.stop_reason || "unknown";
        }
        return finish();
      case "error":
        throw new HarnessError(event.code ?? "internal", event.message ?? "harness error");
    }
  }
  throw closeError() ?? new HarnessError("disconnected", "connection closed before turn_done");
}

export async function structuredTurn<T>(
  content: string,
  options: RunStructuredOptions<T>,
  run: (prompt: string, options: RunOptions) => Promise<TurnResult>,
): Promise<StructuredTurnResult<T>> {
  const { schema, maxRetries = 2, ...runOptions } = options;
  assertRetryCount(maxRetries);
  const validate = compileStructuredSchema(schema);
  const attempts: StructuredOutputAttempt[] = [];
  let prompt = buildStructuredPrompt(content, schema);

  for (let attemptNumber = 1; attemptNumber <= maxRetries + 1; attemptNumber += 1) {
    const turn = await run(prompt, runOptions);
    if (turn.stopReason !== undefined) {
      const code = turn.stopReason === "interrupted" ? "cancelled" : "internal";
      throw new HarnessError(code, turn.stopMessage ?? `Turn stopped: ${turn.stopReason}`);
    }
    const validation = validateStructuredText(turn.finalText, validate);
    const attempt: StructuredOutputAttempt = {
      attempt: attemptNumber,
      text: turn.finalText,
      errors: validation.errors,
    };
    attempts.push(attempt);
    if (validation.ok) return { ...turn, data: validation.data, attempts };
    prompt = buildStructuredCorrectionPrompt(schema, attempt);
  }

  throw new StructuredOutputError(attempts);
}
