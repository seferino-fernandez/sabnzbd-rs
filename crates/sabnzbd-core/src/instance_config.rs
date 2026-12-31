mod changes;
mod model;
pub use changes::{
    CategoryChanges, IndexerChanges, RssFeedChanges, ServerChanges, ServerRetention, ServerTimeout,
    SorterChanges,
};
mod quota;
mod settings;
mod settings_table;
#[cfg(test)]
mod table_tests;
mod wire;

pub use model::{
    Category, Indexer, InstanceConfig, RssFeed, RssFilter, RssFilterKind, Server, Sorter,
    SorterJobType,
};
pub use quota::ServerQuota;
pub(crate) use settings::is_secret_mask;
pub use settings::{SettingValue, Settings};

use crate::{
    Call, Credential, Error, InvalidInput, NotFoundKind, Outcome, RegeneratedCertificates,
    SabnzbdClient, StoredSetting,
    decode::{self, Decoded, WireObject},
    form::FormParams,
    input::{ConfigEntryName, NonBlank, RemovableCategory},
};
use serde::{Deserialize, Serialize};

/// A section of the instance configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum), value(rename_all = "lower"))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Section {
    /// The `misc` section.
    Misc,
    /// The `logging` section.
    Logging,
    /// The `ncenter` section.
    Ncenter,
    /// The `acenter` section.
    Acenter,
    /// The `ntfosd` section.
    Ntfosd,
    /// The `prowl` section.
    Prowl,
    /// The `pushover` section.
    Pushover,
    /// The `pushbullet` section.
    Pushbullet,
    /// The `apprise` section.
    Apprise,
    /// The `nscript` section.
    Nscript,
    /// The `servers` section.
    Servers,
    /// The `categories` section.
    Categories,
    /// The `rss` section.
    #[doc(alias = "rss")]
    Rss,
    /// The `sorters` section.
    Sorters,
    /// The `indexers` section, which `SABnzbd` has from 5.2 on.
    Indexers,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SectionKind {
    Settings,
    NamedObjects,
}

impl Section {
    pub(crate) const fn kind(self) -> SectionKind {
        if self.save_method().is_some() {
            SectionKind::NamedObjects
        } else {
            SectionKind::Settings
        }
    }

    /// The method that saves this section's named objects and the kind of a missing one, or
    /// `None` for a flat section.
    const fn named_objects(self) -> Option<(&'static str, NotFoundKind)> {
        match self {
            Self::Servers => Some(("save_server", NotFoundKind::Server)),
            Self::Categories => Some(("save_category", NotFoundKind::Category)),
            Self::Rss => Some(("save_rss_feed", NotFoundKind::RssFeed)),
            Self::Sorters => Some(("save_sorter", NotFoundKind::Sorter)),
            Self::Indexers => Some(("save_indexer", NotFoundKind::Indexer)),
            Self::Misc
            | Self::Logging
            | Self::Ncenter
            | Self::Acenter
            | Self::Ntfosd
            | Self::Prowl
            | Self::Pushover
            | Self::Pushbullet
            | Self::Apprise
            | Self::Nscript => None,
        }
    }

    /// Returns the method that saves this section's named objects, or `None` for a flat
    /// section.
    pub const fn save_method(self) -> Option<&'static str> {
        match self.named_objects() {
            Some((method, _)) => Some(method),
            None => None,
        }
    }

    /// Returns the section name used by the instance.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Misc => "misc",
            Self::Logging => "logging",
            Self::Ncenter => "ncenter",
            Self::Acenter => "acenter",
            Self::Ntfosd => "ntfosd",
            Self::Prowl => "prowl",
            Self::Pushover => "pushover",
            Self::Pushbullet => "pushbullet",
            Self::Apprise => "apprise",
            Self::Nscript => "nscript",
            Self::Servers => "servers",
            Self::Categories => "categories",
            Self::Rss => "rss",
            Self::Sorters => "sorters",
            Self::Indexers => "indexers",
        }
    }

    const fn target(self) -> NotFoundKind {
        match self.named_objects() {
            Some((_, kind)) => kind,
            None => NotFoundKind::Setting,
        }
    }
}

/// A setting that may be written in a flat configuration section.
pub struct WritableSetting(&'static settings_table::Setting);

impl WritableSetting {
    /// Looks up a setting that may be written, before a value is chosen.
    ///
    /// # Errors
    /// Returns [`Error::NotFound`] with [`NotFoundKind::Setting`] when the section has no
    /// setting of that name.
    /// Returns [`Error::InvalidInput`] when the name is blank, the setting is protected, or the
    /// section holds named objects. [`Section::save_method`] names the method that saves those.
    pub fn new(section: Section, name: &str) -> Result<Self, Error> {
        if let Some(method) = section.save_method() {
            return Err(InvalidInput::new(&format!("use {method} for this section")).into());
        }
        settings::writable(section, name).map(Self)
    }

    /// Checks a new value against this setting's kind and secrecy.
    ///
    /// A setting that is not secret also accepts text it can parse as its own kind. An empty
    /// secret clears a secret setting.
    ///
    /// # Examples
    /// ```
    /// use sabnzbd_core::{Error, Section, SettingValue, WritableSetting};
    ///
    /// # fn main() -> Result<(), Error> {
    /// let limit = WritableSetting::new(Section::Misc, "history_limit")?;
    /// assert!(limit.change(20).is_ok());
    ///
    /// let limit = WritableSetting::new(Section::Misc, "history_limit")?;
    /// assert!(limit.change(SettingValue::Text("many".into())).is_err());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`InvalidInput`] when the value does not fit the setting's kind, when only one
    /// of the setting and the value is secret, or when the secret is unavailable or made only
    /// of asterisks.
    pub fn change(self, value: impl Into<SettingValue>) -> Result<SettingChange, InvalidInput> {
        Ok(SettingChange {
            setting: self.0,
            encoded: self.0.encode(value.into())?,
        })
    }
}

/// A checked update to a flat setting.
///
/// Its encoded value may contain a secret.
pub struct SettingChange {
    setting: &'static settings_table::Setting,
    encoded: String,
}

/// The validated names for a reset of settings in the misc section.
pub struct MiscSettings(Vec<&'static str>);

impl MiscSettings {
    /// Checks every name, so that one bad name refuses the whole reset.
    ///
    /// # Errors
    /// Returns [`Error::NotFound`] with [`NotFoundKind::Setting`] when `misc` has no setting of
    /// that name, and [`Error::InvalidInput`] when a name is blank or its setting is protected.
    pub fn new<S: AsRef<str>>(names: impl IntoIterator<Item = S>) -> Result<Self, Error> {
        names
            .into_iter()
            .map(|name| {
                settings::writable(Section::Misc, name.as_ref()).map(|setting| setting.name)
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }
}

/// Selects the whole config, one section, or one named entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
#[must_use]
pub struct InstanceConfigQuery {
    section: Option<Section>,
    name: Option<String>,
}

impl InstanceConfigQuery {
    /// Selects every section.
    pub fn new() -> Self {
        Self::default()
    }
    /// Selects one section.
    pub const fn section(mut self, section: Section) -> Self {
        self.section = Some(section);
        self
    }
    /// Selects a setting or object in the selected section.
    ///
    /// [`InstanceConfigHandle::get`] refuses a blank name, and a name without a section. When no
    /// category has the name as given, it asks again for the name in lowercase.
    #[doc(alias = "keyword")]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    fn form(&self) -> Result<FormParams, Error> {
        let mut form = FormParams::new();
        if let Some(section) = self.section {
            form.push("section", section.as_str());
        }
        if let Some(name) = &self.name {
            let section = self
                .section
                .ok_or_else(|| InvalidInput::new("a name requires a section"))?;
            // The instance answers a blank name with every entry of the section.
            NonBlank::new(name.as_str())?;
            if section.kind() == SectionKind::Settings
                && settings::lookup(Some(section), name).is_none()
            {
                return Err(Error::NotFound {
                    what: NotFoundKind::Setting,
                });
            }
            form.push("keyword", name);
        }
        Ok(form)
    }

    /// The same query with the category name in lowercase, when that is another name.
    ///
    /// The instance matches a name exactly. It stores categories saved through it in lowercase, but
    /// keeps the letter case of one written into its configuration file.
    fn in_lowercase(&self) -> Option<Self> {
        let name = self.name.as_ref()?;
        let lowercase = name.to_lowercase();
        (self.section == Some(Section::Categories) && lowercase != *name).then(|| Self {
            name: Some(lowercase),
            ..self.clone()
        })
    }
}

/// Read and maintain the configuration stored by the instance.
///
/// ```no_run
/// # async fn example(client: &sabnzbd_core::SabnzbdClient) -> sabnzbd_core::Result<()> {
/// use sabnzbd_core::{InstanceConfigQuery, Section};
/// let query = InstanceConfigQuery::new().section(Section::Servers);
/// for server in client.instance_config().get(&query).await?.servers.into_iter().flatten() {
///     println!("{}", server.name);
/// }
/// # Ok(())
/// # }
/// ```
pub struct InstanceConfigHandle<'a> {
    client: &'a SabnzbdClient,
}

impl SabnzbdClient {
    /// Returns the handle for the configuration stored by the instance.
    pub const fn instance_config(&self) -> InstanceConfigHandle<'_> {
        InstanceConfigHandle { client: self }
    }
}

fn named_form(section: Section, parameter: &'static str, name: &ConfigEntryName) -> FormParams {
    let name = name.as_str();
    let name = if section == Section::Categories {
        name.to_lowercase()
    } else {
        name.to_owned()
    };
    let mut form = FormParams::single("section", section.as_str());
    form.push_raw(parameter, name);
    form
}

impl InstanceConfigHandle<'_> {
    async fn save_named<T>(
        &self,
        call: Call,
        section: Section,
        form: &FormParams,
        decode: fn(&WireObject<'_>) -> Decoded<T>,
    ) -> Result<T, Error> {
        self.client
            .transport
            .call(call)
            .form(form)
            .decode("config", |root| wire::decode_saved(root, section, decode))
            .await
    }

    /// Stops an instance older than 5.2 from splitting a lone list entry on whitespace.
    ///
    /// Those versions need a trailing comma, which later versions would store. No spelling suits
    /// both, so this asks for the version, but only when the entry holds whitespace.
    async fn keep_lone_entry_whole(
        &self,
        call: Call,
        form: &mut FormParams,
        key: &'static str,
    ) -> Result<(), Error> {
        self.client.transport.check_key_allows(call)?;
        if let Some(entry) = form.lone_value_mut(key)
            && settings::needs_list_comma(entry)
            && settings::reads_lone_entry_as_text(&self.client.version().await?.version)
        {
            entry.push(',');
        }
        Ok(())
    }

    async fn delete_named(
        &self,
        call: Call,
        section: Section,
        name: &ConfigEntryName,
    ) -> Result<(), Error> {
        let form = named_form(section, "keyword", name);
        self.client.transport.call(call).form(&form).ack().await
    }

    /// Returns the selected part of the instance configuration.
    ///
    /// Sends `get_config`, and once more in lowercase when a category name with capitals is not
    /// found. If the default category was removed outside core, reading the category list rebuilds
    /// the built-in categories.
    ///
    /// # Errors
    /// Returns [`Error::InvalidInput`] when the query has a blank name, or a name without a section.
    /// Nothing is sent.
    /// Returns [`Error::NotFound`] when the named setting or object does not exist, with the
    /// [`NotFoundKind`] of its section. An unknown setting is refused without sending anything.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "get_config")]
    pub async fn get(&self, query: &InstanceConfigQuery) -> Result<InstanceConfig, Error> {
        let found = self.read(query).await;
        if matches!(found, Err(Error::NotFound { .. }))
            && let Some(lowercase) = query.in_lowercase()
        {
            return self.read(&lowercase).await;
        }
        found
    }

    async fn read(&self, query: &InstanceConfigQuery) -> Result<InstanceConfig, Error> {
        let form = query.form()?;
        self.client
            .transport
            .call(Call::InstanceConfigGet)
            .form(&form)
            .decode("config", |root| wire::decode_config(root, query))
            .await
    }

    /// Changes a flat setting, and returns the value now stored.
    ///
    /// Sends `set_config`. The instance clamps an out-of-range number, and keeps the old value
    /// when it refuses the new one. The returned value is the only indication of either.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: &sabnzbd_core::SabnzbdClient) -> Result<(), sabnzbd_core::Error> {
    /// use sabnzbd_core::{Section, WritableSetting};
    /// let change = WritableSetting::new(Section::Misc, "history_limit")?.change(-5)?;
    /// let stored = client.instance_config().set(change).await?;
    /// println!("Stored history limit is {stored:?}");
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    ///
    /// [`WritableSetting`] refuses an unsuitable setting or value before this call.
    #[doc(alias = "set_config")]
    pub async fn set(&self, change: SettingChange) -> Result<StoredSetting, Error> {
        let mut form = FormParams::new();
        form.push("section", change.setting.section)
            .push("keyword", change.setting.name)
            .push_raw("value", change.encoded);
        self.client
            .transport
            .call(Call::InstanceConfigSet)
            .form(&form)
            .decode("config", |root| {
                wire::decode_stored_setting(root, change.setting)
                    .map(|value| StoredSetting { value })
            })
            .await
    }

    /// Restores the named `misc` settings to their defaults.
    ///
    /// Sends `set_config_default`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    ///
    /// [`MiscSettings::new`] refuses an unsuitable name before this call.
    #[doc(alias = "set_config_default")]
    pub async fn reset_to_default(&self, settings: &MiscSettings) -> Result<(), Error> {
        let mut form = FormParams::new();
        for name in &settings.0 {
            form.push("keyword", *name);
        }
        self.client
            .transport
            .call(Call::InstanceConfigResetToDefault)
            .form(&form)
            .ack()
            .await
    }

    /// Saves the named server, creating it if needed, and returns it as stored.
    ///
    /// Sends `set_config`. A mistyped name creates a second server, and the returned server is
    /// the only tell. A newly created server has an empty host unless the caller set one.
    ///
    /// A server quota is counted from when it was set. `SABnzbd` restarts the count on any save
    /// that does not give the quota exactly as it is stored, letter for letter: `100G` and
    /// `107374182400` are the same amount and still restart it, and so does a save that says
    /// nothing about the quota. Nothing in the reply says the count moved. To keep the count,
    /// read the server and repeat [`Server::quota`] as it is. A server with no quota is not
    /// affected.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(client: &sabnzbd_core::SabnzbdClient) -> Result<(), sabnzbd_core::Error> {
    /// use sabnzbd_core::{InstanceConfigQuery, Section, ServerChanges};
    /// let config = client.instance_config();
    /// let query = InstanceConfigQuery::new().section(Section::Servers).name("news");
    /// let servers = config.get(&query).await?.servers;
    /// if let Some(server) = servers.into_iter().flatten().next() {
    ///     let mut changes = ServerChanges::new().connections(4);
    ///     if let Some(quota) = server.quota {
    ///         changes = changes.quota(quota);
    ///     }
    ///     config.save_server(&sabnzbd_core::input::ConfigEntryName::new("news")?, &changes).await?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`Error::InvalidInput`] when the quota has no amount, as with a stored `unlimited`.
    /// Leave such a quota out of the changes. Nothing is sent.
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "set_config")]
    pub async fn save_server(
        &self,
        name: &ConfigEntryName,
        changes: &ServerChanges,
    ) -> Result<Server, Error> {
        changes.check_quota()?;
        let mut form = named_form(Section::Servers, "name", name);
        changes.append(&mut form);
        self.save_named(
            Call::InstanceConfigSaveServer,
            Section::Servers,
            &form,
            wire::decode_server,
        )
        .await
    }

    /// Deletes the named server.
    ///
    /// Sends `del_config`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "del_config")]
    pub async fn delete_server(&self, name: &ConfigEntryName) -> Result<(), Error> {
        self.delete_named(Call::InstanceConfigDeleteServer, Section::Servers, name)
            .await
    }

    /// Saves the named category, creating it if needed, and returns it as stored.
    ///
    /// Sends `set_config`. A mistyped name creates a second category, and the returned category
    /// is the only tell. It contains the supplied settings and new-category defaults such as
    /// order zero, with nothing inherited from the category the caller meant to change.
    ///
    /// A single indexer category that contains a space is written differently before `SABnzbd` 5.2,
    /// so `version` is sent first in that case.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "set_config")]
    pub async fn save_category(
        &self,
        name: &ConfigEntryName,
        changes: &CategoryChanges,
    ) -> Result<Category, Error> {
        let mut form = named_form(Section::Categories, "name", name);
        changes.append(&mut form);
        self.keep_lone_entry_whole(Call::InstanceConfigSaveCategory, &mut form, "newzbin")
            .await?;
        self.save_named(
            Call::InstanceConfigSaveCategory,
            Section::Categories,
            &form,
            wire::decode_category,
        )
        .await
    }

    /// Deletes the named category.
    ///
    /// Sends `del_config`. Success means the instance accepted the call. [`RemovableCategory`]
    /// keeps the default category (`*`) from being named here.
    ///
    /// The name is sent in lowercase, as `SABnzbd` saves it. A category written with capitals into
    /// the instance's own config file cannot be deleted here, although [`Self::get`] finds it.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "del_config")]
    pub async fn delete_category(&self, name: &RemovableCategory) -> Result<(), Error> {
        self.delete_named(
            Call::InstanceConfigDeleteCategory,
            Section::Categories,
            name.name(),
        )
        .await
    }

    /// Saves the named RSS feed, creating it if needed, and returns it as stored.
    ///
    /// Sends `set_config`. A mistyped name creates a second RSS feed, and the returned feed is
    /// the only tell. It contains the supplied settings and new-feed defaults such as the
    /// initial accept-all filter, with nothing copied from the intended feed.
    ///
    /// A single feed URL that contains a space is written differently before `SABnzbd` 5.2, so
    /// `version` is sent first in that case.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "set_config")]
    pub async fn save_rss_feed(
        &self,
        name: &ConfigEntryName,
        changes: &RssFeedChanges,
    ) -> Result<RssFeed, Error> {
        let mut form = named_form(Section::Rss, "name", name);
        changes.append(&mut form);
        self.keep_lone_entry_whole(Call::InstanceConfigSaveRssFeed, &mut form, "uri")
            .await?;
        self.save_named(
            Call::InstanceConfigSaveRssFeed,
            Section::Rss,
            &form,
            wire::decode_rss_feed,
        )
        .await
    }

    /// Deletes the named RSS feed.
    ///
    /// Sends `del_config`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "del_config")]
    pub async fn delete_rss_feed(&self, name: &ConfigEntryName) -> Result<(), Error> {
        self.delete_named(Call::InstanceConfigDeleteRssFeed, Section::Rss, name)
            .await
    }

    /// Saves the named sorter, creating it if needed, and returns it as stored.
    ///
    /// Sends `set_config`. A mistyped name creates a second sorter, and the returned sorter is
    /// the only tell. It contains the supplied settings and new-sorter defaults such as an
    /// empty multipart label, with nothing copied from the intended sorter.
    ///
    /// A single category that contains a space is written differently before `SABnzbd` 5.2, so
    /// `version` is sent first in that case.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "set_config")]
    pub async fn save_sorter(
        &self,
        name: &ConfigEntryName,
        changes: &SorterChanges,
    ) -> Result<Sorter, Error> {
        let mut form = named_form(Section::Sorters, "name", name);
        changes.append(&mut form);
        self.keep_lone_entry_whole(Call::InstanceConfigSaveSorter, &mut form, "sort_cats")
            .await?;
        self.save_named(
            Call::InstanceConfigSaveSorter,
            Section::Sorters,
            &form,
            wire::decode_sorter,
        )
        .await
    }

    /// Deletes the named sorter.
    ///
    /// Sends `del_config`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "del_config")]
    pub async fn delete_sorter(&self, name: &ConfigEntryName) -> Result<(), Error> {
        self.delete_named(Call::InstanceConfigDeleteSorter, Section::Sorters, name)
            .await
    }

    /// Saves the named indexer, creating it if needed, and returns it as stored.
    ///
    /// Sends `set_config`. A mistyped name creates a second indexer, and the returned indexer is
    /// the only tell. It contains the supplied settings and new-indexer defaults such as an empty
    /// URL, with nothing copied from the intended indexer.
    ///
    /// # Errors
    /// Returns [`Error::Unsupported`] before `SABnzbd` 5.2, which has no indexers.
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "set_config")]
    pub async fn save_indexer(
        &self,
        name: &ConfigEntryName,
        changes: &IndexerChanges,
    ) -> Result<Indexer, Error> {
        let call = Call::InstanceConfigSaveIndexer;
        let mut form = named_form(Section::Indexers, "name", name);
        changes.append(&mut form);
        let saved = self
            .save_named(call, Section::Indexers, &form, wire::decode_indexer)
            .await;
        // An instance without this section looks for a setting instead and does not find one.
        if matches!(saved, Err(Error::NotFound { .. })) {
            return Err(Error::Unsupported { call });
        }
        saved
    }

    /// Deletes the named indexer.
    ///
    /// Sends `del_config`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::Unsupported`] before `SABnzbd` 5.2, which has no indexers.
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "del_config")]
    pub async fn delete_indexer(&self, name: &ConfigEntryName) -> Result<(), Error> {
        self.delete_named(Call::InstanceConfigDeleteIndexer, Section::Indexers, name)
            .await
    }

    /// Replaces the instance's API key, and returns the new credential.
    ///
    /// Sends `config/set_apikey`. The API key held by this client stops working immediately.
    /// Build a new client with the returned credential.
    ///
    /// # Examples
    /// ```no_run
    /// # async fn example(base: &str, client: &sabnzbd_core::SabnzbdClient) -> Result<(), sabnzbd_core::Error> {
    /// use sabnzbd_core::SabnzbdClient;
    /// let new_key = client.instance_config().regenerate_api_key().await?;
    /// let client = SabnzbdClient::builder(base, new_key).build()?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned. If [`Error::outcome_unknown`] is true, the key may have changed without the
    /// caller learning the new one.
    #[doc(alias = "set_apikey")]
    pub async fn regenerate_api_key(&self) -> Result<Credential, Error> {
        self.client
            .transport
            .call(Call::InstanceConfigRegenerateApiKey)
            .decode("apikey", wire::decode_api_key)
            .await
    }

    /// Replaces the instance's NZB key, and returns the new credential.
    ///
    /// Sends `config/set_nzbkey`.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned. If [`Error::outcome_unknown`] is true, the key may have changed without the
    /// caller learning the new one.
    #[doc(alias = "set_nzbkey")]
    pub async fn regenerate_nzb_key(&self) -> Result<Credential, Error> {
        self.client
            .transport
            .call(Call::InstanceConfigRegenerateNzbKey)
            .decode("nzbkey", wire::decode_nzb_key)
            .await
    }

    /// Makes the instance regenerate its HTTPS certificates, and returns whether it did.
    ///
    /// Sends `config/regenerate_certs`.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "regenerate_certs")]
    pub async fn regenerate_certificates(&self) -> Result<RegeneratedCertificates, Error> {
        self.client
            .transport
            .call(Call::InstanceConfigRegenerateCertificates)
            .decode("value", wire::decode_certificate_regenerated)
            .await
    }

    /// Makes the instance back up its configuration.
    ///
    /// Sends `config/create_backup`. A backup that ran and failed returns an outcome with
    /// `passed` set to false.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    pub async fn create_backup(&self) -> Result<Outcome, Error> {
        self.client
            .transport
            .call(Call::InstanceConfigCreateBackup)
            .decode("value", decode::outcome)
            .await
    }

    /// Deletes the instance's log files.
    ///
    /// Sends `config/purge_log_files`. Success means the instance accepted the call.
    ///
    /// # Errors
    /// Returns [`Error::InstanceConfigLocked`] when the instance has locked its configuration.
    /// Any [error common to every call](Error#errors-common-to-every-call) can also be
    /// returned.
    #[doc(alias = "purge_log_files")]
    pub async fn delete_logs(&self) -> Result<(), Error> {
        self.client
            .transport
            .call(Call::InstanceConfigDeleteLogs)
            .ack()
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_sends_the_section_and_the_name() {
        assert_eq!(InstanceConfigQuery::new().form().unwrap().text_pairs(), []);
        let whole_section = InstanceConfigQuery::new().section(Section::Rss);
        assert_eq!(
            whole_section.form().unwrap().text_pairs(),
            [("section", "rss")]
        );
        for (section, name) in [(Section::Misc, "api_key"), (Section::Servers, "any name")] {
            let query = InstanceConfigQuery::new().section(section).name(name);
            assert_eq!(
                query.form().unwrap().text_pairs(),
                [("section", section.as_str()), ("keyword", name)]
            );
        }
    }

    #[test]
    fn a_query_with_an_unusable_name_is_refused() {
        let query = InstanceConfigQuery::new();
        for (refused, rule) in [
            (query.clone().name("port"), "a name requires a section"),
            (
                query.clone().section(Section::Misc).name(" "),
                "expected nonblank text",
            ),
            (
                query.clone().section(Section::Servers).name(" "),
                "expected nonblank text",
            ),
        ] {
            assert!(matches!(
                refused.form(),
                Err(Error::InvalidInput(refusal)) if refusal.message() == rule
            ));
        }
        for (section, name) in [(Section::Logging, "port"), (Section::Misc, "unknown")] {
            assert!(matches!(
                query.clone().section(section).name(name).form(),
                Err(Error::NotFound {
                    what: NotFoundKind::Setting
                })
            ));
        }
    }

    #[test]
    fn only_a_category_is_looked_up_again_in_lowercase() {
        let query = |section, name: &str| InstanceConfigQuery::new().section(section).name(name);
        assert_eq!(
            query(Section::Categories, "TV").in_lowercase(),
            Some(query(Section::Categories, "tv"))
        );
        assert_eq!(query(Section::Categories, "tv").in_lowercase(), None);
        assert_eq!(query(Section::Servers, "TV").in_lowercase(), None);
    }

    #[test]
    fn a_category_is_saved_and_deleted_under_its_lowercase_name() {
        let name = ConfigEntryName::new("AniME").unwrap();
        assert_eq!(
            named_form(Section::Categories, "keyword", &name).text_pairs(),
            [("section", "categories"), ("keyword", "anime")]
        );
        assert_eq!(
            named_form(Section::Servers, "name", &name).text_pairs(),
            [("section", "servers"), ("name", "AniME")]
        );
    }

    #[test]
    fn an_entry_name_has_no_brackets_and_the_default_category_stays() {
        for name in ["", "   ", "a[b", "a]b"] {
            assert_eq!(
                ConfigEntryName::new(name).unwrap_err().message(),
                "expected a nonblank name without square brackets"
            );
        }
        // SABnzbd accepts this deletion, then resets the built-in categories on the next read.
        let default = RemovableCategory::try_from(ConfigEntryName::new("*").unwrap());
        assert_eq!(
            default.unwrap_err().message(),
            "the default category cannot be deleted"
        );
    }

    #[test]
    fn a_named_object_is_not_written_as_a_setting() {
        for (section, method) in [
            (Section::Servers, "save_server"),
            (Section::Categories, "save_category"),
            (Section::Rss, "save_rss_feed"),
            (Section::Sorters, "save_sorter"),
            (Section::Indexers, "save_indexer"),
        ] {
            assert!(matches!(
                WritableSetting::new(section, "item"),
                Err(Error::InvalidInput(refusal))
                    if refusal.message() == format!("use {method} for this section")
            ));
        }
    }

    #[test]
    fn every_setting_to_reset_must_be_writable() {
        MiscSettings::new(["history_limit", "bandwidth_max"]).unwrap_or_else(|error| {
            panic!("{error}");
        });
        assert!(matches!(
            MiscSettings::new(["history_limit", "inet_exposure"]),
            Err(Error::InvalidInput(_))
        ));
        assert!(matches!(
            MiscSettings::new(["history_limit", "bogus"]),
            Err(Error::NotFound { .. })
        ));
    }
}
