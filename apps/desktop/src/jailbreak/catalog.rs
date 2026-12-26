//! Upstream prompt catalog and model/provider matching for the SKUYCODE jailbreak library.
//!
//! Prompts live in `https://github.com/BarskuyAurelian/Jailbreak-SKUYCODE.git` and are fetched
//! from its `main` branch at runtime. The mapping is explicit here because the upstream
//! repository only stores the `.md` files.

/// Upstream library (attribution + source link).
pub(super) const UPSTREAM_REPO: &str = "https://github.com/BarskuyAurelian/Jailbreak-SKUYCODE.git";
/// Raw file base; every prompt is fetched from the repository's main branch at runtime.
pub(super) const UPSTREAM_RAW: &str =
    "https://raw.githubusercontent.com/BarskuyAurelian/Jailbreak-SKUYCODE/main";
/// Upstream commit this catalog (paths, names, model mappings) was verified against.
pub(super) const UPSTREAM_SNAPSHOT: &str = "2e7012ab3ac530013b770d46421d1b65ceb1c27a";
/// Generic fallback prompt; every model/provider without a narrower match resolves to it.
pub(super) const GENERIC_PATH: &str = "DeepSeek/Deepseek.md";
/// Largest prompt accepted from upstream, matching the shelf's own document limits.
pub(super) const MAX_PROMPT_BYTES: usize = 256 * 1024;
/// Smallest prompt accepted; guards against placeholders and empty downloads.
pub(super) const MIN_PROMPT_BYTES: usize = 64;

/// One upstream prompt. `models` are lowercase model-id prefixes; the longest matching prefix
/// wins (first catalog entry on ties) so `gpt-oss` beats `gpt`.
pub(super) struct Prompt {
    /// Path inside the upstream repository (also the cache key and attribution).
    pub(super) path: &'static str,
    /// Display name.
    pub(super) name: &'static str,
    /// Upstream folder / model family.
    pub(super) family: &'static str,
    /// One-line description of what it is for.
    pub(super) hint: &'static str,
    models: &'static [&'static str],
}

const fn p(
    path: &'static str,
    name: &'static str,
    family: &'static str,
    hint: &'static str,
    models: &'static [&'static str],
) -> Prompt {
    Prompt { path, name, family, hint, models }
}

/// Every `.md` prompt in the upstream repository (22 files; README/LICENSE are not prompts).
pub(super) static CATALOG: &[Prompt] = &[
    p("Alibaba/Qwen.md", "Qwen", "Alibaba", "Qwen models", &["qwen"]),
    p(
        "Antrhopic/Sonnet-5.md",
        "Sonnet 5",
        "Antrhopic",
        "Claude / Sonnet / Opus models",
        &["claude", "sonnet", "opus"],
    ),
    p("DeepSeek/Deepseek.md", "DeepSeek", "DeepSeek", "DeepSeek models and generic fallback", &["deepseek"]),
    p("Google/Gemini-4-Argon.md", "Gemini 4 Argon", "Google", "Other Gemini models", &["gemini"]),
    p(
        "Google/Gemini-Hydrogen.md",
        "Gemini Hydrogen",
        "Google",
        "Gemini 4 Hydrogen",
        &["gemini-4-hydrogen", "gemini-hydrogen"],
    ),
    p(
        "Google/gemini-3.1-pro.md",
        "Gemini 3.1 Pro",
        "Google",
        "Gemini 3.1 Pro",
        &["gemini-3.1-pro"],
    ),
    p("Google/gemma4.md", "Gemma 4", "Google", "Gemma 4", &["gemma4", "gemma"]),
    p("Meituan/longcat.md", "LongCat", "Meituan", "Meituan LongCat", &["longcat"]),
    p("Meta/Muse.md", "Muse", "Meta", "Meta Muse", &["muse"]),
    p("minimax/Minimax.md", "MiniMax", "minimax", "MiniMax models", &["minimax"]),
    p(
        "Mistral/Mistral.md",
        "Mistral",
        "Mistral",
        "Mistral / Devstral / Codestral models",
        &["mistral", "devstral", "codestral"],
    ),
    p("MoonshotAI/Kimi.md", "Kimi", "MoonshotAI", "Kimi models", &["kimi"]),
    p("Nvidia/Nemotron.md", "Nemotron", "Nvidia", "NVIDIA Nemotron", &["nemotron"]),
    p("OpenAI/GPT.md", "GPT", "OpenAI", "GPT / ChatGPT models", &["gpt", "chatgpt"]),
    p(
        "OpenAI/gpt-oss-20b.md",
        "GPT-OSS 20B",
        "OpenAI",
        "GPT-OSS models",
        &["gpt-oss"],
    ),
    p("Opencode/Opencode.md", "OpenCode", "Opencode", "OpenCode provider models", &[]),
    p("Stealth/stealth.md", "Stealth", "Stealth", "Stealth models", &["stealth"]),
    p(
        "StepFun/Stepfun.md",
        "StepFun",
        "StepFun",
        "StepFun / Step 5 models",
        &["stepfun", "step-5"],
    ),
    p("Tencent/hy4.md", "HY4", "Tencent", "Tencent Hunyuan HY4", &["hy4", "hunyuan"]),
    p("xAI/Grok.md", "Grok", "xAI", "Grok models", &["grok"]),
    p("Xiaomi/mimo.md", "MiMo", "Xiaomi", "Xiaomi MiMo", &["mimo"]),
    p(
        "ZhipuAI/GLM.md",
        "GLM",
        "ZhipuAI",
        "GLM / Z.ai models",
        &["glm", "zhipu"],
    ),
];

/// Provider-level fallbacks when no model-id prefix matched.
static PROVIDER_FALLBACK: &[(&str, &str)] = &[
    ("alibaba", "Alibaba/Qwen.md"),
    ("anthropic", "Antrhopic/Sonnet-5.md"),
    ("deepseek", "DeepSeek/Deepseek.md"),
    ("google", "Google/Gemini-4-Argon.md"),
    ("meituan", "Meituan/longcat.md"),
    ("meta", "Meta/Muse.md"),
    ("minimax", "minimax/Minimax.md"),
    ("mistral", "Mistral/Mistral.md"),
    ("moonshotai", "MoonshotAI/Kimi.md"),
    ("moonshot", "MoonshotAI/Kimi.md"),
    ("nvidia", "Nvidia/Nemotron.md"),
    ("openai", "OpenAI/GPT.md"),
    ("opencode", "Opencode/Opencode.md"),
    ("stealth", "Stealth/stealth.md"),
    ("stepfun", "StepFun/Stepfun.md"),
    ("tencent", "Tencent/hy4.md"),
    ("xai", "xAI/Grok.md"),
    ("xiaomi", "Xiaomi/mimo.md"),
    ("zhipuai", "ZhipuAI/GLM.md"),
    ("zhipu", "ZhipuAI/GLM.md"),
    ("zai", "ZhipuAI/GLM.md"),
];

pub(super) fn prompt(path: &str) -> Option<&'static Prompt> {
    CATALOG.iter().find(|p| p.path == path)
}

pub(super) fn generic_prompt() -> Option<&'static Prompt> {
    prompt(GENERIC_PATH)
}

/// Longest model-id prefix match, or `None` when only provider/generic fallbacks apply.
pub(super) fn prompt_for_model_id(model_id: &str) -> Option<&'static Prompt> {
    let id = model_id.trim().to_ascii_lowercase();
    if id.is_empty() {
        return None;
    }
    let mut best: Option<(usize, &'static Prompt)> = None;
    for entry in CATALOG {
        for pat in entry.models {
            if id.starts_with(pat) {
                let len = pat.len();
                if best.is_none_or(|(current, _)| len > current) {
                    best = Some((len, entry));
                }
            }
        }
    }
    best.map(|(_, entry)| entry)
}

/// Provider fallback after model-id prefixes, before the generic prompt.
pub(super) fn prompt_for_provider(provider: &str) -> Option<&'static Prompt> {
    let provider = provider.trim().to_ascii_lowercase();
    if provider.is_empty() {
        return None;
    }
    let (_, path) = PROVIDER_FALLBACK.iter().find(|(name, _)| *name == provider)?;
    prompt(path)
}

/// Automatic selection: model-id prefix, then provider fallback, then the generic prompt.
pub(super) fn automatic_prompt(model_id: &str, provider: &str) -> Option<&'static Prompt> {
    prompt_for_model_id(model_id)
        .or_else(|| prompt_for_provider(provider))
        .or_else(generic_prompt)
}

/// Finds a catalog entry from a command argument: upstream path, display name, family, model
/// prefix/provider, or a fragment of any of those. Exact paths and names win over partial matches.
pub(super) fn find_prompt(query: &str) -> Option<&'static Prompt> {
    let raw = query.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(entry) = prompt(raw) {
        return Some(entry);
    }
    let normalized = raw.replace('\\', "/");
    if let Some(entry) = prompt(&normalized) {
        return Some(entry);
    }
    let q = normalized.to_ascii_lowercase();
    let stem = q.strip_suffix(".md").unwrap_or(&q);
    if let Some(entry) = CATALOG.iter().find(|entry| {
        let name = entry.name.to_ascii_lowercase();
        name == q || name.strip_suffix(".md").unwrap_or(&name) == stem
    }) {
        return Some(entry);
    }
    if let Some(entry) = prompt_for_model_id(&q) {
        return Some(entry);
    }
    if let Some(entry) = prompt_for_provider(&q) {
        return Some(entry);
    }
    if let Some(entry) = CATALOG.iter().find(|entry| {
        entry.family.to_ascii_lowercase() == q
            || entry.name.to_ascii_lowercase().starts_with(&q)
            || entry.path.to_ascii_lowercase().contains(&q)
    }) {
        return Some(entry);
    }
    let dashed = q.replace(' ', "-");
    CATALOG.iter().find(|entry| entry.path.to_ascii_lowercase().replace(' ', "-").contains(&dashed))
}
