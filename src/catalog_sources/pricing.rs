//! Descriptive models.dev v1 token rates. These do not authorize or price a request.
use super::{CatalogContribution, CatalogError, ModelsDevSource, MAX_CATALOG_CACHE_AGE_SECONDS};
use crate::brain::{provider_descriptor_by_selector, provider_descriptors};
use serde::Serialize;
use serde_json::{Number, Value};
use std::collections::BTreeSet;

/// Exact route and pricing conditions. No aliases or automatic provider selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PriceQuery<'a> {
    pub selector: &'a str,
    pub catalog_provider: &'a str,
    pub model: &'a str,
    pub adapter_id: &'a str,
    pub context_tokens: Option<u64>,
    pub service_tier: Option<&'a str>,
}

/// Only explicitly reported USD rates per million tokens. None never means zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TokenRates {
    pub input: Option<Number>,
    pub output: Option<Number>,
    pub cache_read: Option<Number>,
    pub cache_write: Option<Number>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReferencePrice {
    Declared {
        context_over: Option<u64>,
        usd_per_million_tokens: TokenRates,
    },
    Unknown,
    Stale,
    NonToken,
}

impl ModelsDevSource {
    /// Read a reference quote from the same validated source as the returned
    /// contribution. Its provenance binds the rate to a digest and retrieval time.
    /// Old normalized cache rows lack tier conditions; never quote from them.
    pub fn parse_with_reference_price(
        &self,
        bytes: &[u8],
        retrieved_at_unix: u64,
        now_unix: u64,
        query: PriceQuery<'_>,
    ) -> Result<(CatalogContribution, ReferencePrice), CatalogError> {
        let (contribution, raw) = self.decode(bytes, retrieved_at_unix)?;
        let price = quote(&raw, query, now_unix.checked_sub(retrieved_at_unix))
            .unwrap_or(ReferencePrice::Unknown);
        Ok((contribution, price))
    }
}

fn quote(raw: &Value, query: PriceQuery<'_>, age: Option<u64>) -> Option<ReferencePrice> {
    let route = provider_descriptor_by_selector(query.selector)?;
    // A catalog host used by multiple routes (e.g. direct and gateway)
    // cannot establish which route a price belongs to.
    if route.selector != query.selector
        || route.adapter_id.as_str() != query.adapter_id
        || !route.catalog_provider_ids.contains(&query.catalog_provider)
        || provider_descriptors()
            .iter()
            .filter(|d| d.catalog_provider_ids.contains(&query.catalog_provider))
            .count()
            != 1
        || query.service_tier.is_some()
    {
        return None;
    }
    let host = raw.get(query.catalog_provider)?;
    let model = host.get("models")?.get(query.model)?;
    if host
        .get("id")
        .is_some_and(|id| id != query.catalog_provider)
        || model.get("id").is_some_and(|id| id != query.model)
        || ["provider", "api", "apis", "service_tier"]
            .iter()
            .any(|k| model.get(*k).is_some())
    {
        return None;
    }
    let cost = model.get("cost")?.as_object()?;
    if age? > MAX_CATALOG_CACHE_AGE_SECONDS {
        return Some(ReferencePrice::Stale);
    }
    if let Some(unit) = cost.get("unit") {
        return match unit.as_str()? {
            "request" | "image" | "second" => Some(ReferencePrice::NonToken),
            _ => None,
        };
    }
    let mut selected = cost;
    let mut threshold = None;
    if let Some(tiers) = cost.get("tiers") {
        let mut sizes = BTreeSet::new();
        for item in tiers.as_array()? {
            let condition = item.get("tier")?.as_object()?;
            if condition.len() != 2 || condition.get("type")? != "context" {
                return None;
            }
            let size = condition.get("size")?.as_u64()?;
            if !sizes.insert(size) {
                return None;
            }
            if query.context_tokens? > size && threshold.is_none_or(|prev| prev < size) {
                threshold = Some(size);
                selected = item.as_object()?;
            }
        }
    } else if let Some(legacy) = cost.get("context_over_200k") {
        // v1 also emits this compatibility field alongside modern tiers.
        // Only consult it if the explicit list is absent.
        if query.context_tokens? > 200_000 {
            threshold = Some(200_000);
            selected = legacy.as_object()?;
        }
    }
    // Unknown units, currencies, or conditional dimensions are not USD token rates.
    let rate_key = |k: &str| {
        matches!(
            k,
            "input"
                | "output"
                | "cache_read"
                | "cache_write"
                | "reasoning"
                | "input_audio"
                | "output_audio"
        )
    };
    if cost
        .keys()
        .any(|k| !rate_key(k) && !matches!(k.as_str(), "tiers" | "context_over_200k"))
        || (threshold.is_some()
            && selected
                .keys()
                .any(|k| !rate_key(k) && !(k == "tier" && cost.contains_key("tiers"))))
    {
        return None;
    }
    let rate = |name: &str| selected.get(name).and_then(super::adapters::parse_number);
    let rates = TokenRates {
        input: rate("input"),
        output: rate("output"),
        cache_read: rate("cache_read"),
        cache_write: rate("cache_write"),
    };
    if rates.input.is_none()
        && rates.output.is_none()
        && rates.cache_read.is_none()
        && rates.cache_write.is_none()
    {
        return None;
    }
    Some(ReferencePrice::Declared {
        context_over: threshold,
        usd_per_million_tokens: rates,
    })
}
