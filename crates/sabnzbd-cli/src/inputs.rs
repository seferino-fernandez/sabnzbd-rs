//! Shared CLI input types and local file readers.

use crate::{diagnostic::CliError, io::Io};
use clap::builder::{PathBufValueParser, TypedValueParser, ValueParserFactory};
use sabnzbd_core::{
    NzbUpload, Secret,
    input::{IndexerApiKey, ServerPassword},
};
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

/// A local file path parsed by clap that rejects `"-"` (standard input).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LocalFilePath(PathBuf);

impl LocalFilePath {
    pub(crate) fn as_path(&self) -> &Path {
        &self.0
    }

    fn try_from_path(path: PathBuf) -> Result<Self, &'static str> {
        if path.as_os_str() == "-" {
            return Err("requires a local file path");
        }
        Ok(Self(path))
    }
}

impl AsRef<Path> for LocalFilePath {
    fn as_ref(&self) -> &Path {
        self.as_path()
    }
}

/// Clap value parser for [`LocalFilePath`].
#[derive(Clone, Debug, Default)]
pub(crate) struct LocalFilePathParser;

impl ValueParserFactory for LocalFilePath {
    type Parser = LocalFilePathParser;

    fn value_parser() -> Self::Parser {
        LocalFilePathParser
    }
}

impl TypedValueParser for LocalFilePathParser {
    type Value = LocalFilePath;

    fn parse_ref(
        &self,
        cmd: &clap::Command,
        arg: Option<&clap::Arg>,
        value: &OsStr,
    ) -> Result<Self::Value, clap::Error> {
        PathBufValueParser::new()
            .try_map(LocalFilePath::try_from_path)
            .parse_ref(cmd, arg, value)
    }
}

/// Reads an NZB upload from a local file path, honoring [`Io`]'s working directory.
pub(crate) fn read_nzb_file(argument: &str, path: &Path, io: &Io) -> Result<NzbUpload, CliError> {
    let file_name = path
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .ok_or_else(|| {
            CliError::Usage(format!(
                "{argument}: expected a file name in {}",
                path.display()
            ))
        })?;
    let resolved = io.resolve_path(path);
    let bytes = fs::read(resolved.as_ref()).map_err(|error| {
        CliError::Usage(format!(
            "{argument}: cannot read NZB file {}: {error}",
            path.display()
        ))
    })?;
    NzbUpload::new(file_name, bytes)
        .map_err(|error| CliError::Usage(format!("{argument}: {error}")))
}

/// Reads a trimmed secret value from a local file path, honoring [`Io`]'s working directory.
pub(crate) fn read_secret_file(flag: &str, path: &Path, io: &Io) -> Result<Secret, CliError> {
    let resolved = io.resolve_path(path);
    let contents = fs::read_to_string(resolved.as_ref())
        .map_err(|error| CliError::Usage(format!("could not read the file for {flag}: {error}")))?;
    Ok(Secret::from(contents.trim_end()))
}

/// Reads and validates a server password from `--password-file`.
pub(crate) fn read_password_file(path: &Path, io: &Io) -> Result<ServerPassword, CliError> {
    read_secret_file("--password-file", path, io)?
        .try_into()
        .map_err(|error| CliError::usage(format!("--password-file: {error}")))
}

/// Reads and validates an indexer's API key from `--indexer-key-file`.
pub(crate) fn read_indexer_key_file(path: &Path, io: &Io) -> Result<IndexerApiKey, CliError> {
    read_secret_file("--indexer-key-file", path, io)?
        .try_into()
        .map_err(|error| CliError::usage(format!("--indexer-key-file: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Debug, Parser)]
    struct Sample {
        #[arg(long, value_name = "FILE")]
        file: LocalFilePath,
    }

    #[test]
    fn local_file_path_rejects_dash_at_parse_time() {
        let error = Sample::try_parse_from(["sample", "--file", "-"]).unwrap_err();
        assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation);
        let rendered = error.to_string();
        assert!(rendered.contains("--file <FILE>"), "{rendered}");
        assert!(
            rendered.contains("requires a local file path"),
            "{rendered}"
        );
    }

    #[test]
    fn local_file_path_accepts_regular_path_and_rejects_empty() {
        let parsed = Sample::try_parse_from(["sample", "--file", "./episode.nzb"]).unwrap();
        assert_eq!(parsed.file.as_path(), Path::new("./episode.nzb"));

        let error = Sample::try_parse_from(["sample", "--file", ""]).unwrap_err();
        assert_eq!(error.kind(), clap::error::ErrorKind::InvalidValue);
    }

    #[cfg(unix)]
    #[test]
    fn local_file_path_preserves_non_utf8_paths() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt as _;

        let raw = OsString::from_vec(vec![
            b'/', b't', b'm', b'p', b'/', 0xff, b'.', b'n', b'z', b'b',
        ]);
        let parsed = Sample::try_parse_from([
            OsString::from("sample"),
            OsString::from("--file"),
            raw.clone(),
        ])
        .unwrap();
        assert_eq!(parsed.file.as_path().as_os_str(), raw.as_os_str());
    }
}
