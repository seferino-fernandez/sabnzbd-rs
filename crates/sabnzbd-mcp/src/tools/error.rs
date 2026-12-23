//! Tool errors carry core's diagnostic chain in one text block.

use rmcp::model::{ContentBlock, IntoContents};
use sabnzbd_core::{Error, InvalidInput};

pub(super) struct ToolError(String);

impl From<Error> for ToolError {
    fn from(error: Error) -> Self {
        let uncertain = error.outcome_unknown();
        let mut message = format!("{:#}", anyhow::Error::from(error));
        if uncertain {
            message.push_str(". The instance may have acted, and a listing shows whether it did.");
        }
        Self(message)
    }
}

impl From<InvalidInput> for ToolError {
    fn from(error: InvalidInput) -> Self {
        Error::from(error).into()
    }
}

impl From<String> for ToolError {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl IntoContents for ToolError {
    fn into_contents(self) -> Vec<ContentBlock> {
        vec![ContentBlock::text(self.0)]
    }
}
