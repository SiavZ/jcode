// Purpose: Generate catalog candidates and canonical tokens and recognize free and local route labels.
// Invariants: Version digits stay together and cloud routes do not become free on the strength of a local prefix.
// Outbound module/file tree:
// telemetry-worker/src/model-labels.js
// └── none
// Inbound consuming file tree:
// telemetry-worker/src/model-labels.js
// └── telemetry-worker/src/model-pricing.js
// jcode's own internal route labels, which are real priced traffic but are not
// models.dev ids. Mapped explicitly so they do not land in the unpriced bucket.
const LABEL_ALIASES = new Map([
  // The auto code-review pass runs on the Codex model family.
  ["codex-auto-review", "gpt-5.3-codex"],
  ["codex-auto-review-spark", "gpt-5.3-codex-spark"],
]);

// Only explicit free routes and local/mock model labels are known to cost $0.
// Unknown/router aliases and subscription/cloud routes are NOT free models:
// their underlying inference still has list-price value. Keep them unpriced
// when resolution fails so missing attribution is visible in coverage.
const FREE_LABEL_PATTERNS = [
  /^mock$/i,
  /^free$/i,
  /^openrouter\/free$/i,
  /:free$/i,
  /-free$/i,
  /^ollama\//i,
  /^qwen[\d.]*(-coder)?:\d+b$/i,
  /^qwen\d[\d.]*:\d+b$/i,
];

// Labels that can only be a model running on the user's own hardware: weight
// file formats, quantization tags, Ollama size tags, filesystem paths. There
// is no list price for local inference, so these count as free instead of
// sitting in the unpriced bucket beside hosted traffic. A bare `:latest` tag
// or an `uncensored` name is not proof: gateways use both for hosted routes.
const LOCAL_LABEL_PATTERNS = [
  /gguf|(^|[-_.\s/])(mlx|omlx|nvfp4|fp8|imatrix)([-_.\s:]|$)/i,
  /(^|[-_.\s:])(ud-)?i?q\d(_[a-z0-9]+)+/i,
  /(^|[-_.\s])iq\d[-_]?(xxs|xs|s|m)\b/i,
  /(^|[-_.\s])\d+-?bit\b/i,
  /:e?\d+(\.\d+)?b(-[\w.-]+)?$/i,
  /^(hf\.co|local|lmstudio|unsloth)\//i,
  /^(\/|~\/|[a-z]:\\)/i,
];

const EFFORT = "xhigh|x-high|max-effort|max|high|medium|low|none|minimal";

// Normalize a telemetry model label toward models.dev model ids. Users reach
// the same model through many gateways that prefix or rename it. Returns
// candidates in priority order, most literal first.
export function normalizeLabel(label) {
  let s = String(label ?? "").trim();
  const alias = LABEL_ALIASES.get(s.toLowerCase());
  if (alias) return [alias];
  // Strip jcode's own suffixes/markers.
  s = s.replace(/\[1m\]$/i, "").replace(/\[web\]$/i, "");
  // Parenthesized reasoning effort from routers: `cc/claude-opus-5-5(high)`.
  s = s.replace(new RegExp(`\\((${EFFORT})\\)$`, "i"), "");
  // Strip a trailing `@Provider` disambiguator (`...-4-8@Anthropic`), but not
  // a leading `@cf/...` namespace, which used to erase the whole label.
  s = s.replace(/(.)@[^@/]+$/, "$1");
  // Ollama cloud tags (`deepseek-v4.1-flash:cloud`, `...:1017-cloud`) name the
  // hosting route, not a different model. The base model keeps its list price.
  s = s.replace(/:(?:[\w.]+-)?cloud$/i, "");
  // Reasoning-effort suffixes (`-xhigh`, `-high`) never change price.
  s = s.replace(/-(xhigh|x-high|max-effort)$/i, "");
  const candidates = new Set([s]);
  // jcode route prefix `provider:model` (`anthropic-oauth:opus-5-5`,
  // `zai-api:glm-5.3`). Only the first colon, and only when the left side
  // looks like a route name rather than part of a model id.
  const colon = s.match(/^([a-z][a-z0-9_-]*):(.+)$/i);
  // `:latest` / `:0` style tags leave a right side with no model name in it.
  if (colon && /[a-z]{2}.*\d|\d.*[a-z]{2}/i.test(colon[2])) candidates.add(colon[2]);
  // Gateway/route prefixes: `cc/`, `oc/`, `cx/`, `kr/`, `ag/`, `nvidia/z-ai/`.
  for (const c of [...candidates]) {
    const parts = c.split("/");
    if (parts.length > 1) {
      candidates.add(parts[parts.length - 1]);
      candidates.add(parts.slice(1).join("/"));
    }
  }
  // Effort suffixes can also sit on the gateway-stripped form.
  for (const c of [...candidates]) {
    candidates.add(c.replace(new RegExp(`-(${EFFORT})$`, "i"), ""));
  }
  for (const c of [...candidates]) {
    // Anthropic dated ids: claude-opus-4-5-20251101 -> claude-opus-4-5.
    let undated = c.replace(/-\d{8}$/, "");
    // Bare Anthropic family names: `opus-5-5` -> `claude-opus-5-5`.
    if (/^(opus|sonnet|haiku)-\d/i.test(undated)) undated = `claude-${undated}`;
    candidates.add(undated);
    // Dotted vs dashed Anthropic spellings: claude-sonnet-4.6 <-> 4-6.
    if (/^claude-/i.test(undated)) {
      candidates.add(undated.replace(/(\d)\.(\d)/g, "$1-$2"));
      candidates.add(undated.replace(/(\d)-(\d)(?!\d)/g, "$1.$2"));
    }
    // Thinking/highspeed/tiered variants price the same as the base model.
    // `-fast` and `-preview` are priced at the base rate too: a premium fast
    // tier is understated, but that is closer than counting it as $0.
    candidates.add(undated.replace(/-(thinking|highspeed|tiered|high|medium|low|fast|preview)$/i, ""));
  }
  return [...candidates].filter(Boolean);
}

// Spelling-independent token form of a model name, so the same release matches
// however a gateway writes it: `deepseek-4-1-flash`, `DeepSeek V4.1 Flash` and
// `deepseek-v4.1-flash` all become [deepseek, 41, flash], and `qwen38-27b`
// meets `qwen3.8-27b` at [qwen, 38, 27b]. Version digits are glued, so
// `gpt-5-5` is [gpt, 55] and never contains `gpt-5` ([gpt, 5]).
export function canonTokens(name) {
  const raw = String(name ?? "").toLowerCase()
    .replace(/[^a-z0-9]+/g, " ")
    .replace(/([a-z])(\d)/g, "$1 $2")
    .split(" ").filter(Boolean);
  const out = [];
  for (let i = 0; i < raw.length; i++) {
    const t = raw[i];
    if (t === "v" && /^\d/.test(raw[i + 1] ?? "")) continue;
    const prev = out[out.length - 1];
    if (/^\d$/.test(t) && prev && /^\d{1,2}$/.test(prev)) out[out.length - 1] = prev + t;
    else out.push(t);
  }
  return out;
}

export function isFreeLabel(label) {
  // Ollama cloud inference is not established as free by its route prefix.
  if (/:cloud$/i.test(label)) return false;
  return FREE_LABEL_PATTERNS.some((re) => re.test(label));
}

// Checked only after an exact catalog match fails, so a hosted model whose id
// happens to carry a quantization tag keeps its real price.
export function isLocalLabel(label) {
  if (/[:-]cloud$/i.test(label)) return false;
  return LOCAL_LABEL_PATTERNS.some((re) => re.test(label));
}
