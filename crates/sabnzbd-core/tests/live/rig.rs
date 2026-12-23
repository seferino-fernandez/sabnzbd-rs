use sabnzbd_core::{Credential, NzbUpload, SabnzbdClient, SabnzbdClientBuilder};
use std::{
    env,
    error::Error,
    fs,
    net::SocketAddr,
    path::{Component, Path, PathBuf},
    time::Duration,
};

pub(super) type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub(super) enum Stage {
    Http,
    Https,
}

pub(super) struct Rig {
    dir: PathBuf,
    address: SocketAddr,
    marker: String,
    stage: Stage,
    api_credential: Option<Credential>,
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
            api_credential: None,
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

    pub(super) fn set_api_credential(&mut self, credential: Credential) {
        self.api_credential = Some(credential);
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
        let config = fs::read_to_string(self.dir.join("config/sabnzbd.ini"))?;
        let key = config
            .lines()
            .find_map(|line| line.strip_prefix("nzb_key = "))
            .filter(|key| !key.trim().is_empty())
            .ok_or("the live rig has no NZB key")?;
        Ok(SabnzbdClient::builder(
            base,
            Credential::nzb_key(key.trim()),
        ))
    }

    pub(super) fn upload(&self, source: &str, file_name: &str) -> Result<NzbUpload> {
        Ok(NzbUpload::new(
            file_name,
            fs::read(self.dir.join("nzb").join(source))?,
        )?)
    }

    pub(super) fn instance_log_path(&self) -> PathBuf {
        self.dir.join("config/logs/sabnzbd.log")
    }

    /// Inspect a job's path through the disposable instance's bind mount.
    pub(super) fn job_path_exists(&self, path: &str) -> Result<bool> {
        let relative = Path::new(path).strip_prefix("/config/Downloads")?;
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err("expected a job path under the rig's Downloads folder".into());
        }
        Ok(self
            .dir
            .join("config/Downloads")
            .join(relative)
            .try_exists()?)
    }

    /// Make the scripts mounted by Compose visible on the disposable instance.
    pub(super) async fn enable_scripts(&self) -> Result<()> {
        self.set_misc("script_dir", "/scripts", &serde_json::json!("/scripts"))
            .await
    }

    /// Configure an enabled local feed so a manual read produces a log entry.
    pub(super) async fn enable_feed(&self) -> Result<()> {
        let body = self
            .set_config(&[
                ("section", "rss"),
                ("name", "live-feed"),
                ("uri", "http://fakenews:8000/nzb/feed.xml"),
                ("enable", "1"),
            ])
            .await?;
        if body
            .pointer("/config/rss/0/name")
            .and_then(serde_json::Value::as_str)
            != Some("live-feed")
        {
            return Err("the rig did not accept its RSS feed".into());
        }
        Ok(())
    }

    /// Watch the fixture mount and disable periodic scans.
    pub(super) async fn watch_nzb_fixtures(&self) -> Result<()> {
        self.set_misc("dirscan_speed", "0", &serde_json::json!(0))
            .await?;
        self.set_misc("dirscan_dir", "/nzb", &serde_json::json!("/nzb"))
            .await
    }

    /// Cap unpaginated wire requests at one job to exercise the client's override.
    pub(super) async fn cap_history(&self) -> Result<()> {
        self.set_misc("history_limit", "1", &serde_json::json!(1))
            .await
    }

    /// Connect the disposable instance to the rig's isolated news server.
    pub(super) async fn enable_news_server(&self) -> Result<()> {
        let body = self
            .set_config(&[
                ("section", "servers"),
                ("name", "fakenews"),
                ("host", "fakenews"),
                ("port", "1119"),
                ("connections", "2"),
                ("ssl", "0"),
                ("enable", "1"),
            ])
            .await?;
        if body
            .pointer("/config/servers/0/host")
            .and_then(serde_json::Value::as_str)
            != Some("fakenews")
        {
            return Err("the rig did not accept its news server".into());
        }
        Ok(())
    }

    /// Store a password the isolated news server rejects. A test that
    /// selects it can distinguish lookup from anonymous access.
    pub(super) async fn configure_test_password(&self) -> Result<()> {
        let body = self
            .set_config(&[
                ("section", "servers"),
                ("name", "saved-password-test"),
                ("host", "fakenews"),
                ("port", "1119"),
                ("enable", "0"),
                ("username", "rig-user"),
                ("password", "wrong"),
            ])
            .await?;
        if body
            .pointer("/config/servers/0/name")
            .and_then(serde_json::Value::as_str)
            != Some("saved-password-test")
        {
            return Err("the rig did not store a configuration for the saved password test".into());
        }
        Ok(())
    }

    async fn set_misc(
        &self,
        keyword: &str,
        value: &str,
        expected: &serde_json::Value,
    ) -> Result<()> {
        let body = self
            .set_config(&[("section", "misc"), ("keyword", keyword), ("value", value)])
            .await?;
        if body
            .pointer("/config/misc")
            .and_then(|misc| misc.get(keyword))
            != Some(expected)
        {
            return Err(format!("the rig did not accept {keyword}").into());
        }
        Ok(())
    }

    async fn set_config(&self, fields: &[(&str, &str)]) -> Result<serde_json::Value> {
        let (base, credential) = self.verified_instance().await?;
        let mut form = vec![
            ("mode", "set_config"),
            ("output", "json"),
            ("apikey", credential.expose()),
        ];
        form.extend_from_slice(fields);
        let response = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()?
            .post(format!("{base}/api"))
            .form(&form)
            .send()
            .await?
            .error_for_status()?;
        Ok(serde_json::from_slice(&response.bytes().await?)?)
    }

    pub(super) async fn verified_instance(&self) -> Result<(String, Credential)> {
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
        if let Some(credential) = &self.api_credential {
            return Ok((base, credential.clone()));
        }
        let key = fs::read_to_string(self.dir.join("api-key"))?;
        Ok((base, Credential::api_key(key.trim())))
    }
}
