//! Local NZB file validation and reading, shared by add and retry uploads.

use std::path::Path;

use sabnzbd_core::NzbUpload;

use super::error::ToolError;

const NZB_EXTENSIONS: [&str; 6] = ["nzb", "gz", "bz2", "zip", "rar", "7z"];

pub(super) async fn read_nzb_upload(argument: &str, value: &str) -> Result<NzbUpload, ToolError> {
    let path = Path::new(value);
    if !path.is_absolute() {
        return Err(format!("{argument}: expected an absolute path").into());
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{argument}: expected a file name"))?;
    if !file_name.rsplit_once('.').is_some_and(|(_, extension)| {
        NZB_EXTENSIONS
            .iter()
            .any(|allowed| extension.eq_ignore_ascii_case(allowed))
    }) {
        return Err(
            format!("{argument}: expected a .nzb, .gz, .bz2, .zip, .rar or .7z file").into(),
        );
    }
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|error| format!("{argument}: could not inspect file: {error}"))?;
    if !metadata.is_file() {
        return Err(format!("{argument}: expected a regular file").into());
    }
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|error| format!("{argument}: could not read file: {error}"))?;
    NzbUpload::new(file_name, bytes).map_err(|error| format!("{argument}: {error}").into())
}
