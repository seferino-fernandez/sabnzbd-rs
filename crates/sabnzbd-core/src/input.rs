//! Values accepted as arguments to the `SABnzbd` API.

use serde::Deserialize;

macro_rules! input_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
        #[serde(rename_all = "snake_case")]
        #[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
        #[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
        #[non_exhaustive]
        pub enum $name {
            $(#[doc = stringify!($variant)] $variant,)+
        }

        impl $name {
            pub(crate) const fn wire_value(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire,)+
                }
            }
        }
    };
}

input_enum! {
    /// Scheduling priority a caller may assign.
    Priority {
        Low => "-1",
        Normal => "0",
        High => "1",
        Force => "2",
    }
}

input_enum! {
    /// Post-processing level a caller may select.
    PostProcessingLevel {
        DownloadOnly => "0",
        Repair => "1",
        Unpack => "2",
        Delete => "3",
    }
}

input_enum! {
    /// Status to select in a history filter.
    HistoryJobStatus {
        Completed => "Completed",
        Failed => "Failed",
        Waiting => "Queued",
        QuickCheck => "QuickCheck",
        Verifying => "Verifying",
        Repairing => "Repairing",
        Fetching => "Fetching",
        Extracting => "Extracting",
        Moving => "Moving",
        Running => "Running",
    }
}

input_enum! {
    /// Action to schedule when the queue empties.
    OnFinishAction {
        ShutDownInstance => "shutdown_program",
        ShutDownMachine => "shutdown_pc",
        HibernateMachine => "hibernate_pc",
        StandbyMachine => "standby_pc",
    }
}

input_enum! {
    /// Certificate verification level for a Server.
    CertificateVerification {
        Disabled => "0",
        Minimal => "1",
        Medium => "2",
        Strict => "3",
    }
}

input_enum! {
    /// Job type to select for a sorter.
    SorterJobType {
        All => "0",
        Tv => "1",
        Date => "2",
        Movie => "3",
        Unknown => "4",
    }
}

/// A caller-selected end of a job's file list.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
#[non_exhaustive]
pub enum FileEnd {
    /// First in the list.
    #[cfg_attr(feature = "clap", value(help = None))]
    Top,
    /// Last in the list.
    #[cfg_attr(feature = "clap", value(help = None))]
    Bottom,
}

impl From<FileEnd> for crate::FileMove {
    fn from(end: FileEnd) -> Self {
        match end {
            FileEnd::Top => Self::Top,
            FileEnd::Bottom => Self::Bottom,
        }
    }
}

input_enum! {
    /// Filter for a bulk history operation.
    HistorySelection {
        Failed => "failed",
        Completed => "completed",
    }
}

impl HistorySelection {
    /// Returns the status name used in a confirmation message or a request.
    pub const fn as_str(self) -> &'static str {
        self.wire_value()
    }
}

/// A nonempty list of values, in caller-supplied order.
///
/// Rejects empty lists so callers cannot omit a required selection or filter.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(inline))]
pub struct NonEmpty<T>(#[cfg_attr(feature = "schema", schemars(length(min = 1)))] Vec<T>);

impl<T> NonEmpty<T> {
    /// Selects exactly one value.
    pub fn one(value: T) -> Self {
        Self(vec![value])
    }

    /// Selects values in the order supplied.
    ///
    /// # Examples
    /// ```
    /// use sabnzbd_core::{JobId, input::NonEmpty};
    ///
    /// # fn main() -> Result<(), sabnzbd_core::Error> {
    /// let jobs = NonEmpty::new([JobId::new("SABnzbd_nzo_a")?, JobId::new("SABnzbd_nzo_b")?])?;
    /// assert_eq!(jobs.len(), 2);
    ///
    /// assert!(NonEmpty::<JobId>::new([]).is_err());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`InvalidInput`](crate::InvalidInput) when `values` is empty.
    pub fn new(values: impl IntoIterator<Item = T>) -> Result<Self, crate::InvalidInput> {
        let values: Vec<_> = values.into_iter().collect();
        if values.is_empty() {
            return Err(crate::InvalidInput::new("expected at least one value"));
        }
        Ok(Self(values))
    }
}

impl<T> From<[T; 1]> for NonEmpty<T> {
    fn from([value]: [T; 1]) -> Self {
        Self::one(value)
    }
}

impl<T> std::ops::Deref for NonEmpty<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for NonEmpty<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(Vec::<T>::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

impl<T> IntoIterator for NonEmpty<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// A required text argument that retains its original spelling.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(try_from = "String")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(inline))]
pub struct NonBlank(String);

impl NonBlank {
    /// Keeps the text as supplied, leading and trailing spaces included.
    ///
    /// # Examples
    /// ```
    /// use sabnzbd_core::input::NonBlank;
    ///
    /// # fn main() -> Result<(), sabnzbd_core::Error> {
    /// assert_eq!(NonBlank::new(" news ")?.as_str(), " news ");
    /// assert!(NonBlank::new("  ").is_err());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`InvalidInput`](crate::InvalidInput) when the text is empty or only whitespace.
    pub fn new(text: impl Into<String>) -> Result<Self, crate::InvalidInput> {
        let text = text.into();
        if text.trim().is_empty() {
            return Err(crate::InvalidInput::new("expected nonblank text"));
        }
        Ok(Self(text))
    }

    /// Borrows the original text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A name accepted by the instance's configuration editor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigEntryName(String);

impl ConfigEntryName {
    /// Keeps the name in its original spelling.
    ///
    /// # Errors
    /// Returns [`InvalidInput`](crate::InvalidInput) when the name is blank or contains a
    /// square bracket.
    pub fn new(name: impl Into<String>) -> Result<Self, crate::InvalidInput> {
        let name = name.into();
        if name.trim().is_empty() || name.contains(['[', ']']) {
            return Err(crate::InvalidInput::new(
                "expected a nonblank name without square brackets",
            ));
        }
        Ok(Self(name))
    }

    /// Borrows the supplied name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A category entry that can be removed from the instance configuration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemovableCategory(ConfigEntryName);

impl TryFrom<ConfigEntryName> for RemovableCategory {
    type Error = crate::InvalidInput;
    fn try_from(name: ConfigEntryName) -> Result<Self, Self::Error> {
        if name.as_str() == "*" {
            return Err(crate::InvalidInput::new(
                "the default category cannot be deleted",
            ));
        }
        Ok(Self(name))
    }
}

impl RemovableCategory {
    /// Returns the validated name of the category.
    pub const fn name(&self) -> &ConfigEntryName {
        &self.0
    }
}

/// An HTTP or HTTPS source supplied to the instance's add operation.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(try_from = "String")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(inline))]
pub struct NzbUrl(String);

impl NzbUrl {
    /// Keeps the URL exactly as supplied.
    ///
    /// # Examples
    /// ```
    /// use sabnzbd_core::input::NzbUrl;
    ///
    /// # fn main() -> Result<(), sabnzbd_core::Error> {
    /// let url = NzbUrl::new("HTTPS://indexer.example/get/1")?;
    /// assert_eq!(url.as_str(), "HTTPS://indexer.example/get/1");
    /// assert!(NzbUrl::new("ftp://indexer.example/get/1").is_err());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`InvalidInput`](crate::InvalidInput) when the text does not start with
    /// `http://` or `https://`, in any ASCII case.
    pub fn new(text: impl Into<String>) -> Result<Self, crate::InvalidInput> {
        let text = text.into();
        let supported_scheme = text.split_once("://").is_some_and(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
        });
        if !supported_scheme {
            return Err(crate::InvalidInput::new(
                "expected a nonempty URL starting with http:// or https://",
            ));
        }
        Ok(Self(text))
    }

    /// Borrows the original URL.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

macro_rules! text_input {
    ($name:ident) => {
        impl TryFrom<String> for $name {
            type Error = crate::InvalidInput;
            fn try_from(text: String) -> Result<Self, Self::Error> {
                Self::new(text)
            }
        }
        impl std::str::FromStr for $name {
            type Err = crate::InvalidInput;
            fn from_str(text: &str) -> Result<Self, Self::Err> {
                Self::new(text)
            }
        }
    };
}
text_input!(NonBlank);
text_input!(NzbUrl);
text_input!(ConfigEntryName);

/// Category override accepted by the instance.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(try_from = "String")]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(with = "String", inline)
)]
pub struct CategoryName(Option<String>);

impl CategoryName {
    /// Use the default category.
    pub const DEFAULT: Self = Self(None);

    /// Parses a category name, or `*` for the default category.
    ///
    /// # Examples
    /// ```
    /// use sabnzbd_core::input::CategoryName;
    ///
    /// # fn main() -> Result<(), sabnzbd_core::Error> {
    /// assert_eq!(CategoryName::new("*")?, CategoryName::DEFAULT);
    /// assert_eq!(CategoryName::new("tv")?.as_str(), "tv");
    /// assert!(CategoryName::new("default").is_err());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`InvalidInput`](crate::InvalidInput) when the name is blank, or is `none` or
    /// `default` in any ASCII case.
    pub fn new(name: impl Into<String>) -> Result<Self, crate::InvalidInput> {
        let name = name.into();
        if name == "*" {
            Ok(Self::DEFAULT)
        } else {
            Self::named(name)
        }
    }

    /// Selects a named category, never the default one.
    ///
    /// # Errors
    /// Returns [`InvalidInput`](crate::InvalidInput) when the name is blank, or is `*`, `none`
    /// or `default` in any ASCII case.
    pub fn named(name: impl Into<String>) -> Result<Self, crate::InvalidInput> {
        let name = name.into();
        if name.trim().is_empty()
            || ["*", "none", "default"]
                .iter()
                .any(|word| name.eq_ignore_ascii_case(word))
        {
            return Err(crate::InvalidInput::new(
                "expected a name other than a default-category keyword",
            ));
        }
        Ok(Self(Some(name)))
    }

    /// Borrows the category name or the default marker.
    pub fn as_str(&self) -> &str {
        self.0.as_deref().unwrap_or("*")
    }
}
text_input!(CategoryName);

/// A category used in a comma-separated listing filter.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(try_from = "String")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(inline))]
pub struct CategoryFilter(String);

impl CategoryFilter {
    /// Parses a category for use in a listing filter.
    ///
    /// The instance compares the filter exactly. It puts a job's category in lowercase, but not
    /// before it has fetched a job added by URL. A name with capitals therefore selects jobs in
    /// that category and in the lowercase one.
    ///
    /// # Errors
    /// Returns [`InvalidInput`](crate::InvalidInput) when [`CategoryName::new`] refuses the
    /// name or it contains a comma, which separates categories in the filter.
    pub fn new(name: impl Into<String>) -> Result<Self, crate::InvalidInput> {
        let name = CategoryName::new(name)?;
        let name = name.as_str();
        if name.contains(',') {
            return Err(crate::InvalidInput::new(
                "a filter name cannot contain a comma",
            ));
        }
        let lowercase = name.to_lowercase();
        Ok(Self(if lowercase == name {
            lowercase
        } else {
            format!("{name},{lowercase}")
        }))
    }
    pub(crate) fn wire_value(&self) -> &str {
        &self.0
    }
}
text_input!(CategoryFilter);

/// Name of a script selected by a caller.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(try_from = "String")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(inline))]
pub struct ScriptName(String);

impl ScriptName {
    /// Selects a named script.
    ///
    /// # Errors
    /// Returns [`InvalidInput`](crate::InvalidInput) when the name is blank, or is `none` or
    /// `default` in any ASCII case.
    pub fn new(name: impl Into<String>) -> Result<Self, crate::InvalidInput> {
        let name = name.into();
        if name.trim().is_empty()
            || name.eq_ignore_ascii_case("none")
            || name.eq_ignore_ascii_case("default")
        {
            return Err(crate::InvalidInput::new(
                "expected a name other than None or Default",
            ));
        }
        Ok(Self(name))
    }
}
text_input!(ScriptName);

/// A caller's script override.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ScriptChoice {
    /// Run no script.
    NoScript,
    /// Run a named script.
    Named(ScriptName),
}

impl ScriptChoice {
    pub(crate) fn wire_value(&self) -> &str {
        match self {
            Self::NoScript => "None",
            Self::Named(name) => &name.0,
        }
    }
}

/// Creates a positive limit for a queue or history listing.
///
/// # Errors
/// Returns [`InvalidInput`](crate::InvalidInput) when `value` is zero, which means different
/// things to the queue and to history.
pub fn list_limit(value: u32) -> Result<std::num::NonZeroU32, crate::InvalidInput> {
    std::num::NonZeroU32::new(value)
        .ok_or_else(|| crate::InvalidInput::new("expected a positive limit"))
}

/// Positive whole minutes representable as a Rust duration.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(try_from = "u64")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(inline))]
#[cfg_attr(feature = "schema", schemars(extend("minimum" = 1, "maximum" = MAX_MINUTES)))]
pub struct PauseMinutes(u64);

const MAX_MINUTES: u64 = u64::MAX / 60;

impl TryFrom<u64> for PauseMinutes {
    type Error = crate::InvalidInput;
    fn try_from(minutes: u64) -> Result<Self, Self::Error> {
        if !(1..=MAX_MINUTES).contains(&minutes) {
            return Err(crate::InvalidInput::new(
                "expected a positive number of whole minutes that fits in a duration",
            ));
        }
        Ok(Self(minutes))
    }
}

impl TryFrom<std::time::Duration> for PauseMinutes {
    type Error = crate::InvalidInput;
    fn try_from(duration: std::time::Duration) -> Result<Self, Self::Error> {
        if duration.is_zero()
            || duration.subsec_nanos() != 0
            || !duration.as_secs().is_multiple_of(60)
        {
            return Err(crate::InvalidInput::new(
                "expected a positive number of whole minutes",
            ));
        }
        Self::try_from(duration.as_secs() / 60)
    }
}

impl PauseMinutes {
    /// Returns the number of minutes.
    ///
    /// # Examples
    /// ```
    /// use sabnzbd_core::input::PauseMinutes;
    /// use std::time::Duration;
    ///
    /// # fn main() -> Result<(), sabnzbd_core::Error> {
    /// assert_eq!(PauseMinutes::try_from(Duration::from_secs(300))?.get(), 5);
    /// assert!(PauseMinutes::try_from(Duration::from_secs(90)).is_err());
    /// assert!(PauseMinutes::try_from(0).is_err());
    /// # Ok(())
    /// # }
    /// ```
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// An absolute speed limit in bytes per second.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(try_from = "u64")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(inline))]
#[cfg_attr(feature = "schema", schemars(extend("minimum" = MIN_SPEED)))]
pub struct SpeedLimit(u64);

const MIN_SPEED: u64 = 101;

impl TryFrom<u64> for SpeedLimit {
    type Error = crate::InvalidInput;
    fn try_from(rate: u64) -> Result<Self, Self::Error> {
        if rate < MIN_SPEED {
            return Err(crate::InvalidInput::new(
                "expected more than 100 bytes per second",
            ));
        }
        Ok(Self(rate))
    }
}

impl SpeedLimit {
    /// Returns the rate in bytes per second.
    ///
    /// # Examples
    /// ```
    /// use sabnzbd_core::input::SpeedLimit;
    ///
    /// # fn main() -> Result<(), sabnzbd_core::Error> {
    /// assert_eq!(SpeedLimit::try_from(5_000_000)?.get(), 5_000_000);
    /// assert!(SpeedLimit::try_from(100).is_err());
    /// # Ok(())
    /// # }
    /// ```
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A whole percentage of the configured bandwidth maximum.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(try_from = "u8")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(inline))]
#[cfg_attr(
    feature = "schema",
    schemars(extend("minimum" = MIN_SPEED_PERCENT, "maximum" = MAX_SPEED_PERCENT))
)]
pub struct SpeedLimitPercent(u8);

const MIN_SPEED_PERCENT: u8 = 1;
const MAX_SPEED_PERCENT: u8 = 100;

impl TryFrom<u8> for SpeedLimitPercent {
    type Error = crate::InvalidInput;

    fn try_from(percent: u8) -> Result<Self, Self::Error> {
        if !(MIN_SPEED_PERCENT..=MAX_SPEED_PERCENT).contains(&percent) {
            return Err(crate::InvalidInput::new(
                "expected a percentage from 1 to 100",
            ));
        }
        Ok(Self(percent))
    }
}

impl SpeedLimitPercent {
    /// Returns the whole percentage.
    pub const fn get(self) -> u8 {
        self.0
    }
}

macro_rules! available_secret {
    ($(#[$doc:meta])* $name:ident, $masked:literal) => {
        $(#[$doc])*
        #[derive(Clone)]
        pub struct $name(secrecy::SecretString);

        impl $name {
            pub(crate) fn credential_value(&self) -> &str {
                secrecy::ExposeSecret::expose_secret(&self.0)
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(crate::MASKED_VALUE)
            }
        }

        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                self.credential_value() == other.credential_value()
            }
        }

        impl Eq for $name {}

        impl TryFrom<secrecy::SecretString> for $name {
            type Error = crate::InvalidInput;

            fn try_from(secret: secrecy::SecretString) -> Result<Self, Self::Error> {
                let text = secrecy::ExposeSecret::expose_secret(&secret);
                if crate::instance_config::is_secret_mask(text) {
                    return Err(crate::InvalidInput::new($masked));
                }
                Ok(Self(secret))
            }
        }

        impl TryFrom<crate::Secret> for $name {
            type Error = crate::InvalidInput;

            fn try_from(secret: crate::Secret) -> Result<Self, Self::Error> {
                let text = secret
                    .expose()
                    .ok_or_else(|| crate::InvalidInput::new("expected an available secret"))?;
                Self::try_from(secrecy::SecretString::from(text))
            }
        }
    };
}

available_secret!(
    /// An available server password that the instance can use verbatim.
    ServerPassword,
    "an all-asterisk password cannot be used"
);
available_secret!(
    /// An available indexer API key that the instance can use verbatim.
    IndexerApiKey,
    "an all-asterisk key cannot be used"
);

#[cfg(test)]
mod tests {
    use super::{
        CategoryFilter, CategoryName, NonBlank, NonEmpty, NzbUrl, OnFinishAction, PauseMinutes,
        PostProcessingLevel, Priority, ScriptChoice, ScriptName, SpeedLimit, SpeedLimitPercent,
        list_limit,
    };
    use crate::JobId;
    use std::time::Duration;

    #[test]
    fn an_empty_selection_is_refused() {
        assert_eq!(
            NonEmpty::<JobId>::new([]).unwrap_err().message(),
            "expected at least one value"
        );
        assert_eq!(
            NonEmpty::<u32>::new([]).unwrap_err().message(),
            "expected at least one value"
        );
    }

    #[test]
    fn blank_text_is_refused() {
        for blank in ["", " \t\n"] {
            let refusal = NonBlank::new(blank).unwrap_err();
            assert_eq!(refusal.message(), "expected nonblank text");
        }
    }

    #[test]
    fn category_name_validates_default_and_reserved_keywords() {
        assert_eq!(CategoryName::DEFAULT.as_str(), "*");
        assert_eq!(CategoryName::new("*").unwrap(), CategoryName::DEFAULT);
        assert_eq!(CategoryName::new("movies").unwrap().as_str(), "movies");
        assert_eq!(CategoryName::named("movies").unwrap().as_str(), "movies");
        for rejected in ["", "   ", "*", "none", "None", "default", "DeFaUlT"] {
            assert_eq!(
                CategoryName::named(rejected).unwrap_err().message(),
                "expected a name other than a default-category keyword"
            );
        }
        for rejected in ["", "   ", "none", "default"] {
            assert_eq!(
                CategoryName::new(rejected).unwrap_err().message(),
                "expected a name other than a default-category keyword"
            );
        }
    }

    #[test]
    fn nzb_url_accepts_mixed_case_schemes_and_keeps_the_original_text() {
        for url in ["HtTp://example.test/A.nzb", "hTtPs://example.test/A.nzb"] {
            assert_eq!(NzbUrl::new(url).unwrap().as_str(), url);
        }
    }

    #[test]
    fn nzb_url_refuses_other_schemes_and_blanks() {
        for url in ["ftp://example.test/a.nzb", "example.test/a.nzb", "", "  "] {
            assert_eq!(
                NzbUrl::new(url).unwrap_err().message(),
                "expected a nonempty URL starting with http:// or https://"
            );
        }
    }

    #[test]
    fn a_category_filter_adds_the_lowercase_spelling_and_refuses_a_comma() {
        assert_eq!(CategoryFilter::new("TV").unwrap().wire_value(), "TV,tv");
        assert_eq!(CategoryFilter::new("tv").unwrap().wire_value(), "tv");
        assert_eq!(CategoryFilter::new("*").unwrap().wire_value(), "*");
        assert_eq!(
            CategoryFilter::new("a,b").unwrap_err().message(),
            "a filter name cannot contain a comma"
        );
    }

    #[test]
    fn a_script_name_cannot_be_blank_or_a_keyword() {
        for name in ["", " \t", "nOnE", "dEfAuLt"] {
            assert_eq!(
                ScriptName::new(name).unwrap_err().message(),
                "expected a name other than None or Default"
            );
        }
        let named = ScriptChoice::Named(ScriptName::new("ok.sh").unwrap());
        assert_eq!(named.wire_value(), "ok.sh");
        assert_eq!(ScriptChoice::NoScript.wire_value(), "None");
    }

    #[test]
    fn a_listing_limit_and_a_speed_limit_have_a_minimum() {
        assert_eq!(list_limit(1).unwrap().get(), 1);
        assert_eq!(
            list_limit(0).unwrap_err().message(),
            "expected a positive limit"
        );
        assert_eq!(SpeedLimit::try_from(101).unwrap().get(), 101);
        assert_eq!(
            SpeedLimit::try_from(100).unwrap_err().message(),
            "expected more than 100 bytes per second"
        );
    }

    #[test]
    fn a_pause_lasts_whole_minutes() {
        let ten = PauseMinutes::try_from(Duration::from_secs(600)).unwrap();
        assert_eq!(ten.get(), 10);
        for duration in [
            Duration::ZERO,
            Duration::from_secs(61),
            Duration::new(60, 1),
        ] {
            assert_eq!(
                PauseMinutes::try_from(duration).unwrap_err().message(),
                "expected a positive number of whole minutes"
            );
        }
    }

    #[test]
    fn job_choices_are_sent_as_sabnzbd_numbers_and_names() {
        let priorities = [
            Priority::Low,
            Priority::Normal,
            Priority::High,
            Priority::Force,
        ];
        assert_eq!(priorities.map(Priority::wire_value), ["-1", "0", "1", "2"]);
        let levels = [
            PostProcessingLevel::DownloadOnly,
            PostProcessingLevel::Repair,
            PostProcessingLevel::Unpack,
            PostProcessingLevel::Delete,
        ];
        assert_eq!(
            levels.map(PostProcessingLevel::wire_value),
            ["0", "1", "2", "3"]
        );
        let actions = [
            OnFinishAction::ShutDownInstance,
            OnFinishAction::ShutDownMachine,
            OnFinishAction::HibernateMachine,
            OnFinishAction::StandbyMachine,
        ];
        assert_eq!(
            actions.map(OnFinishAction::wire_value),
            [
                "shutdown_program",
                "shutdown_pc",
                "hibernate_pc",
                "standby_pc"
            ]
        );
    }

    #[test]
    fn speed_limit_percent_accepts_one_through_one_hundred() {
        for percent in [1, 100] {
            assert_eq!(SpeedLimitPercent::try_from(percent).unwrap().get(), percent);
        }
        for percent in [0, 101] {
            assert_eq!(
                SpeedLimitPercent::try_from(percent).unwrap_err().message(),
                "expected a percentage from 1 to 100"
            );
        }
    }
}
