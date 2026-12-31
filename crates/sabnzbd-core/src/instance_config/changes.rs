use super::ServerQuota;
use crate::InvalidInput;
use crate::form::{FormParams, FormValue};
use crate::input::{
    CategoryName, CertificateVerification, IndexerApiKey, PostProcessingLevel, Priority,
    ScriptChoice, ServerPassword, SorterJobType,
};
use std::time::Duration;

#[derive(Clone, Debug, Eq, PartialEq)]
enum QuotaChange {
    Set(ServerQuota),
    Remove,
}

/// Whole units for a server timeout or retention period.
macro_rules! duration_input {
    ($(#[$doc:meta])* $name:ident, $seconds:literal, $error:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub struct $name(u64);

        impl TryFrom<Duration> for $name {
            type Error = InvalidInput;
            fn try_from(value: Duration) -> Result<Self, Self::Error> {
                if value.subsec_nanos() != 0 || !value.as_secs().is_multiple_of($seconds) {
                    return Err(InvalidInput::new($error));
                }
                Ok(Self(value.as_secs() / $seconds))
            }
        }
    };
}

duration_input!(
    /// A server connection timeout in whole seconds.
    ServerTimeout,
    1,
    "expected whole seconds"
);
duration_input!(
    /// An article retention period in whole days.
    ServerRetention,
    86_400,
    "expected whole days"
);

impl ServerTimeout {
    /// Creates a timeout from whole seconds.
    pub const fn from_seconds(seconds: u64) -> Self {
        Self(seconds)
    }
}

impl FormValue for ServerTimeout {
    fn append_to(&self, key: &'static str, form: &mut FormParams) {
        form.push(key, self.0);
    }
}

impl FormValue for ServerRetention {
    fn append_to(&self, key: &'static str, form: &mut FormParams) {
        form.push(key, self.0);
    }
}

impl FormValue for QuotaChange {
    fn append_to(&self, key: &'static str, form: &mut FormParams) {
        match self {
            Self::Set(quota) => form.push(key, quota.as_str()),
            Self::Remove => form.push(key, ""),
        };
    }
}

macro_rules! list_values {
    ($($ty:ty, $as_str:expr, $when_empty:expr;)*) => {$(
        impl FormValue for Vec<$ty> {
            /// Sends the key once per entry, or once with the value that stands for an empty list.
            fn append_to(&self, key: &'static str, form: &mut FormParams) {
                if self.is_empty() {
                    form.push(key, $when_empty);
                }
                for value in self.iter().map($as_str) {
                    form.push(key, value);
                }
            }
        }
    )*};
}

list_values! {
    String, String::as_str, "";
    CategoryName, CategoryName::as_str, "";
    // SABnzbd 5.2 fails on a blank job type. No job types and all of them mean the same to it.
    SorterJobType, |kind| kind.wire_value(), SorterJobType::All.wire_value();
}

macro_rules! setter {
    ($doc:expr, $field:ident, const($ty:ty)) => {
        #[doc = $doc]
        pub const fn $field(mut self, value: $ty) -> Self {
            self.$field = Some(value);
            self
        }
    };
    ($doc:expr, $field:ident, owned($ty:ty)) => {
        #[doc = $doc]
        pub fn $field(mut self, value: $ty) -> Self {
            self.$field = Some(value);
            self
        }
    };
    ($doc:expr, $field:ident, text($ty:ty)) => {
        #[doc = $doc]
        pub fn $field(mut self, value: impl Into<$ty>) -> Self {
            self.$field = Some(value.into());
            self
        }
    };
    ($doc:expr, $field:ident, quota($ty:ty)) => {
        /// Sets the quota using its exact spelling.
        pub fn $field(mut self, quota: ServerQuota) -> Self {
            self.$field = Some(<$ty>::Set(quota));
            self
        }
        /// Removes the quota, replacing any earlier quota selection.
        pub fn remove_quota(mut self) -> Self {
            self.$field = Some(<$ty>::Remove);
            self
        }
    };
}

macro_rules! change_builder {
    ($(#[$attr:meta])* $model:ident, $changes:ident {
        $($field:ident: $setter:ident($ty:ty) => $key:literal,)*
    }) => {
        #[doc = concat!("Settings to write when saving a [`", stringify!($model), "`](super::", stringify!($model), ").")]
        #[derive(Default, Debug, Clone, Eq, PartialEq)]
        #[must_use]
        #[non_exhaustive]
        $(#[$attr])*
        pub struct $changes {
            $($field: Option<$ty>,)*
        }

        impl $changes {
            #[cfg(all(test, feature = "schema"))]
            pub(super) const FIELDS: &[&str] = &[$(stringify!($field)),*];

            /// Creates an empty set of changes, which writes no settings.
            pub fn new() -> Self {
                Self::default()
            }

            $(setter!(
                concat!("Sets the [`", stringify!($field), "`](super::", stringify!($model), "::", stringify!($field), ") field."),
                $field, $setter($ty)
            );)*

            pub(super) fn append(&self, form: &mut FormParams) {
                $(if let Some(value) = &self.$field {
                    form.push($key, value);
                })*
            }
        }
    };
}

change_builder! {
    Server, ServerChanges {
        display_name: text(String) => "displayname",
        host: text(String) => "host",
        port: const(u16) => "port",
        timeout: const(ServerTimeout) => "timeout",
        username: text(String) => "username",
        password: owned(ServerPassword) => "password",
        connections: const(u32) => "connections",
        tls: const(bool) => "ssl",
        certificate_verification: owned(CertificateVerification) => "ssl_verify",
        tls_ciphers: text(String) => "ssl_ciphers",
        enabled: const(bool) => "enable",
        required: const(bool) => "required",
        optional: const(bool) => "optional",
        articles_per_request: const(u32) => "pipelining_requests",
        retention: const(ServerRetention) => "retention",
        account_expiration_date: text(String) => "expire_date",
        quota: quota(QuotaChange) => "quota",
        priority: const(u8) => "priority",
        notes: text(String) => "notes",
    }
}

impl ServerChanges {
    /// Refuses a quota without an amount, which one read from an instance can be.
    ///
    /// Text such as `up to 5 M` passes, because the instance finds an amount in it.
    pub(super) fn check_quota(&self) -> Result<(), InvalidInput> {
        if let Some(QuotaChange::Set(quota)) = &self.quota
            && quota.bytes() == 0
        {
            ServerQuota::new(quota.as_str())?;
        }
        Ok(())
    }
}

change_builder! {
    Category, CategoryChanges {
        order: const(u32) => "order",
        post_processing_level: owned(PostProcessingLevel) => "pp",
        script: owned(ScriptChoice) => "script",
        priority: owned(Priority) => "priority",
        folder: text(String) => "dir",
        indexer_categories: owned(Vec<String>) => "newzbin",
    }
}

change_builder! {
    ///
    /// `SABnzbd` 5.2 and later ignore an empty `urls` list and keep the URLs they have. Earlier
    /// versions ignore `fetch_duplicates`, and the saved feed then has none.
    #[doc(alias = "rss")]
    RssFeed, RssFeedChanges {
        urls: owned(Vec<String>) => "uri",
        category: owned(CategoryName) => "cat",
        post_processing_level: owned(PostProcessingLevel) => "pp",
        script: owned(ScriptChoice) => "script",
        priority: owned(Priority) => "priority",
        enabled: const(bool) => "enable",
        fetch_duplicates: const(bool) => "fetch_duplicates",
    }
}

change_builder! {
    ///
    /// An empty `job_types` list is sent as [`SorterJobType::All`], which means the same to
    /// `SABnzbd`. The saved sorter then lists `All`.
    Sorter, SorterChanges {
        order: const(u32) => "order",
        min_size_bytes: const(u64) => "min_size",
        multipart_label: text(String) => "multipart_label",
        sort_string: text(String) => "sort_string",
        categories: owned(Vec<CategoryName>) => "sort_cats",
        job_types: owned(Vec<SorterJobType>) => "sort_type",
        active: const(bool) => "is_active",
    }
}

change_builder! {
    Indexer, IndexerChanges {
        url: text(String) => "host",
        api_key: owned(IndexerApiKey) => "api_key",
        api_path: text(String) => "api_path",
        enabled: const(bool) => "enable",
        notes: text(String) => "notes",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::ScriptName;
    use crate::{Secret, ServerQuota};

    #[test]
    fn server_changes_send_only_what_was_set() {
        let mut form = FormParams::new();
        ServerChanges::new().append(&mut form);
        assert_eq!(form.text_pairs(), []);
        ServerChanges::new()
            .display_name("Backup")
            .host("news.test")
            .port(563)
            .timeout(ServerTimeout::from_seconds(60))
            .username("user")
            .password(Secret::from("pw").try_into().unwrap())
            .connections(4)
            .tls(true)
            .certificate_verification(CertificateVerification::Strict)
            .tls_ciphers("")
            .enabled(false)
            .required(false)
            .optional(false)
            .articles_per_request(2)
            .retention(Duration::from_hours(72_000).try_into().unwrap())
            .account_expiration_date("")
            .quota(ServerQuota::new("100G").unwrap())
            .priority(2)
            .notes("")
            .append(&mut form);
        assert_eq!(
            form.text_pairs(),
            [
                ("displayname", "Backup"),
                ("host", "news.test"),
                ("port", "563"),
                ("timeout", "60"),
                ("username", "user"),
                ("password", "pw"),
                ("connections", "4"),
                ("ssl", "1"),
                ("ssl_verify", "3"),
                ("ssl_ciphers", ""),
                ("enable", "0"),
                ("required", "0"),
                ("optional", "0"),
                ("pipelining_requests", "2"),
                ("retention", "3000"),
                ("expire_date", ""),
                ("quota", "100G"),
                ("priority", "2"),
                ("notes", ""),
            ]
        );
    }

    #[test]
    fn the_last_quota_change_wins() {
        let quota = || ServerQuota::from(1024);
        for (changes, sent) in [
            (ServerChanges::new().remove_quota().quota(quota()), "1024"),
            (ServerChanges::new().quota(quota()).remove_quota(), ""),
        ] {
            let mut form = FormParams::new();
            changes.append(&mut form);
            assert_eq!(form.text_pairs(), [("quota", sent)]);
        }
    }

    #[test]
    fn a_stored_quota_is_sent_back_only_when_it_has_an_amount() {
        let changes = |text: &str| ServerChanges::new().quota(ServerQuota::stored(text.into()));
        for text in ["0", ".5T", "up to 5 M"] {
            let mut form = FormParams::new();
            changes(text).check_quota().unwrap();
            changes(text).append(&mut form);
            assert_eq!(form.text_pairs(), [("quota", text)]);
        }
        for text in ["unlimited", "-1"] {
            assert_eq!(
                changes(text).check_quota().unwrap_err().message(),
                "expected a leading number representable in bytes"
            );
        }
        ServerChanges::new().remove_quota().check_quota().unwrap();
    }

    #[test]
    fn a_timeout_has_whole_seconds_and_a_retention_whole_days() {
        assert_eq!(
            ServerTimeout::try_from(Duration::from_secs(60)).unwrap(),
            ServerTimeout::from_seconds(60)
        );
        let timeout = ServerTimeout::try_from(Duration::from_millis(1)).unwrap_err();
        assert_eq!(timeout.message(), "expected whole seconds");
        let retention = ServerRetention::try_from(Duration::from_secs(1)).unwrap_err();
        assert_eq!(retention.message(), "expected whole days");
    }

    #[test]
    fn indexer_changes_send_only_what_was_set() {
        let key = |text| IndexerApiKey::try_from(Secret::from(text));
        let mut form = FormParams::new();
        IndexerChanges::new().append(&mut form);
        assert_eq!(form.text_pairs(), []);
        IndexerChanges::new()
            .url("https://api.indexer.test")
            .api_key(key("k+1").unwrap())
            .api_path("/newznab/api")
            .enabled(true)
            .notes("")
            .append(&mut form);
        assert_eq!(
            form.text_pairs(),
            [
                ("host", "https://api.indexer.test"),
                ("api_key", "k+1"),
                ("api_path", "/newznab/api"),
                ("enable", "1"),
                ("notes", ""),
            ]
        );
        // SABnzbd ignores a key made of asterisks and keeps the one it has.
        assert_eq!(
            key("***").unwrap_err().message(),
            "an all-asterisk key cannot be used"
        );
    }

    #[test]
    fn a_server_password_may_be_cleared_but_not_masked() {
        let password = |text| ServerPassword::try_from(Secret::from(text));
        assert_eq!(password("").unwrap().credential_value(), "");
        assert_eq!(
            password("***").unwrap_err().message(),
            "an all-asterisk password cannot be used"
        );
        let withheld: Secret = serde_json::from_str(r#""**********""#).unwrap();
        assert_eq!(
            ServerPassword::try_from(withheld).unwrap_err().message(),
            "expected an available secret"
        );
    }

    #[test]
    fn category_changes_repeat_the_key_for_each_indexer_category() {
        let mut form = FormParams::new();
        CategoryChanges::new()
            .order(0)
            .post_processing_level(PostProcessingLevel::Unpack)
            .script(ScriptChoice::Named(ScriptName::new("ok.sh").unwrap()))
            .priority(Priority::High)
            .folder("Anime")
            .indexer_categories(vec!["Anime*".into(), "TV > Anime".into()])
            .append(&mut form);
        assert_eq!(
            form.text_pairs(),
            [
                ("order", "0"),
                ("pp", "2"),
                ("script", "ok.sh"),
                ("priority", "1"),
                ("dir", "Anime"),
                ("newzbin", "Anime*"),
                ("newzbin", "TV > Anime"),
            ]
        );
    }

    #[test]
    fn rss_feed_changes_repeat_the_key_for_each_url() {
        let mut form = FormParams::new();
        RssFeedChanges::new()
            .urls(vec![
                "https://a.test/?key=1".into(),
                "https://b.test".into(),
            ])
            .category(CategoryName::DEFAULT)
            .post_processing_level(PostProcessingLevel::Delete)
            .script(ScriptChoice::NoScript)
            .priority(Priority::Low)
            .enabled(false)
            .fetch_duplicates(true)
            .append(&mut form);
        assert_eq!(
            form.text_pairs(),
            [
                ("uri", "https://a.test/?key=1"),
                ("uri", "https://b.test"),
                ("cat", "*"),
                ("pp", "3"),
                ("script", "None"),
                ("priority", "-1"),
                ("enable", "0"),
                ("fetch_duplicates", "1"),
            ]
        );
    }

    #[test]
    fn sorter_changes_send_job_types_as_numbers() {
        let mut form = FormParams::new();
        SorterChanges::new()
            .order(0)
            .min_size_bytes(52_428_800)
            .multipart_label("")
            .sort_string("%sn")
            .categories(vec![CategoryName::named("tv").unwrap()])
            .job_types(vec![
                SorterJobType::All,
                SorterJobType::Tv,
                SorterJobType::Date,
                SorterJobType::Movie,
                SorterJobType::Unknown,
            ])
            .active(true)
            .append(&mut form);
        assert_eq!(
            form.text_pairs(),
            [
                ("order", "0"),
                ("min_size", "52428800"),
                ("multipart_label", ""),
                ("sort_string", "%sn"),
                ("sort_cats", "tv"),
                ("sort_type", "0"),
                ("sort_type", "1"),
                ("sort_type", "2"),
                ("sort_type", "3"),
                ("sort_type", "4"),
                ("is_active", "1"),
            ]
        );
    }

    #[test]
    fn an_empty_job_type_list_is_sent_as_all() {
        let mut form = FormParams::new();
        SorterChanges::new()
            .categories(vec![])
            .job_types(vec![])
            .append(&mut form);
        assert_eq!(form.text_pairs(), [("sort_cats", ""), ("sort_type", "0")]);
    }
}
