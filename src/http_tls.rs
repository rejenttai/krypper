//! TLS policy shared by the existing HTTP clients.

use rustls::crypto::CryptoProvider;
use std::sync::{Arc, OnceLock};
use ureq::tls::TlsConfig;

#[cfg(test)]
#[path = "http_tls/test_fixtures.rs"]
#[allow(dead_code)] // Also loaded by standalone TLS policy tests.
pub(crate) mod test_fixtures;

pub(crate) fn client_config() -> TlsConfig {
    static PROVIDER: OnceLock<Arc<CryptoProvider>> = OnceLock::new();
    let provider = PROVIDER.get_or_init(|| Arc::new(ring_provider()));
    // Keep the bundled roots and normal certificate checks without setting
    // a process-wide provider for hosts that embed Rejentt.
    let builder = TlsConfig::builder().unversioned_rustls_crypto_provider(Arc::clone(provider));
    #[cfg(test)]
    let builder = if let Some(roots) = test_fixtures::test_roots() {
        builder.root_certs(roots)
    } else {
        builder
    };
    builder.build()
}

// This update intentionally preserves the existing classical TLS backend.
// Rustls deprecates this constructor because ring does not provide PQ key exchange.
#[allow(deprecated)]
fn ring_provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ureq::tls::{RootCerts, TlsProvider};

    #[test]
    fn clients_share_ring_and_keep_webpki_verification() {
        let first = client_config();
        let second = client_config();
        assert_eq!(first.provider(), TlsProvider::Rustls);
        assert!(matches!(first.root_certs(), RootCerts::WebPki));
        assert!(!first.disable_verification());
        assert!(first.use_sni());
        let first = first.unversioned_rustls_crypto_provider().as_ref().unwrap();
        let second = second
            .unversioned_rustls_crypto_provider()
            .as_ref()
            .unwrap();
        assert!(Arc::ptr_eq(first, second));
        assert_eq!(
            first.cipher_suites,
            rustls::crypto::ring::DEFAULT_CIPHER_SUITES
        );
    }
}
