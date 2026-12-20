//! One TLS setup for every HTTPS client: rustls with ring and the platform's certificate store.

use std::sync::Arc;

use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

#[expect(
    deprecated,
    reason = "ring has no post-quantum key exchange, but is half a megabyte smaller than aws-lc"
)]
pub fn config() -> TlsConfig {
    TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build()
}
