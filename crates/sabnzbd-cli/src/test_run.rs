//! Runs one command in process against a local server that gives a fixed reply.

use crate::{Io, Status, run_cli};
use sabnzbd_core::env::MapEnv;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

pub(crate) const STATUS: &str = r#"{"status": {
    "version": "5.1.3", "paused": false, "paused_all": false,
    "diskspace1": "1.00", "diskspacetotal1": "2.00", "diskspace2": "1.00", "diskspacetotal2": "2.00",
    "have_quota": true, "quota": "100 KB", "left_quota": "-110 KB",
    "cache_art": "0", "cache_size": "0 B", "have_warnings": "1", "uptime": "6m", "pid": 153,
    "active_lang": "en", "rtl": false, "confighelpuri": "", "windows": false, "macos": false,
    "power_options": false, "pp_pause_event": false, "cache_buster": "",
    "my_lcldata": "/config", "my_home": "", "webdir": "", "downloaddir": "", "completedir": "",
    "configfn": "", "loglevel": "1", "delayed_assembler": 0, "folders": ["Old job"],
    "warnings": [
        {"type": "WARNING", "text": "Disk full", "time": 1795384946, "origin": "disk.py1"}
    ],
    "pystone": 698583, "downloaddirspeed": 457.5, "dnslookup": true, "servers": []
}}"#;

pub(crate) struct Run {
    pub(crate) status: Status,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    /// The body of each request, in order.
    pub(crate) forms: Vec<String>,
}

pub(crate) async fn run(args: &[&str], reply: &str) -> Run {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(reply))
        .mount(&server)
        .await;
    let config = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/empty-config.toml");
    let env = MapEnv::new()
        .with("SABNZBD_CONFIG", config)
        .with("SABNZBD_BASE_URL", server.uri())
        .with("SABNZBD_API_KEY", "key")
        // Seven hours behind UTC, so that a time printed in UTC is noticed.
        .with("TZ", "MST7");
    let mut io = Io::in_memory();
    let status = run_cli(["sabnzbd"].iter().chain(args).copied(), &env, &mut io).await;
    let requests = server.received_requests().await.unwrap_or_default();
    Run {
        status,
        stdout: io.stdout_text(),
        stderr: io.stderr_text(),
        forms: requests
            .iter()
            .map(|request| String::from_utf8_lossy(&request.body).into_owned())
            .collect(),
    }
}

/// What a command prints in one format when it succeeds without a warning.
pub(crate) async fn printed(args: &[&str], format: &str, reply: &str) -> String {
    let args: Vec<&str> = args.iter().copied().chain(["--output", format]).collect();
    let run = run(&args, reply).await;
    assert_eq!(
        (run.status, run.stderr.as_str()),
        (Status::Success, ""),
        "{args:?}"
    );
    run.stdout
}
