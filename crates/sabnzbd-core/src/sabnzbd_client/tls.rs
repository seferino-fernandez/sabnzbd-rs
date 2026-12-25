use super::Sourced;
use crate::LocalConfigError;
use reqwest::{Client, ClientBuilder};
use url::Url;

pub(super) struct TlsSettings {
    pub(super) trusted_pem: Option<Sourced<Vec<u8>>>,
    pub(super) accept_invalid: Option<Sourced<bool>>,
}

impl TlsSettings {
    pub(super) fn require_backend(
        &self,
        base: &Url,
        base_source: &Sourced<String>,
    ) -> Result<(), LocalConfigError> {
        if cfg!(any(feature = "rustls", feature = "native-tls")) {
            return Ok(());
        }
        let (setting, layer) = if base.scheme() == "https" {
            (base_source.setting, base_source.layer)
        } else if let Some(cert) = &self.trusted_pem {
            (cert.setting, cert.layer)
        } else if let Some(accept) = &self.accept_invalid {
            (accept.setting, accept.layer)
        } else {
            return Ok(());
        };
        Err(LocalConfigError::TlsNotCompiled {
            setting: setting.into(),
            layer,
        })
    }

    pub(super) fn build_http(
        &self,
        http: ClientBuilder,
        base_source: &Sourced<String>,
    ) -> Result<Client, LocalConfigError> {
        let http = select_backend(http);
        #[cfg(any(feature = "rustls", feature = "native-tls"))]
        {
            let accept_invalid = self
                .accept_invalid
                .as_ref()
                .is_some_and(|sourced| sourced.value);
            let mut http = http.tls_danger_accept_invalid_certs(accept_invalid);
            if let Some(cert) = &self.trusted_pem {
                let roots = reqwest::Certificate::from_pem_bundle(&cert.value)
                    .map_err(|_parse| invalid_certificate(cert))?;
                if roots.is_empty() {
                    return Err(invalid_certificate(cert));
                }
                // With verification disabled, reqwest's rustls backend skips
                // parsing the DER. Validate the configured roots on that path too.
                #[cfg(feature = "rustls")]
                if accept_invalid {
                    select_backend(Client::builder().no_proxy())
                        .tls_certs_only(roots.clone())
                        .build()
                        .map_err(|_invalid| invalid_certificate(cert))?;
                }
                http = http.tls_certs_only(roots);
            }
            let client = http.build().map_err(|error| {
                self.trusted_pem
                    .as_ref()
                    .map_or_else(|| client_setup(base_source, error), invalid_certificate)
            })?;
            if accept_invalid {
                tracing::warn!("SABnzbd client accepts invalid TLS certificates");
            }
            Ok(client)
        }
        #[cfg(not(any(feature = "rustls", feature = "native-tls")))]
        http.build()
            .map_err(|error| client_setup(base_source, error))
    }
}

/// Skips loading the platform's certificates, for a client that never uses TLS.
pub(super) fn without_platform_roots(http: ClientBuilder) -> ClientBuilder {
    #[cfg(any(feature = "rustls", feature = "native-tls"))]
    let http = http.tls_certs_only([]);
    http
}

fn select_backend(http: ClientBuilder) -> ClientBuilder {
    #[cfg(feature = "rustls")]
    let http = http.tls_backend_rustls();
    #[cfg(all(not(feature = "rustls"), feature = "native-tls"))]
    let http = http.tls_backend_native();
    http
}

fn client_setup(base_source: &Sourced<String>, error: reqwest::Error) -> LocalConfigError {
    LocalConfigError::ClientSetup {
        setting: base_source.setting.into(),
        layer: base_source.layer,
        source: error.into(),
    }
}

#[cfg(any(feature = "rustls", feature = "native-tls"))]
fn invalid_certificate(cert: &Sourced<Vec<u8>>) -> LocalConfigError {
    LocalConfigError::InvalidCertificate {
        setting: cert.setting.into(),
        layer: cert.layer,
    }
}
