//! [`AppTools`]: the rmcp [`ServerHandler`] implementation, server info,
//! tool listing, and registry-backed dispatch.

use std::ops::Deref;
use std::sync::{Arc, OnceLock};

use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, Implementation, ListToolsResult,
    PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use sabnzbd_core::{CredentialKind, SabnzbdClient};

use super::confirm::ConsumedConfirmations;
use super::registry::{CallContext, ToolRegistry};
use super::{
    add, budget, history, indexers, instance, instance_config, job_files, orphaned_jobs, queue,
    servers,
};
use crate::config::ConfirmDestructive;

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;

/// Runtime settings controlling which tools are advertised and how they execute.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ToolOptions {
    pub(crate) read_only: bool,
    pub(crate) confirm_destructive: ConfirmDestructive,
    pub(crate) max_response_bytes: usize,
}

/// Builds the full registry of every MCP tool before startup filtering.
pub(super) fn all_tools() -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    instance::register(&mut registry);
    queue::register(&mut registry);
    add::register(&mut registry);
    job_files::register(&mut registry);
    history::register(&mut registry);
    orphaned_jobs::register(&mut registry);
    servers::register(&mut registry);
    indexers::register(&mut registry);
    instance_config::register(&mut registry);
    registry
}

/// Smallest response budget guaranteed to fit the longest read-tool overflow
/// diagnostic.
pub(crate) fn min_response_bytes() -> usize {
    static FLOOR: OnceLock<usize> = OnceLock::new();
    *FLOOR.get_or_init(|| {
        budget::min_response_bytes_for(
            all_tools()
                .entries()
                .filter(|entry| entry.call.is_read())
                .map(|entry| entry.narrowing),
        )
    })
}

/// MCP tool handler for the `SABnzbd` API.
///
/// A cheap handle: cloning it bumps one reference count, so every request
/// shares the client, the tool registry and the advertised tools built by
/// [`AppTools::new`].
#[derive(Clone)]
pub(crate) struct AppTools(Arc<Inner>);

/// The state every [`AppTools`] handle shares.
#[derive(Clone)]
pub(crate) struct Inner {
    /// The upstream API client every tool calls.
    pub(super) client: SabnzbdClient,
    /// Every visible tool, with its input and output schemas already closed.
    pub(super) registry: ToolRegistry,
    /// The tools `tools/list` advertises: the registry's tools, sorted by name.
    pub(super) advertised: ListToolsResult,
    /// Instructions for the tool list fixed at startup.
    pub(super) instructions: String,
    /// Maximum number of bytes in a completed read's text.
    pub(super) max_response_bytes: usize,
    /// Policy controlling confirmation for destructive tools.
    pub(crate) confirm_destructive: ConfirmDestructive,
    /// The confirmations already used, shared by every handle so each runs
    /// its tool at most once.
    pub(super) consumed_confirmations: Arc<ConsumedConfirmations>,
}

impl AppTools {
    /// Register only tools available with this credential and read-only setting.
    pub(crate) fn new(client: SabnzbdClient, options: ToolOptions) -> Self {
        let api_key = client.credential_kind() == CredentialKind::ApiKey;
        let registry = all_tools().filter(options.read_only, api_key);
        let advertised = ListToolsResult::with_all_items(registry.list_all())
            .with_ttl_ms(300_000)
            .with_cache_scope(CacheScope::Private);
        Self(Arc::new(Inner {
            client,
            registry,
            advertised,
            instructions: instructions(options.read_only, api_key),
            max_response_bytes: options.max_response_bytes,
            confirm_destructive: options.confirm_destructive,
            consumed_confirmations: Arc::default(),
        }))
    }

    /// Sets the confirmation policy for destructive tools.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_confirm_destructive(mut self, policy: ConfirmDestructive) -> Self {
        // Unshared right after `new`, so this updates in place.
        Arc::make_mut(&mut self.0).confirm_destructive = policy;
        self
    }

    /// The shared tool registry, schemas already closed.
    #[cfg(test)]
    pub(super) fn registry(&self) -> &ToolRegistry {
        &self.0.registry
    }

    /// Whether `self` and `other` share one [`Inner`].
    #[cfg(test)]
    pub(crate) fn shares_state_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Deref for AppTools {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

fn instructions(read_only: bool, api_key: bool) -> String {
    let base = include_str!("instructions.md").trim_end();
    let mode = match (read_only, api_key) {
        (false, true) => return base.to_owned(),
        (true, true) => {
            "This server is in read-only mode, so it lists only the tools that change nothing."
        }
        (false, false) => {
            "This server holds an NZB key, which can only add jobs, so it lists only the tools that add a job and the version and credential checks."
        }
        (true, false) => {
            "This server is in read-only mode and holds an NZB key, so it lists only the version and credential checks."
        }
    };
    format!("{base}\n\n{mode}")
}

impl ServerHandler for AppTools {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        // Named explicitly rather than taken from `ProtocolVersion::LATEST`,
        // which follows the SDK and may move past what this server implements.
        info.protocol_version = ProtocolVersion::V_2026_07_28;
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info.server_info = Implementation::new(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
            .with_description(env!("CARGO_PKG_DESCRIPTION"));
        info.instructions = Some(self.instructions.clone());
        info
    }

    /// Advertises the tools selected at startup to every caller.
    #[expect(
        clippy::unused_async_trait_impl,
        reason = "the handler builds its response only when the returned future is polled"
    )]
    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(self.advertised.clone())
    }

    /// Runs a tool call through confirmation state verification, single-pass
    /// typed decoding, destructive-tool confirmation, the typed handler and
    /// the response budget.
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        tracing::info!(tool = %request.name, "call_tool");
        self.registry
            .call(
                request,
                CallContext {
                    client: &self.client,
                    confirm_destructive: self.confirm_destructive,
                    max_response_bytes: self.max_response_bytes,
                    consumed: &self.consumed_confirmations,
                    request_context: &context,
                },
            )
            .await
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.registry.get(name).map(|entry| entry.attr.clone())
    }
}
