//! Trusted connection suggestions, separate from advisory model metadata.
//!
//! These are setup defaults, not capability or live-compatibility evidence.
//! Explicit endpoint confirmation and the existing profile validator are required.

/// OpenCode services are deliberately outside the native expansion scope.
pub fn excluded(id: &str) -> bool {
    matches!(id, "opencode" | "opencode-go" | "opencode-zen")
}

/// Exact catalog ID to reviewed Chat Completions endpoint. Never derive an
/// authenticated destination from downloaded model metadata.
pub fn catalog_endpoint(id: &str) -> Option<&'static str> {
    match id {
        "alibaba" => Some("https://dashscope-intl.aliyuncs.com/compatible-mode/v1/chat/completions"),
        "alibaba-cn" => Some("https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions"),
        "baseten" => Some("https://inference.baseten.co/v1/chat/completions"),
        "cerebras" => Some("https://api.cerebras.ai/v1/chat/completions"),
        "cohere" => Some("https://api.cohere.ai/compatibility/v1/chat/completions"),
        "deepinfra" => Some("https://api.deepinfra.com/v1/openai/chat/completions"),
        "digitalocean" => Some("https://inference.do-ai.run/v1/chat/completions"),
        "fireworks-ai" => Some("https://api.fireworks.ai/inference/v1/chat/completions"),
        "meta" => Some("https://api.meta.ai/v1/chat/completions"),
        "minimax" => Some("https://api.minimax.io/v1/chat/completions"),
        "moonshotai" => Some("https://api.moonshot.ai/v1/chat/completions"),
        "togetherai" => Some("https://api.together.ai/v1/chat/completions"),
        "venice" => Some("https://api.venice.ai/api/v1/chat/completions"),
        "vercel" | "vercel-ai-gateway" => Some("https://ai-gateway.vercel.sh/v1/chat/completions"),
        "zai-coding-plan" => Some("https://api.z.ai/api/coding/paas/v4/chat/completions"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_are_exact_and_never_include_opencode_services() {
        for id in [
            "alibaba",
            "alibaba-cn",
            "baseten",
            "cerebras",
            "cohere",
            "deepinfra",
            "digitalocean",
            "fireworks-ai",
            "meta",
            "minimax",
            "moonshotai",
            "togetherai",
            "venice",
            "vercel",
            "zai-coding-plan",
        ] {
            let endpoint = catalog_endpoint(id).unwrap();
            assert!(endpoint.starts_with("https://"));
            assert!(endpoint.ends_with("/chat/completions"));
            assert!(crate::brain::validate_profile_endpoint(endpoint, true).is_ok());
        }
        for id in ["opencode", "opencode-go", "opencode-zen"] {
            assert!(excluded(id));
            assert_eq!(catalog_endpoint(id), None);
        }
        assert_eq!(catalog_endpoint("Cerebras"), None);
        assert_eq!(catalog_endpoint("unreviewed"), None);
    }
}
