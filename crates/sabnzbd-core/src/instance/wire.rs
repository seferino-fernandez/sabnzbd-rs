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
        .map(|name| name.text("scripts"))
        .collect::<Decoded<_>>()
        .map_err(DecodeError::InvalidField)
}

pub(super) fn decode_translation(root: &WireObject<'_>) -> Result<String, DecodeError> {
    root.text("value").map_err(DecodeError::InvalidField)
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
    let orphaned_jobs = status.text_list("folders")?;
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
        language: status.text("active_lang")?,
        right_to_left: status.boolean("rtl")?,
        color_scheme: status.optional_text("color_scheme")?,
        help_url: status.text("confighelpuri")?,
        url_base: status.optional_text("url_base")?,
        windows: status.boolean("windows")?,
        macos: status.boolean("macos")?,
        power_options: status.boolean("power_options")?,
        post_processing_pause_scheduled: status.boolean("pp_pause_event")?,
        new_release: status.optional_text("new_release")?,
        new_release_url: status.optional_text("new_rel_url")?,
        cache_buster: status.text("cache_buster")?,
        data_folder: status.text("my_lcldata")?,
        home_folder: status.text("my_home")?,
        web_folder: status.text("webdir")?,
        temporary_folder: status.text("downloaddir")?,
        completed_folder: status.text("completedir")?,
        config_file: status.text("configfn")?,
        log_file: status.optional_text("logfile")?,
        web_log_file: status.optional_text("weblogfile")?,
        log_level: status
            .signed("loglevel")
            .ok()
            .and_then(|v| v.try_into().ok())
            .ok_or("loglevel")?,
        load_average: status.optional_text("loadavg")?,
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
        socks5_proxy: status.optional_text("active_socks5_proxy")?,
        local_ipv4: status.optional_text("localipv4")?,
        public_ipv4: status.optional_text("publicipv4")?,
        ipv6: status.optional_text("ipv6")?,
        dns_lookup_works: status.boolean("dnslookup")?,
    })
}

fn decode_server(server: &WireObject<'_>) -> Decoded<InstanceStatusServer> {
    Ok(InstanceStatusServer {
        display_name: server.text("servername")?,
        active: server.boolean("serveractive")?,
        active_connections: server.count("serveractiveconn")?,
        total_connections: server.count("servertotalconn")?,
        busy_connections: server.rows("serverconnections", decode_connection)?,
        tls: server.boolean("serverssl")?,
        tls_info: server.optional_text("serversslinfo")?,
        address: server.optional_text("serveripaddress")?,
        canonical_name: server.optional_text("servercanonname")?,
        warning: server.optional_text("serverwarning")?,
        error: server.optional_text("servererror")?,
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
        article: connection.text("art_name")?,
        file_name: connection.text("nzf_name")?,
        job_name: connection.text("nzo_name")?,
    })
}

fn decode_warning(warning: &WireObject<'_>) -> Decoded<Warning> {
    Ok(Warning {
        level: warning.reply_enum("type")?,
        text: warning.text("text")?,
        logged_at: warning.timestamp("time")?.ok_or("time")?,
        origin: warning.text("origin")?,
    })
}

fn benchmark_speed(status: &WireObject<'_>, field: &'static str) -> Decoded<Option<u64>> {
    Ok(status
        .optional(field, |value| value.scaled_bytes(1 << 20))?
        .filter(|bytes| *bytes != 0))
}

#[cfg(test)]
mod tests {
    use super::{
        decode_categories, decode_scripts, decode_status, decode_translation, decode_warnings,
    };
    use crate::{InstanceStatus, decode::test_reply, transport::DecodeError};
    use serde_json::{Value, json};

    const STATUS: &str = r#"{"status": {
        "version": "5.2.1", "paused": true, "paused_all": false, "pause_int": "9:30",
        "speedlimit_abs": "204800", "diskspace1": "1.50", "diskspacetotal1": "2.00",
        "diskspace2": "2.50", "diskspacetotal2": "3.00", "have_quota": true, "quota": "100 KB",
        "left_quota": "-110 KB", "cache_art": "4", "cache_size": "32 KB", "have_warnings": "1",
        "finishaction": "shutdown_program", "uptime": "6m", "pid": 153, "active_lang": "zh_CN",
        "rtl": false, "color_scheme": "Auto", "confighelpuri": "https://help.example/5.2/",
        "url_base": "/sabnzbd", "windows": false, "macos": true, "power_options": false,
        "pp_pause_event": true, "new_release": "5.3.0", "new_rel_url": "https://new.example",
        "cache_buster": "5.2.1-a647", "my_lcldata": "/config", "my_home": "/home",
        "webdir": "/app/web", "downloaddir": "/incomplete", "completedir": "/complete",
        "configfn": "/config/sabnzbd.ini", "logfile": "/logs/sabnzbd.log",
        "weblogfile": "/logs/web.log", "loglevel": "-1", "loadavg": "0.13 | V=152M",
        "delayed_assembler": 7, "folders": ["Old job"],
        "warnings": [{"type": "wArNiNg", "text": "没有活动的服务器！", "time": "1795384946",
                      "origin": "downloader.py579"}],
        "pystone": 698583, "downloaddirspeed": 457.5, "completedirspeed": 731.25,
        "internetbandwidth": 2.5,
        "active_socks5_proxy": "socks5://user:password@host:1080?token=two words",
        "localipv4": "192.0.2.2", "publicipv4": "192.0.2.3", "ipv6": "2001:db8::1",
        "dnslookup": true,
        "servers": [{
            "servername": "news", "serveractive": true, "serveractiveconn": 1,
            "servertotalconn": 8,
            "serverconnections": [{"thrdnum": 3, "art_name": "article@news",
                                   "nzf_name": "pack.7z", "nzo_name": "Pack"}],
            "serverssl": 1, "serversslinfo": "TLSv1.3", "serveripaddress": "192.0.2.1",
            "servercanonname": "news.example", "serverwarning": "正在解析地址",
            "servererror": "无法连接到服务器", "serverpriority": 2, "serveroptional": 0,
            "serverbps": "2048"
        }]
    }}"#;

    fn status_reply() -> Value {
        serde_json::from_str(STATUS).unwrap()
    }

    fn decode(reply: &Value, skip_dashboard: bool) -> Result<InstanceStatus, DecodeError> {
        decode_status(&test_reply(&reply.to_string()), skip_dashboard)
    }

    #[test]
    fn a_status_reply_fills_every_field() {
        let expected: Value = serde_json::from_str(
            r#"{
                "version": "5.2.1", "paused": true, "all_paused": false,
                "pause_time_left_seconds": 570, "speed_limit_bytes_per_second": 204800,
                "temporary_folder_free_bytes": 1610612736,
                "temporary_folder_total_bytes": 2147483648,
                "completed_folder_free_bytes": 2684354560,
                "completed_folder_total_bytes": 3221225472,
                "quota_bytes": 102400, "quota_left_bytes": -112640, "cached_articles": 4,
                "cache_bytes": 32768, "warning_count": 1,
                "on_finish_action": "shut_down_instance", "uptime_seconds": 360,
                "process_id": 153, "language": "zh_CN", "right_to_left": false,
                "color_scheme": "Auto", "help_url": "https://help.example/5.2/",
                "url_base": "/sabnzbd", "windows": false, "macos": true, "power_options": false,
                "post_processing_pause_scheduled": true, "new_release": "5.3.0",
                "new_release_url": "https://new.example", "cache_buster": "5.2.1-a647",
                "data_folder": "/config", "home_folder": "/home", "web_folder": "/app/web",
                "temporary_folder": "/incomplete", "completed_folder": "/complete",
                "config_file": "/config/sabnzbd.ini", "log_file": "/logs/sabnzbd.log",
                "web_log_file": "/logs/web.log", "log_level": -1,
                "load_average": "0.13 | V=152M", "assembler_delays_today": 7,
                "orphaned_jobs": ["Old job"],
                "warnings": [{"level": "warning", "text": "没有活动的服务器！",
                              "logged_at": "2026-11-22T22:02:26Z", "origin": "downloader.py579"}],
                "processor_score": 698583,
                "temporary_folder_speed_bytes_per_second": 479723520,
                "completed_folder_speed_bytes_per_second": 766771200,
                "internet_speed_bytes_per_second": 2621440,
                "dashboard": {
                    "socks5_proxy": "socks5://user:password@host:1080?token=two words",
                    "local_ipv4": "192.0.2.2", "public_ipv4": "192.0.2.3",
                    "ipv6": "2001:db8::1", "dns_lookup_works": true
                },
                "servers": [{
                    "display_name": "news", "active": true, "active_connections": 1,
                    "total_connections": 8,
                    "busy_connections": [{"thread": 3, "article": "article@news",
                                          "file_name": "pack.7z", "job_name": "Pack"}],
                    "tls": true, "tls_info": "TLSv1.3", "address": "192.0.2.1",
                    "canonical_name": "news.example", "warning": "正在解析地址",
                    "error": "无法连接到服务器", "priority": 2, "optional": false,
                    "speed_bytes_per_second": 2048
                }]
            }"#,
        )
        .unwrap();
        let status = decode(&status_reply(), false).unwrap();
        assert_eq!(serde_json::to_value(&status).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<InstanceStatus>(expected).unwrap(),
            status
        );
    }

    #[test]
    fn blank_values_and_speeds_not_measured_are_absent() {
        let mut reply = status_reply();
        for (field, blank) in [
            ("color_scheme", json!("")),
            ("url_base", json!("")),
            ("new_release", json!(null)),
            ("new_rel_url", json!(null)),
            ("logfile", json!(null)),
            ("weblogfile", json!(null)),
            ("loadavg", json!("")),
            ("pystone", json!(0)),
            ("downloaddirspeed", json!(0.0)),
            ("completedirspeed", json!(0)),
            ("internetbandwidth", json!(0.0)),
        ] {
            reply["status"][field] = blank;
        }
        let server = &mut reply["status"]["servers"][0];
        server["serversslinfo"] = json!("");
        server["serveripaddress"] = json!(null);
        server["servercanonname"] = json!(null);
        server["serverwarning"] = json!("");
        server["servererror"] = json!("");

        let status = serde_json::to_value(decode(&reply, true).unwrap()).unwrap();
        let absent = |model: &Value| -> Vec<String> {
            let fields = model.as_object().into_iter().flatten();
            let mut names: Vec<_> = fields
                .filter(|(_, value)| value.is_null())
                .map(|(name, _)| name.clone())
                .collect();
            names.sort();
            names
        };
        assert_eq!(
            absent(&status),
            [
                "color_scheme",
                "completed_folder_speed_bytes_per_second",
                "internet_speed_bytes_per_second",
                "load_average",
                "log_file",
                "new_release",
                "new_release_url",
                "processor_score",
                "temporary_folder_speed_bytes_per_second",
                "url_base",
                "web_log_file",
            ]
        );
        assert_eq!(
            absent(&status["servers"][0]),
            ["address", "canonical_name", "error", "tls_info", "warning"]
        );
    }

    #[test]
    fn the_dashboard_is_read_only_when_it_was_asked_for() {
        let mut reply = status_reply();
        reply["status"].as_object_mut().unwrap().remove("dnslookup");
        assert_eq!(decode(&reply, true).unwrap().dashboard, None);
        assert_eq!(
            decode(&reply, false).unwrap_err(),
            DecodeError::InvalidOrMissing("dnslookup")
        );
    }

    #[test]
    fn an_unreadable_status_field_is_named() {
        for (path, value, field) in [
            ("/status/paused", json!("maybe"), "paused"),
            ("/status/uptime", json!("0"), "uptime"),
            ("/status/pid", json!(-1), "pid"),
            ("/status/loglevel", json!("300"), "loglevel"),
            ("/status/folders", json!([1]), "folders"),
            (
                "/status/downloaddirspeed",
                json!("fast"),
                "downloaddirspeed",
            ),
            ("/status/warnings/0/time", json!("yesterday"), "time"),
            (
                "/status/servers/0/serverpriority",
                json!(256),
                "serverpriority",
            ),
            (
                "/status/servers/0/serverconnections/0/thrdnum",
                json!(null),
                "thrdnum",
            ),
        ] {
            let mut reply = status_reply();
            *reply.pointer_mut(path).unwrap() = value;
            assert_eq!(
                decode(&reply, false).unwrap_err(),
                DecodeError::InvalidOrMissing(field)
            );
        }
    }

    #[test]
    fn warnings_keep_their_text_and_an_unknown_level() {
        let text = "password=secret at https://us:pw@example.test/path?token=secret";
        let reply = json!({"warnings": [
            {"type": "CRITICAL", "text": text, "time": 1_795_384_947, "origin": "a.py1"},
            {"type": "NOTICE", "text": "new level", "time": 1_795_384_948, "origin": "b.py2"}
        ]});
        let warnings = decode_warnings(&test_reply(&reply.to_string())).unwrap();
        assert_eq!(
            serde_json::to_value(warnings).unwrap(),
            json!([
                {"level": "critical", "text": text, "logged_at": "2026-11-22T22:02:27Z",
                 "origin": "a.py1"},
                {"level": "NOTICE", "text": "new level", "logged_at": "2026-11-22T22:02:28Z",
                 "origin": "b.py2"}
            ])
        );
    }

    #[test]
    fn category_and_script_names_are_listed_without_the_leading_none() {
        let categories = decode_categories(&test_reply(r#"{"categories": ["*", "tv"]}"#)).unwrap();
        assert_eq!(
            serde_json::to_value(categories).unwrap(),
            json!(["*", "tv"])
        );
        for (reply, scripts) in [
            (r#"{"scripts": ["None", "ok.sh"]}"#, &["ok.sh"][..]),
            (r#"{"scripts": ["ok.sh", "None"]}"#, &["ok.sh", "None"]),
            (r#"{"scripts": []}"#, &[]),
        ] {
            assert_eq!(decode_scripts(&test_reply(reply)).unwrap(), scripts);
        }
        assert_eq!(
            decode_categories(&test_reply(r#"{"categories": "tv"}"#)).unwrap_err(),
            DecodeError::InvalidField("categories")
        );
        assert_eq!(
            decode_scripts(&test_reply(r#"{"scripts": [1]}"#)).unwrap_err(),
            DecodeError::InvalidField("scripts")
        );
    }

    #[test]
    fn a_translation_is_returned_as_sent() {
        assert_eq!(
            decode_translation(&test_reply(r#"{"value": "下载"}"#)).unwrap(),
            "下载"
        );
        assert_eq!(
            decode_translation(&test_reply(r#"{"value": null}"#)).unwrap_err(),
            DecodeError::InvalidField("value")
        );
    }
}
