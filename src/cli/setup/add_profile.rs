//! Add a user-approved endpoint; do not migrate defaults or bind existing keys.
use super::{
    input::prompt_required_line, load_model_defaults, lock_provider_settings, prompt_yes_no,
    usage_error, UserSettingsPaths,
};
use crate::cli::provider_profiles::{
    add_profile, credential_name, is_profile_id_candidate, validate_profile, ProfileProtocol,
    ProviderProfile,
};
use crate::cli::settings::{
    advance_provider_profile_epoch, load_credentials_for_browse, provider_profile_epoch,
    sync_provider_settings_entry,
};
use std::io::{self, Read, Write};

fn prepare(input: &mut dyn Read, output: &mut dyn Write) -> Result<ProviderProfile, &'static str> {
    let mut lines = input.take(4096);
    let mut ask = |prompt| {
        prompt_required_line(&mut lines, output, prompt)
            .map_err(|_| "profile setup cancelled or invalid input")
    };
    let id = ask("New profile ID: ")?;
    if !is_profile_id_candidate(&id) {
        return Err("invalid or reserved profile ID");
    }
    let choice = ask("Protocol (openai-compatible-chat, openai-responses, anthropic-messages, gemini-generate-content or ollama-chat): ")?;
    let protocol = match choice.as_str() {
        "openai-compatible-chat" => ProfileProtocol::OpenAiCompatibleChat,
        "openai-responses" => ProfileProtocol::OpenAiResponses,
        "anthropic-messages" => ProfileProtocol::AnthropicMessages,
        "gemini-generate-content" => ProfileProtocol::GeminiGenerateContent,
        "ollama-chat" => ProfileProtocol::OllamaChat,
        _ => return Err("unsupported profile protocol"),
    };
    let endpoint = ask(match protocol {
        ProfileProtocol::OllamaChat | ProfileProtocol::GeminiGenerateContent => {
            "Trusted base URL (no secrets): "
        }
        _ => "Trusted full request URL (no secrets): ",
    })?;
    let uri = endpoint
        .parse::<ureq::http::Uri>()
        .map_err(|_| "invalid endpoint")?;
    if lines.limit() == 0
        || !endpoint.is_ascii()
        || endpoint.contains('\\')
        || uri.port_u16() == Some(0)
        || uri.host().is_none()
    {
        return Err("invalid endpoint");
    }
    let profile = ProviderProfile {
        credential_ref: protocol
            .has_api_key()
            .then(|| format!("profile:{id}:api-key")),
        label: id.clone(),
        id,
        enabled: true,
        protocol,
        endpoint,
    };
    validate_profile(&profile)?;
    writeln!(
        output,
        "Profile {} ({choice}) will send task data to {} when selected.",
        profile.id, profile.endpoint
    )
    .map_err(|_| "cannot display endpoint")?;
    if protocol.has_api_key() {
        writeln!(
            output,
            "Use a fresh ID across all environments that will use this profile. Setup checks only this process and the shared store. Set {} only after saving, with a key for this endpoint. Do not paste a key here.",
            credential_name(&profile.id)
        )
        .map_err(|_| "cannot display key reference")?;
    }
    Ok(profile)
}

fn profiles_present(paths: &UserSettingsPaths) -> io::Result<bool> {
    match std::fs::symlink_metadata(&paths.provider_profiles) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn save(
    paths: &UserSettingsPaths,
    profile: ProviderProfile,
    epoch: Option<uuid::Uuid>,
    had_profiles: bool,
) -> Result<(), String> {
    let _lock = lock_provider_settings(paths).map_err(|e| e.to_string())?;
    let has_profiles = profiles_present(paths).map_err(|e| e.to_string())?;
    if provider_profile_epoch(paths).map_err(|e| e.to_string())? != epoch
        || has_profiles != had_profiles
    {
        return Err("profile settings changed during confirmation; retry setup".into());
    }
    if load_model_defaults(&paths.model)
        .map_err(|e| e.to_string())?
        .and_then(|d| d.provider)
        .as_ref()
        == Some(&profile.id)
    {
        return Err("choose a new ID not referenced by existing defaults".into());
    }
    if profile.protocol.has_api_key() {
        let name = credential_name(&profile.id);
        if std::env::var_os(&name).is_some()
            || load_credentials_for_browse(&paths.credentials)
                .map_err(|e| e.to_string())?
                .is_some_and(|store| store.get(&name).is_some())
        {
            return Err("choose a new ID without a pre-existing credential".into());
        }
    }
    sync_provider_settings_entry(paths).map_err(|e| {
        format!(
            "could not synchronize the settings directory entry: {}",
            e.kind()
        )
    })?;
    // The first profile after an absent document starts a new generation,
    // including after an incomplete reset that could not replace its marker.
    if !has_profiles {
        advance_provider_profile_epoch(paths).map_err(|e| e.to_string())?;
    }
    add_profile(&paths.provider_profiles, profile)
}

pub(super) fn run(
    paths: &UserSettingsPaths,
    input: &mut dyn Read,
    output: &mut dyn Write,
    error: &mut dyn Write,
) -> io::Result<i32> {
    let epoch = match provider_profile_epoch(paths) {
        Ok(epoch) => epoch,
        Err(e) => return usage_error(error, Some("setup"), &e.to_string()),
    };
    let had_profiles = match profiles_present(paths) {
        Ok(present) => present,
        Err(e) => return usage_error(error, Some("setup"), &e.to_string()),
    };
    let profile = match prepare(input, output) {
        Ok(p) => p,
        Err(e) => return usage_error(error, Some("setup"), e),
    };
    if !prompt_yes_no(
        input,
        output,
        "Trust this endpoint and add the profile without testing? [y/N] ",
        false,
    )? {
        writeln!(output, "Profile not added.")?;
        return Ok(0);
    }
    match save(paths, profile, epoch, had_profiles) {
        Ok(()) => {
            writeln!(output, "Profile added. Model defaults are unchanged.")?;
            Ok(0)
        }
        Err(e) => usage_error(error, Some("setup"), &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pending_add_requires_confirmation_after_reset() {
        let directory = crate::test_support::TempDir::new();
        let paths = crate::cli::setup::tests::settings_paths(&directory);
        let epoch = provider_profile_epoch(&paths).unwrap();
        let had_profiles = profiles_present(&paths).unwrap();
        let form = b"fresh-local\nollama-chat\nhttp://127.0.0.1:11434\n";
        let profile = prepare(&mut &form[..], &mut Vec::new()).unwrap();

        crate::cli::settings::remove_settings(&paths).unwrap();
        assert!(save(&paths, profile, epoch, had_profiles).is_err());
        assert!(!paths.provider_profiles.exists());
    }
}
