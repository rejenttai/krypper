//! Change a single built-in credential, never a profile or a model default.
use super::{
    input, lock_provider_settings, prompt_yes_no, save_credentials, usage_error, CredentialStore,
    UserSettingsPaths, NVIDIA_NIM_API_KEY,
};
use crate::brain::{provider_descriptors, AuthFieldRole, ProviderDecisionSourceRegistry};
use crate::cli::settings::{
    load_credentials, load_credentials_for_browse, provider_profile_epoch,
    sync_provider_profile_directory, sync_provider_settings_entry, CredentialStoreError,
};
use std::io::{self, Read, Write};
use std::path::Path;

pub(super) const PLATFORM_UNAVAILABLE: &str =
    "direct saved-key changes are unavailable on this platform because credential-store durability cannot be verified; no settings changed";

fn persist_key_change(
    paths: &UserSettingsPaths,
    path: &Path,
    store: &mut CredentialStore,
    sync_config_directory: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), String> {
    save_credentials(path, store).map_err(|cause| cause.to_string())?;
    if path == paths.nvidia_nim_credentials().as_path() {
        // The vault syncs its own directory, not that directory's entry in config.
        // Retry this on every direct change so a failed first sync is not skipped.
        sync_config_directory(&paths.model).map_err(|cause| {
            format!("isolated credential change is visible, but the configuration directory could not be synchronized: {cause}")
        })?;
    }
    Ok(())
}

// No store directory means there is nothing to sync and nothing to create.
// If the directory exists, absence alone is not a durability guarantee: a
// prior removal may have reached the journal unlink but missed the final sync.
fn sync_absent_key(
    paths: &UserSettingsPaths,
    path: &Path,
    sync_directory_of: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let directory = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "missing credential directory")
    })?;
    match std::fs::symlink_metadata(directory) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid credential directory",
            ))
        }
        Err(cause) if cause.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(cause) => return Err(cause),
    }
    sync_directory_of(path)?;
    if path == paths.nvidia_nim_credentials().as_path() {
        sync_directory_of(&paths.model)?;
    }
    Ok(())
}

fn lock_unchanged_settings(
    paths: &UserSettingsPaths,
    epoch: Option<uuid::Uuid>,
) -> Result<crate::cli::settings::CredentialFileLock, String> {
    let guard = lock_provider_settings(paths).map_err(|cause| cause.to_string())?;
    if provider_profile_epoch(paths).map_err(|cause| cause.to_string())? != epoch {
        return Err("settings were reset during confirmation; retry setup".into());
    }
    Ok(guard)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Change {
    selector: &'static str,
    name: &'static str,
    prompt: &'static str,
    remove: bool,
}

impl Change {
    pub(super) fn resolve(selector: &str, remove: bool) -> Option<Self> {
        let providers = provider_descriptors();
        let provider = providers.iter().find(|p| p.selector == selector)?;
        let [key] = provider.auth_fields else {
            return None;
        };
        if key.role != AuthFieldRole::ApiKey
            || !key.secret
            || !key.required
            || !ProviderDecisionSourceRegistry::with_builtins().contains(provider.adapter_id)
            || providers
                .iter()
                .flat_map(|p| p.auth_fields)
                .filter(|f| f.name == key.name)
                .count()
                != 1
        {
            return None;
        }
        Some(Self {
            selector: provider.selector,
            name: key.name,
            prompt: key.setup_prompt,
            remove,
        })
    }

    pub(super) fn run(
        self,
        paths: &UserSettingsPaths,
        input: &mut dyn Read,
        output: &mut dyn Write,
        error: &mut dyn Write,
        read_hidden: impl FnOnce(&mut dyn Write, &str) -> Result<String, input::SetupInputError>,
    ) -> io::Result<i32> {
        // A direct change can replace the whole vault, even when adding one key.
        // Do not start it where a durable handoff to the new vault is unverified.
        if !cfg!(unix) {
            return usage_error(error, Some("setup"), PLATFORM_UNAVAILABLE);
        }
        let path = if self.name == NVIDIA_NIM_API_KEY {
            paths.nvidia_nim_credentials()
        } else {
            paths.credentials.clone()
        };
        // No lock creation, recovery or writes before confirmation.
        let epoch = match provider_profile_epoch(paths) {
            Ok(epoch) => epoch,
            Err(cause) => return usage_error(error, Some("setup"), &cause.to_string()),
        };
        let mut store = match load_credentials_for_browse(&path) {
            Ok(value) => value.unwrap_or_else(CredentialStore::empty),
            Err(CredentialStoreError::TransactionInterrupted(_)) => {
                if !prompt_yes_no(
                    input,
                    output,
                    &format!("Recover the interrupted credential change for {} before continuing? [y/N] ", self.selector),
                    false,
                )? {
                    writeln!(output, "No settings changed.")?;
                    return Ok(0);
                }
                let _guard = match lock_unchanged_settings(paths, epoch) {
                    Ok(guard) => guard,
                    Err(cause) => return usage_error(error, Some("setup"), &cause),
                };
                match load_credentials(&path) {
                    Ok(value) => value.unwrap_or_else(CredentialStore::empty),
                    Err(cause) => return usage_error(error, Some("setup"), &cause.to_string()),
                }
            }
            Err(cause) => return usage_error(error, Some("setup"), &cause.to_string()),
        };
        let present = store.get(self.name).is_some();
        if self.remove && !present {
            if let Err(cause) = sync_absent_key(paths, &path, sync_provider_profile_directory) {
                return usage_error(
                    error,
                    Some("setup"),
                    &format!(
                        "no saved key is visible, but removal durability could not be verified: {}",
                        cause.kind()
                    ),
                );
            }
            writeln!(
                output,
                "No saved key for {}. Environment variables are unchanged.",
                self.selector
            )?;
            return Ok(0);
        }
        let action = if self.remove {
            "Remove"
        } else if present {
            "Replace"
        } else {
            "Save"
        };
        writeln!(
            output,
            "Model defaults stay unchanged. {} overrides the saved key while set.",
            self.name
        )?;
        if self.remove {
            store.remove(self.name);
        } else {
            let key = match read_hidden(output, self.prompt) {
                Ok(key) => key,
                Err(cause) => return usage_error(error, Some("setup"), &cause.to_string()),
            };
            store.insert(self.name, key);
        }
        if !prompt_yes_no(
            input,
            output,
            &format!(
                "{action} the {} API key for this user? [y/N] ",
                self.selector
            ),
            false,
        )? {
            writeln!(output, "No settings changed.")?;
            return Ok(0);
        }
        // save_credentials rejects a stale key reference under its document lock.
        let _guard = match lock_unchanged_settings(paths, epoch) {
            Ok(guard) => guard,
            Err(cause) => return usage_error(error, Some("setup"), &cause),
        };
        if let Err(cause) = sync_provider_settings_entry(paths) {
            return usage_error(
                error,
                Some("setup"),
                &format!(
                    "could not synchronize the settings directory entry: {}",
                    cause.kind()
                ),
            );
        }
        if let Err(cause) =
            persist_key_change(paths, &path, &mut store, sync_provider_profile_directory)
        {
            return usage_error(error, Some("setup"), &cause);
        }
        if self.remove {
            writeln!(output, "Saved key removed. Without an environment key, this provider needs setup before use.")?;
        } else {
            writeln!(output, "Encrypted key saved. Connection not tested.")?;
        }
        Ok(0)
    }
}

#[cfg(all(test, unix))]
#[test]
fn isolated_key_sync_failure_is_reported_without_changing_model_defaults() {
    let directory = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&directory);
    std::fs::create_dir_all(paths.model.parent().unwrap()).unwrap();
    std::fs::write(&paths.model, b"unchanged model").unwrap();
    let isolated = paths.nvidia_nim_credentials();
    assert!(!isolated.parent().unwrap().exists());
    let mut store = CredentialStore::empty();
    store.insert(NVIDIA_NIM_API_KEY, "synthetic-isolated-key".into());

    let error = persist_key_change(&paths, &isolated, &mut store, |config_file| {
        assert_eq!(config_file, paths.model.as_path());
        assert!(isolated.is_file());
        Err(io::Error::other("synthetic config sync failure"))
    })
    .unwrap_err();
    assert!(error.contains("visible") && error.contains("could not be synchronized"));
    assert!(!error.contains("synthetic-isolated-key"));
    assert_eq!(std::fs::read(&paths.model).unwrap(), b"unchanged model");
    assert!(!paths.credentials.exists());

    let mut retried_sync = false;
    persist_key_change(&paths, &isolated, &mut store, |config_file| {
        assert_eq!(config_file, paths.model);
        retried_sync = true;
        Ok(())
    })
    .unwrap();
    assert!(retried_sync);
}

#[cfg(all(test, unix))]
#[test]
fn absent_key_sync_retries_both_isolated_directories_without_creating_a_store() {
    use std::cell::RefCell;
    let directory = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&directory);
    let path = paths.nvidia_nim_credentials();
    let seen = RefCell::new(Vec::new());
    sync_absent_key(&paths, &path, |_| panic!("missing store must be a no-op")).unwrap();
    assert!(!paths.model.parent().unwrap().exists());

    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let error = sync_absent_key(&paths, &path, |file| {
        seen.borrow_mut().push(file.to_owned());
        if file == paths.model {
            return Err(io::Error::other(
                "synthetic directory synchronization failure",
            ));
        }
        Ok(())
    })
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(seen.take(), [path.clone(), paths.model.clone()]);
    sync_absent_key(&paths, &path, |file| {
        seen.borrow_mut().push(file.to_owned());
        Ok(())
    })
    .unwrap();
    assert_eq!(seen.take(), [path.clone(), paths.model]);
    assert!(!path.exists());
}

#[cfg(all(test, unix))]
#[test]
fn interrupted_isolated_remove_recovers_only_with_consent_and_without_model_setup() {
    use crate::cli::settings::write_private_file;
    let directory = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&directory);
    let path = paths.nvidia_nim_credentials();
    let lock = path.with_file_name("credentials.json.lock");
    let journal = path.with_file_name("credentials.json.pending");
    let pending = br#"{"version":2,"old_key_reference":null,"new_key_reference":null}"#;
    write_private_file(&lock, b"", "fixture lock").unwrap();
    write_private_file(&journal, pending, "fixture journal").unwrap();
    write_private_file(&paths.model, b"unchanged model", "fixture default").unwrap();
    write_private_file(
        &paths.credentials,
        b"untouched shared store",
        "fixture store",
    )
    .unwrap();
    let change = Change::resolve("nvidia_nim", true).unwrap();

    let invoke = |mut response: &[u8]| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = change
            .run(&paths, &mut response, &mut out, &mut err, |_, _| {
                panic!("credential recovery must not request a replacement key")
            })
            .unwrap();
        assert_eq!(code, 0);
        assert!(err.is_empty());
        String::from_utf8(out).unwrap()
    };
    assert!(invoke(b"n\n").contains("No settings changed."));
    assert_eq!(std::fs::read(&journal).unwrap(), pending);
    assert!(!paths
        .model
        .with_file_name("provider-settings.lock")
        .exists());

    let output = invoke(b"y\n");
    assert!(output.contains("Recover the interrupted credential change"));
    assert!(output.contains("No saved key"));
    assert!(!journal.exists());
    assert_eq!(std::fs::read(&paths.model).unwrap(), b"unchanged model");
    assert_eq!(
        std::fs::read(&paths.credentials).unwrap(),
        b"untouched shared store"
    );
}
