use super::{
    rig::{Result, Rig},
    wait::{LOG_EVENT_TIMEOUT, RESTART_TIMEOUT, Timing, wait_for},
};
use sabnzbd_core::{CategoryName, Error, SabnzbdClient};
use std::{
    error::Error as StdError,
    fs::{self, File},
    future::Future,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    time::Duration,
};

const STARTUP: &str = "Starting SABnzbd.py-";
const RESPAWNING: &str = "Re-spawning";

pub(super) async fn reads_log(client: &SabnzbdClient) -> Result<()> {
    let log = client.instance().log().await?.log;
    assert!(log.starts_with("--------------------------------\nSABnzbd version: "));
    assert!(log.contains("api_key = <HASH>"));
    assert!(log.contains("nzb_key = <HASH>"));
    Ok(())
}

pub(super) async fn lists_categories(client: &SabnzbdClient) -> Result<()> {
    let categories = client.instance().categories().await?.categories;
    assert!(categories.contains(&CategoryName::Default));
    assert!(categories.contains(&CategoryName::Named("tv".into())));
    Ok(())
}

pub(super) async fn lists_scripts(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    rig.enable_scripts().await?;
    let scripts = client.instance().scripts().await?.scripts;
    assert_eq!(scripts, ["ok.sh", "sleep.sh"]);
    Ok(())
}

pub(super) async fn translates(client: &SabnzbdClient) -> Result<()> {
    assert_eq!(
        client
            .instance()
            .translate(&sabnzbd_core::input::NonBlank::new("Paused")?)
            .await?,
        "Paused"
    );
    Ok(())
}

pub(super) async fn pauses_post_processing(client: &SabnzbdClient) -> Result<()> {
    checks_log_event(
        client,
        "Pausing post-processing",
        client.instance().pause_post_processing(),
    )
    .await
}

pub(super) async fn resumes_post_processing(client: &SabnzbdClient) -> Result<()> {
    checks_log_event(
        client,
        "Resuming post-processing",
        client.instance().resume_post_processing(),
    )
    .await
}

pub(super) async fn reads_rss_feeds(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    rig.enable_feed().await?;
    checks_log_event(
        client,
        "Starting scheduled RSS read-out for \"live-feed\"",
        client.instance().read_rss_feeds(),
    )
    .await
}

pub(super) async fn scans_watched_folder(rig: &Rig, client: &SabnzbdClient) -> Result<()> {
    rig.watch_nzb_fixtures().await?;
    checks_log_event(
        client,
        "Trying to import /nzb/small.nzb",
        client.instance().scan_watched_folder(),
    )
    .await
}

pub(super) async fn resets_quota(client: &SabnzbdClient) -> Result<()> {
    checks_log_event(
        client,
        "Quota was reset to ",
        client.instance().reset_quota(),
    )
    .await
}

pub(super) async fn restarts(rig: &Rig) -> Result<()> {
    let client = lifecycle_client(rig).await?;
    checks_lifecycle(rig, async move { client.instance().restart().await })
        .await
        .map(drop)
}

pub(super) async fn restarts_with_queue_repair(rig: &Rig) -> Result<()> {
    let client = lifecycle_client(rig).await?;
    let log = checks_lifecycle(rig, async move {
        client.instance().restart_and_repair_queue().await
    })
    .await?;
    assert!(log.contains("Queue repair requested by API"));
    Ok(())
}

pub(super) async fn shuts_down(rig: &Rig) -> Result<()> {
    let client = lifecycle_client(rig).await?;
    checks_lifecycle(rig, async move {
        match client.instance().shut_down().await {
            // The server can exit before the relay delivers a response. The startup check
            // still has to prove that the shutdown took effect.
            Err(error @ Error::Transport(_)) if error.outcome_unknown() => Ok(()),
            result => result,
        }
    })
    .await
    .map(drop)
}

async fn lifecycle_client(rig: &Rig) -> Result<SabnzbdClient> {
    Ok(rig
        .builder()
        .await?
        .request_timeout(Duration::from_secs(5))
        .build()?)
}

async fn checks_log_event(
    client: &SabnzbdClient,
    event: &str,
    send: impl Future<Output = std::result::Result<(), Error>>,
) -> Result<()> {
    let instance = client.instance();
    let before = instance.log().await?.log;
    let mut cursor = LogCursor::default();
    cursor.advance(&before);
    send.await?;
    wait_for(
        &format!("the instance log to record {event}"),
        Timing::immediate(LOG_EVENT_TIMEOUT, Duration::from_millis(200)),
        false,
        async |received_log| {
            let log = instance.log().await?.log;
            *received_log = true;
            Ok(cursor.advance(&log).contains(event).then_some(()))
        },
        async |received_log| {
            if received_log {
                "no matching event in the new log entries".to_owned()
            } else {
                "no log reply received after the call".to_owned()
            }
        },
    )
    .await
}

async fn checks_lifecycle(
    rig: &Rig,
    send: impl Future<Output = std::result::Result<(), Error>>,
) -> Result<String> {
    let (base, credential) = rig.verified_instance().await?;
    let client_for_log = |url, key| {
        SabnzbdClient::builder(url, key)
            .request_timeout(Duration::from_secs(3))
            .build()
    };
    let before_log = client_for_log(base.clone(), credential.clone())?
        .instance()
        .log()
        .await?
        .log;
    let log_path = rig.instance_log_path();
    let mut offset = fs::metadata(&log_path)?.len();
    send.await
        .map_err(|error| format!("sending the lifecycle request failed: {error}"))?;

    // Use a fresh connection after startup. A pooled connection can outlive the server
    // on the far side of the relay.
    let client = client_for_log(base, credential)?;
    let instance = client.instance();
    // The relay can leave an HTTP request hanging while SABnzbd is offline.
    // The startup line follows HTTP bind, so wait for it on the rig's log volume.
    wait_for(
        "the rig to log a fresh SABnzbd startup",
        Timing::delayed(RESTART_TIMEOUT, Duration::from_secs(1)),
        RestartObservation::default(),
        async |observed| {
            let entries = read_appended_log(&log_path, &mut offset)?;
            observed.respawning |= entries.contains(RESPAWNING);
            observed.started |= entries.contains(STARTUP);
            if !observed.started {
                return Ok(None);
            }
            match instance.log().await {
                Ok(log) => Ok(Some(log.log)),
                Err(error) if connection_refused(&error) => Ok(None),
                Err(error) => Err(format!("reading the log after startup failed: {error}").into()),
            }
        },
        async |observed| {
            let latest = instance.log().await.map(|result| result.log);
            describe_restart(&before_log, &latest, &observed)
        },
    )
    .await
}

#[derive(Default)]
struct RestartObservation {
    respawning: bool,
    started: bool,
}

fn read_appended_log(path: &Path, offset: &mut u64) -> io::Result<String> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error),
    };
    if file.metadata()?.len() < *offset {
        *offset = 0;
    }
    file.seek(SeekFrom::Start(*offset))?;
    let mut entries = Vec::new();
    file.read_to_end(&mut entries)?;
    // A line being written can finish during the next poll.
    let Some(end) = entries.iter().rposition(|&byte| byte == b'\n') else {
        return Ok(String::new());
    };
    let complete = entries.get(..=end).ok_or(io::ErrorKind::InvalidData)?;
    *offset = offset.saturating_add(complete.len() as u64);
    Ok(String::from_utf8_lossy(complete).into_owned())
}

fn describe_restart(
    before_log: &str,
    latest: &std::result::Result<String, Error>,
    observed: &RestartObservation,
) -> String {
    let before = log_body(before_log).matches(STARTUP).count();
    let (last_log, last_error) = match latest {
        Ok(log) => (log.as_str(), String::new()),
        Err(error) => (before_log, format!("final log read failed: {error}\n")),
    };
    let log = log_body(last_log);
    let startup_at_end = log.matches(STARTUP).count();
    let respawning = observed.respawning
        || log.matches(RESPAWNING).count() > log_body(before_log).matches(RESPAWNING).count();
    let last_log_lines = log
        .lines()
        .rev()
        .filter(|line| {
            line.as_bytes().get(4) == Some(&b'-') && line.as_bytes().get(7) == Some(&b'-')
        })
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{last_error}Re-spawning logged after call: {respawning}; \
         fresh startup seen in mounted log: {}; \
         startup lines before call: {before}; startup lines in last redacted log: {startup_at_end}; \
         last three lines from the redacted log:\n{last_log_lines}",
        observed.started
    )
}

fn connection_refused(error: &Error) -> bool {
    let Error::Transport(detail) = error else {
        return false;
    };
    std::iter::successors(detail.source(), |&cause| cause.source()).any(|cause| {
        cause
            .downcast_ref::<io::Error>()
            .is_some_and(|io_error| io_error.kind() == io::ErrorKind::ConnectionRefused)
    })
}

/// Track the end of the current file inside the full redacted showlog attachment.
#[derive(Default)]
struct LogCursor {
    end: usize,
    last_line: String,
}

impl LogCursor {
    fn advance<'a>(&mut self, attachment: &'a str) -> &'a str {
        let body = log_body(attachment);
        let new_entries = body
            .split_at_checked(self.end)
            .filter(|(seen, _)| seen.lines().next_back().unwrap_or_default() == self.last_line)
            .map_or(body, |(_, new_entries)| new_entries);
        // A shorter or replaced log means SABnzbd started a new file.
        self.end = body.len();
        self.last_line.clear();
        self.last_line
            .push_str(body.lines().next_back().unwrap_or_default());
        new_entries
    }
}

fn log_body(attachment: &str) -> &str {
    // showlog prepends a banner and appends the INI, whose first entry is __version__.
    let body = attachment
        .splitn(4, "--------------------------------\n")
        .nth(3)
        .unwrap_or(attachment);
    body.rsplit_once("\n__version__ = ")
        .map_or(body, |(body, _)| body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sabnzbd_core::Credential;
    use std::io::Write;
    use tokio::net::TcpSocket;

    #[tokio::test]
    async fn restart_retries_only_connection_refusal() {
        // Reserve a loopback port without listening so the kernel refuses the connection.
        let socket = TcpSocket::new_v4().expect("open a loopback socket");
        socket
            .bind("127.0.0.1:0".parse().expect("valid loopback address"))
            .expect("reserve a loopback port");
        let base = format!(
            "http://{}",
            socket.local_addr().expect("read the reserved address")
        );
        let client = SabnzbdClient::builder(base, Credential::api_key("unused"))
            .build()
            .expect("build the client for the reserved port");
        let refused = client
            .version()
            .await
            .expect_err("the socket should refuse connections");

        let invalid = SabnzbdClient::builder("invalid URL", Credential::api_key("unused"))
            .build()
            .expect_err("the client should reject the URL");
        assert!(connection_refused(&refused));
        assert!(!connection_refused(&invalid));
    }

    #[test]
    fn mounted_log_reads_only_new_complete_lines() {
        let mut log = tempfile::NamedTempFile::new().expect("create a temporary log");
        writeln!(log, "previous startup").expect("write the baseline");
        let mut offset = log.as_file().metadata().expect("read the log length").len();
        write!(log, "Starting SABnzbd").expect("append a partial entry");
        assert_eq!(
            read_appended_log(log.path(), &mut offset).expect("read new entries"),
            ""
        );

        writeln!(log, ".py-5.1.3").expect("finish the entry");
        assert_eq!(
            read_appended_log(log.path(), &mut offset).expect("read new entries"),
            "Starting SABnzbd.py-5.1.3\n"
        );
        assert_eq!(
            read_appended_log(log.path(), &mut offset).expect("read new entries"),
            ""
        );
    }

    #[test]
    fn cursor_reads_new_entries_across_config_changes_and_rotation() {
        let mut cursor = LogCursor::default();
        cursor.advance("first event\n__version__ = 19\nsetting = old");
        assert_eq!(
            cursor.advance("first event\n__version__ = 19\nsetting = edited"),
            ""
        );
        assert_eq!(
            cursor.advance("first event\nfirst event\n__version__ = 19\nsetting = edited"),
            "\nfirst event"
        );
        assert_eq!(
            cursor.advance("new log\n__version__ = 19\nsetting = edited"),
            "new log"
        );
    }
}
