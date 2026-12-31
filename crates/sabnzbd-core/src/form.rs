use std::num::NonZeroU32;

use crate::JobId;
use crate::input::{
    CategoryFilter, CategoryName, CertificateVerification, IndexerApiKey, NonBlank, NonEmpty,
    OnFinishAction, PauseMinutes, PostProcessingLevel, Priority, ScriptChoice, ServerPassword,
    SpeedLimit,
};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct FormParams(Vec<(&'static str, String)>);

pub(crate) trait FormValue {
    fn append_to(&self, key: &'static str, form: &mut FormParams);
}

impl FormParams {
    pub(crate) const fn new() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn single(key: &'static str, value: impl FormValue) -> Self {
        let mut form = Self::new();
        form.push(key, value);
        form
    }

    pub(crate) fn push(&mut self, key: &'static str, value: impl FormValue) -> &mut Self {
        value.append_to(key, self);
        self
    }

    pub(crate) fn push_raw(&mut self, key: &'static str, value: String) -> &mut Self {
        self.0.push((key, value));
        self
    }

    pub(crate) fn push_opt<V: FormValue>(
        &mut self,
        key: &'static str,
        value: Option<V>,
    ) -> &mut Self {
        if let Some(value) = value {
            value.append_to(key, self);
        }
        self
    }

    pub(crate) fn push_flag(&mut self, key: &'static str, enabled: bool) -> &mut Self {
        if enabled {
            self.push(key, true);
        }
        self
    }

    pub(crate) fn push_joined<T>(
        &mut self,
        key: &'static str,
        values: &NonEmpty<T>,
        as_str: impl Fn(&T) -> &str,
    ) -> &mut Self {
        let joined = values.iter().map(as_str).collect::<Vec<_>>().join(",");
        self.push_raw(key, joined)
    }

    pub(crate) fn push_search_and_categories(
        &mut self,
        search: Option<&str>,
        categories: Option<&NonEmpty<CategoryFilter>>,
    ) -> &mut Self {
        self.push_opt("search", search);
        if let Some(categories) = categories {
            self.push_joined("cat", categories, CategoryFilter::wire_value);
        }
        self
    }

    pub(crate) fn push_ids_and_start(
        &mut self,
        ids: Option<&NonEmpty<JobId>>,
        start: Option<u32>,
    ) -> &mut Self {
        if let Some(ids) = ids {
            self.push_joined("nzo_ids", ids, JobId::as_str);
        }
        self.push_opt("start", start)
    }

    /// Returns the value sent for `key`, if exactly one is sent.
    pub(crate) fn lone_value_mut(&mut self, key: &str) -> Option<&mut String> {
        let mut values = self.0.iter_mut().filter(|(name, _)| *name == key);
        let (_, value) = values.next()?;
        values.next().is_none().then_some(value)
    }

    pub(crate) fn pairs(&self) -> &[(&'static str, String)] {
        &self.0
    }

    pub(crate) fn into_pairs(self) -> Vec<(&'static str, String)> {
        self.0
    }
}

#[cfg(test)]
impl FormParams {
    /// The pairs as borrowed text, so a test can compare them with literals.
    pub(crate) fn text_pairs(&self) -> Vec<(&str, &str)> {
        let pairs = self.0.iter();
        pairs.map(|(name, value)| (*name, value.as_str())).collect()
    }
}

impl<T: FormValue + ?Sized> FormValue for &T {
    fn append_to(&self, key: &'static str, form: &mut FormParams) {
        (*self).append_to(key, form);
    }
}

impl FormValue for str {
    fn append_to(&self, key: &'static str, form: &mut FormParams) {
        form.push_raw(key, self.to_owned());
    }
}

macro_rules! scalar_form_values {
    ($($ty:ty, |$value:ident| $encoded:expr;)*) => {$(
        impl FormValue for $ty {
            fn append_to(&self, key: &'static str, form: &mut FormParams) {
                let $value = self;
                form.push_raw(key, $encoded);
            }
        }
    )*};
}

scalar_form_values! {
    String, |value| value.clone();
    u8, |value| value.to_string();
    u16, |value| value.to_string();
    u32, |value| value.to_string();
    u64, |value| value.to_string();
    NonZeroU32, |value| value.to_string();
    bool, |value| u8::from(*value).to_string();
    NonBlank, |value| value.as_str().to_owned();
    JobId, |value| value.as_str().to_owned();
    CategoryName, |value| value.as_str().to_owned();
    ServerPassword, |value| value.credential_value().to_owned();
    IndexerApiKey, |value| value.credential_value().to_owned();
    CertificateVerification, |value| value.wire_value().to_owned();
    PostProcessingLevel, |value| value.wire_value().to_owned();
    ScriptChoice, |value| value.wire_value().to_owned();
    Priority, |value| value.wire_value().to_owned();
    OnFinishAction, |value| value.wire_value().to_owned();
    PauseMinutes, |value| value.get().to_string();
    SpeedLimit, |value| value.get().to_string();
}

#[cfg(test)]
mod tests {
    use super::FormParams;
    use crate::JobId;
    use crate::input::{CategoryFilter, NonEmpty};

    #[test]
    fn encodes_scalars_flags_options_and_joined_lists() {
        let mut form = FormParams::new();
        form.push("text", "hello")
            .push("flag_on", true)
            .push("flag_off", false)
            .push_flag("omitted", false)
            .push_flag("included", true)
            .push_opt("none", Option::<u32>::None)
            .push_opt("some", Some(42_u32))
            .push_search_and_categories(
                Some("linux"),
                Some(
                    &NonEmpty::new([
                        CategoryFilter::new("*").unwrap(),
                        CategoryFilter::new("tv").unwrap(),
                    ])
                    .unwrap(),
                ),
            )
            .push_ids_and_start(
                Some(&NonEmpty::new([JobId::new("a").unwrap(), JobId::new("b").unwrap()]).unwrap()),
                Some(10),
            );
        assert_eq!(
            form.pairs(),
            &[
                ("text", String::from("hello")),
                ("flag_on", String::from("1")),
                ("flag_off", String::from("0")),
                ("included", String::from("1")),
                ("some", String::from("42")),
                ("search", String::from("linux")),
                ("cat", String::from("*,tv")),
                ("nzo_ids", String::from("a,b")),
                ("start", String::from("10")),
            ]
        );
    }
}
