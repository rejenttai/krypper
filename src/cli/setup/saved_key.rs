//! Change a single built-in credential, never a profile or a model default.
use super::{
    input, lock_provider_settings, prompt_yes_no, usage_error, CredentialStore, UserSettingsPaths,
    NVIDIA_NIM_API_KEY,
};
use crate::brain::{provider_descriptors, AuthFieldRole, ProviderDecisionSourceRegistry};
use crate::cli::settings::{
    advance_provider_profile_epoch, credential_recovery_checkpoint, credential_setup_retry_exists,
    load_credentials_for_browse, provider_profile_epoch, recover_confirmed_credentials,
    save_direct_credentials, sync_provider_profile_directory, sync_provider_settings_entry,
    ConfirmedCredentialRecovery, CredentialRecoveryOutcome, CredentialStoreError,
};
use std::io::{self, Read, Write};
use std::path::Path;

pub(super) const PLATFORM_UNAVAILABLE: &str =
    "direct saved-key changes are unavailable on this platform because credential-store durability cannot be verified; no settings changed";

const ISOLATED_PLAINTEXT_GUIDANCE: &str =
    "Plaintext NVIDIA NIM credentials remain. Guided migration is unavailable for the isolated store. Use NVIDIA_API_KEY from the environment, or use `rejentt setup --reset` if you intend to remove all saved settings.";

const LEGACY_ROLLBACK_GUIDANCE: &str =
    "Interrupted migration rolled back. Run `rejentt setup` to approve migration before using the plaintext credential store.";

fn persist_key_change(
    paths: &UserSettingsPaths,
    path: &Path,
    store: &mut CredentialStore,
    mut sync_config_directory: impl FnMut(&Path) -> io::Result<()>,
) -> Result<(), String> {
    let isolated = path == paths.nvidia_nim_credentials().as_path();
    save_direct_credentials(path, store, || {
        // Runs under the credential lock, after the isolated directory exists
        // and before either the journal or vault key can be stored.
        if isolated {
            sync_config_directory(&paths.model)?;
        }
        Ok(())
    }).map_err(|cause| match cause {
        CredentialStoreError::TransactionInterrupted(_)
        | CredentialStoreError::SaveRollbackInterrupted { .. }
        | CredentialStoreError::JournalWrite(_, _) => {
            let selector = if path == paths.nvidia_nim_credentials() { "nvidia_nim" } else { "openai" };
            format!("{cause}; run `rejentt setup --recover-key {selector}` before retrying the key change")
        }
        _ => cause.to_string(),
    })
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
        return Err("settings changed during confirmation; retry setup".into());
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

    fn store_path(self, paths: &UserSettingsPaths) -> std::path::PathBuf {
        if self.name == NVIDIA_NIM_API_KEY {
            paths.nvidia_nim_credentials()
        } else {
            paths.credentials.clone()
        }
    }

    fn store_label(self) -> &'static str {
        if self.name == NVIDIA_NIM_API_KEY {
            "isolated NVIDIA NIM credential store"
        } else {
            "shared credential store used by multiple providers"
        }
    }

    fn finish_recovery(
        paths: &UserSettingsPaths,
        path: &Path,
        checkpoint: crate::cli::settings::CredentialRecoveryCheckpoint,
        load_store: bool,
        sync_settings_ancestors: impl FnOnce(&UserSettingsPaths) -> io::Result<()>,
        sync_config_directory: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<ConfirmedCredentialRecovery, String> {
        // The caller holds the provider settings lock and has established
        // that a store or recovery lock exists. Sync before retiring a journal
        // so an ancestor-sync failure keeps the pending transaction retryable.
        sync_settings_ancestors(paths).map_err(|cause| {
            format!(
                "could not synchronize the settings directory entry: {}; retry recovery",
                cause.kind()
            )
        })?;
        if path == paths.nvidia_nim_credentials() {
            sync_config_directory(&paths.model).map_err(|cause| {
                format!(
                    "could not synchronize the configuration directory: {}",
                    cause.kind()
                )
            })?;
        }
        recover_confirmed_credentials(path, checkpoint, load_store)
            .map_err(|cause| format!("{cause}; retry recovery if the pending change is different"))
    }

    pub(super) fn recover(
        self,
        paths: &UserSettingsPaths,
        input: &mut dyn Read,
        output: &mut dyn Write,
        error: &mut dyn Write,
    ) -> io::Result<i32> {
        if !cfg!(unix) {
            return usage_error(error, Some("setup"), PLATFORM_UNAVAILABLE);
        }
        let path = self.store_path(paths);
        let epoch = match provider_profile_epoch(paths) {
            Ok(epoch) => epoch,
            Err(cause) => return usage_error(error, Some("setup"), &cause.to_string()),
        };
        match credential_setup_retry_exists(&path) {
            Ok(true) => {}
            Ok(false) => {
                writeln!(
                    output,
                    "No saved credential store for {}. No settings changed.",
                    self.selector
                )?;
                return Ok(0);
            }
            Err(cause) => return usage_error(error, Some("setup"), &cause.to_string()),
        }
        let checkpoint = match credential_recovery_checkpoint(&path) {
            Ok(checkpoint) => checkpoint,
            Err(cause) => return usage_error(error, Some("setup"), &cause.to_string()),
        };
        if !prompt_yes_no(
            input,
            output,
            &format!("Retry recovery of the {}? [y/N] ", self.store_label()),
            false,
        )? {
            writeln!(output, "No settings changed.")?;
            return Ok(0);
        }
        let _guard = match lock_unchanged_settings(paths, epoch) {
            Ok(guard) => guard,
            Err(cause) => return usage_error(error, Some("setup"), &cause),
        };
        let outcome = match Self::finish_recovery(
            paths,
            &path,
            checkpoint,
            false,
            sync_provider_settings_entry,
            sync_provider_profile_directory,
        ) {
            Ok(recovery) => recovery.outcome,
            Err(cause) => return usage_error(error, Some("setup"), &cause),
        };
        if path == paths.nvidia_nim_credentials()
            && matches!(
                outcome,
                CredentialRecoveryOutcome::LegacyMigrationRequired
                    | CredentialRecoveryOutcome::LegacyMigrationRolledBack
            )
        {
            return usage_error(error, Some("setup"), ISOLATED_PLAINTEXT_GUIDANCE);
        }
        match outcome {
            CredentialRecoveryOutcome::LegacyMigrationRolledBack => {
                writeln!(output, "{LEGACY_ROLLBACK_GUIDANCE}",)?
            }
            CredentialRecoveryOutcome::LegacyMigrationRequired => {
                writeln!(
                    output,
                    "Credential store cleanup is durable. Run `rejentt setup` to approve migration before using the plaintext credential store."
                )?
            }
            CredentialRecoveryOutcome::NoPending | CredentialRecoveryOutcome::Completed => {
                writeln!(
                    output,
                    "Credential store recovery completed. No new key or model default was saved."
                )?
            }
        }
        Ok(0)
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
        let path = self.store_path(paths);
        let mut recovered = false;
        // No lock creation, recovery or writes before confirmation.
        let epoch = match provider_profile_epoch(paths) {
            Ok(epoch) => epoch,
            Err(cause) => return usage_error(error, Some("setup"), &cause.to_string()),
        };
        let mut store = match load_credentials_for_browse(&path) {
            Ok(value) => value.unwrap_or_else(CredentialStore::empty),
            Err(CredentialStoreError::MissingBrowseLock(_)) => {
                return usage_error(
                    error,
                    Some("setup"),
                    &format!("the credential inspection lock is missing; run `rejentt setup --recover-key {}` before retrying the key change", self.selector),
                );
            }
            Err(CredentialStoreError::TransactionInterrupted(_)) => {
                let checkpoint = match credential_recovery_checkpoint(&path) {
                    Ok(checkpoint) => checkpoint,
                    Err(cause) => return usage_error(error, Some("setup"), &cause.to_string()),
                };
                if !prompt_yes_no(
                    input,
                    output,
                    &format!(
                        "Recover the interrupted change in the {} before continuing? [y/N] ",
                        self.store_label()
                    ),
                    false,
                )? {
                    writeln!(output, "No settings changed.")?;
                    return Ok(0);
                }
                let _guard = match lock_unchanged_settings(paths, epoch) {
                    Ok(guard) => guard,
                    Err(cause) => return usage_error(error, Some("setup"), &cause),
                };
                match Self::finish_recovery(
                    paths,
                    &path,
                    checkpoint,
                    true,
                    sync_provider_settings_entry,
                    sync_provider_profile_directory,
                ) {
                    Ok(recovery) => {
                        if recovery.outcome == CredentialRecoveryOutcome::LegacyMigrationRolledBack
                        {
                            let guidance = if path == paths.nvidia_nim_credentials() {
                                ISOLATED_PLAINTEXT_GUIDANCE
                            } else {
                                LEGACY_ROLLBACK_GUIDANCE
                            };
                            return usage_error(error, Some("setup"), guidance);
                        }
                        match recovery.reloaded_store {
                            Ok(value) => {
                                recovered = true;
                                writeln!(output, "Credential store recovery completed.")?;
                                value.unwrap_or_else(CredentialStore::empty)
                            }
                            Err(CredentialStoreError::LegacyPlaintext(_))
                                if path == paths.nvidia_nim_credentials() =>
                            {
                                return usage_error(
                                    error,
                                    Some("setup"),
                                    ISOLATED_PLAINTEXT_GUIDANCE,
                                );
                            }
                            Err(cause) => {
                                return usage_error(
                                    error,
                                    Some("setup"),
                                    &format!("Credential store recovery completed, but reloading credentials failed: {cause}. No key edit was made. Resolve the reload error before retrying the key edit."),
                                );
                            }
                        }
                    }
                    Err(cause) => return usage_error(error, Some("setup"), &cause.to_string()),
                }
            }
            Err(CredentialStoreError::LegacyPlaintext(_))
                if path == paths.nvidia_nim_credentials() =>
            {
                return usage_error(error, Some("setup"), ISOLATED_PLAINTEXT_GUIDANCE);
            }
            Err(cause) => return usage_error(error, Some("setup"), &cause.to_string()),
        };
        let present = store.get(self.name).is_some();
        if self.remove && !present {
            // Confirmed recovery has already synchronized the store and, for
            // the isolated store, its configuration parent.
            if !recovered {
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
            if recovered {
                writeln!(output, "The new key change was canceled.")?;
            } else {
                writeln!(output, "No settings changed.")?;
            }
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
        // Persist a new generation before changing credentials. It survives the
        // last-key unlink, so an absent store cannot validate an older prompt.
        if let Err(cause) = advance_provider_profile_epoch(paths) {
            return usage_error(error, Some("setup"), &cause.to_string());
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
fn isolated_key_parent_sync_precedes_journal_and_vault_write() {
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
        assert!(isolated.with_file_name("credentials.json.lock").is_file());
        assert!(!isolated.is_file());
        assert!(!isolated.with_file_name("credentials.json.pending").exists());
        Err(io::Error::other("synthetic config sync failure"))
    })
    .unwrap_err();
    assert!(
        error.contains("synchronize the parent directory"),
        "{error}"
    );
    assert!(!isolated.exists());
    assert!(!isolated.with_file_name("credentials.json.pending").exists());
    assert!(!error.contains("synthetic-isolated-key"));
    assert_eq!(std::fs::read(&paths.model).unwrap(), b"unchanged model");
    assert!(!paths.credentials.exists());

    let mut retried_sync = false;
    persist_key_change(&paths, &isolated, &mut store, |config_file| {
        assert_eq!(config_file, paths.model);
        assert!(!isolated.exists());
        assert!(!isolated.with_file_name("credentials.json.pending").exists());
        retried_sync = true;
        sync_provider_profile_directory(config_file)
    })
    .unwrap();
    assert!(retried_sync);
    assert!(isolated.is_file());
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
    assert!(output
        .contains("Recover the interrupted change in the isolated NVIDIA NIM credential store"));
    assert!(output.contains("No saved key"));
    assert!(!journal.exists());
    assert_eq!(std::fs::read(&paths.model).unwrap(), b"unchanged model");
    assert_eq!(
        std::fs::read(&paths.credentials).unwrap(),
        b"untouched shared store"
    );
}

#[cfg(all(test, unix))]
#[test]
fn direct_key_edit_guides_missing_locks_to_the_selected_store_without_model_defaults() {
    use crate::cli::settings::{save_credentials, write_private_file};

    for (selector, key_name) in [
        ("openai", "OPENAI_API_KEY"),
        ("nvidia_nim", NVIDIA_NIM_API_KEY),
    ] {
        let directory = crate::test_support::TempDir::new();
        let paths = super::tests::settings_paths(&directory);
        let change = Change::resolve(selector, false).unwrap();
        let path = change.store_path(&paths);
        let lock = path.with_file_name("credentials.json.lock");
        let journal = path.with_file_name("credentials.json.pending");
        let mut store = CredentialStore::empty();
        store.insert(key_name, "synthetic-restored-key".into());
        save_credentials(&path, &mut store).unwrap();
        std::fs::remove_file(&lock).unwrap();
        let document = std::fs::read(&path).unwrap();
        let defaults = b"[[malformed default";
        write_private_file(&paths.model, defaults, "fixture default").unwrap();

        for remove in [false, true] {
            let mut output = Vec::new();
            let mut error = Vec::new();
            let code = Change::resolve(selector, remove)
                .unwrap()
                .run(&paths, &mut io::empty(), &mut output, &mut error, |_, _| {
                    panic!("key entry must not run without the inspection lock")
                })
                .unwrap();
            assert_eq!(code, 2);
            assert!(output.is_empty());
            let guidance = String::from_utf8(error).unwrap();
            assert!(guidance.contains(&format!("rejentt setup --recover-key {selector}")));
            assert!(!guidance.contains("approve migration"));
            assert!(!guidance.contains("synthetic-restored-key"));
            assert!(!lock.exists() && !journal.exists());
            assert_eq!(std::fs::read(&path).unwrap(), document);
        }

        let mut output = Vec::new();
        let mut error = Vec::new();
        assert_eq!(
            change
                .recover(&paths, &mut &b"y\n"[..], &mut output, &mut error)
                .unwrap(),
            0
        );
        assert!(error.is_empty());
        assert!(lock.exists() && !journal.exists());
        assert_eq!(std::fs::read(&path).unwrap(), document);
        assert_eq!(std::fs::read(&paths.model).unwrap(), defaults);
    }
}

#[cfg(all(test, unix))]
#[test]
fn recovery_only_retries_selected_store_without_loading_malformed_defaults() {
    use crate::cli::settings::write_private_file;
    let directory = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&directory);
    let path = paths.nvidia_nim_credentials();
    let lock = path.with_file_name("credentials.json.lock");
    let journal = path.with_file_name("credentials.json.pending");
    let pending = br#"{"version":2,"old_key_reference":null,"new_key_reference":null}"#;
    let recover = Change::resolve("nvidia_nim", false).unwrap();
    let invoke = |mut response: &[u8]| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(
            recover
                .recover(&paths, &mut response, &mut out, &mut err)
                .unwrap(),
            0,
            "{}",
            String::from_utf8_lossy(&err)
        );
        assert!(err.is_empty());
        String::from_utf8(out).unwrap()
    };

    assert!(invoke(b"").contains("No saved credential store"));
    assert!(!paths.model.parent().unwrap().exists());
    write_private_file(&lock, b"", "fixture lock").unwrap();
    write_private_file(&journal, pending, "fixture journal").unwrap();
    write_private_file(&paths.model, b"[[malformed default", "fixture default").unwrap();
    write_private_file(
        &paths.credentials,
        b"untouched shared store",
        "fixture store",
    )
    .unwrap();
    assert!(invoke(b"n\n").contains("No settings changed."));
    assert_eq!(std::fs::read(&journal).unwrap(), pending);
    for _ in 0..2 {
        let output = invoke(b"y\n");
        assert!(output.contains("Credential store recovery completed."));
        assert!(!journal.exists() && !path.exists());
        assert_eq!(std::fs::read(&paths.model).unwrap(), b"[[malformed default");
        assert_eq!(
            std::fs::read(&paths.credentials).unwrap(),
            b"untouched shared store"
        );
    }
}

#[cfg(all(test, unix))]
#[test]
fn direct_key_cancellation_reports_approved_recovery_without_saving_new_key() {
    use crate::cli::settings::write_private_file;
    let directory = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&directory);
    let journal = paths.credentials.with_file_name("credentials.json.pending");
    let pending = br#"{"version":2,"old_key_reference":null,"new_key_reference":null}"#;
    write_private_file(
        &paths.credentials.with_file_name("credentials.json.lock"),
        b"",
        "fixture lock",
    )
    .unwrap();
    write_private_file(&journal, pending, "fixture journal").unwrap();
    let change = Change::resolve("openai", false).unwrap();
    let invoke = |mut response: &[u8], prompt_expected| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut prompted = false;
        assert_eq!(
            change
                .run(&paths, &mut response, &mut out, &mut err, |_, _| {
                    prompted = true;
                    Ok("synthetic-key".into())
                })
                .unwrap(),
            0,
            "{}",
            String::from_utf8_lossy(&err)
        );
        assert_eq!(prompted, prompt_expected);
        assert!(err.is_empty());
        String::from_utf8(out).unwrap()
    };
    assert!(invoke(b"n\n", false).contains("No settings changed."));
    assert!(journal.exists());
    let message = invoke(b"y\nn\n", true);
    assert_eq!(
        message
            .matches("Credential store recovery completed.")
            .count(),
        1
    );
    assert!(message.contains("The new key change was canceled."));
    assert!(!message.contains("No settings changed."));
    assert!(!journal.exists() && !paths.credentials.exists() && !paths.model.exists());
}

#[cfg(all(test, unix))]
#[test]
fn isolated_recovery_retries_parent_sync_when_the_journal_is_already_absent() {
    use crate::cli::settings::write_private_file;
    let directory = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&directory);
    let path = paths.nvidia_nim_credentials();
    let journal = path.with_file_name("credentials.json.pending");
    write_private_file(
        &journal,
        br#"{"version":2,"old_key_reference":null,"new_key_reference":null}"#,
        "fixture journal",
    )
    .unwrap();
    let _guard = lock_provider_settings(&paths).unwrap();
    let interrupted = Change::finish_recovery(
        &paths,
        &path,
        credential_recovery_checkpoint(&path).unwrap(),
        false,
        |_| Err(io::Error::other("fixture settings ancestor sync failure")),
        |_| panic!("must stop before the isolated parent sync"),
    );
    assert!(interrupted
        .err()
        .unwrap()
        .contains("settings directory entry"));
    assert!(journal.exists());

    let mut attempts = 0;
    for (fail, pending) in [(true, true), (false, true), (false, false)] {
        let checkpoint = credential_recovery_checkpoint(&path).unwrap();
        let result = Change::finish_recovery(
            &paths,
            &path,
            checkpoint,
            false,
            sync_provider_settings_entry,
            |configuration| {
                assert_eq!(configuration, paths.model);
                assert_eq!(journal.exists(), pending);
                attempts += 1;
                if fail {
                    Err(io::Error::other("fixture parent sync failure"))
                } else {
                    sync_provider_profile_directory(configuration)
                }
            },
        );
        if fail {
            assert!(result.err().unwrap().contains("configuration directory"));
            assert!(journal.exists());
        } else {
            assert!(result.unwrap().reloaded_store.unwrap().is_none());
            assert!(!journal.exists());
        }
    }
    assert_eq!(attempts, 3);
    assert!(!path.exists() && !paths.credentials.exists() && !paths.model.exists());
}

#[cfg(all(test, unix))]
#[test]
fn recovery_only_reports_legacy_rollback_without_reloading_credentials() {
    use crate::cli::settings::write_private_file;
    let directory = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&directory);
    let journal = paths.credentials.with_file_name("credentials.json.pending");
    let original = br#"{"OPENAI_API_KEY":"synthetic-plaintext"}"#;
    write_private_file(&paths.credentials, original, "fixture legacy document").unwrap();
    write_private_file(
        &journal,
        br#"{"version":2,"old_key_reference":null,"new_key_reference":"11111111-1111-4111-8111-111111111111"}"#,
        "fixture journal",
    ).unwrap();
    let command = Change::resolve("openai", false).unwrap();
    for pending in [true, false] {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = command
            .recover(&paths, &mut &b"y\n"[..], &mut out, &mut err)
            .unwrap();
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
        assert!(err.is_empty());
        let out = String::from_utf8(out).unwrap();
        assert!(!out.contains("synthetic-plaintext"));
        if pending {
            assert!(out.contains("Interrupted migration rolled back."));
        } else {
            assert!(out.contains("Credential store cleanup is durable."));
            assert!(!out.contains("rolled back"));
        }
        assert!(out.contains("Run `rejentt setup` to approve migration"));
        assert!(!journal.exists());
        assert_eq!(std::fs::read(&paths.credentials).unwrap(), original);
        assert!(!paths.model.exists());
    }
}

#[cfg(all(test, unix))]
#[test]
fn isolated_plaintext_recovery_does_not_suggest_guided_migration() {
    use crate::cli::settings::write_private_file;
    let directory = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&directory);
    let path = paths.nvidia_nim_credentials();
    let original = br#"{"NVIDIA_API_KEY":"synthetic-plaintext"}"#;
    write_private_file(&path, original, "fixture legacy document").unwrap();
    let command = Change::resolve("nvidia_nim", false).unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command
        .recover(&paths, &mut &b"y\n"[..], &mut out, &mut err)
        .unwrap();
    assert_eq!(code, 2);
    let diagnostic = String::from_utf8(err).unwrap();
    assert!(diagnostic.contains(ISOLATED_PLAINTEXT_GUIDANCE));
    for bytes in [diagnostic.as_bytes(), out.as_slice()] {
        let text = String::from_utf8_lossy(bytes);
        assert!(!text.contains("approve migration"));
        assert!(!text.contains("cleanup is durable"));
        assert!(!text.contains("synthetic-plaintext"));
    }
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(!paths.model.exists());
    assert!(!paths.credentials.exists());
}

#[cfg(all(test, unix))]
#[test]
fn recovery_does_not_report_an_unreadable_document_as_complete() {
    use crate::cli::settings::write_private_file;
    let directory = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&directory);
    let path = paths.nvidia_nim_credentials();
    let original = b"synthetic invalid credential document";
    write_private_file(&path, original, "fixture invalid document").unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = Change::resolve("nvidia_nim", false)
        .unwrap()
        .recover(&paths, &mut &b"y\n"[..], &mut out, &mut err)
        .unwrap();
    assert_eq!(code, 2);
    assert!(!String::from_utf8_lossy(&out).contains("recovery completed"));
    assert!(!String::from_utf8_lossy(&err).contains("synthetic invalid credential document"));
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(!paths.model.exists());
}

#[cfg(all(test, unix))]
#[test]
fn direct_key_edits_report_legacy_rollback_and_stop_without_an_edit() {
    use crate::cli::settings::write_private_file;
    for remove in [false, true] {
        let directory = crate::test_support::TempDir::new();
        let paths = super::tests::settings_paths(&directory);
        let journal = paths.credentials.with_file_name("credentials.json.pending");
        let original = br#"{"OPENAI_API_KEY":"synthetic-plaintext"}"#;
        write_private_file(&paths.credentials, original, "fixture legacy document").unwrap();
        write_private_file(
            &paths.credentials.with_file_name("credentials.json.lock"),
            b"",
            "fixture lock",
        )
        .unwrap();
        write_private_file(
            &journal,
            br#"{"version":2,"old_key_reference":null,"new_key_reference":"11111111-1111-4111-8111-111111111111"}"#,
            "fixture journal",
        )
        .unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = Change::resolve("openai", remove)
            .unwrap()
            .run(&paths, &mut &b"y\n"[..], &mut out, &mut err, |_, _| {
                panic!("recovery must not prompt for a new key")
            })
            .unwrap();
        assert_eq!(code, 2);
        let diagnostic = String::from_utf8(err).unwrap();
        assert!(
            diagnostic.contains(LEGACY_ROLLBACK_GUIDANCE),
            "{diagnostic}"
        );
        assert!(!diagnostic.contains("retry recovery"));
        assert!(!diagnostic.contains("synthetic-plaintext"));
        assert!(!String::from_utf8_lossy(&out).contains("synthetic-plaintext"));
        assert!(!journal.exists());
        assert_eq!(std::fs::read(&paths.credentials).unwrap(), original);
        assert!(!paths.model.exists());
    }
}

#[cfg(all(test, unix))]
#[test]
fn direct_key_edits_report_recovery_before_noop_removal_or_hidden_input_error() {
    use crate::cli::settings::write_private_file;
    for remove in [true, false] {
        let directory = crate::test_support::TempDir::new();
        let paths = super::tests::settings_paths(&directory);
        let journal = paths.credentials.with_file_name("credentials.json.pending");
        write_private_file(
            &paths.credentials.with_file_name("credentials.json.lock"),
            b"",
            "fixture lock",
        )
        .unwrap();
        write_private_file(
            &journal,
            br#"{"version":2,"old_key_reference":null,"new_key_reference":null}"#,
            "fixture journal",
        )
        .unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = Change::resolve("openai", remove)
            .unwrap()
            .run(&paths, &mut &b"y\n"[..], &mut out, &mut err, |_, _| {
                assert!(!remove, "removal must not request a hidden key");
                Err(input::SetupInputError::HiddenInput(io::Error::other(
                    "fixture read failure",
                )))
            })
            .unwrap();
        let output = String::from_utf8(out).unwrap();
        let diagnostic = String::from_utf8(err).unwrap();
        let completed = "Credential store recovery completed.";
        assert_eq!(output.matches(completed).count(), 1, "{output}");
        if remove {
            assert_eq!(code, 0);
            assert!(diagnostic.is_empty());
            assert!(output.find(completed).unwrap() < output.find("No saved key").unwrap());
        } else {
            assert_eq!(code, 2);
            assert!(diagnostic.contains("could not read hidden input"));
            assert!(!diagnostic.contains(completed));
            assert!(!output.contains("Encrypted key saved."));
        }
        assert!(!journal.exists() && !paths.credentials.exists() && !paths.model.exists());
    }
}

#[cfg(all(test, unix))]
#[test]
fn same_build_removal_invalidates_an_older_absent_store_prompt() {
    let directory = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&directory);
    let save = Change::resolve("openai", false).unwrap();
    let remove = Change::resolve("openai", true).unwrap();
    let mut output = Vec::new();
    let mut error = Vec::new();

    let status = save
        .run(&paths, &mut &b"y\n"[..], &mut output, &mut error, |_, _| {
            assert!(provider_profile_epoch(&paths).unwrap().is_none());
            assert_eq!(
                save.run(
                    &paths,
                    &mut &b"y\n"[..],
                    &mut io::sink(),
                    &mut io::sink(),
                    |_, _| { Ok("synthetic-second-session-key".into()) }
                )
                .unwrap(),
                0
            );
            assert_eq!(
                remove
                    .run(
                        &paths,
                        &mut &b"y\n"[..],
                        &mut io::sink(),
                        &mut io::sink(),
                        |_, _| { panic!("remove must not collect a new key") }
                    )
                    .unwrap(),
                0
            );
            assert!(!paths.credentials.exists());
            assert!(provider_profile_epoch(&paths).unwrap().is_some());
            Ok("synthetic-stale-first-session-key".into())
        })
        .unwrap();

    assert_eq!(status, 2);
    assert!(String::from_utf8(error)
        .unwrap()
        .contains("settings changed during confirmation"));
    assert!(!paths.credentials.exists());
    assert!(!paths.model.exists());
}

#[cfg(all(test, unix))]
#[test]
fn last_isolated_removal_syncs_parent_under_lock_before_changing_the_store() {
    use crate::cli::settings::save_credentials;

    let directory = crate::test_support::TempDir::new();
    let paths = super::tests::settings_paths(&directory);
    let path = paths.nvidia_nim_credentials();
    let pending = path.with_file_name("credentials.json.pending");
    let mut store = CredentialStore::empty();
    store.insert(NVIDIA_NIM_API_KEY, "synthetic-retained-key".into());
    save_credentials(&path, &mut store).unwrap();
    let before = std::fs::read(&path).unwrap();
    store.remove(NVIDIA_NIM_API_KEY);
    let mut calls = 0;
    for fail in [true, false] {
        let result = persist_key_change(&paths, &path, &mut store, |configuration| {
            assert_eq!(configuration, paths.model);
            let lock = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path.with_file_name("credentials.json.lock"))
                .unwrap();
            assert!(fs2::FileExt::try_lock_exclusive(&lock).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), before);
            assert!(!pending.exists());
            calls += 1;
            if fail {
                Err(io::Error::other("synthetic parent sync failure"))
            } else {
                sync_provider_profile_directory(configuration)
            }
        });
        if fail {
            assert!(result
                .unwrap_err()
                .contains("synchronize the parent directory"));
            let original = load_credentials_for_browse(&path).unwrap().unwrap();
            assert_eq!(
                original.get(NVIDIA_NIM_API_KEY),
                Some("synthetic-retained-key")
            );
        } else {
            result.unwrap();
            assert!(!path.exists());
        }
        assert!(!pending.exists());
    }
    assert_eq!(calls, 2);
}
