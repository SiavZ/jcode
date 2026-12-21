// Purpose: Validate versioned response usage and persist a deduplicated receipt for atomic rollup.
// Invariants: Version two requires timestamped disjoint buckets and retries use the same installation and event digest.
// Outbound module/file tree:
// telemetry-worker/src/usage-report.js
// ├── external: Cloudflare D1 [runtime]
// ├── external: Web Crypto [runtime]
// └── telemetry-worker/src/events.js
// Inbound consuming file tree:
// telemetry-worker/src/usage-report.js
// ├── telemetry-worker/src/event-store.js
// └── telemetry-worker/src/worker.js
import { boolToInt } from "./events.js";

const USAGE_REPORT_SOURCES = new Set(["agent", "compaction", "sidecar"]);
const USAGE_TOKEN_FIELDS = [
  "input_tokens",
  "output_tokens",
  "cache_read_input_tokens",
  "cache_creation_input_tokens",
  "total_tokens",
];

// Bind NULL explicitly: omitting a column would apply D1's DEFAULT 0. Lifecycle
// counts may span many responses, so do not apply the per-report limit or infer
// a total from potentially partial buckets. Each table filters to its columns.
export function lifecycleTokenEntries(body) {
  return USAGE_TOKEN_FIELDS.map((name) => {
    const value = body[name];
    return [name, Number.isSafeInteger(value) && value >= 0 ? value : null];
  });
}

// One provider response cannot plausibly exceed this; rejects garbage that
// would otherwise poison the spend rollup.
const MAX_USAGE_TOKENS_PER_REPORT = 50_000_000;

function normalizeUsageLabel(value) {
  if (typeof value !== "string") {
    return "";
  }
  return value.trim().slice(0, 120);
}

// Validates legacy native buckets separately from canonical disjoint v2.
// Dedicated FIREHOSE_USAGE preserves all buckets and the contract version.
export function normalizeUsageReportEvent(body) {
  if (typeof body.id !== "string" || !body.id.trim() || new TextEncoder().encode(body.id).length > 96) return "Invalid usage_report id";
  for (const field of ["provider", "model", "build_channel"]) {
    if (body[field] != null && (typeof body[field] !== "string" || body[field].trim().length > 120)) return `Invalid usage_report ${field}`;
  }
  for (const field of ["requested_model", "resolved_model"]) {
    const value = body[field];
    if (value != null && (typeof value !== "string" || !value.trim()
      || new TextEncoder().encode(value).length > 120 || /[\u0000-\u001f\u007f-\u009f]/u.test(value))) {
      return `Invalid usage_report ${field}`;
    }
    if (value != null) body[field] = normalizeUsageLabel(value);
  }
  body.usage_contract_version ??= 1;
  if (![1, 2].includes(body.usage_contract_version)) return "Invalid usage_report usage_contract_version";
  if (body.usage_contract_version === 2 && body.occurred_at == null) return "Missing usage_report occurred_at";
  if (typeof body.event_id !== "string" || !body.event_id.trim() || body.event_id.length > 120) return "Invalid usage_report event_id";
  if (body.is_ci != null && typeof body.is_ci !== "boolean") return "Invalid usage_report is_ci";
  body.is_ci ??= false;
  body.build_channel = normalizeUsageLabel(body.build_channel);
  if (body.occurred_at != null) {
    const value = body.occurred_at;
    const timestamp = typeof value === "string" && /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,3})?Z$/.test(value) ? Date.parse(value) : NaN;
    if (!Number.isFinite(timestamp) || new Date(timestamp).toISOString().slice(0, 10) !== value.slice(0, 10)
      || timestamp < Date.now() - 7 * 86400000 || timestamp > Date.now() + 300000) {
      return "Invalid or expired usage_report occurred_at";
    }
    body.occurred_at = new Date(timestamp).toISOString();
  }
  if (!USAGE_REPORT_SOURCES.has(body.source)) {
    return "Invalid usage_report source";
  }
  body.provider = normalizeUsageLabel(body.provider);
  body.model = normalizeUsageLabel(body.model);
  if (!body.model) {
    return "Missing usage_report model";
  }
  // Resolution is response-observed metadata, not a historical alias rewrite.
  // Old clients retain their original model and unknown attribution (NULL).
  if (body.resolved_model != null) {
    body.requested_model ??= body.model;
    body.model = body.resolved_model;
  } else if (body.requested_model != null) {
    body.model = body.requested_model;
  }
  const suppliedTotal = body.total_tokens;
  for (const field of USAGE_TOKEN_FIELDS) {
    const value = body[field] ?? 0;
    if (!Number.isInteger(value) || value < 0 || value > MAX_USAGE_TOKENS_PER_REPORT) {
      return `Invalid usage_report ${field}`;
    }
    body[field] = value;
  }
  if (body.usage_contract_version === 2) {
    const total = body.input_tokens + body.output_tokens + body.cache_read_input_tokens + body.cache_creation_input_tokens;
    if (total > MAX_USAGE_TOKENS_PER_REPORT || (suppliedTotal != null && suppliedTotal !== total)) return "Invalid usage_report total_tokens";
    body.total_tokens = total;
  }
  const responses = body.responses ?? 1;
  if (!Number.isInteger(responses) || responses < 1 || responses > 10_000) {
    return "Invalid usage_report responses";
  }
  body.responses = responses;
  body.provider_end = body.provider;
  body.model_end = body.model;
  body.step = body.source;
  return null;
}

export async function recordDailyModelUsage(env, body) {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(JSON.stringify([body.id, body.event_id])));
  const receiptKey = digest;
  const usageDate = (body.occurred_at || new Date().toISOString()).slice(0, 10);
  await env.DB.prepare(`
    INSERT INTO usage_report_ledger (
      usage_date, source, provider, model, build_channel, is_ci, responses,
      input_tokens, output_tokens, cache_read_input_tokens,
      cache_creation_input_tokens, total_tokens, receipt_key, usage_contract_version,
      requested_model, resolved_model, telemetry_id
    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
    ON CONFLICT(receipt_key) DO NOTHING
  `).bind(
    usageDate,
    body.source,
    body.provider || "",
    body.model,
    body.build_channel || "",
    boolToInt(body.is_ci),
    body.responses,
    body.input_tokens,
    body.output_tokens,
    body.cache_read_input_tokens,
    body.cache_creation_input_tokens,
    body.total_tokens,
    receiptKey,
    body.usage_contract_version,
    body.requested_model ?? null,
    body.resolved_model ?? null,
    body.id || null,
  ).run();
}
