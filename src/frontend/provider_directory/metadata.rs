//! Offline, exact-route metadata. A declared feature is not an authorization.
use super::{protocol, ProviderDirectoryProtocol};
use crate::brain::provider_descriptor_by_selector;
use crate::catalog_data::{embedded_model_index, ModelSpec};
use crate::routing::CapabilityVerification;
use serde::{Deserialize, Serialize};

/// Exact identity for one built-in selector and API adapter, not a display alias.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct ModelRoute<'a> {
    pub selector: &'a str,
    pub catalog_provider: &'a str,
    pub model: &'a str,
    pub adapter_id: &'a str,
}

/// Optional decision evidence from a trusted host. The host resolves freshness
/// and the current account/configuration revision before projecting this fact.
/// Never deserialize this from catalog data.
#[derive(Clone, Copy, Debug)]
pub struct DecisionEvidence<'a> {
    pub route: ModelRoute<'a>,
    pub verification: CapabilityVerification,
}

/// Revision of the descriptive, embedded catalog, not of any account probe.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SnapshotOrigin<'a> {
    pub source: &'a str,
    pub license: &'a str,
    pub upstream_revision: &'a str,
    pub retrieved_at: &'a str,
    pub snapshot_sha256: &'a str,
    pub generator_version: &'a str,
}

#[derive(Debug, Serialize)]
pub struct RouteMetadata {
    pub route: ModelRoute<'static>,
    pub protocol: ProviderDirectoryProtocol,
    pub origin: SnapshotOrigin<'static>,
    /// Provider/model declarations only. Unknown fields remain absent or null.
    pub declared: &'static ModelSpec,
    /// Built-in adapter support, not an observation of the remote service.
    pub native_decision_streaming: Option<bool>,
    /// Verification of the decision request only, never every declared feature.
    pub decision_verification: CapabilityVerification,
}

/// No account lookup, cache refresh, fallback provider, or network activity.
/// Unknown routes and missing catalog rows produce no match.
pub fn lookup(
    route: ModelRoute<'_>,
    evidence: Option<DecisionEvidence<'_>>,
) -> Result<Option<RouteMetadata>, serde_json::Error> {
    let Some(descriptor) = provider_descriptor_by_selector(route.selector) else {
        return Ok(None);
    };
    if descriptor.selector != route.selector
        || descriptor.adapter_id.as_str() != route.adapter_id
        || !descriptor
            .catalog_provider_ids
            .contains(&route.catalog_provider)
    {
        return Ok(None);
    }
    let Some(declared) = embedded_model_index()?.get(route.catalog_provider, route.model) else {
        return Ok(None);
    };
    let decision_verification = evidence
        .filter(|item| item.route == route)
        .map_or(CapabilityVerification::Unknown, |item| item.verification);
    Ok(Some(RouteMetadata {
        route: ModelRoute {
            selector: descriptor.selector,
            catalog_provider: &declared.provider,
            model: &declared.id,
            adapter_id: descriptor.adapter_id.as_str(),
        },
        protocol: protocol(descriptor.protocol),
        origin: serde_json::from_str(include_str!("../../../snapshots/models-dev/metadata.json"))?,
        declared,
        native_decision_streaming: descriptor.native_decision_streaming_for_model(route.model),
        decision_verification,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct() -> ModelRoute<'static> {
        let model = &embedded_model_index()
            .unwrap()
            .for_catalog_provider("cloudflare-workers-ai")[0];
        ModelRoute {
            selector: "cloudflare",
            catalog_provider: &model.provider,
            model: &model.id,
            adapter_id: "openai-compatible-chat",
        }
    }

    #[test]
    fn direct_and_gateway_routes_share_declarations_but_not_verification() {
        let route = direct();
        let gateway = ModelRoute {
            selector: "cloudflare-ai-gateway",
            ..route
        };
        let proof = DecisionEvidence {
            route,
            verification: CapabilityVerification::Verified,
        };
        let detail = lookup(route, Some(proof)).unwrap().unwrap();
        assert_eq!(detail.route, route);
        assert_eq!(detail.protocol, ProviderDirectoryProtocol::CompatibleChat);
        assert_eq!(
            detail.decision_verification,
            CapabilityVerification::Verified
        );
        let indirect = lookup(gateway, Some(proof)).unwrap().unwrap();
        assert_eq!(indirect.route, gateway);
        assert!(std::ptr::eq(indirect.declared, detail.declared));
        assert_eq!(
            indirect.decision_verification,
            CapabilityVerification::Unknown
        );
        assert_eq!(detail.origin.license, "MIT");
        assert_eq!(detail.origin.snapshot_sha256.len(), 64);
        assert!(!detail.origin.retrieved_at.is_empty());
        let wire = serde_json::to_value(&detail).unwrap();
        assert_eq!(
            wire["declared"]["context_window"],
            serde_json::json!(detail.declared.context_window)
        );
        assert_eq!(
            wire["declared"]["tool_calling"],
            serde_json::json!(detail.declared.tool_calling)
        );
    }

    #[test]
    fn catalog_data_cannot_verify_or_rebind_a_route() {
        let route = direct();
        assert_eq!(
            lookup(route, None).unwrap().unwrap().decision_verification,
            CapabilityVerification::Unknown
        );
        for other in [
            ModelRoute {
                selector: "unregistered",
                ..route
            },
            ModelRoute {
                catalog_provider: "openai",
                ..route
            },
            ModelRoute {
                adapter_id: "openai-responses",
                ..route
            },
            ModelRoute {
                model: "not-in-catalog",
                ..route
            },
        ] {
            let evidence = DecisionEvidence {
                route: other,
                verification: CapabilityVerification::Verified,
            };
            assert!(lookup(other, Some(evidence)).unwrap().is_none());
            assert_eq!(
                lookup(route, Some(evidence))
                    .unwrap()
                    .unwrap()
                    .decision_verification,
                CapabilityVerification::Unknown
            );
        }
        for verification in [
            CapabilityVerification::Stale,
            CapabilityVerification::Failed,
        ] {
            let detail = lookup(
                route,
                Some(DecisionEvidence {
                    route,
                    verification,
                }),
            )
            .unwrap()
            .unwrap();
            assert_eq!(detail.decision_verification, verification);
        }
    }
}
