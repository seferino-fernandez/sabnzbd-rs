use std::fs;

use serde_json::json;
use wiremock::MockServer;

use super::test_support::{assert_no_requests, call_tool, first_text, tools_for};

#[tokio::test]
async fn add_upload_refuses_invalid_paths_without_sending() {
    let server = MockServer::start().await;
    let tools = tools_for(&server);
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("folder.nzb");
    let empty = directory.path().join("empty.nzb");
    fs::create_dir(&folder).unwrap();
    fs::File::create(&empty).unwrap();
    let cases = [
        (json!({}), "missing field"),
        (json!({"local_path": 123}), "invalid type"),
        (json!({"local_path": "relative.nzb"}), "absolute path"),
        (json!({"local_path": "~/download.nzb"}), "absolute path"),
        (
            json!({"local_path": directory.path().join("download.txt")}),
            "expected a .nzb",
        ),
        (
            json!({"local_path": directory.path().join("download")}),
            "expected a .nzb",
        ),
        (
            json!({"local_path": directory.path().join("missing.nzb")}),
            "could not inspect file",
        ),
        (json!({"local_path": folder}), "regular file"),
        (json!({"local_path": empty}), "nonempty file contents"),
    ];
    for (arguments, diagnostic) in cases {
        let result = call_tool(&tools, "sabnzbd_add_nzb_upload", arguments).await;
        assert_eq!(result.is_error, Some(true));
        assert!(result.structured_content.is_none());
        assert_eq!(result.content.len(), 1);
        let text = first_text(&result);
        assert!(
            text.contains("local_path") && text.contains(diagnostic),
            "{text}"
        );
        assert_no_requests(&server).await;
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn add_upload_refuses_an_unreadable_regular_file_without_sending() {
    let directory = tempfile::tempdir().unwrap();
    let link = directory.path().join("unreadable.nzb");
    // This proc file has regular-file metadata and rejects reads even as root.
    std::os::unix::fs::symlink("/proc/self/clear_refs", &link).unwrap();
    let server = MockServer::start().await;
    let result = call_tool(
        &tools_for(&server),
        "sabnzbd_add_nzb_upload",
        json!({"local_path": link}),
    )
    .await;
    assert_eq!(result.is_error, Some(true));
    assert!(result.structured_content.is_none());
    assert!(first_text(&result).starts_with("local_path: could not read file:"));
    assert_no_requests(&server).await;
}

#[cfg(unix)]
#[tokio::test]
async fn add_upload_follows_a_link_and_sends_the_links_own_name() {
    use super::test_support::{NZB_PATH, assert_uploaded, run_tool, structured};
    let directory = tempfile::tempdir().unwrap();
    let link = directory.path().join("download.NzB");
    std::os::unix::fs::symlink(NZB_PATH, &link).unwrap();
    let reply = r#"{"status":true,"nzo_ids":["job-1"]}"#;
    let arguments = json!({"local_path": link, "name": "Show", "category": "tv"});
    let (body, result) = run_tool("sabnzbd_add_nzb_upload", arguments, reply).await;
    assert_uploaded(
        &body,
        "download.NzB",
        &[("mode", "addfile"), ("nzbname", "Show"), ("cat", "tv")],
    );
    assert_eq!(
        structured(result),
        json!({"job_count": 1, "job_ids": ["job-1"]})
    );
}

#[tokio::test]
async fn add_tools_refuse_invalid_arguments_without_sending() {
    let server = MockServer::start().await;
    let tools = tools_for(&server);
    for (tool, arguments, expected) in [
        (
            "sabnzbd_add_nzb_url",
            json!({"url": " "}),
            ["url", "nonempty"],
        ),
        (
            "sabnzbd_add_nzb_instance_path",
            json!({"instance_path": " "}),
            ["instance_path", "nonblank"],
        ),
        (
            "sabnzbd_add_nzb_url",
            json!({"url": "ftp://fakenews/nzb/slow-foxtrot.nzb"}),
            ["url", "https://"],
        ),
        (
            "sabnzbd_add_nzb_upload",
            json!({"local_path": "relative.nzb", "script": "ok.sh", "no_script": true}),
            ["script", "no_script"],
        ),
        (
            "sabnzbd_add_nzb_url",
            json!({"url": "http://fakenews/nzb/slow-foxtrot.nzb", "priority": "high", "paused": true}),
            ["priority", "paused"],
        ),
        (
            "sabnzbd_add_nzb_upload",
            json!({"local_path": "relative.nzb", "priority": "high", "paused": true}),
            ["priority", "paused"],
        ),
        (
            "sabnzbd_add_nzb_instance_path",
            json!({"instance_path": "/nzb/pack-slow.nzb", "priority": "high", "paused": true}),
            ["priority", "paused"],
        ),
        (
            "sabnzbd_add_nzb_instance_path",
            json!({"instance_path": "/nzb/pack-slow.nzb", "priority": "repair"}),
            ["priority", "unknown variant"],
        ),
        (
            "sabnzbd_add_nzb_instance_path",
            json!({"instance_path": "/nzb/pack-slow.nzb", "post_processing_level": 2}),
            ["post_processing_level", "invalid type"],
        ),
    ] {
        let result = call_tool(&tools, tool, arguments).await;
        assert_eq!(result.is_error, Some(true));
        assert!(result.structured_content.is_none());
        assert_eq!(result.content.len(), 1);
        let text = first_text(&result);
        assert!(
            expected.into_iter().all(|word| text.contains(word)),
            "{text}"
        );
        assert_no_requests(&server).await;
    }
}
