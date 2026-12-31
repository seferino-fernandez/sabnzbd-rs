use super::ServerQuota;
use crate::InvalidInput;
use crate::form::{FormParams, FormValue};
use crate::input::{
    CategoryName, CertificateVerification, PostProcessingLevel, Priority, ScriptChoice,
    ServerPassword, SorterJobType,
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
    /// `SABnzbd` 5.2 and later ignore an empty `urls` list and keep the URLs they have.
    #[doc(alias = "rss")]
    RssFeed, RssFeedChanges {
        urls: owned(Vec<String>) => "uri",
        category: owned(CategoryName) => "cat",
        post_processing_level: owned(PostProcessingLevel) => "pp",
        script: owned(ScriptChoice) => "script",
        priority: owned(Priority) => "priority",
        enabled: const(bool) => "enable",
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

#[cfg(test)]
mod tests {
    use super::SorterChanges;
    use crate::form::FormParams;

    #[test]
    fn an_empty_job_type_list_is_sent_as_all() {
        let mut form = FormParams::new();
        SorterChanges::new()
            .categories(vec![])
            .job_types(vec![])
            .append(&mut form);
        assert_eq!(
            form.pairs(),
            &[
                ("sort_cats", String::new()),
                ("sort_type", String::from("0"))
            ]
        );
    }
}
