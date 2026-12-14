//! Change one named profile's availability, not its keys or model defaults.
use super::{
    input::prompt_required_line, lock_provider_settings, prompt_yes_no, usage_error,
    UserSettingsPaths,
};
use crate::cli::provider_profiles::{
    load_provider_profiles, save_provider_profiles, ProviderProfile,
};
use std::io::{self, Read, Write};

fn commit(
    paths: &UserSettingsPaths,
    expected: &ProviderProfile,
    enabled: bool,
) -> Result<(), String> {
    let _lock = lock_provider_settings(paths).map_err(|e| e.to_string())?;
    let mut profiles =
        load_provider_profiles(&paths.provider_profiles).map_err(|e| e.to_string())?;
    let profile = profiles
        .iter_mut()
        .find(|p| **p == *expected)
        .ok_or_else(|| "profile changed during confirmation; retry setup".to_owned())?;
    profile.enabled = enabled;
    save_provider_profiles(&paths.provider_profiles, &profiles)
}

pub(super) fn run(
    paths: &UserSettingsPaths,
    id: &std::ffi::OsStr,
    enabled: bool,
    input: &mut dyn Read,
    output: &mut dyn Write,
    error: &mut dyn Write,
) -> io::Result<i32> {
    let profiles = match load_provider_profiles(&paths.provider_profiles) {
        Ok(profiles) => profiles,
        Err(e) => return usage_error(error, Some("setup"), &e.to_string()),
    };
    let Some(profile) = profiles.iter().find(|p| Some(p.id.as_str()) == id.to_str()) else {
        return usage_error(
            error,
            Some("setup"),
            "unknown provider profile; inspect setup --status",
        );
    };
    if profile.enabled == enabled {
        writeln!(
            output,
            "Profile {} already {}.",
            profile.id,
            if enabled { "enabled" } else { "disabled" }
        )?;
        return Ok(0);
    }
    let action = if enabled { "Enable" } else { "Disable" };
    writeln!(output,"{action} {} ({:?}) for future selections. Defaults, keys and running tasks stay unchanged.",profile.id,profile.protocol)?;
    if enabled {
        let mut reader = input.take(4096);
        let endpoint = prompt_required_line(
            &mut reader,
            output,
            "Re-enter the exact trusted endpoint (no secrets): ",
        );
        if reader.limit() == 0 || endpoint.as_deref().ok() != Some(profile.endpoint.as_str()) {
            return usage_error(
                error,
                Some("setup"),
                "endpoint not confirmed; profile remains disabled",
            );
        }
    }
    if !prompt_yes_no(input, output, "Apply this change? [y/N] ", false)? {
        writeln!(output, "Profile unchanged.")?;
        return Ok(0);
    }
    match commit(paths, profile, enabled) {
        Ok(()) => {
            writeln!(
                output,
                "Profile {} {}.",
                profile.id,
                if enabled { "enabled" } else { "disabled" }
            )?;
            Ok(0)
        }
        Err(e) => usage_error(error, Some("setup"), &e),
    }
}
