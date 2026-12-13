//! Build protocol-specific decision sources after the registry selects an adapter.

use super::{
    AnthropicDecisionSource, DecisionProtocol, GeminiDecisionSource, ModelProvider,
    OllamaDecisionSource, OpenAiCompatibleDecisionSource, ProviderDecisionSource,
    ProviderSourceConfig, ProviderSourceCredentials, ResponsesDecisionSource, ResponsesProvider,
};

pub(super) fn ollama_source_factory(
    config: ProviderSourceConfig,
) -> Result<Box<dyn ProviderDecisionSource>, &'static str> {
    let ProviderSourceConfig {
        provider,
        profile,
        model,
        action_budget,
        ollama_endpoint,
        credentials,
    } = config;
    if let Some(profile) = profile {
        if profile.protocol != DecisionProtocol::OllamaChat {
            return Err("Ollama adapter received a different profile protocol");
        }
        if !matches!(credentials, ProviderSourceCredentials::None) {
            return Err("Ollama profile does not accept hosted credentials");
        }
        return Ok(Box::new(OllamaDecisionSource::with_profile_endpoint(
            model,
            action_budget,
            profile.endpoint,
        )));
    }
    if provider != Some(ModelProvider::Ollama) {
        return Err("Ollama adapter requires the Ollama provider");
    }
    if !matches!(credentials, ProviderSourceCredentials::None) {
        return Err("Ollama adapter does not accept hosted credentials");
    }
    Ok(Box::new(
        OllamaDecisionSource::with_endpoint_and_extensions(
            model,
            action_budget,
            ollama_endpoint,
            &[],
        ),
    ))
}

pub(super) fn gemini_source_factory(
    config: ProviderSourceConfig,
) -> Result<Box<dyn ProviderDecisionSource>, &'static str> {
    let ProviderSourceConfig {
        provider,
        profile,
        model,
        action_budget,
        credentials,
        ..
    } = config;
    if let Some(profile) = profile {
        if profile.protocol != DecisionProtocol::GeminiGenerateContent {
            return Err("Gemini adapter received a different profile protocol");
        }
        let ProviderSourceCredentials::HostedApiKey(api_key) = credentials else {
            return Err("Gemini profile requires an API key");
        };
        return Ok(Box::new(GeminiDecisionSource::with_profile_endpoint(
            model,
            api_key,
            action_budget,
            profile.endpoint,
        )?));
    }
    if provider != Some(ModelProvider::Gemini) {
        return Err("Gemini adapter requires the Gemini provider");
    }
    let ProviderSourceCredentials::HostedApiKey(api_key) = credentials else {
        return Err("Gemini adapter requires hosted API key credentials");
    };
    Ok(Box::new(GeminiDecisionSource::new(
        model,
        api_key,
        action_budget,
    )?))
}

pub(super) fn responses_source_factory(
    config: ProviderSourceConfig,
) -> Result<Box<dyn ProviderDecisionSource>, &'static str> {
    let ProviderSourceConfig {
        provider,
        profile,
        model,
        action_budget,
        credentials,
        ..
    } = config;
    if let Some(profile) = profile {
        if profile.protocol != DecisionProtocol::Responses {
            return Err("Responses adapter received a different profile protocol");
        }
        let ProviderSourceCredentials::HostedApiKey(api_key) = credentials else {
            return Err("Responses profile requires an API key");
        };
        return Ok(Box::new(ResponsesDecisionSource::with_profile_endpoint(
            model,
            api_key,
            action_budget,
            profile.endpoint,
        )));
    }
    let responses_provider = match provider {
        Some(ModelProvider::OpenAi) => ResponsesProvider::OpenAi,
        Some(ModelProvider::Xai) => ResponsesProvider::Xai,
        _ => return Err("Responses adapter requires OpenAI or xAI"),
    };
    let ProviderSourceCredentials::HostedApiKey(api_key) = credentials else {
        return Err("Responses adapter requires hosted API key credentials");
    };
    Ok(Box::new(ResponsesDecisionSource::new(
        model,
        responses_provider,
        api_key,
        action_budget,
    )))
}

pub(super) fn anthropic_source_factory(
    config: ProviderSourceConfig,
) -> Result<Box<dyn ProviderDecisionSource>, &'static str> {
    let ProviderSourceConfig {
        provider,
        profile,
        model,
        action_budget,
        credentials,
        ..
    } = config;
    if let Some(profile) = profile {
        if profile.protocol != DecisionProtocol::AnthropicMessages {
            return Err("Anthropic adapter received a different profile protocol");
        }
        let ProviderSourceCredentials::HostedApiKey(api_key) = credentials else {
            return Err("Anthropic profile requires an API key");
        };
        return Ok(Box::new(AnthropicDecisionSource::with_profile_endpoint(
            model,
            api_key,
            action_budget,
            profile.endpoint,
        )));
    }
    if provider != Some(ModelProvider::Anthropic) {
        return Err("Anthropic adapter requires the Anthropic provider");
    }
    let ProviderSourceCredentials::HostedApiKey(api_key) = credentials else {
        return Err("Anthropic adapter requires hosted API key credentials");
    };
    Ok(Box::new(AnthropicDecisionSource::new(
        model,
        api_key,
        action_budget,
    )))
}

pub(super) fn compatible_source_factory(
    config: ProviderSourceConfig,
) -> Result<Box<dyn ProviderDecisionSource>, &'static str> {
    let ProviderSourceConfig {
        provider,
        profile,
        model,
        action_budget,
        credentials,
        ..
    } = config;
    if let Some(profile) = profile {
        if profile.protocol != DecisionProtocol::CompatibleChat {
            return Err("compatible chat adapter received a different profile protocol");
        }
        let ProviderSourceCredentials::HostedApiKey(api_key) = credentials else {
            return Err("compatible profile requires an API key");
        };
        return Ok(Box::new(
            OpenAiCompatibleDecisionSource::with_profile_endpoint(
                model,
                api_key,
                action_budget,
                profile.endpoint,
            ),
        ));
    }
    let Some(ModelProvider::OpenAiCompatible(selected_provider)) = provider else {
        return Err("compatible chat adapter requires an OpenAI-compatible provider");
    };
    let ProviderSourceCredentials::OpenAiCompatible(credentials) = credentials else {
        return Err("compatible chat adapter requires provider credentials");
    };
    if credentials.provider() != selected_provider {
        return Err("compatible provider credentials do not match the selected provider");
    }
    Ok(Box::new(OpenAiCompatibleDecisionSource::new(
        model,
        credentials,
        action_budget,
    )?))
}
