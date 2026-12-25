use sabnzbd_core::{Credential, NzbUpload, SabnzbdClient, SabnzbdClientBuilder};
use std::{env, error::Error, fs, net::SocketAddr, path::PathBuf, time::Duration};
use tokio::time::{sleep, timeout};

pub(super) type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// A client for the current API key, and the rig it talks to.
pub(super) struct Live<'a> {
    pub(super) rig: &'a Rig,
    pub(super) client: SabnzbdClient,
}

impl<'a> Live<'a> {
    pub(super) async fn connect(rig: &'a Rig) -> Result<Self> {
        let client = rig.builder().await?.build()?;
        Ok(Self { rig, client })
    }
}

/// Repeats `probe` until it returns a value. Its error is the state to report when time runs out.
pub(super) async fn wait_for<T>(
    target: &str,
    mut probe: impl AsyncFnMut() -> Result<std::result::Result<T, String>>,
) -> Result<T> {
    const LIMIT: Duration = Duration::from_secs(60);
    let mut last = String::new();
    let waited = timeout(LIMIT, async {
        loop {
            match probe().await? {
                Ok(value) => return Ok(value),
                Err(state) => last = state,
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    match waited {
        Ok(result) => result,
        Err(_elapsed) => {
            Err(format!("timed out after {LIMIT:?} waiting for {target}: {last}").into())
        }
    }
}

pub(super) enum Stage {
    Http,
    Https,
}

pub(super) struct Rig {
    dir: PathBuf,
    address: SocketAddr,
    marker: String,
    stage: Stage,
}

impl Rig {
    pub(super) fn load(stage: Stage) -> Result<Self> {
        let dir = PathBuf::from(env::var_os("SABNZBD_LIVE_STATE").ok_or("run just integration")?);
        let file = match stage {
            Stage::Http => "http-address",
            Stage::Https => "https-address",
        };
        Ok(Self {
            address: fs::read_to_string(dir.join(file))?.trim().parse()?,
            marker: fs::read_to_string(dir.join("marker"))?,
            dir,
            stage,
        })
    }

    pub(super) fn with_address(mut self, address: SocketAddr) -> Self {
        self.address = address;
        self
    }

    pub(super) fn with_missing_marker(mut self) -> Self {
        self.marker.push('0');
        self
    }

    pub(super) fn certificate(&self) -> Result<Vec<u8>> {
        Ok(fs::read(self.dir.join("config/admin/server.cert"))?)
    }

    /// Verify the unauthenticated marker on the selected listener before releasing a builder.
    pub(super) async fn builder(&self) -> Result<SabnzbdClientBuilder> {
        let (base, credential) = self.verified_instance().await?;
        Ok(SabnzbdClient::builder(base, credential))
    }

    pub(super) async fn builder_for_credential(
        &self,
        credential: Credential,
    ) -> Result<SabnzbdClientBuilder> {
        let (base, _) = self.verified_instance().await?;
        Ok(SabnzbdClient::builder(base, credential))
    }

    pub(super) async fn nzb_key_builder(&self) -> Result<SabnzbdClientBuilder> {
        let (base, _) = self.verified_instance().await?;
        let key = self.current_key("nzb_key")?;
        Ok(SabnzbdClient::builder(base, Credential::nzb_key(key)))
    }

    /// Reads a key from the instance's own configuration, which it saves before it answers a call
    /// that replaces the key.
    fn current_key(&self, name: &str) -> Result<String> {
        let config = fs::read_to_string(self.dir.join("config/sabnzbd.ini"))?;
        let key = config
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(" = "))
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .ok_or_else(|| format!("the live rig has no {name}"))?;
        Ok(key.to_owned())
    }

    pub(super) fn upload(&self, source: &str, file_name: &str) -> Result<NzbUpload> {
        Ok(NzbUpload::new(
            file_name,
            fs::read(self.dir.join("nzb").join(source))?,
        )?)
    }

    async fn verified_instance(&self) -> Result<(String, Credential)> {
        if !self.address.ip().is_loopback() {
            return Err("live suite requires a loopback address".into());
        }
        if self.marker.is_empty() || !self.marker.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid rig marker".into());
        }
        let probe = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5));
        let (scheme, probe) = match self.stage {
            Stage::Http => ("http", probe),
            #[cfg(any(feature = "rustls", feature = "native-tls"))]
            Stage::Https => (
                "https",
                probe.tls_certs_only(reqwest::Certificate::from_pem_bundle(&self.certificate()?)?),
            ),
            #[cfg(not(any(feature = "rustls", feature = "native-tls")))]
            Stage::Https => return Err("live HTTPS stage requires a TLS backend".into()),
        };
        let base = format!("{scheme}://{}", self.address);
        let reply = probe
            .build()?
            .get(format!("{base}/static/live-{}.txt", self.marker))
            .send()
            .await?;
        if reply.status() != reqwest::StatusCode::OK || reply.text().await? != self.marker {
            return Err("listener did not serve this rig's marker".into());
        }
        Ok((base, Credential::api_key(self.current_key("api_key")?)))
    }
}
