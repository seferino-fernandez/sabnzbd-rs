use crate::{
    AccessDeniedReason, Call, Credential, CredentialKind, CredentialResult, Error,
    LocalConfigError, VersionResult,
    redact::Redactor,
    transport::{DecodeError, Transport},
};
use reqwest::{Client, NoProxy, Proxy, header::HeaderValue};
use std::{cell::Cell, fmt, sync::Arc, time::Duration};
use url::{Host, SyntaxViolation, Url};

mod tls;
use tls::TlsSettings;

/// A builder setting paired with its provenance for local-config error attribution.
pub(crate) struct Sourced<T> {
    pub(crate) value: T,
    pub(crate) setting: &'static str,
    pub(crate) layer: &'static str,
}

impl<T> Sourced<T> {
    pub(crate) const fn builder(setting: &'static str, value: T) -> Self {
        Self {
            value,
            setting,
            layer: "builder",
        }
    }

    #[cfg(feature = "config")]
    pub(crate) const fn from_config(
        setting: &'static str,
        layer: crate::config::ConfigLayer,
        value: T,
    ) -> Self {
        Self {
            value,
            setting,
            layer: layer.label(),
        }
    }
}

/// An immutable client for one instance.
///
/// Clones share a credential. Each call opens its own HTTP connection.
///
/// # Cancel safety
///
/// Dropping the future of a call leaves the client usable. The request may already have reached
/// the instance and taken effect, so check the instance before repeating a call that changes
/// something.
#[derive(Clone)]
pub struct SabnzbdClient {
    pub(crate) transport: Arc<Transport>,
}

impl fmt::Debug for SabnzbdClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SabnzbdClient")
            .field("base_url", &self.transport.redacted_base_url())
            .field("credential_kind", &self.transport.credential_kind())
            .finish_non_exhaustive()
    }
}

impl SabnzbdClient {
    /// Creates a builder for a client of one instance with one credential.
    ///
    /// See [`SabnzbdClientBuilder`] for an example.
    pub fn builder(base_url: impl Into<String>, credential: Credential) -> SabnzbdClientBuilder {
        SabnzbdClientBuilder::from_sourced(
            Sourced::builder("base_url", base_url.into()),
            credential,
        )
    }

    /// Builds a client directly from a loaded [`Config`](crate::Config).
    ///
    /// # Errors
    /// Returns [`Error::LocalConfig`] when the configuration has no credential, when its
    /// certificate file cannot be read, or for any reason that [`SabnzbdClientBuilder::build`]
    /// gives.
    #[cfg(feature = "config")]
    pub fn from_config(config: &crate::Config) -> Result<Self, Error> {
        SabnzbdClientBuilder::try_from(config.clone())?.build()
    }

    /// Returns the kind of credential held by this client.
    pub fn credential_kind(&self) -> CredentialKind {
        self.transport.credential_kind()
    }

    /// Returns the instance's version string.
    ///
    /// Sends `version` without the key, so it can establish reachability before
    /// [`Self::check_credential`].
    ///
    /// # Errors
    /// Returns an [error common to every call](Error#errors-common-to-every-call).
    pub async fn version(&self) -> Result<VersionResult, Error> {
        self.transport
            .call(Call::Version)
            .decode("version", |root| {
                let version = root.text("version").map_err(DecodeError::InvalidField)?;
                Ok::<_, DecodeError>(VersionResult { version })
            })
            .await
    }

    /// Returns the kind of credential the instance recognizes in the held key.
    ///
    /// Sends `auth` with the held key. An incorrect key adds no warning to the instance log.
    ///
    /// # Errors
    /// Returns [`Error::AccessDenied`] with [`AccessDeniedReason::KeyIncorrect`] when the
    /// instance answers HTTP 200 with `badkey`. Any
    /// [error common to every call](Error#errors-common-to-every-call) can also be returned.
    #[doc(alias = "auth")]
    pub async fn check_credential(&self) -> Result<CredentialResult, Error> {
        self.transport
            .call(Call::CheckCredential)
            .decode("auth", |root| {
                let auth = root.field("auth").map_err(DecodeError::InvalidField)?;
                if auth.is_string("apikey") {
                    Ok(CredentialResult {
                        credential: CredentialKind::ApiKey,
                    })
                } else if auth.is_string("nzbkey") {
                    Ok(CredentialResult {
                        credential: CredentialKind::NzbKey,
                    })
                } else if auth.is_string("badkey") {
                    Err(DecodeError::AccessDenied(AccessDeniedReason::KeyIncorrect))
                } else {
                    Err(DecodeError::InvalidField("auth"))
                }
            })
            .await
    }
}

/// Settings used to build a [`SabnzbdClient`].
///
/// ```no_run
/// use sabnzbd_core::{Credential, Error, SabnzbdClient};
/// # async fn example(key: String) -> Result<(), Error> {
/// let client = SabnzbdClient::builder("http://localhost:8080", Credential::api_key(key))
///     .build()?;
/// let version = client.version().await?;
/// # Ok(())
/// # }
/// ```
#[must_use]
pub struct SabnzbdClientBuilder {
    base_url: Sourced<String>,
    credential: Credential,
    request_timeout: Duration,
    connect_timeout: Duration,
    product: Option<String>,
    tls: TlsSettings,
}

impl fmt::Debug for SabnzbdClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let base_url = Redactor::new(&self.credential).url(&self.base_url.value);
        f.debug_struct("SabnzbdClientBuilder")
            .field("base_url", &base_url)
            .field("credential", &self.credential)
            .field("request_timeout", &self.request_timeout)
            .field("connect_timeout", &self.connect_timeout)
            .field("product", &self.product)
            .field("has_trusted_certificate", &self.tls.trusted_pem.is_some())
            .field(
                "danger_accept_invalid_certificates",
                &self.tls.accept_invalid.as_ref().map(|s| s.value),
            )
            .finish()
    }
}

impl SabnzbdClientBuilder {
    pub(crate) const fn from_sourced(base_url: Sourced<String>, credential: Credential) -> Self {
        Self {
            base_url,
            credential,
            request_timeout: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(10),
            product: None,
            tls: TlsSettings {
                trusted_pem: None,
                accept_invalid: None,
            },
        }
    }

    #[cfg(feature = "config")]
    pub(crate) fn with_sourced_tls(
        mut self,
        trusted_pem: Option<Sourced<Vec<u8>>>,
        accept_invalid: Option<Sourced<bool>>,
    ) -> Self {
        self.tls.trusted_pem = trusted_pem;
        self.tls.accept_invalid = accept_invalid;
        self
    }

    /// Sets the whole-request timeout, which defaults to 30 seconds.
    ///
    /// [`Self::build`] refuses zero and accepts positive sub-second durations.
    pub const fn request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }
    /// Sets the connection timeout, which defaults to 10 seconds.
    ///
    /// [`Self::build`] refuses zero and accepts positive sub-second durations.
    pub const fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }
    /// Prepends a product such as `sabnzbd-cli/0.1.0` to the user agent.
    pub fn user_agent_product(mut self, product: impl Into<String>) -> Self {
        self.product = Some(product.into());
        self
    }

    /// Sets the certificates in the PEM as the only trusted roots.
    ///
    /// The generated `server.cert` covers the instance's own machine (localhost, its hostname
    /// and its addresses). Trusting it still requires a matching name. See the
    /// [TLS feature notes](crate#features) for platform test coverage.
    ///
    /// ```no_run
    /// use sabnzbd_core::{Credential, Error, SabnzbdClient};
    /// # async fn connect(base: &str, key: String, certificate: &[u8]) -> Result<(), Error> {
    /// let client = SabnzbdClient::builder(base, Credential::api_key(key))
    ///     .trusted_certificate_pem(certificate)
    ///     .build()?;
    /// let version = client.version().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn trusted_certificate_pem(mut self, bytes: impl AsRef<[u8]>) -> Self {
        self.tls.trusted_pem = Some(Sourced::builder(
            "trusted_certificate_pem",
            bytes.as_ref().to_vec(),
        ));
        self
    }

    /// Sets whether to accept invalid certificates.
    ///
    /// Enabling this disables verification of the peer's identity and allows an attacker to
    /// impersonate the instance.
    pub fn danger_accept_invalid_certificates(mut self, accept: bool) -> Self {
        self.tls.accept_invalid = Some(Sourced::builder(
            "danger_accept_invalid_certificates",
            accept,
        ));
        self
    }

    /// Builds the client without contacting the instance.
    ///
    /// # Examples
    /// ```
    /// use sabnzbd_core::{Credential, CredentialKind, Error, LocalConfigError, SabnzbdClient};
    ///
    /// # fn main() -> Result<(), Error> {
    /// let client = SabnzbdClient::builder("http://localhost:8080", Credential::api_key("key")).build()?;
    /// assert_eq!(client.credential_kind(), CredentialKind::ApiKey);
    ///
    /// let refused = SabnzbdClient::builder("localhost:8080", Credential::api_key("key")).build();
    /// assert!(matches!(
    ///     refused,
    ///     Err(Error::LocalConfig(LocalConfigError::InvalidBaseUrl { .. }))
    /// ));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`Error::LocalConfig`] with one of these causes:
    ///
    /// - [`LocalConfigError::InvalidBaseUrl`]: the URL cannot be parsed, is not HTTP or HTTPS,
    ///   or has user information, a query or a fragment.
    /// - [`LocalConfigError::EmptyKey`]: the key is blank.
    /// - [`LocalConfigError::InvalidValue`]: a timeout is zero, the user agent product is not a
    ///   valid header value, or the proxy variable for the URL's scheme is not a valid URL.
    /// - [`LocalConfigError::InvalidCertificate`]: the trusted PEM cannot be parsed, holds no
    ///   certificate, or holds one the TLS backend refuses.
    /// - [`LocalConfigError::TlsNotCompiled`]: neither TLS feature is enabled, and the URL is
    ///   HTTPS or a certificate setting was given, even one that accepts nothing extra.
    /// - [`LocalConfigError::ClientSetup`]: the HTTP client could not start, for example because
    ///   HTTPS needs trusted certificates and the system has none.
    pub fn build(self) -> Result<SabnzbdClient, Error> {
        self.build_with_env(&|var| std::env::var(var).ok())
    }

    pub(crate) fn build_with_env(
        self,
        env: &impl Fn(&str) -> Option<String>,
    ) -> Result<SabnzbdClient, Error> {
        let base = parse_base(&self.base_url)?;
        self.tls.require_backend(&base, &self.base_url)?;
        if self.credential.expose().trim().is_empty() {
            let setting = match self.credential.kind() {
                CredentialKind::ApiKey => "api_key",
                CredentialKind::NzbKey => "nzb_key",
            };
            return Err(LocalConfigError::EmptyKey {
                layer: "builder",
                setting: setting.into(),
            }
            .into());
        }
        if self.request_timeout.is_zero() {
            return Err(invalid_value("request_timeout", "builder").into());
        }
        if self.connect_timeout.is_zero() {
            return Err(invalid_value("connect_timeout", "builder").into());
        }
        let mut endpoint = base.clone();
        endpoint
            .path_segments_mut()
            .map_err(|()| invalid_base(&self.base_url))?
            .pop_if_empty()
            .push("api");
        let core_product = concat!("sabnzbd-rs/", env!("CARGO_PKG_VERSION"));
        let agent = self.product.map_or_else(
            || core_product.to_owned(),
            |product| format!("{product} {core_product}"),
        );
        let header = HeaderValue::from_str(&agent)
            .map_err(|_invalid| invalid_value("user_agent_product", "builder"))?;
        let mut http = Client::builder()
            .user_agent(header)
            .timeout(self.request_timeout)
            .connect_timeout(self.connect_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            // SABnzbd 5.2 closes a connection after 5 idle seconds, and right after an HTTP 500
            // without announcing it. A call sent on a closing connection fails, so never reuse one.
            .pool_max_idle_per_host(0)
            .gzip(true)
            .no_deflate()
            .no_brotli()
            .no_zstd()
            .no_proxy();
        if let Some(proxy) = proxy_for(&base, env)? {
            // The proxy's own address can use HTTPS.
            http = http.proxy(proxy);
        } else if base.scheme() == "http" {
            http = tls::without_platform_roots(http);
        }
        let http = self.tls.build_http(http, &self.base_url)?;
        Ok(SabnzbdClient {
            transport: Arc::new(Transport::new(base, endpoint, http, self.credential)),
        })
    }
}

fn invalid_value(setting: &str, layer: &'static str) -> LocalConfigError {
    LocalConfigError::InvalidValue {
        setting: setting.into(),
        layer,
    }
}

fn invalid_base(base_url: &Sourced<String>) -> LocalConfigError {
    LocalConfigError::InvalidBaseUrl {
        setting: base_url.setting.into(),
        layer: base_url.layer,
    }
}

fn parse_base(base_url: &Sourced<String>) -> Result<Url, LocalConfigError> {
    // The parser normalizes even an explicitly empty user-info component away.
    let user_info = Cell::new(false);
    let mut base = Url::options()
        .syntax_violation_callback(Some(&|violation| {
            if violation == SyntaxViolation::EmbeddedCredentials {
                user_info.set(true);
            }
        }))
        .parse(&base_url.value)
        .map_err(|_invalid| invalid_base(base_url))?;
    if !matches!(base.scheme(), "http" | "https")
        || base.host().is_none()
        || base.query().is_some()
        || base.fragment().is_some()
        || user_info.get()
    {
        return Err(invalid_base(base_url));
    }
    let path = base.path().trim_end_matches('/');
    let prefix = path.strip_suffix("/api").unwrap_or(path).to_owned();
    base.set_path(&prefix);
    Ok(base)
}

fn proxy_for(
    base: &Url,
    env: &impl Fn(&str) -> Option<String>,
) -> Result<Option<Proxy>, LocalConfigError> {
    let loopback = match base.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Some(Host::Domain(name)) => {
            let host = name.trim_end_matches('.');
            host == "localhost" || host.ends_with(".localhost")
        }
        None => false,
    };
    if loopback {
        return Ok(None);
    }
    let var = if base.scheme() == "https" {
        "HTTPS_PROXY"
    } else {
        "HTTP_PROXY"
    };
    let Some(value) = env(var) else {
        return Ok(None);
    };
    if value.is_empty() {
        return Ok(None);
    }
    let proxy = Proxy::all(value).map_err(|_invalid| invalid_value(var, "environment"))?;
    Ok(Some(proxy.no_proxy(no_proxy_from_env(env))))
}

fn no_proxy_from_env(env: &impl Fn(&str) -> Option<String>) -> Option<NoProxy> {
    let raw = env("NO_PROXY").or_else(|| env("no_proxy"))?;
    Some(NoProxy::from_string(&raw).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _},
        net::TcpListener,
    };
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path},
    };

    fn version_reply() -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_string(r#"{"version":"5.1.3"}"#)
    }

    async fn version_proxy() -> MockServer {
        let proxy = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(version_reply())
            .expect(1)
            .mount(&proxy)
            .await;
        proxy
    }

    #[test]
    fn client_and_builder_debug_redact_credentials() {
        let builder = SabnzbdClient::builder(
            "http://localhost:8080",
            Credential::api_key("super-secret-key"),
        );
        let builder_debug = format!("{builder:?}");
        assert!(
            !builder_debug.contains("super-secret-key"),
            "{builder_debug}"
        );
        assert!(builder_debug.contains("********"), "{builder_debug}");

        let client = builder.build().unwrap();
        let client_debug = format!("{client:?}");
        assert!(!client_debug.contains("super-secret-key"), "{client_debug}");
        assert!(client_debug.contains("ApiKey"), "{client_debug}");
    }

    #[test]
    fn client_exposes_its_credential_kind() {
        let api = SabnzbdClient::builder("http://localhost:8080", Credential::api_key("key"))
            .build()
            .unwrap();
        let nzb = SabnzbdClient::builder("http://localhost:8080", Credential::nzb_key("key"))
            .build()
            .unwrap();
        assert_eq!(api.credential_kind(), CredentialKind::ApiKey);
        assert_eq!(nzb.credential_kind(), CredentialKind::NzbKey);
    }

    #[test]
    fn builder_refuses_invalid_addresses_and_blank_keys() {
        for url in [
            "not a url",
            "ftp://host",
            "http://",
            "https://host/?",
            "http://host/#",
            "http://held-key@host",
            "http://:held-key@host",
            "http://@host",
        ] {
            let Err(Error::LocalConfig(error @ LocalConfigError::InvalidBaseUrl { .. })) =
                SabnzbdClient::builder(url, Credential::api_key("key")).build()
            else {
                panic!("accepted or misclassified an invalid base URL");
            };
            assert!(!error.to_string().contains("held-key"));
        }
        for key in ["", " \n\t"] {
            assert!(matches!(
                SabnzbdClient::builder("http://localhost", Credential::nzb_key(key)).build(),
                Err(Error::LocalConfig(LocalConfigError::EmptyKey { .. }))
            ));
        }
    }

    #[test]
    fn builder_refuses_zero_timeouts() {
        let new_builder = || SabnzbdClient::builder("http://localhost", Credential::api_key("key"));
        for (name, builder) in [
            (
                "request_timeout",
                new_builder().request_timeout(Duration::ZERO),
            ),
            (
                "connect_timeout",
                new_builder().connect_timeout(Duration::ZERO),
            ),
        ] {
            let Err(error) = builder.build() else {
                panic!("builder accepted zero for {name}");
            };
            assert!(
                matches!(&error, Error::LocalConfig(LocalConfigError::InvalidValue { setting, layer: "builder", .. }) if setting == name),
                "{error:?}"
            );
        }
    }

    #[test]
    fn builder_accepts_positive_subsecond_timeouts() {
        let timeout = Duration::from_millis(500);
        SabnzbdClient::builder("http://localhost", Credential::api_key("key"))
            .request_timeout(timeout)
            .connect_timeout(timeout)
            .build()
            .unwrap();
    }

    #[tokio::test]
    async fn each_call_opens_its_own_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let client = SabnzbdClient::builder(url, Credential::api_key("key"))
            .request_timeout(Duration::from_secs(5))
            .build()
            .unwrap();

        // Answer once per connection and keep it open. A client that reuses the first connection
        // never gets its second answer.
        let instance = async {
            let mut connections = Vec::new();
            for _ in 0..2 {
                let (mut connection, _) = listener.accept().await.unwrap();
                assert_ne!(connection.read(&mut [0; 4096]).await.unwrap(), 0);
                let reply = b"HTTP/1.1 200 OK\r\nContent-Length: 19\r\n\r\n{\"version\":\"5.2.1\"}";
                connection.write_all(reply).await.unwrap();
                connections.push(connection);
            }
            connections
        };
        let calls = async {
            for _ in 0..2 {
                assert_eq!(client.version().await.unwrap().version, "5.2.1");
            }
        };
        let ((), _connections) = tokio::join!(calls, instance);
    }

    #[tokio::test]
    async fn loopback_bypasses_the_environment_proxy() {
        let proxy = version_proxy().await;
        let local = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api"))
            .and(header(
                "user-agent",
                concat!("sabnzbd-rs/", env!("CARGO_PKG_VERSION")),
            ))
            .respond_with(version_reply())
            .expect(2)
            .mount(&local)
            .await;

        let proxy_uri = proxy.uri();
        let env = |var: &str| match var {
            "HTTP_PROXY" => Some(proxy_uri.clone()),
            "NO_PROXY" => Some("excluded.invalid".into()),
            _ => None,
        };
        let client_for = |url: &str| {
            SabnzbdClient::builder(url, Credential::nzb_key("test-key")).build_with_env(&env)
        };

        for url in [local.uri(), local.uri().replace("127.0.0.1", "localhost")] {
            assert_eq!(
                client_for(&url).unwrap().version().await.unwrap().version,
                "5.1.3"
            );
        }
        assert_eq!(
            client_for("http://instance.invalid")
                .unwrap()
                .version()
                .await
                .unwrap()
                .version,
            "5.1.3"
        );
        let direct = client_for("http://excluded.invalid")
            .unwrap()
            .version()
            .await
            .unwrap_err();
        assert!(matches!(&direct, Error::Transport(error) if error.is_connect()));
        assert!(!direct.outcome_unknown());
    }

    #[tokio::test]
    async fn lowercase_no_proxy_applies_when_uppercase_is_unset() {
        let proxy = version_proxy().await;
        let proxy_uri = proxy.uri();
        let lowercase_env = |var: &str| match var {
            "HTTP_PROXY" => Some(proxy_uri.clone()),
            "no_proxy" => Some("excluded.invalid".into()),
            _ => None,
        };
        let direct = SabnzbdClient::builder("http://excluded.invalid", Credential::nzb_key("key"))
            .build_with_env(&lowercase_env)
            .unwrap()
            .version()
            .await
            .unwrap_err();
        assert!(matches!(&direct, Error::Transport(error) if error.is_connect()));

        let precedence_env = |var: &str| match var {
            "HTTP_PROXY" => Some(proxy_uri.clone()),
            "NO_PROXY" => Some("other.invalid".into()),
            "no_proxy" => Some("excluded.invalid".into()),
            _ => None,
        };
        assert_eq!(
            SabnzbdClient::builder("http://excluded.invalid", Credential::nzb_key("key"))
                .build_with_env(&precedence_env)
                .unwrap()
                .version()
                .await
                .unwrap()
                .version,
            "5.1.3"
        );
    }

    #[test]
    fn invalid_proxy_url_names_the_environment_variable() {
        let env = |var: &str| (var == "HTTP_PROXY").then(|| "://bad-proxy".into());
        let err = SabnzbdClient::builder("http://instance.invalid", Credential::api_key("key"))
            .build_with_env(&env)
            .err()
            .unwrap();
        assert!(
            matches!(
                err,
                Error::LocalConfig(LocalConfigError::InvalidValue {
                    ref setting,
                    layer: "environment",
                    ..
                }) if setting == "HTTP_PROXY"
            ),
            "{err:?}"
        );
    }
}

#[cfg(all(test, feature = "config"))]
mod config_tests {
    use super::*;
    use crate::{Config, ConfigOverrides, env::MapEnv};

    #[test]
    fn loaded_config_carries_timeouts_certificate_and_accept_invalid_to_builder() {
        let dir = tempfile::tempdir().unwrap();
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()])
            .unwrap()
            .cert
            .pem();
        let cert_path = dir.path().join("trusted.pem");
        std::fs::write(&cert_path, &cert).unwrap();
        let path = dir.path().join("config.toml");
        let document = format!(
            "nzb_key='submission-key'\n[http]\nrequest_timeout_secs=19\nconnect_timeout_secs=4\nca_cert_file={cert_path:?}"
        );
        std::fs::write(&path, document).unwrap();
        let env = MapEnv::new().with("SABNZBD_HTTP_DANGER_ACCEPT_INVALID_CERTS", "yes");
        let config = Config::load_with_env(Some(&path), &ConfigOverrides::default(), &env).unwrap();
        let builder = SabnzbdClientBuilder::try_from(config).unwrap();
        assert_eq!(builder.credential.kind(), CredentialKind::NzbKey);
        assert_eq!(builder.request_timeout, Duration::from_secs(19));
        assert_eq!(builder.connect_timeout, Duration::from_secs(4));
        assert_eq!(
            builder.tls.trusted_pem.as_ref().map(|s| s.value.as_slice()),
            Some(cert.as_bytes())
        );
        assert_eq!(
            builder.tls.accept_invalid.as_ref().map(|s| s.value),
            Some(true)
        );
    }

    #[test]
    fn from_config_builds_client_directly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "nzb_key='submission-key'\n").unwrap();
        let config =
            Config::load_with_env(Some(&path), &ConfigOverrides::default(), &MapEnv::new())
                .unwrap();
        let client = SabnzbdClient::from_config(&config).unwrap();
        assert_eq!(client.credential_kind(), CredentialKind::NzbKey);
    }

    #[cfg(any(feature = "rustls", feature = "native-tls"))]
    #[test]
    fn builder_setters_update_only_their_own_provenance() {
        let dir = tempfile::tempdir().unwrap();
        let cert_path = dir.path().join("bad.pem");
        std::fs::write(&cert_path, "not valid pem").unwrap();
        let path = dir.path().join("config.toml");
        let document = format!("api_key='key'\n[http]\nca_cert_file={cert_path:?}");
        std::fs::write(&path, document).unwrap();
        let overrides = ConfigOverrides {
            base_url: Some("not a url".into()),
            ..ConfigOverrides::default()
        };
        let invalid_url_config =
            Config::load_with_env(Some(&path), &overrides, &MapEnv::new()).unwrap();
        let url_err = SabnzbdClientBuilder::try_from(invalid_url_config)
            .unwrap()
            .trusted_certificate_pem(b"also invalid")
            .build()
            .err()
            .unwrap();
        assert!(
            matches!(
                url_err,
                Error::LocalConfig(LocalConfigError::InvalidBaseUrl {
                    ref setting,
                    layer: "flag",
                    ..
                }) if setting == "base_url"
            ),
            "{url_err:?}"
        );

        let valid_url_config =
            Config::load_with_env(Some(&path), &ConfigOverrides::default(), &MapEnv::new())
                .unwrap();
        // Calling another setter preserves http.ca_cert_file's "file" provenance.
        let file_cert_err = SabnzbdClientBuilder::try_from(valid_url_config.clone())
            .unwrap()
            .danger_accept_invalid_certificates(true)
            .build()
            .err()
            .unwrap();
        assert!(
            matches!(
                file_cert_err,
                Error::LocalConfig(LocalConfigError::InvalidCertificate {
                    ref setting,
                    layer: "file",
                    ..
                }) if setting == "http.ca_cert_file"
            ),
            "{file_cert_err:?}"
        );

        // Overriding trusted_certificate_pem replaces only its own provenance with "builder".
        let builder_cert_err = SabnzbdClientBuilder::try_from(valid_url_config)
            .unwrap()
            .trusted_certificate_pem(b"also invalid")
            .build()
            .err()
            .unwrap();
        assert!(
            matches!(
                builder_cert_err,
                Error::LocalConfig(LocalConfigError::InvalidCertificate {
                    ref setting,
                    layer: "builder",
                    ..
                }) if setting == "trusted_certificate_pem"
            ),
            "{builder_cert_err:?}"
        );
    }

    #[cfg(not(any(feature = "rustls", feature = "native-tls")))]
    #[test]
    fn no_tls_accept_invalid_provenance_tracks_config_and_builder_override() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "api_key='key'\n").unwrap();
        let env = MapEnv::new().with("SABNZBD_HTTP_DANGER_ACCEPT_INVALID_CERTS", "true");
        let config = Config::load_with_env(Some(&path), &ConfigOverrides::default(), &env).unwrap();

        let env_err = SabnzbdClientBuilder::try_from(config.clone())
            .unwrap()
            .build()
            .err()
            .unwrap();
        assert!(
            matches!(
                env_err,
                Error::LocalConfig(LocalConfigError::TlsNotCompiled {
                    ref setting,
                    layer: "environment",
                    ..
                }) if setting == "http.danger_accept_invalid_certs"
            ),
            "{env_err:?}"
        );

        let builder_err = SabnzbdClientBuilder::try_from(config)
            .unwrap()
            .danger_accept_invalid_certificates(false)
            .build()
            .err()
            .unwrap();
        assert!(
            matches!(
                builder_err,
                Error::LocalConfig(LocalConfigError::TlsNotCompiled {
                    ref setting,
                    layer: "builder",
                    ..
                }) if setting == "danger_accept_invalid_certificates"
            ),
            "{builder_err:?}"
        );
    }
}
