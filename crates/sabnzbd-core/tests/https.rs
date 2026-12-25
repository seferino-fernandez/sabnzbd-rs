//! Exercise the public TLS settings and a real loopback TLS handshake.

use sabnzbd_core::{Credential, Error, LocalConfigError, SabnzbdClient, SabnzbdClientBuilder};

fn builder(url: &str) -> SabnzbdClientBuilder {
    SabnzbdClient::builder(url, Credential::api_key("test-key"))
}

#[cfg(not(any(feature = "rustls", feature = "native-tls")))]
#[test]
fn no_tls_refuses_https_and_each_certificate_setting() {
    let plain = "http://localhost:8080";
    builder(plain).build().unwrap();

    for (builder, setting) in [
        (builder("https://localhost:8080"), "base_url"),
        (
            builder(plain).trusted_certificate_pem([]),
            "trusted_certificate_pem",
        ),
        (
            builder(plain).danger_accept_invalid_certificates(true),
            "danger_accept_invalid_certificates",
        ),
        (
            builder(plain).danger_accept_invalid_certificates(false),
            "danger_accept_invalid_certificates",
        ),
    ] {
        let error = builder.build().err().unwrap();
        assert_eq!(
            error.to_string(),
            format!("builder setting {setting}: https requires rustls or native-tls")
        );
        assert!(matches!(
            error,
            Error::LocalConfig(LocalConfigError::TlsNotCompiled { .. })
        ));
    }
}

#[cfg(any(feature = "rustls", feature = "native-tls"))]
#[test]
fn invalid_or_empty_certificate_bundles_are_refused() {
    let builder = || builder("https://localhost:8080");
    for pem in [
        "",
        "not PEM",
        "-----BEGIN PRIVATE KEY-----\nYWJj\n-----END PRIVATE KEY-----\n",
        "-----BEGIN CERTIFICATE-----\n!\n-----END CERTIFICATE-----\n",
        "-----BEGIN CERTIFICATE-----\nYWJj\n-----END CERTIFICATE-----\n",
    ] {
        for accept in [false, true] {
            let result = builder()
                .trusted_certificate_pem(pem)
                .danger_accept_invalid_certificates(accept)
                .build();
            assert!(matches!(
                result,
                Err(Error::LocalConfig(LocalConfigError::InvalidCertificate {
                    setting,
                    layer: "builder",
                    ..
                })) if setting == "trusted_certificate_pem"
            ));
        }
    }
}

#[cfg(any(feature = "rustls", feature = "native-tls"))]
#[test]
fn accepting_invalid_certificates_warns_once_per_successful_build() {
    use std::sync::Arc;

    let file = tempfile::NamedTempFile::new().unwrap();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .without_time()
        .with_ansi(false)
        .with_writer(Arc::new(file.as_file().try_clone().unwrap()))
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let url = "https://localhost:8080";
        builder(url).build().unwrap();
        builder(url)
            .danger_accept_invalid_certificates(false)
            .build()
            .unwrap();
        builder(url)
            .danger_accept_invalid_certificates(true)
            .build()
            .unwrap();
        builder(url)
            .danger_accept_invalid_certificates(true)
            .trusted_certificate_pem([])
            .build()
            .unwrap_err();
    });
    let logs = std::fs::read_to_string(file.path()).unwrap();
    let message = "SABnzbd client accepts invalid TLS certificates";
    assert_eq!(
        logs.lines().filter(|line| line.contains(message)).count(),
        1,
        "{logs}"
    );
    assert!(
        logs.lines()
            .any(|line| line.contains("WARN") && line.contains(message))
    );
}

#[cfg(all(target_os = "linux", any(feature = "rustls", feature = "native-tls")))]
mod linux {
    use super::{Error, builder};
    use rcgen::{
        BasicConstraints, Certificate, CertificateParams, CertifiedKey, DnType, IsCa, Issuer,
        KeyPair, generate_simple_self_signed,
    };
    use std::{
        error::Error as _,
        process::{Command, Output},
        sync::Arc,
        time::Duration,
    };
    use tokio::{
        io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
        net::TcpListener,
    };
    use tokio_rustls::{
        TlsAcceptor,
        rustls::{ServerConfig, crypto::aws_lc_rs},
    };

    /// On Linux, both backends load `SSL_CERT_FILE` as a platform trust source.
    /// This override does not configure the macOS or Windows system trust stores.
    /// The live suite's HTTPS stage tracks live certificate coverage.
    #[tokio::test]
    async fn supplied_bundle_excludes_platform_roots() {
        const CHILD_URL: &str = "SABNZBD_TEST_PLATFORM_ROOT_URL";
        if let Ok(url) = std::env::var(CHILD_URL) {
            assert_eq!(
                builder(&url)
                    .build()
                    .unwrap()
                    .version()
                    .await
                    .unwrap()
                    .version,
                "5.1.3"
            );

            let (unrelated, _) = test_ca("Unrelated test root").unwrap();
            let error = builder(&url)
                .trusted_certificate_pem(unrelated.pem())
                .build()
                .unwrap()
                .version()
                .await
                .expect_err("the supplied bundle excludes the platform root that signed the server certificate");
            assert!(matches!(&error, Error::Transport(detail) if detail.is_connect()));
            return;
        }

        let (platform_root, issuer) = test_ca("Platform test root").unwrap();
        let root_file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(root_file.path(), platform_root.pem()).unwrap();
        let empty_root_dir = tempfile::tempdir().unwrap();

        let server_key = KeyPair::generate().unwrap();
        let server_cert = CertificateParams::new(vec!["127.0.0.1".into()])
            .unwrap()
            .signed_by(&server_key, &issuer)
            .unwrap();
        let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![server_cert.der().clone()], server_key.into())
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://{}/", listener.local_addr().unwrap());

        let server = tokio::spawn(serve_platform_trust_checks(listener, acceptor));

        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                "linux::supplied_bundle_excludes_platform_roots",
                "--nocapture",
            ])
            .env(CHILD_URL, url)
            .env("SSL_CERT_FILE", root_file.path())
            .env("SSL_CERT_DIR", empty_root_dir.path());
        let output = tokio::task::spawn_blocking(move || child.output().unwrap())
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "TLS child failed: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        assert_one_test_ran(&output);
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .expect("both requests reached the loopback server")
            .unwrap()
            .unwrap();
    }

    /// A minimal container image has no platform trust store.
    #[test]
    fn plain_http_needs_no_platform_roots() {
        const CHILD: &str = "SABNZBD_TEST_NO_PLATFORM_ROOTS";
        if std::env::var_os(CHILD).is_some() {
            #[cfg(feature = "rustls")]
            {
                let Err(Error::LocalConfig(error)) = builder("https://localhost:8080").build()
                else {
                    panic!("rustls needs platform roots");
                };
                assert_eq!(
                    error.to_string(),
                    "builder setting base_url: could not set up the http client"
                );
                assert!(error.source().is_some());
            }
            builder("http://localhost:8080").build().unwrap();
            return;
        }
        let empty = tempfile::tempdir().unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "linux::plain_http_needs_no_platform_roots",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("SSL_CERT_FILE", empty.path().join("missing.pem"))
            .env("SSL_CERT_DIR", empty.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_one_test_ran(&output);
    }

    /// A test name that matches nothing also succeeds.
    fn assert_one_test_ran(child: &Output) {
        let stdout = String::from_utf8_lossy(&child.stdout);
        assert!(stdout.contains("1 passed"), "{stdout}");
    }

    fn test_ca(name: &str) -> Result<(Certificate, Issuer<'static, KeyPair>), rcgen::Error> {
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.distinguished_name.push(DnType::CommonName, name);
        let key = KeyPair::generate()?;
        let cert = params.self_signed(&key)?;
        Ok((cert, Issuer::new(params, key)))
    }

    async fn serve_platform_trust_checks(
        listener: TcpListener,
        acceptor: TlsAcceptor,
    ) -> std::io::Result<()> {
        for _ in 0..2 {
            let (stream, _) = listener.accept().await?;
            // Reply on either successful handshake so merged roots let the
            // second request succeed and trip the client's assertion.
            if let Ok(stream) = acceptor.accept(stream).await {
                reply_with_captured_version(BufReader::new(stream)).await?;
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn https_trusts_the_supplied_bundle_or_an_explicit_opt_out() {
        let CertifiedKey { cert, signing_key } =
            generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
        let mut other = CertificateParams::new(vec!["unrelated.test".into()]).unwrap();
        other
            .distinguished_name
            .push(DnType::CommonName, "unrelated.test");
        let other_pem = other
            .self_signed(&KeyPair::generate().unwrap())
            .unwrap()
            .pem();
        let bundle = format!("{other_pem}{}", cert.pem());
        let config = ServerConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], signing_key.into())
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://{}/", listener.local_addr().unwrap());
        let wrong_name = url.replace("127.0.0.1", "localhost");

        let server = tokio::spawn(serve(listener, acceptor));

        for (refused, address) in [
            (builder(&url), &url),
            (builder(&url).trusted_certificate_pem(other_pem), &url),
            (
                builder(&wrong_name).trusted_certificate_pem(&bundle),
                &wrong_name,
            ),
        ] {
            let error = refused.build().unwrap().version().await.unwrap_err();
            assert!(matches!(&error, Error::Transport(detail) if detail.is_connect()));
            assert!(!error.outcome_unknown());
            assert_eq!(
                error.to_string(),
                format!("connection failed for {address}")
            );
            let mut cause = error.source().unwrap();
            while let Some(source) = cause.source() {
                cause = source;
            }
            let backend_diagnostic = if cfg!(feature = "rustls") {
                "invalid peer certificate"
            } else {
                "certificate verify failed"
            };
            assert!(cause.to_string().contains(backend_diagnostic), "{cause}");
        }

        for trusted in [
            builder(&url).trusted_certificate_pem(bundle),
            builder(&url).danger_accept_invalid_certificates(true),
        ] {
            assert_eq!(
                trusted.build().unwrap().version().await.unwrap().version,
                "5.1.3"
            );
        }
        server.await.unwrap().unwrap();
    }

    async fn serve(listener: TcpListener, acceptor: TlsAcceptor) -> std::io::Result<()> {
        for should_connect in [false, false, false, true, true] {
            let (stream, _) = listener.accept().await?;
            let handshake = acceptor.accept(stream).await;
            if should_connect {
                reply_with_captured_version(BufReader::new(handshake?)).await?;
            } else {
                assert!(
                    handshake.err().is_some(),
                    "unexpected TLS handshake success"
                );
            }
        }
        Ok(())
    }

    async fn reply_with_captured_version(
        mut stream: BufReader<tokio_rustls::server::TlsStream<tokio::net::TcpStream>>,
    ) -> std::io::Result<()> {
        let mut line = String::new();
        stream.read_line(&mut line).await?;
        assert_eq!(line, "POST /api HTTP/1.1\r\n");
        loop {
            line.clear();
            assert_ne!(stream.read_line(&mut line).await?, 0);
            if line == "\r\n" {
                break;
            }
        }
        let expected = b"mode=version&output=json";
        let mut request = [0; b"mode=version&output=json".len()];
        stream.read_exact(&mut request).await?;
        assert_eq!(&request, expected);

        let body = include_bytes!("../../../captures/00-fresh/01-version.json");
        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(headers.as_bytes()).await?;
        stream.write_all(body).await?;
        stream.shutdown().await
    }
}
