//! Trusted connection suggestions, separate from advisory model metadata.
//!
//! These are setup defaults, not capability or live-compatibility evidence.
//! Explicit endpoint confirmation and the existing profile validator are required.

/// Provider services deliberately excluded from the product's connection list.
pub fn excluded_provider(id: &str) -> bool {
    matches!(id, "opencode" | "opencode-zen" | "opencode-go")
}

/// These routes require contracts the bounded chat runtime does not implement.
/// A catalog listing must never silently select an incompatible chat adapter.
pub fn unavailable_reason(id: &str) -> Option<&'static str> {
    match id {
        "opencode" | "opencode-zen" | "opencode-go" => {
            Some("OpenCode services are not offered by Rejentt")
        }
        "byteplus" | "volcengine" => Some("video generation adapter not implemented"),
        "deepgram" => Some("audio transcription adapter not implemented"),
        "typesafe-ai" => Some("System One decision adapter not implemented"),
        _ => None,
    }
}

/// User-specific cloud destinations cannot be derived from advisory metadata.
/// These hints cover explicit Bearer-authenticated Chat Completions routes only.
pub fn cloud_endpoint_hint(id: &str) -> Option<&'static str> {
    match id {
        "azure" => Some(
            "Azure resource Chat Completions URL (https://RESOURCE.openai.azure.com/openai/v1/chat/completions); use a deployment ID and API key",
        ),
        "amazon-bedrock" => Some(
            "Bedrock regional Chat Completions URL (https://bedrock-runtime.REGION.amazonaws.com/openai/v1/chat/completions); use a Bedrock API key",
        ),
        "google-vertex" => Some(
            "Vertex project Chat Completions URL (https://aiplatform.googleapis.com/v1/projects/PROJECT/locations/LOCATION/endpoints/openapi/chat/completions); use a current OAuth access token, not a Gemini API key",
        ),
        _ => None,
    }
}

/// Exact catalog ID to reviewed Chat Completions endpoint. Never derive an
/// authenticated destination from downloaded model metadata.
pub fn catalog_endpoint(id: &str) -> Option<&'static str> {
    match id {
        "alibaba" => {
            Some("https://dashscope-intl.aliyuncs.com/compatible-mode/v1/chat/completions")
        }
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
    fn suggestions_are_exact_and_exclude_unimplemented_routes() {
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
        for id in [
            "opencode",
            "opencode-zen",
            "opencode-go",
            "byteplus",
            "volcengine",
            "deepgram",
            "typesafe-ai",
        ] {
            assert!(unavailable_reason(id).is_some());
            assert_eq!(catalog_endpoint(id), None);
        }
        for id in ["azure", "amazon-bedrock", "google-vertex"] {
            assert!(cloud_endpoint_hint(id).is_some());
            assert_eq!(catalog_endpoint(id), None);
            assert_eq!(unavailable_reason(id), None);
        }
        assert_eq!(catalog_endpoint("Cerebras"), None);
        assert_eq!(catalog_endpoint("unreviewed"), None);
    }
}
