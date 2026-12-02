//! What every HTTP request shares: the system's own certificate store,
//! so Ramble works behind a company proxy that inspects TLS with a root
//! certificate the system trusts (the built-in Mozilla list would not).

use ureq::config::ConfigBuilder;
use ureq::tls::{RootCerts, TlsConfig};
use ureq::typestate::AgentScope;

/// A ureq agent configuration that verifies certificates the way the
/// operating system does. Callers add their own timeouts.
pub fn config() -> ConfigBuilder<AgentScope> {
    ureq::Agent::config_builder().tls_config(
        TlsConfig::builder()
            .root_certs(RootCerts::PlatformVerifier)
            .build(),
    )
}
