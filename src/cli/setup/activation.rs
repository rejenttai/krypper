//! Change one named profile's availability, not its keys or model defaults.
use super::{
    input::prompt_required_line, lock_provider_settings, prompt_yes_no, usage_error,
    UserSettingsPaths,
};
use crate::cli::provider_profiles::{
    load_provider_profiles, save_enabled_profile, save_revoked_profiles, validate_profile,
    ProviderProfile,
};
use crate::cli::settings::{provider_profile_epoch, sync_provider_profile_directory};
use std::io::{self, Read, Write};
use std::path::Path;

fn commit(
    paths: &UserSettingsPaths,
    expected: &ProviderProfile,
    expected_epoch: Option<uuid::Uuid>,
    enabled: bool,
    sync: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), String> {
    let _lock = lock_provider_settings(paths).map_err(|e| e.to_string())?;
    if provider_profile_epoch(paths).map_err(|e| e.to_string())? != expected_epoch {
        return Err("profile settings were reset during confirmation; retry setup".into());
    }
    let mut profiles =
        load_provider_profiles(&paths.provider_profiles).map_err(|e| e.to_string())?;
    let profile = profiles
        .iter_mut()
        .find(|p| **p == *expected)
        .ok_or_else(|| "profile changed during confirmation; retry setup".to_owned())?;
    if enabled {
        validate_profile(profile).map_err(str::to_owned)?;
    }
    if profile.enabled == enabled {
        return sync(&paths.provider_profiles).map_err(|e| {
            format!("profile setting is visible, but could not sync its parent directory: {e}")
        });
    }
    profile.enabled = enabled;
    if enabled {
        save_enabled_profile(&paths.provider_profiles, &profiles, expected)
    } else {
        save_revoked_profiles(&paths.provider_profiles, &profiles)
    }
}

pub(super) fn run(
    paths: &UserSettingsPaths,
    id: &std::ffi::OsStr,
    enabled: bool,
    input: &mut dyn Read,
    output: &mut dyn Write,
    error: &mut dyn Write,
) -> io::Result<i32> {
    let (profiles, epoch) = {
        let _lock = match lock_provider_settings(paths) {
            Ok(lock) => lock,
            Err(e) => return usage_error(error, Some("setup"), &e.to_string()),
        };
        let profiles = match load_provider_profiles(&paths.provider_profiles) {
            Ok(profiles) => profiles,
            Err(e) => return usage_error(error, Some("setup"), &e.to_string()),
        };
        let epoch = match provider_profile_epoch(paths) {
            Ok(epoch) => epoch,
            Err(e) => return usage_error(error, Some("setup"), &e.to_string()),
        };
        (profiles, epoch)
    };
    let Some(profile) = profiles.iter().find(|p| Some(p.id.as_str()) == id.to_str()) else {
        return usage_error(
            error,
            Some("setup"),
            "unknown provider profile; inspect setup --status",
        );
    };
    if enabled {
        if let Err(cause) = validate_profile(profile) {
            return usage_error(error, Some("setup"), cause);
        }
    }
    if profile.enabled == enabled {
        if let Err(e) = commit(
            paths,
            profile,
            epoch,
            enabled,
            sync_provider_profile_directory,
        ) {
            return usage_error(error, Some("setup"), &e);
        }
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
    match commit(
        paths,
        profile,
        epoch,
        enabled,
        sync_provider_profile_directory,
    ) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::settings::advance_provider_profile_epoch;

    fn add_fixture(paths: &UserSettingsPaths) -> ProviderProfile {
        let form = b"fixture-epoch\nopenai-responses\nhttps://fixture-epoch.invalid/responses\ny\n";
        assert_eq!(
            crate::cli::setup::add_profile::run(
                paths,
                &mut &form[..],
                &mut Vec::new(),
                &mut Vec::new(),
            )
            .unwrap(),
            0
        );
        load_provider_profiles(&paths.provider_profiles)
            .unwrap()
            .remove(0)
    }

    #[test]
    fn stale_confirmation_is_rejected_when_the_reset_epoch_changes() {
        let directory = crate::test_support::TempDir::new();
        let paths = crate::cli::setup::tests::settings_paths(&directory);
        let expected = add_fixture(&paths);
        let before = std::fs::read(&paths.provider_profiles).unwrap();
        let epoch = provider_profile_epoch(&paths).unwrap();
        assert!(epoch.is_some());
        {
            let _lock = lock_provider_settings(&paths).unwrap();
            advance_provider_profile_epoch(&paths).unwrap();
        }
        assert!(commit(&paths, &expected, epoch, false, |_| Ok(())).is_err());
        assert_eq!(std::fs::read(&paths.provider_profiles).unwrap(), before);
        assert!(provider_profile_epoch(&paths).unwrap().is_some());
    }

    #[test]
    fn reset_keeps_a_fresh_marker_for_future_confirmations() {
        let directory = crate::test_support::TempDir::new();
        let paths = crate::cli::setup::tests::settings_paths(&directory);
        add_fixture(&paths);
        let before = provider_profile_epoch(&paths).unwrap();
        assert!(before.is_some());

        crate::cli::settings::remove_settings(&paths).unwrap();
        assert!(!paths.provider_profiles.exists());
        let first = provider_profile_epoch(&paths).unwrap().unwrap();

        crate::cli::settings::remove_settings(&paths).unwrap();
        assert!(!paths.provider_profiles.exists());
        let second = provider_profile_epoch(&paths).unwrap().unwrap();
        assert_ne!(first, second);
    }

    #[test]
    fn blocked_profile_reset_still_clears_saved_credentials() {
        let directory = crate::test_support::TempDir::new();
        let paths = crate::cli::setup::tests::settings_paths(&directory);
        add_fixture(&paths);
        let prior = provider_profile_epoch(&paths).unwrap();
        assert!(prior.is_some());
        std::fs::write(&paths.model, b"synthetic-fixture").unwrap();
        let marker = paths
            .provider_profiles
            .with_file_name("provider-profiles.epoch");
        std::fs::remove_file(&marker).unwrap();
        std::fs::create_dir(&marker).unwrap();
        for path in [&paths.credentials, &paths.nvidia_nim_credentials()] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            options.open(path).unwrap().write_all(b"{}").unwrap();
        }
        crate::cli::settings::remove_settings(&paths).unwrap();
        assert!(!paths.credentials.exists());
        assert!(!paths.nvidia_nim_credentials().exists());
        assert!(!paths.provider_profiles.exists());
        assert!(!paths.model.exists());
        assert!(marker.is_dir());
        let recovered = provider_profile_epoch(&paths).unwrap();
        assert!(recovered.is_some());
        assert_ne!(recovered, prior);
        {
            let _lock = lock_provider_settings(&paths).unwrap();
            advance_provider_profile_epoch(&paths).unwrap();
        }
        assert_ne!(provider_profile_epoch(&paths).unwrap(), recovered);
    }

    #[test]
    fn unchanged_activation_requires_a_successful_directory_sync() {
        let directory = crate::test_support::TempDir::new();
        let paths = crate::cli::setup::tests::settings_paths(&directory);
        let expected = add_fixture(&paths);
        let epoch = provider_profile_epoch(&paths).unwrap();
        let before = std::fs::read(&paths.provider_profiles).unwrap();

        let error = commit(&paths, &expected, epoch, expected.enabled, |_| {
            Err(io::Error::other("synthetic sync failure"))
        })
        .unwrap_err();
        assert!(error.contains("visible") && error.contains("sync"));
        let mut synced = false;
        commit(&paths, &expected, epoch, expected.enabled, |path| {
            assert_eq!(path, paths.provider_profiles);
            synced = true;
            Ok(())
        })
        .unwrap();
        assert!(synced);
        assert_eq!(std::fs::read(&paths.provider_profiles).unwrap(), before);
    }
}

#[cfg(all(test, unix))]
#[test]
fn activation_can_disable_blocked_http_profile_and_enable_unrelated_https_profile() {
    let root = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&root);
    let make = |id: &str, endpoint: &str, enabled| ProviderProfile {
        id: id.to_owned(),
        label: id.to_owned(),
        enabled,
        protocol: crate::cli::provider_profiles::ProfileProtocol::OpenAiCompatibleChat,
        endpoint: endpoint.to_owned(),
        catalog_provider_id: None,
        credential_ref: Some(format!("profile:{id}:api-key")),
    };
    let blocked = make("blocked-http", "http://127.0.0.1:8765/v1", true);
    let compliant = make("valid-https", "https://fixture.invalid/v1", false);
    crate::cli::provider_profiles::save_provider_profiles(
        &paths.provider_profiles,
        &[blocked.clone(), compliant.clone()],
    )
    .unwrap();
    let call = |id: &str, enabled, reply: &[u8]| {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run(
            &paths,
            std::ffi::OsStr::new(id),
            enabled,
            &mut &reply[..],
            &mut out,
            &mut err,
        )
        .unwrap();
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    };
    let rejected = call("blocked-http", true, b"http://127.0.0.1:8765/v1\ny\n");
    assert_ne!(rejected.0, 0);
    assert!(rejected.2.contains("require HTTPS"));
    assert!(!rejected.1.contains("Re-enter"));
    let links = crate::cli::provider_profiles::catalog_links_path(&paths.provider_profiles);
    std::fs::write(&links, b"malformed advisory metadata").unwrap();
    assert_eq!(call("blocked-http", false, b"y\n").0, 0);
    assert_eq!(
        std::fs::read(&links).unwrap(),
        b"malformed advisory metadata"
    );
    std::fs::remove_file(links).unwrap();
    assert_ne!(
        call("blocked-http", true, b"http://127.0.0.1:8765/v1\ny\n").0,
        0
    );
    assert_eq!(
        call("valid-https", true, b"https://fixture.invalid/v1\ny\n").0,
        0
    );
    let profiles = load_provider_profiles(&paths.provider_profiles).unwrap();
    assert_eq!(profiles.len(), 2);
    assert_eq!(
        profiles[0],
        ProviderProfile {
            enabled: false,
            ..blocked
        }
    );
    assert_eq!(
        profiles[1],
        ProviderProfile {
            enabled: true,
            ..compliant
        }
    );
    assert!(!paths.credentials.exists() && !paths.model.exists());
}
