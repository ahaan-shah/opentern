//! The name tag on the agent's cursor and on its caret in the Editor: the
//! model at work by its plain name ("Opus", "Terra", "Qwen"), with no
//! version, size or date, in the agent's colours. The colours come from the
//! agent, never from the name.

use super::Agent;

/// Who's at work: the name to show, and the agent whose colours it has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tag {
    pub agent: Agent,
    pub name: String,
}

impl Tag {
    /// `agent` on a model known by its `label` and `id` (either may be
    /// empty). Its own name when neither says which model it is.
    pub fn new(agent: Agent, label: &str, id: &str) -> Tag {
        let name = short_name(label, id).unwrap_or_else(|| agent.name().to_string());
        Tag { agent, name }
    }
}

/// The longest a name gets (in characters).
const LONGEST: usize = 16;

/// Model families, written as their makers do. Whatever follows the family's
/// name (Coder, Flash, Pro, R1) is left off.
const FAMILIES: [(&str, &str); 48] = [
    ("aya", "Aya"),
    ("chatglm", "GLM"),
    ("codegemma", "CodeGemma"),
    ("codellama", "Llama"),
    ("codestral", "Codestral"),
    ("cogito", "Cogito"),
    ("deepseek", "DeepSeek"),
    ("devstral", "Devstral"),
    ("dolphin", "Dolphin"),
    ("doubao", "Doubao"),
    ("ernie", "ERNIE"),
    ("exaone", "EXAONE"),
    ("falcon", "Falcon"),
    ("gemini", "Gemini"),
    ("gemma", "Gemma"),
    ("glm", "GLM"),
    ("granite", "Granite"),
    ("grok", "Grok"),
    ("hermes", "Hermes"),
    ("hunyuan", "Hunyuan"),
    ("hy", "Hy"),
    ("internlm", "InternLM"),
    ("jamba", "Jamba"),
    ("kimi", "Kimi"),
    ("lfm", "LFM"),
    ("ling", "Ling"),
    ("llama", "Llama"),
    ("longcat", "LongCat"),
    ("magistral", "Magistral"),
    ("mercury", "Mercury"),
    ("mimo", "MiMo"),
    ("minimax", "MiniMax"),
    ("ministral", "Ministral"),
    ("mistral", "Mistral"),
    ("mixtral", "Mixtral"),
    ("muse", "Muse"),
    ("nemotron", "Nemotron"),
    ("nova", "Nova"),
    ("olmo", "OLMo"),
    ("phi", "Phi"),
    ("pixtral", "Pixtral"),
    ("qvq", "QVQ"),
    ("qwen", "Qwen"),
    ("qwq", "QwQ"),
    ("ring", "Ring"),
    ("smollm", "SmolLM"),
    ("sonar", "Sonar"),
    ("yi", "Yi"),
];

/// Claude's, as an alias has them alone ("opus").
const CLAUDES: [&str; 4] = ["fable", "haiku", "opus", "sonnet"];

/// Words that say what kind of model it is, how it's packed or who made it,
/// not its name.
const NOISE: [&str; 91] = [
    "abliterated",
    "adaptive",
    "ai",
    "anthropic",
    "apac",
    "api",
    "auto",
    "awq",
    "base",
    "beta",
    "bf",
    "chat",
    "classic",
    "cloud",
    "code",
    "coder",
    "contributor",
    "customtools",
    "default",
    "distill",
    "dwq",
    "eu",
    "exacto",
    "exp",
    "experimental",
    "extended",
    "fast",
    "flash",
    "flex",
    "fp",
    "free",
    "gguf",
    "global",
    "google",
    "gptq",
    "high",
    "hf",
    "image",
    "instant",
    "instruct",
    "int",
    "it",
    "large",
    "latest",
    "library",
    "lite",
    "local",
    "low",
    "max",
    "medium",
    "meta",
    "micro",
    "mini",
    "minimal",
    "mlx",
    "model",
    "models",
    "moe",
    "multimodal",
    "nano",
    "nitro",
    "none",
    "nvidia",
    "online",
    "openai",
    "original",
    "plus",
    "preview",
    "pro",
    "qat",
    "reasoning",
    "safeguard",
    "search",
    "small",
    "speed",
    "stable",
    "standard",
    "text",
    "thinking",
    "tools",
    "turbo",
    "uncensored",
    "ultra",
    "us",
    "variant",
    "vision",
    "vl",
    "xhigh",
    "xl",
    "xlarge",
    "xs",
];

/// A model's plain name from its `label` ("Opus 5.6") and `id`
/// (`claude-opus-5-6`); `None` when they don't say.
pub fn short_name(label: &str, id: &str) -> Option<String> {
    known(label)
        .or_else(|| known(id))
        .or_else(|| tidy(label))
        .or_else(|| tidy(id))
        .map(|n| cut(&n))
}

/// `s` without its provider and what's in brackets: `openrouter/qwen/qwen3`
/// → `qwen3`, "OpenAI: GPT-6 (Azure)" → "GPT-6".
fn own(s: &str) -> &str {
    let s = s.rsplit('/').find(|p| !p.trim().is_empty()).unwrap_or("");
    let s = s.split_once(": ").map_or(s, |(_, m)| m);
    s.split(['(', '[']).find(|p| !p.trim().is_empty()).unwrap_or("")
}

fn words(s: &str) -> Vec<&str> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect()
}

/// A word up to its first digit, in small letters: "Qwen3" → "qwen".
fn stem(w: &str) -> String {
    w.chars()
        .take_while(|c| c.is_alphabetic())
        .collect::<String>()
        .to_lowercase()
}

/// A word that names something: not a version, a size or a date (`5`,
/// `v4`, `70b`, `4o`, `q4`), nor one of `NOISE`.
fn names(w: &str) -> bool {
    let s = stem(w);
    let version = s.is_empty() || (s.chars().count() == 1 && s.len() < w.len());
    !version && !NOISE.contains(&s.as_str())
}

/// The first family or maker's line `s` speaks of.
fn known(s: &str) -> Option<String> {
    let w = words(own(s));
    for (k, word) in w.iter().enumerate() {
        let stem = stem(word);
        // The model's own name comes after its line's: Opus, Terra.
        let next = || w[k + 1..].iter().find(|x| names(x)).map(|x| titled(x));
        match stem.as_str() {
            "claude" => return Some(next().unwrap_or_else(|| "Claude".into())),
            "gpt" | "chatgpt" => {
                return Some(match next() {
                    Some(n) if n.eq_ignore_ascii_case("oss") => "GPT-OSS".into(),
                    Some(n) => n,
                    None => "GPT".into(),
                });
            }
            "codex" => return Some("Codex".into()),
            // OpenAI's o3 and o4 have no other name.
            "o" if word.len() == 2 && w[..k].iter().all(|x| !names(x)) => return Some(word.to_lowercase()),
            s if CLAUDES.contains(&s) => return Some(titled(word)),
            s => {
                if let Some((_, n)) = FAMILIES.iter().find(|(f, _)| *f == s) {
                    return Some(n.to_string());
                }
            }
        }
    }
    None
}

/// A name for a model nobody told us about: its first two words before any
/// version, size or date.
fn tidy(s: &str) -> Option<String> {
    let s = own(s);
    // An address, not a name.
    if s.starts_with("arn:") {
        return None;
    }
    // Ollama's tag: `mistral:7b-instruct`.
    let s = s.split([':', '@']).find(|p| !p.trim().is_empty())?;
    let mut got: Vec<String> = Vec::new();
    for w in words(s) {
        if names(w) {
            got.push(titled(w));
        }
        // What follows a version says more about it.
        if got.len() == 2 || (!got.is_empty() && w.contains(|c: char| c.is_ascii_digit())) {
            break;
        }
    }
    let both = got.join(" ");
    if both.chars().count() <= LONGEST {
        return (!both.is_empty()).then_some(both);
    }
    got.into_iter().next()
}

/// A word without its version, its first letter a capital; capitals it has
/// already are its own.
fn titled(w: &str) -> String {
    let w: String = w.chars().take_while(|c| c.is_alphabetic()).collect();
    let mut c = w.chars();
    match c.next() {
        Some(f) if !w.contains(char::is_uppercase) => f.to_uppercase().chain(c).collect(),
        _ => w,
    }
}

fn cut(n: &str) -> String {
    if n.chars().count() <= LONGEST {
        return n.to_string();
    }
    let short: String = n.chars().take(LONGEST - 1).collect();
    format!("{short}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_goes_by_its_plain_name() {
        for (label, id, want) in [
            // Claude Code.
            ("Opus 5.6", "claude-opus-5-6", "Opus"),
            ("", "claude-opus-5-6[1m]", "Opus"),
            ("", "claude-sonnet-4-5-20250929", "Sonnet"),
            ("", "claude-3-5-haiku-20241022", "Haiku"),
            ("Fable 5.2", "claude-fable-5-2", "Fable"),
            ("", "us.anthropic.claude-opus-5-6-v1:0", "Opus"),
            ("", "claude-sonnet-5@default", "Sonnet"),
            ("", "opus", "Opus"),
            ("", "claude-2.1", "Claude"),
            // One that isn't out yet.
            ("", "claude-ballad-6", "Ballad"),
            // Codex.
            ("GPT-6.1-Terra", "gpt-6.1-terra", "Terra"),
            ("GPT-6.1 Terra", "gpt-6.1-terra", "Terra"),
            ("", "gpt-6.3-astra", "Astra"),
            ("GPT-5.6-Sol", "gpt-5.6-sol", "Sol"),
            ("", "gpt-5.6-sol-pro", "Sol"),
            ("GPT-Reserve", "gpt-reserve", "Reserve"),
            ("GPT-6.1", "gpt-6.1", "GPT"),
            ("", "gpt-6-mini", "GPT"),
            ("", "gpt-4o", "GPT"),
            ("", "gpt-5-codex", "Codex"),
            ("", "gpt-5.1-codex-max", "Codex"),
            ("Codex Auto Review", "codex-auto-review", "Codex"),
            ("", "openai/gpt-oss-120b", "GPT-OSS"),
            ("", "openrouter/openai/o3-mini", "o3"),
            ("OpenAI o3", "x", "o3"),
            ("GPT-5 Nano (Azure)", "azure/gpt-5-nano", "GPT"),
            // Antigravity.
            ("Gemini 4 Hydrogen", "g4h", "Gemini"),
            ("Gemini 3 Pro (High)", "gemini-3-pro-high", "Gemini"),
            ("Claude Sonnet 5 (Thinking)", "x", "Sonnet"),
            // OpenCode.
            ("qwen3-coder:30b", "ollama/qwen3-coder:30b", "Qwen"),
            ("qwen3:4b", "ollama/qwen3:4b", "Qwen"),
            ("", "ollama/hf.co/bartowski/Qwen2.5-Coder-GGUF:Q4_K_M", "Qwen"),
            ("", "deepseek/deepseek-v4", "DeepSeek"),
            ("DeepSeek V4.1 Flash", "opencode/deepseek-v4.1-flash-free", "DeepSeek"),
            ("", "opencode/muse-ember-1.1-free", "Muse"),
            ("", "groq/meta-llama/Llama-3.2-90B-Vision-Instruct", "Llama"),
            ("", "moonshotai/kimi-k2-0905", "Kimi"),
            ("", "baseten/zai-org/GLM-5.1", "GLM"),
            ("", "mistral/mistral-large-latest", "Mistral"),
            ("", "xai/grok-code-fast-1", "Grok"),
            ("", "opencode/minimax-m2.7", "MiniMax"),
            ("", "opencode/mimo-v2.6-flash-free", "MiMo"),
            ("", "opencode/hy4-flash-free", "Hy"),
            ("", "opencode/nemotron-3.5-super-vl-free", "Nemotron"),
            ("", "anthropic/claude-opus-5-6", "Opus"),
            ("", "openai/gpt-6.1-astra", "Astra"),
            ("", "google/gemini-3.6-flash", "Gemini"),
            // Ones we don't know.
            ("Big Pickle", "opencode/big-pickle", "Big Pickle"),
            ("Thinking Machines: Inkling (free)", "inkling:free", "Inkling"),
            ("", "opencode/flint-v1.1-free", "Flint"),
            ("", "opencode/iceman-free", "Iceman"),
            ("", "mine/ORCA-13b-instruct-q4_K_M-20250101", "ORCA"),
            ("", "mine/my-own-model-7b", "My Own"),
            ("", "mine/preposterously-long-winded-3", "Preposterously"),
            ("", "mine/pneumonoultramicroscopic-3", "Pneumonoultrami…"),
        ] {
            assert_eq!(short_name(label, id).as_deref(), Some(want), "{label:?} {id:?}");
        }
    }

    #[test]
    fn an_unknown_model_leaves_the_agents_name() {
        for id in [
            "",
            "  ",
            "latest",
            "7b-instruct",
            "v2",
            "arn:aws:bedrock:us-east-1:1:x/",
            "arn:aws:x",
        ] {
            for a in Agent::ALL {
                assert_eq!(Tag::new(a, "", id).name, a.name(), "{id:?}");
            }
        }
        // An address that names its model does say.
        let arn = "arn:aws:bedrock:us-east-1:1:inference-profile/us.anthropic.claude-opus-5-6-v1:0";
        assert_eq!(Tag::new(Agent::Claude, "", arn).name, "Opus");
    }
}
