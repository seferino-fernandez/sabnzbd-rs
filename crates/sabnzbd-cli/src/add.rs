//! Resolve an NZB source and submit it with the requested job options.

use crate::{commands::CommandOutcome, diagnostic::CliError, inputs, io::Io, output::Reply};
use clap::Args;
use sabnzbd_core::input;
use sabnzbd_core::{
    AddOptions, NzbUpload, SabnzbdClient,
    input::{NonBlank, NzbUrl, PostProcessingLevel, Priority},
};
use std::{io::Read as _, path::Path};

pub(crate) const ABOUT: &str = "Add an NZB from a URL, a file, or standard input.";
pub(crate) const LONG_ABOUT: &str = "Add an NZB from a URL, a file, or standard input.

SABnzbd queues a placeholder for a URL and fetches the NZB later. A successful reply can include a job sent straight to failed history, for example because it was a duplicate or had an unwanted extension.

SABnzbd treats name{{password}} and name/password as job names with an embedded archive password.

SABnzbd 5.1.3 accepted a valid NZB uploaded as small.txt. The upload filename's extension is unchecked. An archive of NZBs can return several job IDs.";
pub(crate) const EXAMPLES: &str = "Examples:
  sabnzbd add https://indexer.example/jobs/episode.nzb
  sabnzbd add ./episode.nzb --paused
  sabnzbd add - --name Episode < episode.nzb
  sabnzbd add /nzb/episode.nzb --on-instance";

#[derive(Args)]
pub(crate) struct AddArgs {
    /// HTTP(S) URL, local file to upload, or '-' for standard input (requires --name and redirected input).
    nzb: String,
    /// Read a path on the instance's machine. Incompatible with a URL or '-'.
    #[arg(long)]
    on_instance: bool,
    /// Override the job name. For standard input, also use this name with .nzb for the upload.
    #[arg(long)]
    name: Option<String>,
    /// Set the category (use '*' for Default). Omit to use the category default.
    #[arg(long)]
    category: Option<input::CategoryName>,
    /// Set the priority. Omit to use the category default unless --paused is set.
    #[arg(long, value_enum)]
    priority: Option<Priority>,
    /// Run a named script. Omit both script flags to use the category default.
    #[arg(long)]
    script: Option<input::ScriptName>,
    /// Run no script.
    #[arg(long, conflicts_with = "script")]
    no_script: bool,
    /// Set the post-processing level. Omit to use the category default.
    #[arg(long, value_enum, value_name = "LEVEL")]
    post_processing: Option<PostProcessingLevel>,
    /// Set the job's archive password.
    #[arg(long)]
    password: Option<String>,
    /// Add the job paused.
    #[arg(long, conflicts_with = "priority")]
    paused: bool,
}

enum Source {
    Url(NzbUrl),
    Upload(NzbUpload),
    InstancePath(NonBlank),
}

impl Source {
    fn read(
        nzb: String,
        on_instance: bool,
        name: Option<&str>,
        io: &mut Io,
    ) -> Result<Self, CliError> {
        let url = NzbUrl::new(&nzb);
        if on_instance {
            return Ok(Self::InstancePath(
                NonBlank::new(nzb).map_err(|error| CliError::usage(format!("NZB: {error}")))?,
            ));
        }
        if let Ok(url) = url {
            return Ok(Self::Url(url));
        }
        if nzb == "-" {
            let name = name.ok_or_else(|| CliError::usage("add - requires --name"))?;
            let mut bytes = Vec::new();
            io.stdin().read_to_end(&mut bytes).map_err(|error| {
                CliError::usage(format!("cannot read NZB from standard input: {error}"))
            })?;
            let upload = NzbUpload::new(format!("{name}.nzb"), bytes)
                .map_err(|error| CliError::usage(format!("NZB: {error}")))?;
            return Ok(Self::Upload(upload));
        }
        Ok(Self::Upload(inputs::read_nzb_file(
            "NZB",
            Path::new(&nzb),
            io,
        )?))
    }
}

pub(crate) struct PreparedAdd {
    source: Source,
    options: AddOptions,
}

impl AddArgs {
    pub(crate) fn pre_config_error(&self, stdin_is_terminal: bool) -> Option<&'static str> {
        if self.on_instance && (self.nzb == "-" || NzbUrl::new(&self.nzb).is_ok()) {
            return Some("--on-instance requires a path on the instance");
        }
        if self.nzb == "-" {
            if stdin_is_terminal {
                return Some("standard input is a terminal; redirect an NZB to add -");
            }
            if self.name.is_none() {
                return Some("add - requires --name");
            }
        }
        None
    }

    pub(crate) fn prepare(self, io: &mut Io) -> Result<PreparedAdd, CliError> {
        let source = Source::read(self.nzb, self.on_instance, self.name.as_deref(), io)?;
        let mut options = AddOptions::new();
        if let Some(name) = self.name {
            options = options.name(name);
        }
        if let Some(category) = self.category {
            options = options.category(category);
        }
        if let Some(priority) = self.priority {
            options = options.priority(priority);
        }
        if let Some(script) = self.script {
            options = options.script(input::ScriptChoice::Named(script));
        } else if self.no_script {
            options = options.script(input::ScriptChoice::NoScript);
        }
        if let Some(level) = self.post_processing {
            options = options.post_processing_level(level);
        }
        if let Some(password) = self.password {
            options = options.password(password);
        }
        if self.paused {
            options = options.paused();
        }
        Ok(PreparedAdd { source, options })
    }
}

impl PreparedAdd {
    pub(crate) async fn run(self, client: &SabnzbdClient) -> Result<CommandOutcome, CliError> {
        let queue = client.queue();
        let added = match self.source {
            Source::Url(url) => queue.add_url(&url, &self.options).await?,
            Source::Upload(upload) => queue.add_upload(&upload, &self.options).await?,
            Source::InstancePath(path) => queue.add_path(&path, &self.options).await?,
        };
        let ids: Vec<&str> = added
            .job_ids
            .iter()
            .map(sabnzbd_core::JobId::as_str)
            .collect();
        let sentence = match ids.as_slice() {
            [] => "SABnzbd reported no job IDs.".into(),
            [id] => format!("SABnzbd reported job ID {id}."),
            _ => format!("SABnzbd reported job IDs {}.", ids.join(", ")),
        };
        Ok(CommandOutcome::ok(Reply::sentence(&added, sentence)?))
    }
}
