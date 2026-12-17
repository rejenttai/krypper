//! Native first-time setup using an existing environment credential.
use super::{
    has_config_override, input, save_model_configuration, user_settings_paths, RoutingMode,
    UserSettingsPaths, NVIDIA_NIM_API_KEY,
};
use crate::brain::{
    provider_descriptor_by_selector, provider_descriptors, AuthFieldRole,
    ProviderDecisionSourceRegistry, ProviderDescriptor,
};
use crate::catalog_data::{embedded_model_index, ModelSpec};
use crate::cli::settings::{
    credential_file_or_journal_exists, provider_profile_epoch, sync_provider_settings_entry,
    try_lock_provider_settings, valid_credential, ModelConfigurationWriteError,
    PrivateFileWriteError,
};
use std::collections::BTreeMap;
use std::{fs, io};
use zeroize::Zeroizing;

/// Visible commit and durability are separate for the saved model default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstConnectionSave {
    Saved,
    CommittedWithoutSync,
    /// No preference was written; retry requires another explicit confirmation.
    Busy,
}

fn model_save_outcome(
    result: Result<(), ModelConfigurationWriteError>,
) -> io::Result<FirstConnectionSave> {
    match result {
        Ok(()) => Ok(FirstConnectionSave::Saved),
        Err(ModelConfigurationWriteError::Write(PrivateFileWriteError::AfterCommit { .. })) => {
            Ok(FirstConnectionSave::CommittedWithoutSync)
        }
        Err(_) => Err(io::Error::other(
            "Could not save the model default; check setup status",
        )),
    }
}

/// A supported first-time setup option, not proof of an available credential
/// or of provider access. The environment field is a name, never its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstConnectionChoice {
    pub provider_id: &'static str,
    pub label: &'static str,
    pub env_name: &'static str,
    pub models: Vec<&'static ModelSpec>,
}

fn environment_key(
    descriptor: &ProviderDescriptor,
    registry: &ProviderDecisionSourceRegistry,
) -> Option<&'static str> {
    let [key] = descriptor.auth_fields else {
        return None;
    };
    (key.role == AuthFieldRole::ApiKey
        && key.required
        && key.secret
        && registry.contains(descriptor.adapter_id))
    .then_some(key.name)
}

/// A pending first default. Dropping it cancels without creating any files.
/// No credentials are stored here and no connection is probed.
pub struct FirstConnection {
    paths: UserSettingsPaths,
    provider: &'static str,
    model: String,
    field: Option<&'static str>,
    epoch: Option<uuid::Uuid>,
}

impl FirstConnection {
    /// Browse trusted built-ins and the embedded snapshot only. No account,
    /// environment, credential store or network is consulted.
    pub fn choices() -> io::Result<Vec<FirstConnectionChoice>> {
        let index =
            embedded_model_index().map_err(|_| io::Error::other("Model catalog unavailable"))?;
        let registry = ProviderDecisionSourceRegistry::with_builtins();
        let mut choices = Vec::new();
        for descriptor in provider_descriptors() {
            let Some(env_name) = environment_key(descriptor, &registry) else {
                continue;
            };
            let mut models = BTreeMap::new();
            for id in descriptor.catalog_provider_ids {
                for row in index.for_catalog_provider(id) {
                    if input::validate_model(descriptor.selector, &row.id).is_ok() {
                        models.entry(row.id.as_str()).or_insert(row);
                    }
                }
            }
            if !models.is_empty() {
                choices.push(FirstConnectionChoice {
                    provider_id: descriptor.selector,
                    label: descriptor.setup_label,
                    env_name,
                    models: models.into_values().collect(),
                });
            }
        }
        choices.sort_unstable_by_key(|choice| choice.provider_id);
        Ok(choices)
    }

    /// Check an exact built-in catalog selection after the user has chosen it.
    /// Only single-key providers with an existing environment key are supported.
    pub fn prepare(provider: &str, model: &str) -> io::Result<Self> {
        let descriptor = provider_descriptor_by_selector(provider)
            .filter(|d| d.selector == provider)
            .ok_or_else(unsupported)?;
        let field = environment_key(descriptor, &ProviderDecisionSourceRegistry::with_builtins())
            .ok_or_else(unsupported)?;
        let index =
            embedded_model_index().map_err(|_| io::Error::other("Model catalog unavailable"))?;
        if !descriptor
            .catalog_provider_ids
            .iter()
            .any(|id| index.get(id, model).is_some())
        {
            return Err(unsupported());
        }
        let paths = user_settings_paths().ok_or_else(unavailable)?;
        let pending = Self {
            epoch: provider_profile_epoch(&paths).map_err(|_| unavailable())?,
            paths,
            provider: descriptor.selector,
            model: input::validate_model(provider, model).map_err(|_| unsupported())?,
            field: Some(field),
        };
        pending.check()?;
        Ok(pending)
    }

    /// Prepare a manually entered local model, without probing Ollama,
    /// downloading weights, or asserting the model is installed.
    pub fn prepare_ollama(model: &str) -> io::Result<Self> {
        crate::cli::tui_local_read::validate_tui_local_model_name(model)?;
        let paths = user_settings_paths().ok_or_else(unavailable)?;
        let pending = Self {
            epoch: provider_profile_epoch(&paths).map_err(|_| unavailable())?,
            paths,
            provider: "ollama",
            model: model.to_owned(),
            field: None,
        };
        pending.check()?;
        Ok(pending)
    }

    fn check(&self) -> io::Result<()> {
        if has_config_override()
            || user_settings_paths().is_none_or(|paths| paths.model != self.paths.model)
            || !matches!(fs::symlink_metadata(&self.paths.model), Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            return Err(unavailable());
        }
        let Some(field) = self.field else {
            return Ok(());
        };
        let credentials = if field == NVIDIA_NIM_API_KEY {
            self.paths.nvidia_nim_credentials()
        } else {
            self.paths.credentials.clone()
        };
        // Do not open a vault, recover a transaction, or risk changing which
        // credential is used when the environment is absent in a future shell.
        if credential_file_or_journal_exists(&credentials).map_err(|_| unavailable())? {
            return Err(unavailable());
        }
        let key = Zeroizing::new(std::env::var(field).map_err(|_| missing_key())?);
        if !valid_credential(&key) {
            return Err(missing_key());
        }
        Ok(())
    }

    /// Save the reviewed preference only on a fresh, explicit confirmation.
    /// Existing settings must be managed through normal interactive setup.
    pub fn confirm(&self) -> io::Result<FirstConnectionSave> {
        self.confirm_with_settings_sync(sync_provider_settings_entry)
    }

    fn confirm_with_settings_sync(
        &self,
        sync_settings: impl FnOnce(&UserSettingsPaths) -> io::Result<()>,
    ) -> io::Result<FirstConnectionSave> {
        self.check()?;
        let Some(_lock) = try_lock_provider_settings(&self.paths).map_err(|_| unavailable())?
        else {
            return Ok(FirstConnectionSave::Busy);
        };
        if provider_profile_epoch(&self.paths).map_err(|_| unavailable())? != self.epoch {
            return Err(unavailable());
        }
        self.check()?;
        sync_settings(&self.paths).map_err(|_| {
            io::Error::other("Could not synchronize settings directories; no default was written")
        })?;
        model_save_outcome(save_model_configuration(
            &self.paths.model,
            self.provider,
            &self.model,
            RoutingMode::Manual,
            false,
            None,
        ))
    }
}

#[cfg(test)]
#[test]
fn confirmation_distinguishes_the_commit_boundary_without_exposing_error_details() {
    assert_eq!(
        model_save_outcome(Ok(())).unwrap(),
        FirstConnectionSave::Saved
    );
    for committed in [false, true] {
        let write = if committed {
            PrivateFileWriteError::AfterCommit {
                message: "fixture private path".into(),
                source: None,
            }
        } else {
            PrivateFileWriteError::BeforeCommit {
                message: "fixture private path".into(),
                source: None,
            }
        };
        let result = model_save_outcome(Err(ModelConfigurationWriteError::Write(write)));
        if committed {
            assert_eq!(result.unwrap(), FirstConnectionSave::CommittedWithoutSync);
        } else {
            let message = result.unwrap_err().to_string();
            assert!(message.contains("check setup status"));
            assert!(!message.contains("fixture private path"));
        }
    }
}

fn unavailable() -> io::Error {
    io::Error::other("First-time setup unavailable; use rejentt setup")
}

fn unsupported() -> io::Error {
    io::Error::other("Choose a built-in single-key provider and its catalog model")
}

fn missing_key() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        "Set a valid provider environment key before connecting",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::session_model_default;
    use crate::frontend::session_model::{SessionModelDefault, SessionModelRoute};
    use crate::test_support::{lock_environment, RestoreEnvironmentVariable as Env, TempDir};

    fn fixture(f: impl FnOnce(UserSettingsPaths)) {
        let _lock = lock_environment();
        let directory = TempDir::new();
        let _home = Env::set("XDG_CONFIG_HOME", directory.path());
        let _config = Env::remove("REJENTT_CONFIG");
        let _key = Env::set("OPENAI_API_KEY", "synthetic-never-render");
        let paths = user_settings_paths().unwrap();
        assert!(paths.model.starts_with(directory.path()));
        f(paths);
    }

    fn openai() -> io::Result<FirstConnection> {
        FirstConnection::prepare("openai", "gpt-4.1")
    }

    #[test]
    fn manual_local_setup_rejects_cloud_paths_and_endpoints_before_writing() {
        fixture(|paths| {
            for model in [
                "",
                "model:Cloud",
                "model-CLOUD",
                "http://localhost:11434",
                "../escape",
                "org/../escape",
                "model\nname",
            ] {
                assert!(FirstConnection::prepare_ollama(model).is_err());
            }
            drop(FirstConnection::prepare_ollama("org/local:small").unwrap());
            assert!(!paths.model.parent().unwrap().exists());
        });
    }

    #[test]
    fn manual_local_setup_saves_only_the_confirmed_default_without_a_key() {
        fixture(|paths| {
            let _key = Env::remove("OPENAI_API_KEY");
            let pending = FirstConnection::prepare_ollama("org/local:small").unwrap();
            let stale = FirstConnection::prepare_ollama("different").unwrap();
            pending.confirm().unwrap();
            assert!(stale.confirm().is_err());
            assert_eq!(
                session_model_default().unwrap(),
                SessionModelDefault::Manual(SessionModelRoute {
                    provider: "ollama".into(),
                    model: "org/local:small".into(),
                    connection_binding: None,
                })
            );
            assert!(!paths.credentials.exists());
            assert!(!paths.permission_mode.exists());
        });
    }

    #[test]
    fn choices_are_offline_and_offer_only_exact_supported_selections() {
        fixture(|paths| {
            let choices = FirstConnection::choices().unwrap();
            let openai = choices.iter().find(|c| c.provider_id == "openai").unwrap();
            assert_eq!(openai.env_name, "OPENAI_API_KEY");
            assert!(openai.models.iter().any(|m| m.id == "gpt-4.1"));
            assert!(!choices
                .iter()
                .any(|c| c.provider_id == "ollama" || c.provider_id == "cloudflare"));
            for choice in &choices {
                let _key = Env::set(choice.env_name, "synthetic");
                assert!(!choice.models.is_empty());
                assert!(choice.models.windows(2).all(|pair| pair[0].id < pair[1].id));
                for model in &choice.models {
                    let pending = FirstConnection::prepare(choice.provider_id, &model.id).unwrap();
                    assert_eq!(pending.field, Some(choice.env_name));
                }
            }
            let _removed = Env::remove("OPENAI_API_KEY");
            let _override = Env::set("REJENTT_CONFIG", &paths.model);
            assert_eq!(FirstConnection::choices().unwrap(), choices);
            assert!(!paths.model.parent().unwrap().exists());
        });
    }

    #[test]
    fn only_confirmation_saves_a_manual_default_for_the_next_session() {
        fixture(|paths| {
            drop(openai().unwrap());
            assert!(!paths.model.parent().unwrap().exists());
            let first = openai().unwrap();
            let second = openai().unwrap();
            first.confirm().unwrap();
            let contents = fs::read_to_string(&paths.model).unwrap();
            assert!(!contents.contains("synthetic"));
            assert!(!paths.credentials.exists());
            assert!(!paths.permission_mode.exists());
            assert_eq!(
                session_model_default().unwrap(),
                SessionModelDefault::Manual(SessionModelRoute {
                    provider: "openai".into(),
                    model: "gpt-4.1".into(),
                    connection_binding: None,
                })
            );
            assert!(second.confirm().is_err());
            assert_eq!(fs::read_to_string(paths.model).unwrap(), contents);
        });
    }

    #[test]
    fn contention_does_not_write_or_queue_a_preference() {
        fixture(|paths| {
            let cancelled = openai().unwrap();
            let pending = openai().unwrap();
            let lock = crate::cli::settings::lock_provider_settings(&paths).unwrap();
            assert_eq!(cancelled.confirm().unwrap(), FirstConnectionSave::Busy);
            assert_eq!(pending.confirm().unwrap(), FirstConnectionSave::Busy);
            drop(cancelled);
            drop(lock);
            assert!(!paths.model.exists());
            assert!(!paths.credentials.exists());
            assert_eq!(pending.confirm().unwrap(), FirstConnectionSave::Saved);
        });
    }

    #[test]
    fn retry_after_contention_rechecks_the_epoch() {
        fixture(|paths| {
            let pending = openai().unwrap();
            let lock = crate::cli::settings::lock_provider_settings(&paths).unwrap();
            assert_eq!(pending.confirm().unwrap(), FirstConnectionSave::Busy);
            drop(lock);
            crate::cli::settings::remove_settings(&paths).unwrap();
            assert!(pending.confirm().is_err());
            assert!(!paths.model.exists());
        });
    }

    #[cfg(unix)]
    #[test]
    fn first_default_requires_nested_settings_sync_before_publication() {
        fixture(|paths| {
            let config_root = paths
                .model
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("fresh-home")
                .join(".config");
            let _home = Env::set("XDG_CONFIG_HOME", &config_root);
            assert!(!config_root.exists());
            let pending = FirstConnection::prepare_ollama("org/local:small").unwrap();
            let paths = user_settings_paths().unwrap();
            let error = pending
                .confirm_with_settings_sync(|paths| {
                    assert!(config_root.is_dir());
                    assert!(!paths.model.exists());
                    assert!(try_lock_provider_settings(paths).unwrap().is_none());
                    Err(io::Error::other("synthetic settings ancestor sync failure"))
                })
                .unwrap_err();
            assert!(error.to_string().contains("no default was written"));
            assert!(!paths.model.exists());
            assert!(!paths.credentials.exists());
            assert_eq!(pending.confirm().unwrap(), FirstConnectionSave::Saved);
            assert!(paths.model.is_file());
        });
    }

    #[test]
    fn a_reset_requires_fresh_confirmation_for_an_initial_default() {
        fixture(|paths| {
            let pending = openai().unwrap();
            crate::cli::settings::remove_settings(&paths).unwrap();
            assert!(pending.confirm().is_err());
            assert!(!paths.model.exists());
            openai().unwrap().confirm().unwrap();
            assert!(paths.model.exists());
        });
    }

    #[test]
    fn invalid_or_removed_key_and_invalid_route_do_not_write() {
        fixture(|paths| {
            assert!(FirstConnection::prepare("unknown", "gpt-4.1").is_err());
            assert!(FirstConnection::prepare("openai", "not-a-catalog-row").is_err());
            let pending = openai().unwrap();
            let _missing = Env::remove("OPENAI_API_KEY");
            assert!(pending.confirm().is_err());
            assert_eq!(openai().err().unwrap().kind(), io::ErrorKind::NotFound);
            let _invalid = Env::set("OPENAI_API_KEY", "invalid\nsynthetic");
            assert!(!openai().err().unwrap().to_string().contains("synthetic"));
            assert!(!paths.model.parent().unwrap().exists());
        });
    }

    #[test]
    fn override_or_new_store_blocks_commit_without_opening_credentials() {
        fixture(|paths| {
            let stale = openai().unwrap();
            {
                let _override = Env::set("REJENTT_CONFIG", &paths.model);
                assert!(openai().is_err());
                assert!(stale.confirm().is_err());
            }
            let pending = openai().unwrap();
            fs::create_dir_all(paths.model.parent().unwrap()).unwrap();
            fs::write(&paths.credentials, b"unreadable-store-fixture").unwrap();
            assert!(pending.confirm().is_err());
            assert_ne!(openai().err().unwrap().kind(), io::ErrorKind::NotFound);
            assert!(!paths.model.exists());
            assert_eq!(
                fs::read(paths.credentials).unwrap(),
                b"unreadable-store-fixture"
            );
        });
    }
}
