use super::rig::Result;
use std::time::Duration;
use tokio::time::{sleep, timeout};

// rig/check_greetings.py reports misses against this same limit for the seeded jobs.
pub(super) const HISTORY_TIMEOUT: Duration = Duration::from_secs(45);
pub(super) const ABORT_TIMEOUT: Duration = Duration::from_secs(120);
pub(super) const LOG_EVENT_TIMEOUT: Duration = Duration::from_secs(8);
pub(super) const RESTART_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
pub(super) struct Timing {
    limit: Duration,
    initial_delay: Duration,
    interval: Duration,
}

impl Timing {
    pub(super) const fn immediate(limit: Duration, interval: Duration) -> Self {
        Self {
            limit,
            initial_delay: Duration::ZERO,
            interval,
        }
    }

    pub(super) const fn delayed(limit: Duration, interval: Duration) -> Self {
        Self {
            limit,
            initial_delay: interval,
            interval,
        }
    }
}

pub(super) const fn history_poll(limit: Duration) -> Timing {
    Timing::immediate(limit, Duration::from_millis(250))
}

pub(super) async fn wait_for<S, T>(
    target: &str,
    timing: Timing,
    mut state: S,
    mut probe: impl AsyncFnMut(&mut S) -> Result<Option<T>>,
    describe: impl AsyncFnOnce(S) -> String,
) -> Result<T> {
    let Timing {
        limit,
        initial_delay,
        interval,
    } = timing;
    let result = timeout(limit, async {
        if !initial_delay.is_zero() {
            sleep(initial_delay).await;
        }
        loop {
            if let Some(value) = probe(&mut state).await? {
                return Ok(value);
            }
            sleep(interval).await;
        }
    })
    .await;
    match result {
        Ok(result) => result,
        Err(_elapsed) => Err(format!(
            "timed out waiting for {target} after {limit:?}. Last state: {}",
            describe(state).await
        )
        .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sabnzbd_core::{Credential, Error, SabnzbdClient};

    #[tokio::test(start_paused = true)]
    async fn timeout_reports_target_limit_and_latest_state() {
        let limit = Duration::from_secs(3);
        let error = wait_for(
            "job completion",
            Timing::immediate(limit, Duration::from_secs(2)),
            "unobserved",
            async |state| {
                *state = if *state == "unobserved" {
                    "queued"
                } else {
                    "running"
                };
                Ok(None::<()>)
            },
            async |state| state.to_owned(),
        )
        .await
        .expect_err("the wait should time out");

        assert_eq!(
            error.to_string(),
            "timed out waiting for job completion after 3s. Last state: running"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn client_error_ends_wait_immediately() {
        let mut probes = 0;
        let mut describes = 0;
        let started = tokio::time::Instant::now();
        let error = wait_for(
            "job completion",
            history_poll(HISTORY_TIMEOUT),
            (),
            async |()| {
                probes += 1;
                SabnzbdClient::builder("invalid URL", Credential::api_key(String::new()))
                    .build()
                    .map(Some)
                    .map_err(Into::into)
            },
            async |()| {
                describes += 1;
                "unexpected timeout".to_owned()
            },
        )
        .await
        .expect_err("the client error should end the wait");

        assert!(matches!(error.downcast_ref(), Some(Error::LocalConfig(_))));
        assert_eq!(probes, 1);
        assert_eq!(describes, 0);
        assert_eq!(started.elapsed(), Duration::ZERO);
    }
}
