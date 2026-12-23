use super::{Dashboard, InstanceStatus, InstanceStatusServer, ServerConnection, Warning};
use crate::{
    CategoryName,
    decode::{Decoded, WireObject, WireValue},
    queue_status::QueueStatusFields,
    transport::DecodeError,
};

pub(super) fn decode_categories(root: &WireObject<'_>) -> Result<Vec<CategoryName>, DecodeError> {
    root.field("categories")
        .map_err(DecodeError::InvalidField)?
        .array("categories")
        .map_err(DecodeError::InvalidField)?
        .into_iter()
        .map(|name| name.category_name("categories"))
        .collect::<Decoded<_>>()
        .map_err(DecodeError::InvalidField)
}

pub(super) fn decode_scripts(root: &WireObject<'_>) -> Result<Vec<String>, DecodeError> {
    let scripts = root
        .field("scripts")
        .map_err(DecodeError::InvalidField)?
        .array("scripts")
        .map_err(DecodeError::InvalidField)?;
    let leading_placeholder = scripts.first().is_some_and(|name| name.is_string("None"));
    scripts
        .into_iter()
        .skip(usize::from(leading_placeholder))
        .map(|name| name.plain_text("scripts"))
        .collect::<Decoded<_>>()
        .map_err(DecodeError::InvalidField)
}

pub(super) fn decode_translation(root: &WireObject<'_>) -> Result<String, DecodeError> {
    root.instance_text("value")
        .map_err(DecodeError::InvalidField)
}

pub(super) fn decode_warnings(root: &WireObject<'_>) -> Decoded<Vec<Warning>> {
    root.rows("warnings", decode_warning)
}

pub(super) fn decode_status(
    root: &WireObject<'_>,
    skip_dashboard: bool,
) -> Result<InstanceStatus, DecodeError> {
    let status = root.object("status").map_err(DecodeError::InvalidField)?;
    let shared = QueueStatusFields::from_wire(&status)?;
    let dashboard = if skip_dashboard {
        None
    } else {
        Some(decode_dashboard(&status)?)
    };
    let orphaned_jobs = status.plain_text_list("folders")?;
    Ok(InstanceStatus {
        version: shared.version,
        paused: shared.paused,
        all_paused: shared.all_paused,
        pause_time_left: shared.pause_time_left,
        speed_limit_bytes_per_second: shared.speed_limit_bytes_per_second,
        temporary_folder_free_bytes: shared.temporary_folder_free_bytes,
        temporary_folder_total_bytes: shared.temporary_folder_total_bytes,
        completed_folder_free_bytes: shared.completed_folder_free_bytes,
        completed_folder_total_bytes: shared.completed_folder_total_bytes,
        quota_bytes: shared.quota_bytes,
        quota_left_bytes: shared.quota_left_bytes,
        cached_articles: shared.cached_articles,
        cache_bytes: shared.cache_bytes,
        warning_count: shared.warning_count,
        on_finish_action: shared.on_finish_action,
        uptime: status.age("uptime")?.ok_or("uptime")?,
        process_id: status.count("pid")?,
        language: status.plain_text("active_lang")?,
        right_to_left: status.boolean("rtl")?,
        color_scheme: status.optional_plain_text("color_scheme")?,
        help_url: status.plain_text("confighelpuri")?,
        url_base: status.optional_plain_text("url_base")?,
        windows: status.boolean("windows")?,
        macos: status.boolean("macos")?,
        power_options: status.boolean("power_options")?,
        post_processing_pause_scheduled: status.boolean("pp_pause_event")?,
        new_release: status.optional_plain_text("new_release")?,
        new_release_url: status.optional_plain_text("new_rel_url")?,
        cache_buster: status.plain_text("cache_buster")?,
        data_folder: status.plain_text("my_lcldata")?,
        home_folder: status.plain_text("my_home")?,
        web_folder: status.plain_text("webdir")?,
        temporary_folder: status.plain_text("downloaddir")?,
        completed_folder: status.plain_text("completedir")?,
        config_file: status.plain_text("configfn")?,
        log_file: status.optional_plain_text("logfile")?,
        web_log_file: status.optional_plain_text("weblogfile")?,
        log_level: status
            .signed("loglevel")
            .ok()
            .and_then(|v| v.try_into().ok())
            .ok_or("loglevel")?,
        load_average: status.optional_plain_text("loadavg")?,
        assembler_delays_today: status.count("delayed_assembler")?,
        orphaned_jobs,
        warnings: status.rows("warnings", decode_warning)?,
        processor_score: status
            .optional("pystone", WireValue::count)?
            .filter(|score| *score != 0),
        temporary_folder_speed_bytes_per_second: benchmark_speed(&status, "downloaddirspeed")?,
        completed_folder_speed_bytes_per_second: benchmark_speed(&status, "completedirspeed")?,
        internet_speed_bytes_per_second: benchmark_speed(&status, "internetbandwidth")?,
        dashboard,
        servers: status.rows("servers", decode_server)?,
    })
}

fn decode_dashboard(status: &WireObject<'_>) -> Decoded<Dashboard> {
    Ok(Dashboard {
        socks5_proxy: status.optional_url_text("active_socks5_proxy")?,
        local_ipv4: status.optional_plain_text("localipv4")?,
        public_ipv4: status.optional_plain_text("publicipv4")?,
        ipv6: status.optional_plain_text("ipv6")?,
        dns_lookup_works: status.boolean("dnslookup")?,
    })
}

fn decode_server(server: &WireObject<'_>) -> Decoded<InstanceStatusServer> {
    Ok(InstanceStatusServer {
        display_name: server.plain_text("servername")?,
        active: server.boolean("serveractive")?,
        active_connections: server.count("serveractiveconn")?,
        total_connections: server.count("servertotalconn")?,
        busy_connections: server.rows("serverconnections", decode_connection)?,
        tls: server.boolean("serverssl")?,
        tls_info: server.optional_plain_text("serversslinfo")?,
        address: server.optional_plain_text("serveripaddress")?,
        canonical_name: server.optional_plain_text("servercanonname")?,
        warning: server.optional_instance_text("serverwarning")?,
        error: server.optional_instance_text("servererror")?,
        priority: server
            .unsigned("serverpriority")
            .ok()
            .and_then(|v| v.try_into().ok())
            .ok_or("serverpriority")?,
        optional: server.boolean("serveroptional")?,
        speed_bytes_per_second: server.size_bytes("serverbps")?,
    })
}

fn decode_connection(connection: &WireObject<'_>) -> Decoded<ServerConnection> {
    Ok(ServerConnection {
        thread: connection.count("thrdnum")?,
        article: connection.plain_text("art_name")?,
        file_name: connection.plain_text("nzf_name")?,
        job_name: connection.plain_text("nzo_name")?,
    })
}

fn decode_warning(warning: &WireObject<'_>) -> Decoded<Warning> {
    Ok(Warning {
        level: warning.reply_enum("type")?,
        text: warning.instance_text("text")?,
        logged_at: warning.timestamp("time")?.ok_or("time")?,
        origin: warning.plain_text("origin")?,
    })
}

fn benchmark_speed(status: &WireObject<'_>, field: &'static str) -> Decoded<Option<u64>> {
    Ok(status
        .optional(field, |value| value.scaled_bytes(1 << 20))?
        .filter(|bytes| *bytes != 0))
}
