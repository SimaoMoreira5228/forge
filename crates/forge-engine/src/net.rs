use ureq::tls::{RootCerts, TlsConfig};

pub(crate) fn tls_config() -> TlsConfig {
	TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build()
}

pub(crate) fn agent() -> ureq::Agent {
	ureq::Agent::config_builder().tls_config(tls_config()).build().into()
}

#[cfg(test)]
mod tests {
	use ureq::tls::RootCerts;

	use super::*;

	#[test]
	fn tls_verification_uses_the_platform_certificate_store() {
		assert!(matches!(tls_config().root_certs(), RootCerts::PlatformVerifier));
	}
}
