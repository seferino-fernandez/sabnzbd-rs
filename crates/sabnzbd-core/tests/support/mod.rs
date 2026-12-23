use sabnzbd_core::{Credential, Error, SabnzbdClient};

pub(super) const KEY: &str = "held+key&suffix";

#[track_caller]
pub(super) fn assert_no_held_key(text: &str) {
    for form in [KEY, "held%2Bkey%26suffix"] {
        assert!(!text.contains(form), "found held test credential {form}");
    }
}

pub(super) use sabnzbd_test_support::{capture, server_for};

pub(super) fn client(url: &str) -> Result<SabnzbdClient, Error> {
    SabnzbdClient::builder(url, Credential::nzb_key(KEY)).build()
}
