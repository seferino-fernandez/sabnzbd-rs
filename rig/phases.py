"""Capture phases. Run in the order of PHASES, starting from `rig.sh up`."""

import os
import secrets
import time

from recording import KEY_FIELDS, SECRETS

UNKNOWN = "SABnzbd_nzo_doesnotexist"
NEWS = "http://fakenews:8000"


def fresh(rig):
    """Read calls against an instance nobody has configured yet."""
    rig.begin("00-fresh")
    rig.cap("version", "version", key=None, note="no key needed")
    rig.cap("auth", "auth", key=None, note="no key needed; reports the credential kind the server expects")
    rig.cap("queue-empty", "queue", note="empty queue")
    rig.cap("history-empty", "history", note="empty history")
    rig.cap("status", "status", note="dashboard fields present; no servers configured; isolated network")
    rig.cap("status-skip-dashboard", "status", p={"skip_dashboard": 1}, note="dashboard fields absent")
    rig.cap("fullstatus", "fullstatus", p={"skip_dashboard": 1}, note="alias of mode=status")
    rig.cap("server-stats", "server_stats", note="no servers, no traffic")
    rig.cap("warnings", "warnings", note="what a fresh container warns about")
    rig.cap("get-cats", "get_cats", note="default categories")
    rig.cap("get-scripts", "get_scripts", note="no script folder configured")
    rig.cap("get-config", "get_config", note="whole config on a fresh install: which list sections are absent")
    rig.cap("get-config-misc-port", "get_config", p={"section": "misc", "keyword": "port"},
            note="prediction 10: misc.port as string or int")
    rig.cap("get-config-misc-host-whitelist", "get_config", p={"section": "misc", "keyword": "host_whitelist"},
            note="seeded with the container hostname")
    rig.cap("get-config-misc-url-base", "get_config", p={"section": "misc", "keyword": "url_base"},
            note="empty on a fresh install")
    rig.cap("get-config-misc-inet-exposure", "get_config", p={"section": "misc", "keyword": "inet_exposure"},
            note="0 on a fresh install, yet the published port is reachable")


def setup(rig):
    """Uncaptured: point SABnzbd at the fake news server and the script folder."""
    print("== setup (not captured)")
    rig.quiet("set_config", p={"section": "misc", "keyword": "script_dir", "value": "/scripts"})
    rig.quiet("set_config", p={"section": "servers", "name": "fakenews", "host": "fakenews", "port": 1119,
                               "connections": 2, "ssl": 0, "enable": 1, "displayname": "Fake News"})
    print(rig.quiet("get_config", p={"section": "servers"}))
    print(rig.quiet("get_scripts"))


def gates(rig):
    """Everything decided before a handler runs: keys, network, hostname, path, method."""
    rig.begin("10-gates")
    api, nzb = rig.keys["api"], rig.keys["nzb"]
    one = {"limit": 1}
    rig.cap("version-no-key", "version", key=None, note="reachability probe")
    rig.cap("auth-no-key", "auth", key=None, note="always apikey")
    rig.cap("auth-key-api", "auth", p={"key": api}, key=None, note="classifies a candidate key")
    rig.cap("auth-key-nzb", "auth", p={"key": nzb}, key=None, note="the only call that recognises the NZB key as such")
    rig.cap("auth-key-bad", "auth", p={"key": "nope"}, key=None, note="badkey, still HTTP 200")
    rig.cap("missing-key", "queue", key=None, note="failure class: missing key")
    rig.cap("empty-key", "queue", key="", note="empty apikey counts as missing")
    rig.cap("wrong-key", "queue", key="wrong", note="failure class: wrong key")
    rig.cap("nzb-key-on-queue", "queue", key="nzb", note="failure class: NZB key on a forbidden mode (level 2)")
    rig.cap("nzb-key-on-get-config", "get_config", key="nzb", note="NZB key on a level 3 mode")
    rig.cap("nzb-key-on-addurl", "addurl", key="nzb", note="NZB key passes the gate on an add call; the handler then wants a name")
    rig.cap("nzb-key-on-unknown-mode", "bogus", key="nzb", note="unknown mode is level 4: key error wins")
    rig.cap("missing-key-unknown-mode", "bogus", key=None, note="a mistyped mode without a key reads as a key error")
    rig.cap("missing-key-output-xml", "queue", key=None, output="xml", note="gate failures ignore output=")
    rig.cap("key-in-form-body", "queue", p=one, via="form", note="POST urlencoded: every parameter in the body")
    rig.cap("key-in-multipart", "queue", p=one, via="multipart", note="POST multipart: every parameter in the body")
    rig.cap("key-in-json-body", via="raw", method="POST", key=None, output=None,
            headers=[("Content-Type", "application/json")],
            body=('{"mode": "queue", "output": "json", "apikey": "%s"}' % api).encode(),
            note="a JSON request body is not read")
    rig.cap("key-in-header", "queue", key=None, headers=[("X-Api-Key", api)], note="no header form exists")
    rig.cap("key-in-query-and-body", "queue", p=one, via="form", query=[("apikey", api)],
            note="open item 4: apikey sent twice (query and body)")
    rig.cap("key-twice-in-query", "queue", p=one, query=[("apikey", api)], note="open item 4: apikey twice in the query")
    rig.cap("mode-twice-in-query", "queue", p=one, query=[("mode", "queue")], note="open item 4: mode twice in the query")
    rig.cap("mode-in-query-and-body", "queue", p=one, via="form", query=[("mode", "queue")],
            note="open item 4: mode in the query and in the body")
    rig.cap("value-twice-in-query", "translate", p=[("value", "Paused"), ("value", "Download")],
            note="a repeated scalar parameter keeps its first value")
    rig.cap("host-not-whitelisted", "queue", p=one, skip_host=True, headers=[("Host", "sabnzbd.example.com")],
            note="failure class: hostname check, correct key")
    rig.cap("host-whitelisted", "queue", p=one, skip_host=True, headers=[("Host", "sabnzbd:8080")],
            note="the container hostname is whitelisted on first run")
    rig.cap("host-dot-local", "queue", p=one, skip_host=True, headers=[("Host", "fakenews.local")], note=".local always passes")
    rig.cap("host-missing", "queue", p=one, skip_host=True, note="no Host header at all")
    rig.cap("host-bad-wrong-key", "queue", key="wrong", skip_host=True, headers=[("Host", "sabnzbd.example.com")],
            note="gate order: hostname before key")
    rig.cap("forwarded-external", "queue", p=one, headers=[("X-Forwarded-For", "8.8.8.8")],
            note="failure class: external access denied (inet_exposure 0, forwarded public address), correct key")
    rig.cap("forwarded-external-version", "version", key=None, headers=[("X-Forwarded-For", "8.8.8.8")],
            note="even mode=version is refused for an external client at inet_exposure 0")
    rig.cap("forwarded-external-wrong-key", "queue", key="wrong", headers=[("X-Forwarded-For", "8.8.8.8")],
            note="gate order: network before key")
    rig.cap("forwarded-external-bad-host", "queue", skip_host=True,
            headers=[("Host", "sabnzbd.example.com"), ("X-Forwarded-For", "8.8.8.8")], note="gate order: network before hostname")
    rig.cap("forwarded-local", "queue", p=one, headers=[("X-Forwarded-For", "192.168.1.20")],
            note="a forwarded private address still counts as local")
    rig.cap("trailing-slash", "version", key=None, path="/api/", note="open item 3: /api/")
    rig.cap("extra-path-segment", "version", key=None, path="/api/x", note="404 HTML page")
    rig.cap("url-base-guess", "version", key=None, path="/sabnzbd/api", note="no /sabnzbd alias on a fresh install")
    rig.cap("head", "version", key=None, method="HEAD", note="open item 3: HEAD")
    rig.cap("options", "version", key=None, method="OPTIONS",
            headers=[("Origin", "http://fakenews:8000"), ("Access-Control-Request-Method", "GET")],
            note="open item 3: OPTIONS, as a CORS preflight")
    rig.cap("put-form", "version", key=None, via="form", method="PUT", note="PUT with a form body")
    rig.cap("delete-query", "version", key=None, method="DELETE", note="DELETE with a query string")
    rig.cap("gzip-requested", "get_config", p={"section": "misc"}, headers=[("Accept-Encoding", "gzip")],
            note="open item 7: gzip when asked for (body saved compressed)")
    rig.cap("gzip-not-requested", "get_config", p={"section": "misc"}, note="open item 7: the same call without Accept-Encoding")
    rig.cap("gzip-requested-small", "version", key=None, headers=[("Accept-Encoding", "gzip")],
            note="open item 7: gzip on a tiny body")
    rig.cap("gzip-requested-on-403", "queue", key=None, headers=[("Accept-Encoding", "gzip")],
            note="open item 7: gzip on a gate failure")
    rig.cap("output-xml", "version", key=None, output="xml", note="XML mode, out of scope, kept for contrast")
    rig.cap("output-unknown", "version", key=None, output="yaml", note="an unknown output value falls back to JSON")
    rig.cap("output-absent", "version", key=None, output=None, note="no output parameter: JSON")
    rig.cap("callback", "version", key=None, p={"callback": "cb"}, note="is JSONP still honoured?")


def errors(rig):
    """Application failures: HTTP 200 with a JSON body, on an empty queue and history."""
    rig.begin("20-errors")
    rig.clean()
    c = rig.cap
    c("unknown-mode", "bogus", note="failure class: unknown mode")
    c("empty-mode", "", note="empty mode")
    c("absent-mode", note="no mode parameter")
    c("config-unknown-name", "config", "bogus", note="unknown name under mode=config")
    c("warnings-unknown-name", "warnings", "bogus", note="unknown name under mode=warnings")
    c("queue-unknown-name", "queue", "bogus", note="unknown name under mode=queue: the listing, not an error")
    c("history-unknown-name", "history", "bogus", note="unknown name under mode=history: the listing, not an error")

    # Missing parameters.
    c("queue-delete-no-value", "queue", "delete", note="failure class: missing parameter (expects one parameter)")
    c("addfile-get", "addfile", note="addfile over GET: no file part")
    c("addfile-post-no-file", "addfile", via="multipart", note="multipart POST without a file part")
    c("addlocalfile-no-name", "addlocalfile")
    c("addurl-no-name", "addurl")
    c("change-cat-no-value2", "change_cat", p={"value": UNKNOWN})
    c("change-script-no-values", "change_script")
    c("history-delete-no-value", "history", "delete")
    c("history-mark-as-completed-no-value", "history", "mark_as_completed")
    c("get-files-no-value", "get_files")
    c("move-nzf-bulk-no-values", "move_nzf_bulk", "top")
    c("move-nzf-bulk-bad-name", "move_nzf_bulk", "sideways", p={"value": UNKNOWN, "nzf_ids": "x"})
    c("move-nzf-bulk-up-no-size", "move_nzf_bulk", "up", p={"value": UNKNOWN, "nzf_ids": "x"})
    c("queue-delete-nzf-no-value2", "queue", "delete_nzf", p={"value": UNKNOWN},
      note="failure class: missing parameter (expects two parameters)")
    c("queue-rename-no-value2", "queue", "rename", p={"value": UNKNOWN})
    c("queue-priority-no-value2", "queue", "priority", p={"value": UNKNOWN})
    c("queue-priority-not-integer", "queue", "priority", p={"value": UNKNOWN, "value2": "high"},
      note="expects integer value")
    c("queue-sort-no-sort", "queue", "sort")
    c("switch-no-value2", "switch", p={"value": UNKNOWN})
    c("retry-no-value", "retry", note="missing parameter reported as item does not exist")
    c("cancel-pp-no-value", "cancel_pp")
    c("change-opts-no-value2", "change_opts", p={"value": UNKNOWN})
    c("change-opts-negative", "change_opts", p={"value": UNKNOWN, "value2": -1}, note="non-digit value2 is rejected")
    c("status-delete-orphan-no-value", "status", "delete_orphan")
    c("status-add-orphan-no-value", "status", "add_orphan")
    c("queue-pause-no-value", "queue", "pause", note="nzo_ids is false, not a list; no error key")
    c("queue-resume-no-value", "queue", "resume")
    c("translate-no-value", "translate")
    c("eval-sort-empty", "eval_sort", note="not implemented when the inputs are empty")
    c("queue-start-not-integer", "queue", p={"start": "abc", "limit": "abc"}, note="non-integer paging values")
    c("history-limit-not-integer", "history", p={"start": "abc", "limit": "abc"})

    # Nonexistent job.
    c("queue-delete-unknown", "queue", "delete", p={"value": UNKNOWN}, note="failure class: nonexistent job")
    c("queue-delete-nzf-unknown", "queue", "delete_nzf", p={"value": UNKNOWN, "value2": "SABnzbd_nzf_nope"})
    c("queue-rename-unknown", "queue", "rename", p={"value": UNKNOWN, "value2": "New Name"})
    c("queue-pause-unknown", "queue", "pause", p={"value": UNKNOWN}, note="reports success for a job that does not exist")
    c("queue-resume-unknown", "queue", "resume", p={"value": UNKNOWN})
    c("queue-priority-unknown", "queue", "priority", p={"value": UNKNOWN, "value2": 1}, note="position -1")
    c("switch-unknown", "switch", p={"value": UNKNOWN, "value2": UNKNOWN + "2"})
    c("change-cat-unknown", "change_cat", p={"value": UNKNOWN, "value2": "tv"})
    c("change-script-unknown", "change_script", p={"value": UNKNOWN, "value2": "ok.sh"})
    c("change-opts-unknown", "change_opts", p={"value": UNKNOWN, "value2": 3})
    c("get-files-unknown", "get_files", p={"value": UNKNOWN}, note="indistinguishable from a job with no files")
    c("move-nzf-bulk-unknown", "move_nzf_bulk", "top", p={"value": UNKNOWN, "nzf_ids": "SABnzbd_nzf_nope"},
      note="reports success for a job that does not exist")
    c("retry-unknown", "retry", p={"value": UNKNOWN})
    c("cancel-pp-unknown", "cancel_pp", p={"value": UNKNOWN})
    c("history-delete-unknown", "history", "delete", p={"value": UNKNOWN}, note="reports success")
    c("history-mark-as-completed-unknown", "history", "mark_as_completed", p={"value": UNKNOWN}, note="reports success")
    c("queue-nzo-ids-unknown", "queue", p={"nzo_ids": UNKNOWN}, note="empty slots")
    c("history-nzo-ids-unknown", "history", p={"nzo_ids": UNKNOWN}, note="empty slots")
    c("status-unblock-server-unknown", "status", "unblock_server", p={"value": "nope"}, note="reports success")
    c("status-delete-orphan-traversal", "status", "delete_orphan", p={"value": "../../etc"},
      note="a path outside the download folder")
    c("status-delete-orphan-unknown", "status", "delete_orphan", p={"value": "no-such-folder"},
      note="reports success for a folder that does not exist")
    c("status-add-orphan-unknown", "status", "add_orphan", p={"value": "no-such-folder"})

    # Configuration.
    c("get-config-unknown-section", "get_config", p={"section": "bogus"}, note="empty config, not an error")
    c("get-config-unknown-keyword", "get_config", p={"section": "misc", "keyword": "bogus"})
    c("set-config-unknown-keyword", "set_config", p={"section": "misc", "keyword": "bogus", "value": 1},
      note="Config item does not exist")
    c("set-config-unknown-section", "set_config", p={"section": "bogus", "keyword": "bogus", "value": 1})
    c("set-config-no-value", "set_config", p={"section": "misc", "keyword": "history_limit"},
      note="changes nothing, echoes the current value")
    c("set-config-protected", "set_config", p={"section": "misc", "keyword": "inet_exposure", "value": 4},
      note="a protected option ignores the write; the echo shows the old value")
    c("set-config-out-of-range", "set_config", p={"section": "misc", "keyword": "history_limit", "value": -5},
      note="a rejected value is not an error")
    c("set-config-wrong-type", "set_config", p={"section": "misc", "keyword": "history_limit", "value": "many"})
    rig.quiet("set_config", p={"section": "misc", "keyword": "history_limit", "value": 10})
    c("del-config-bad-section", "del_config", p={"section": "misc", "keyword": "history_limit"}, note="not implemented")
    c("del-config-missing-item", "del_config", p={"section": "servers", "keyword": "nope"}, note="reports success")
    c("del-config-no-keyword", "del_config", p={"section": "servers"}, note="reports success")
    c("set-config-default-unknown", "set_config_default", p={"keyword": "bogus"}, note="reports success")

    # Adding.
    c("addlocalfile-missing-file", "addlocalfile", p={"name": "/nzb/nope.nzb"}, note="file does not exist")
    c("addlocalfile-bad-extension", "addlocalfile", p={"name": "/config/sabnzbd.ini"}, note="no file given")
    c("addurl-not-http", "addurl", p={"name": "ftp://fakenews/x.nzb"}, note="rejected outright")
    c("addfile-garbage", "addfile", via="multipart", files=rig.upload("garbage.nzb"), note="a file that is not an NZB")
    c("addfile-empty-nzb", "addfile", via="multipart", files=rig.upload("empty.nzb"), note="an NZB with no files")
    c("addfile-wrong-extension", "addfile", via="multipart", files=rig.upload("small.nzb", as_name="small.txt"),
      note="a valid NZB under an unsupported file name")
    time.sleep(3)
    c("queue-after-bad-adds", "queue", note="what the rejected uploads left behind in the queue")
    c("history-after-bad-adds", "history", note="what the rejected uploads left behind in history")
    c("warnings-after-bad-adds", "warnings", note="warnings raised by the rejected uploads")
    rig.clean()


def queue(rig):
    """Jobs in every queue state we can reach, the listing and its filters, and every queue action."""
    rig.begin("30-queue")
    rig.clean()
    c, ids = rig.cap, {}

    def one(reply):
        found = (reply.json or {}).get("nzo_ids") or [None]
        return found[0]

    def conf(keyword, value):
        rig.quiet("set_config", p={"section": "misc", "keyword": keyword, "value": value})

    def look(slug, nzo_id, note):
        c(slug, "queue", p={"nzo_ids": nzo_id}, note=note)

    c("pause", "pause", note="pause the whole queue; always true")
    ids["alpha"] = one(c("addfile", "addfile", via="multipart", files=rig.upload("slow-alpha.nzb"),
                         note="plain upload, file part in `name`"))
    ids["show"] = one(c("addfile-options", "addfile", via="multipart", files=rig.upload("slow-bravo.nzb", field="nzbfile"),
                        p={"nzbname": "Rig.Show.S01E02.1080p.WEB-RIG", "cat": "tv", "priority": 1, "pp": 3, "script": "ok.sh"},
                        note="every shared add option, file part in `nzbfile`"))
    ids["secret"] = one(c("addfile-password", "addfile", via="multipart", files=rig.upload("slow-charlie.nzb"),
                          p={"nzbname": "Rig.Secret{{" + SECRETS["other"]["job_password"] + "}}"}, note="password embedded in nzbname"))
    ids["paused"] = one(c("addfile-paused", "addfile", via="multipart", files=rig.upload("slow-delta.nzb"),
                          p={"priority": -2, "nzbname": "Rig.Added.Paused"}, note="priority -2 on add pauses the job"))
    ids["force"] = one(c("addfile-force", "addfile", via="multipart", files=rig.upload("slow-hotel.nzb"),
                         p={"priority": 2, "nzbname": "Rig.Forced"}, note="priority 2 downloads while the queue is paused"))
    ids["low"] = one(c("addfile-nzb-key", "addfile", via="multipart", files=rig.upload("slow-echo.nzb"), key="nzb",
                       p={"priority": -1, "nzbname": "Rig.Low"}, note="the NZB key is enough for an add call"))
    c("addfile-zip", "addfile", via="multipart", files=rig.upload("bundle.zip"),
      note="an archive of two NZB files yields two ids")
    ids["pack"] = one(c("addlocalfile", "addlocalfile", p={"name": "/nzb/pack-slow.nzb", "cat": "movies", "nzbname": "Rig.Pack"},
                        note="server-side path; a 7z archive with a par2 set"))
    ids["url"] = one(c("addurl", "addurl", p={"name": f"{NEWS}/nzb/slow-foxtrot.nzb", "nzbname": "Rig.From.Url"},
                       note="status true means a placeholder was queued"))
    c("queue-after-addurl", "queue", p={"nzo_ids": ids["url"]}, note="the placeholder, straight after addurl")
    ids["grab"] = one(c("addurl-slow", "addurl", p={"name": f"{NEWS}/slow/600/slow-golf.nzb?apikey={SECRETS['other']['url_key']}"},
                        note="a URL that takes ten minutes to answer: the job stays Grabbing"))
    conf("no_dupes", 2)
    ids["dupe"] = one(c("addfile-duplicate", "addfile", via="multipart", files=rig.upload("slow-alpha.nzb"),
                        note="same NZB again with duplicate detection set to pause"))
    conf("no_dupes", 0)
    conf("size_limit", "1M")
    ids["large"] = one(c("addfile-too-large", "addfile", via="multipart", files=rig.upload("slow-echo.nzb"),
                         p={"nzbname": "Rig.Too.Large"}, note="over misc.size_limit"))
    conf("size_limit", "")
    conf("propagation_delay", 120)
    ids["fresh"] = one(c("addfile-propagating", "addfile", via="multipart", files=rig.upload("fresh.nzb"),
                         p={"nzbname": "Rig.Fresh"}, note="articles posted seconds ago, propagation delay 120 minutes"))
    print(ids)
    time.sleep(4)

    c("queue-paused", "queue", note="whole queue paused: per-slot status while paused; one forced job downloading")
    c("status-paused", "status", p={"skip_dashboard": 1}, note="status while the queue is paused")
    c("resume", "resume", note="always true")
    rig.wait("a download to start", lambda: float(rig.quiet("queue")["queue"]["kbpersec"]) > 0, 60)
    time.sleep(6)

    c("queue", "queue", note="every reachable slot state: downloading, waiting, paused, grabbing, propagating, duplicate, too large")
    c("queue-limit", "queue", p={"start": 1, "limit": 2}, note="paging: start, limit and finish echo")
    c("queue-search", "queue", p={"search": "show"}, note="case-insensitive substring; noofslots follows the search")
    c("queue-cat", "queue", p={"cat": "tv"}, note="noofslots ignores the cat filter")
    c("queue-category-alias", "queue", p={"category": "movies"}, note="category is an alias of cat")
    c("queue-cat-default", "queue", p={"cat": "*"}, note="the default category")
    c("queue-priority-filter", "queue", p={"priority": 1}, note="numeric priority filter")
    c("queue-priority-filter-list", "queue", p={"priority": "-1,2"})
    c("queue-status-downloading", "queue", p={"status": "Downloading"},
      note="prediction 5: the filter matches the internal state, so Downloading selects little or nothing")
    c("queue-status-queued", "queue", p={"status": "Queued"}, note="prediction 5: Queued selects the jobs shown as Downloading")
    c("queue-status-paused", "queue", p={"status": "Paused"})
    c("queue-status-grabbing", "queue", p={"status": "Grabbing"})
    c("queue-status-propagating", "queue", p={"status": "Propagating"})
    c("queue-nzo-ids", "queue", p={"nzo_ids": f"{ids['alpha']},{ids['show']}"}, note="noofslots follows nzo_ids")
    c("queue-unknown-name", "queue", "bogus", p={"limit": 1}, note="a misspelt name returns the listing")
    c("status-downloading", "status", p={"skip_dashboard": 1}, note="servers with live connections")
    c("get-files", "get_files", p={"value": ids["force"]}, note="files of a job that is downloading")
    c("get-files-par2", "get_files", p={"value": ids["pack"]}, note="a job with a par2 set: `set` appears on queued entries only")

    # Per-job actions.
    c("queue-pause-jobs", "queue", "pause", p={"value": f"{ids['alpha']},{ids['show']},{UNKNOWN}"},
      note="echoes every id sent, including the unknown one")
    look("queue-after-pause-jobs", f"{ids['alpha']},{ids['show']}", "both jobs now Paused")
    c("queue-resume-jobs", "queue", "resume", p={"value": f"{ids['alpha']},{ids['show']}"})
    c("priority", "queue", "priority", p={"value": ids["low"], "value2": 1}, note="returns the new position")
    c("priority-unchanged", "queue", "priority", p={"value": ids["low"], "value2": 1}, note="same priority again")
    c("priority-minus-2", "queue", "priority", p={"value": ids["low"], "value2": -2}, note="prediction 2: -2 through queue/priority")
    look("queue-after-priority-minus-2", ids["low"], "prediction 2: is the job paused, and what does priority read?")
    c("priority-on-paused-job", "queue", "priority", p={"value": ids["paused"], "value2": 1},
      note="prediction 2: a priority change on a paused job")
    look("queue-after-priority-on-paused-job", ids["paused"], "prediction 2: is the paused job resumed?")
    c("priority-default", "queue", "priority", p={"value": ids["low"], "value2": -100}, note="prediction 2: -100 through queue/priority")
    c("queue-after-priority-default", "queue", note="prediction 2: where a -100 job sorts and how it is labelled")
    c("priority-unlisted", "queue", "priority", p={"value": ids["low"], "value2": 7}, note="a number outside the table")
    look("queue-after-priority-unlisted", ids["low"], "slot priority for an unlisted number")
    c("priority-several", "queue", "priority", p={"value": f"{ids['low']},{ids['secret']}", "value2": 0},
      note="position of the last id handled")
    c("rename", "queue", "rename", p={"value": ids["low"], "value2": "Rig.Renamed"})
    c("rename-with-password", "queue", "rename", p={"value": ids["low"], "value2": "Rig.Renamed.Again", "value3": SECRETS["other"]["renamed_password"]})
    look("queue-after-rename-with-password", ids["low"], "the slot exposes the password")
    c("rename-embedded-password", "queue", "rename", p={"value": ids["low"], "value2": "Rig.Renamed.Third{{" + SECRETS["other"]["embedded_password"] + "}}"})
    look("queue-after-rename-embedded-password", ids["low"], "name and password split apart")
    c("switch", "switch", p={"value": ids["low"], "value2": ids["alpha"]}, note="move above another job")
    c("switch-index", "switch", p={"value": ids["low"], "value2": 0}, note="move to a queue index")
    c("switch-across-priority", "switch", p={"value": ids["low"], "value2": ids["show"]},
      note="moving next to a job of another priority changes the priority")
    c("change-cat", "change_cat", p={"value": ids["low"], "value2": "movies"})
    c("change-cat-unknown-category", "change_cat", p={"value": ids["low"], "value2": "nope"})
    c("change-cat-mixed", "change_cat", p={"value": f"{ids['low']},{UNKNOWN}", "value2": "tv"}, note="partial success reads as success")
    c("change-script", "change_script", p={"value": ids["low"], "value2": "sleep.sh"})
    c("change-script-missing-script", "change_script", p={"value": ids["low"], "value2": "nope.sh"})
    c("change-opts", "change_opts", p={"value": ids["low"], "value2": 1})
    c("change-opts-above-range", "change_opts", p={"value": ids["low"], "value2": 9})
    look("queue-after-changes", ids["low"], "category, script and unpackopts after the calls above")

    files = [f["nzf_id"] for f in rig.quiet("get_files", p={"value": ids["pack"]})["files"]]
    print("pack files", files)
    if len(files) >= 3:
        c("move-nzf-bulk-bottom", "move_nzf_bulk", "bottom", p={"value": ids["pack"], "nzf_ids": files[0]})
        c("move-nzf-bulk-top", "move_nzf_bulk", "top", p={"value": ids["pack"], "nzf_ids": f"{files[1]},{files[2]}"})
        c("move-nzf-bulk-down", "move_nzf_bulk", "down", p={"value": ids["pack"], "nzf_ids": files[1], "size": 1})
        c("move-nzf-bulk-up", "move_nzf_bulk", "up", p={"value": ids["pack"], "nzf_ids": files[1], "size": 1})
        c("get-files-after-moves", "get_files", p={"value": ids["pack"]})
        c("delete-nzf", "queue", "delete_nzf", p={"value": ids["pack"], "value2": files[-1]}, note="returns the ids removed")
        c("delete-nzf-mixed", "queue", "delete_nzf", p={"value": ids["pack"], "value2": f"{files[-2]},SABnzbd_nzf_nope"},
          note="only the id that existed comes back")
        c("get-files-after-delete-nzf", "get_files", p={"value": ids["pack"]})

    c("sort-name-desc", "queue", "sort", p={"sort": "name", "dir": "desc"})
    c("queue-after-sort", "queue", note="sorted by name descending, then regrouped by priority")
    c("sort-size", "queue", "sort", p={"sort": "size", "dir": "asc"})
    c("sort-avg-age", "queue", "sort", p={"sort": "avg_age"})
    c("sort-remaining-bytes", "queue", "sort", p={"sort": "remaining_bytes"}, note="undocumented key")
    c("sort-unknown-key", "queue", "sort", p={"sort": "bogus"}, note="reports success")
    c("complete-action", "queue", "change_complete_action", p={"value": "hibernate_pc"})
    c("queue-finishaction", "queue", p={"limit": 1}, note="finishaction set")
    c("complete-action-script", "queue", "change_complete_action", p={"value": "script_ok.sh"},
      note="docs say this runs a script; source says it clears the action")
    c("queue-finishaction-after-script", "queue", p={"limit": 1})
    c("complete-action-clear", "queue", "change_complete_action", p={"value": ""})
    rig.quiet("config", "speedlimit", {"value": "400K"})
    c("queue-speedlimit", "queue", p={"limit": 1}, note="prediction 8: speedlimit and speedlimit_abs under an absolute limit of 400K")
    rig.quiet("config", "speedlimit", {"value": 0})
    rig.quiet("config", "set_pause", {"value": 5})
    c("queue-timed-pause", "queue", p={"limit": 1}, note="five-minute timed pause: pause_int")
    rig.quiet("config", "set_pause", {"value": 0})
    rig.quiet("resume")

    # Stop, delete, purge.
    look("queue-before-stop", ids["force"], "the forced job, partly downloaded")
    c("priority-stop", "queue", "priority", p={"value": ids["force"], "value2": -4},
      note="-4 stops the download and sends the job to post-processing; no position in the reply")
    rig.wait("the stopped job to reach history", lambda: (rig.entry(ids["force"]) or {}).get("status") in ("Completed", "Failed"), 90)
    c("history-after-stop", "history", p={"nzo_ids": ids["force"]}, note="where the stopped job ended up")
    c("delete", "queue", "delete", p={"value": ids["show"], "del_files": 1})
    c("delete-mixed", "queue", "delete", p={"value": f"{ids['secret']},{UNKNOWN}"}, note="only the id that existed comes back")
    c("purge-search", "queue", "purge", p={"search": "golf"}, note="purge filtered by a substring")
    c("delete-all-search", "queue", "delete", p={"value": "all", "search": "Rig.Pack"}, note="undocumented: search with value=all")
    c("purge", "queue", "purge", note="everything left, including the grabbing and propagating jobs")
    c("purge-empty", "queue", "purge", note="nothing left to remove: status false")
    c("delete-all-empty", "queue", "delete", p={"value": "all"})
    c("queue-after-purge", "queue")
    conf("propagation_delay", 0)
    rig.clean()


def files(rig):
    """get_files while a job with a par2 set is partly downloaded."""
    rig.begin("35-files")
    rig.clean()
    nzo_id = rig.add("pack-slow.nzb", nzbname="Rig.Pack.Files", priority=2)

    def some_finished():
        listing = rig.quiet("get_files", p={"value": nzo_id})["files"]
        return any(f["status"] == "finished" for f in listing)

    rig.wait("the first file to finish", some_finished, 90, 0.5)
    rig.cap("get-files-partway", "get_files", p={"value": nzo_id},
            note="finished, active and queued files; `set` on the queued par2 volumes")
    rig.cap("queue-partway", "queue", p={"nzo_ids": nzo_id}, note="the same job in the queue listing")
    rig.clean()


def history(rig):
    """Completed and failed jobs, the listing and its filters, post-processing in flight, retry and delete."""
    rig.begin("40-history")
    rig.clean()
    c, ids = rig.cap, {}

    def conf(keyword, value):
        rig.quiet("set_config", p={"section": "misc", "keyword": keyword, "value": value})

    def states(*names):
        found = {s["nzo_id"]: s for s in rig.history()}
        queued = {s["nzo_id"]: s for s in rig.slots()}
        for name in names:
            where = found.get(ids[name]) or queued.get(ids[name]) or {}
            print(f"   {name:<10} {where.get('status')} {str(where.get('fail_message', ''))[:90]!r} retry={where.get('retry')}")

    for n in range(1, 13):
        ids[f"tiny{n:02}"] = rig.add(f"tiny-{n:02}.nzb", nzbname=f"Rig.Tiny.{n:02}")
    ids["small"] = rig.add("small.nzb", nzbname="Rig.Small", cat="software", pp=1)
    ids["show"] = rig.add("tiny-01.nzb", nzbname="Rig.Show.S01E03.720p.HDTV-RIG", cat="tv", script="ok.sh")
    ids["locked"] = rig.add("password.nzb", nzbname="Rig.Locked")
    ids["pack"] = rig.add("pack.nzb", nzbname="Rig.Pack.Complete", cat="movies")
    ids["repaired"] = rig.add("pack-damaged.nzb", nzbname="Rig.Pack.Repaired", cat="movies")
    ids["gone"] = rig.add("gone.nzb", nzbname="Rig.Gone")
    ids["gone2"] = rig.add("gone-2.nzb", nzbname="Rig.Gone.Two")
    ids["url"] = rig.quiet("addurl", p={"name": f"{NEWS}/nzb/tiny-02.nzb", "nzbname": "Rig.Url.Ok"})["nzo_ids"][0]
    ids["url404"] = rig.quiet("addurl", p={"name": f"{NEWS}/nzb/nope.nzb", "nzbname": "Rig.Url.Missing"})["nzo_ids"][0]
    ids["urlbad"] = rig.quiet("addurl", p={"name": f"{NEWS}/nzb/garbage.nzb", "nzbname": "Rig.Url.Garbage"})["nzo_ids"][0]
    time.sleep(5)
    c("queue-url-fetch-failing", "queue", p={"nzo_ids": f"{ids['url404']},{ids['urlbad']}"},
      note="URL jobs whose fetch failed: still queued, waiting to retry?")
    rig.finished([v for k, v in ids.items() if not k.startswith("url4") and k != "urlbad"], 240)
    rig.wait("the failing URL jobs to give up", lambda: rig.entry(ids["url404"]) and rig.entry(ids["urlbad"]), 200, 5)
    states(*ids)

    c("history", "history", note="no limit sent: only misc.history_limit (10) entries come back")
    c("history-limit", "history", p={"limit": 100}, note="every entry: completed, failed, repaired, unpacked, URL fetches")
    c("history-page", "history", p={"start": 2, "limit": 3}, note="paging")
    c("history-search", "history", p={"search": "Tiny.0", "limit": 100})
    c("history-search-wildcard", "history", p={"search": "Rig*Pack", "limit": 100}, note="* as a wildcard")
    c("history-cat", "history", p={"cat": "tv", "limit": 100})
    c("history-category-default", "history", p={"category": "Default", "limit": 3}, note="Default is mapped to *")
    c("history-status-failed", "history", p={"status": "Failed", "limit": 100})
    c("history-status-completed", "history", p={"status": "Completed", "limit": 2})
    c("history-failed-only", "history", p={"failed_only": 1, "limit": 100}, note="overrides status")
    c("history-nzo-ids", "history", p={"nzo_ids": f"{ids['pack']},{ids['gone']},{UNKNOWN}"})
    counter = rig.quiet("history", p={"limit": 1})["history"]["last_history_update"]
    c("history-last-update-current", "history", p={"last_history_update": counter}, note="nothing changed: history is false")
    c("history-last-update-stale", "history", p={"last_history_update": 1, "limit": 1}, note="a stale counter returns the listing")
    c("history-archive-empty", "history", p={"archive": 1}, note="archive view, nothing archived yet")
    conf("history_limit", 0)
    c("history-limit-setting-zero", "history", note="prediction 6: misc.history_limit = 0 and no limit sent")
    conf("history_limit", 10)

    # Post-processing in flight: sleep.sh holds each job in Running for 90 seconds.
    for name in ("one", "two", "three"):
        ids[name] = rig.add("tiny-03.nzb", nzbname=f"Rig.Script.{name.title()}", script="sleep.sh")
    rig.wait("the first script to run", lambda: (rig.entry(ids["one"]) or {}).get("status") == "Running", 60, 0.5)
    rig.wait("the others to queue", lambda: rig.entry(ids["three"]), 30, 0.5)
    c("history-post-processing", "history", p={"limit": 4},
      note="active post-processing slots first: Running, then Queued")
    c("queue-during-post-processing", "queue", note="the queue is empty while jobs post-process")
    c("pause-pp", "pause_pp", note="always true")
    c("status-pp-paused", "status", p={"skip_dashboard": 1}, note="status while post-processing is paused")
    c("resume-pp", "resume_pp", note="always true")
    c("cancel-pp-second", "cancel_pp", p={"value": ids["two"]},
      note="prediction 4: a job that is not first in the post-processing queue")
    c("cancel-pp-several", "cancel_pp", p={"value": f"{ids['three']},{ids['two']}"}, note="prediction 4: two jobs, neither first")
    c("cancel-pp-first", "cancel_pp", p={"value": ids["one"]}, note="the job that is running its script")
    time.sleep(4)
    c("history-after-cancel-pp", "history", p={"nzo_ids": f"{ids['one']},{ids['two']},{ids['three']}"},
      note="what cancel_pp did to each job")
    states("one", "two", "three")
    rig.wait("the second script to run", lambda: (rig.entry(ids["two"]) or {}).get("status") == "Running", 100, 0.5)
    c("history-delete-active", "history", "delete", p={"value": ids["two"]},
      note="deleting a job that is post-processing")
    time.sleep(3)
    c("history-after-delete-active", "history", p={"nzo_ids": f"{ids['one']},{ids['two']},{ids['three']}"})
    rig.wait("the third script to run", lambda: (rig.entry(ids["three"]) or {}).get("status") == "Running", 100, 0.5)
    rig.quiet("cancel_pp", p={"value": ids["three"]})
    rig.wait("post-processing to drain", lambda: not rig.quiet("history")["history"]["ppslots"], 120)
    states("one", "two", "three")

    # Retry.
    c("retry-completed", "retry", p={"value": ids["small"]}, note="a completed job cannot be retried")
    reply = c("retry", "retry", p={"value": ids["gone"]}, note="a failed job goes back to the queue")
    ids["gone-again"] = (reply.json or {}).get("nzo_id")
    c("queue-after-retry", "queue", note="the retried job")
    c("history-after-retry", "history", p={"nzo_ids": ids["gone"]}, note="the old history entry is gone")
    reply = c("retry-with-nzb", "retry", via="multipart", p={"value": ids["gone2"], "password": SECRETS["other"]["retry_password"]},
              files=rig.upload("small.nzb", field="nzbfile"), note="retry with a replacement NZB and a password")
    ids["gone2-again"] = (reply.json or {}).get("nzo_id")
    reply = c("retry-url", "retry", p={"value": ids["url404"]},
              note="prediction 3: retry of a failed URL fetch; is nzo_id a nested array?")
    print("   retry-url:", reply.json)
    time.sleep(3)
    c("queue-after-retry-url", "queue", note="what the URL retry queued")
    rig.wait("retried jobs to finish", lambda: not rig.slots(), 240, 3)
    c("history-after-retries", "history", p={"limit": 6}, note="the retried jobs, finished again")
    c("retry-all", "retry_all", note="prediction 3: status is a list; shape for file and URL failures")
    time.sleep(3)
    c("queue-after-retry-all", "queue")
    rig.wait("retried jobs to finish", lambda: not rig.slots(), 240, 3)
    c("retry-all-nothing-left", "retry_all", note="after everything retryable was retried once more")
    rig.wait("retried jobs to finish", lambda: not rig.slots(), 240, 3)

    # Mark as completed, archive, delete.
    failed = [s["nzo_id"] for s in rig.history(failed_only=1)]
    print("   failed now:", len(failed))
    if failed:
        c("mark-as-completed", "history", "mark_as_completed", p={"value": failed[0]})
        c("history-after-mark-as-completed", "history", p={"nzo_ids": failed[0]}, note="status and retry after the mark")
    c("delete", "history", "delete", p={"value": ids["tiny01"]}, note="default delete moves the entry to the archive")
    c("history-archive", "history", p={"archive": 1}, note="archive view: archive is true on the slot")
    c("history-after-archiving", "history", p={"nzo_ids": ids["tiny01"]}, note="the main view no longer has it")
    c("delete-archived-again", "history", "delete", p={"value": ids["tiny01"]}, note="no-op that still reports success")
    c("delete-permanent", "history", "delete", p={"value": ids["tiny01"], "archive": 0}, note="archive=0 deletes for good")
    c("history-archive-after-permanent", "history", p={"archive": 1})
    c("delete-several-with-files", "history", "delete", p={"value": f"{ids['tiny02']},{ids['small']}", "archive": 0, "del_files": 1})
    c("delete-failed", "history", "delete", p={"value": "failed"}, note="keyword: every failed entry, to the archive")
    c("delete-completed-search", "history", "delete", p={"value": "completed", "search": "Tiny.1"},
      note="keyword with a search filter")
    c("history-after-deletes", "history", p={"limit": 100})
    c("history-archive-after-deletes", "history", p={"archive": 1, "limit": 100})
    c("delete-all", "history", "delete", p={"value": "all", "archive": 0, "del_files": 1})
    c("history-after-delete-all", "history", note="main view empty; totals remain")
    c("history-archive-after-delete-all", "history", p={"archive": 1, "limit": 100},
      note="does value=all with archive=0 reach the archive?")
    rig.clean()


def wait_up(rig, timeout=120):
    """Wait for the API to answer again after a restart."""
    time.sleep(4)

    def up():
        try:
            return rig.quiet("version", key=None)
        except Exception:
            return None

    return rig.wait("the API to come back", up, timeout)


def status(rig):
    """Status with servers, performance numbers, orphaned folders, server stats and warnings."""
    rig.begin("50-status")
    rig.clean()
    c = rig.cap
    rig.quiet("set_config", p={"section": "servers", "name": "deadnews", "host": "127.0.0.1", "port": 563,
                               "ssl": 1, "connections": 1, "enable": 1, "optional": 1, "priority": 1,
                               "username": "rig-user", "password": SECRETS["other"]["server_password"]})
    forced = rig.add("slow-alpha.nzb", nzbname="Rig.Status.Job", priority=2)
    rig.wait("a download to start", lambda: float(rig.quiet("queue")["queue"]["kbpersec"]) > 0, 60)
    time.sleep(10)
    c("status", "status", note="dashboard fields, a live server and an unreachable one; isolated network")
    c("status-skip-dashboard", "status", p={"skip_dashboard": 1})
    c("fullstatus", "fullstatus", p={"skip_dashboard": 1}, note="same handler as mode=status")
    c("fullstatus-ignores-name", "fullstatus", "unblock_server", p={"value": "deadnews", "skip_dashboard": 1},
      note="sub-actions exist under mode=status only")
    c("unblock-server", "status", "unblock_server", p={"value": "deadnews"}, note="by config name")
    c("unblock-server-display-name", "status", "unblock_server", p={"value": "Fake News"}, note="by display name: ignored, still true")
    c("status-calculate-performance", "status", p={"calculate_performance": 1},
      note="blocks while benchmarks run: pystone, downloaddirspeed, completedirspeed, internetbandwidth")
    c("server-stats", "server_stats", note="bare object; articles_success counts failures (docs disagree)")
    c("warnings", "warnings", note="at most 20 kept")
    c("warnings-show", "warnings", "show", note="undocumented alias")
    c("warnings-clear", "warnings", "clear")
    c("warnings-after-clear", "warnings")

    # A real orphan: delete a partly downloaded job and keep its files.
    rig.quiet("queue", "delete", {"value": forced})
    incomplete = os.path.join(rig.state, "config", "Downloads", "incomplete")
    for name in ("Rig.Orphan.Empty", "Rig.Orphan.Other"):
        os.makedirs(os.path.join(incomplete, name), exist_ok=True)
        with open(os.path.join(incomplete, name, "leftover.bin"), "wb") as handle:
            handle.write(b"rig")
    time.sleep(2)
    c("status-orphans", "status", p={"skip_dashboard": 1}, note="folders lists the orphaned job folders")
    c("add-orphan", "status", "add_orphan", p={"value": "Rig.Status.Job"}, note="re-queue the deleted job from its folder")
    time.sleep(2)
    c("queue-after-add-orphan", "queue", note="is the orphan a job again?")
    c("history-after-add-orphan", "history", note="or did it go straight to history?")
    c("warnings-after-add-orphan", "warnings")
    c("add-orphan-no-job-data", "status", "add_orphan", p={"value": "Rig.Orphan.Empty"},
      note="a folder with no job data in it: still true")
    c("delete-orphan", "status", "delete_orphan", p={"value": "Rig.Orphan.Other"})
    c("status-after-orphan-calls", "status", p={"skip_dashboard": 1})
    rig.quiet("queue", "delete", {"value": "all"})
    time.sleep(2)
    c("add-all-orphan", "status", "add_all_orphan", note="always true")
    time.sleep(2)
    c("queue-after-add-all-orphan", "queue")
    rig.quiet("queue", "delete", {"value": "all"})
    time.sleep(2)
    c("delete-all-orphan", "status", "delete_all_orphan", note="always true")
    time.sleep(1)
    c("status-after-delete-all-orphan", "status", p={"skip_dashboard": 1})
    rig.quiet("del_config", p={"section": "servers", "keyword": "deadnews"})
    rig.clean()


def config(rig):
    """get_config per section, set_config and del_config for each section kind, and the mode=config calls."""
    rig.begin("60-config")
    rig.clean()
    c = rig.cap

    def header(slug):
        c(slug, "queue", p={"limit": 1}, note="queue header after the call above")

    # Preserve generated credentials for the fresh-install and rotation cases.
    # Store only their fixed-width public representations in the corpus.
    for section, settings in SECRETS["settings"].items():
        for keyword, value in settings.items():
            kind = next((k for k, field in KEY_FIELDS.items() if field == keyword), None)
            if kind:
                value = secrets.token_hex(16)
                rig.recorded_keys.remember(kind, value)
            result = rig.quiet("set_config", p={"section": section, "keyword": keyword, "value": value}, via="form")
            expected = "*" * 10 if keyword in ("password", "email_pwd") else value
            if result["config"][section][keyword] != expected:
                raise ValueError(f"could not set {section}.{keyword}")
            if kind:
                rig.keys[kind] = value

    for section in ("misc", "logging", "ncenter", "acenter", "ntfosd", "prowl", "pushover", "pushbullet", "apprise",
                    "nscript", "servers", "categories", "rss", "sorters"):
        c(f"get-config-{section}", "get_config", p={"section": section})
    c("get-config-keyword", "get_config", p={"section": "misc", "keyword": "api_key"}, note="the API key in clear text")
    c("get-config-server-by-name", "get_config", p={"section": "servers", "keyword": "fakenews"}, note="a one-element array")
    c("get-config-category-by-name", "get_config", p={"section": "categories", "keyword": "tv"})

    c("set-config", "set_config", p={"section": "misc", "keyword": "history_limit", "value": 25}, note="echoes the stored slice")
    c("set-config-size", "set_config", p={"section": "misc", "keyword": "bandwidth_max", "value": "10M"}, note="size options keep their suffix")
    c("set-config-bool", "set_config", p={"section": "misc", "keyword": "pre_check", "value": 1}, note="booleans are 0 or 1")
    c("set-config-bool-word", "set_config", p={"section": "misc", "keyword": "pre_check", "value": "false"}, note="a word for a boolean")
    c("set-config-list", "set_config", p={"section": "misc", "keyword": "unwanted_extensions", "value": "exe, com"})
    c("set-config-password", "set_config", p={"section": "misc", "keyword": "email_pwd", "value": SECRETS["settings"]["misc"]["email_pwd"]}, note="the echo is masked")
    c("set-config-post", "set_config", p={"section": "misc", "keyword": "email_account", "value": "rig@rig.invalid"}, via="form",
      note="POST form; email_account is not masked")
    c("set-config-other-flat-section", "set_config", p={"section": "prowl", "keyword": "prowl_apikey", "value": SECRETS["settings"]["prowl"]["prowl_apikey"]},
      note="notification tokens are not masked")
    c("set-config-server-create", "set_config",
      p={"section": "servers", "name": "backup", "host": "fakenews", "port": 563, "ssl": 1, "username": "rig-user",
         "password": SECRETS["other"]["server_password"], "connections": 4, "priority": 2, "enable": 0, "retention": 3000, "quota": "100G"},
      note="an unknown name creates the server")
    c("set-config-server-update", "set_config", p={"section": "servers", "keyword": "backup", "connections": 8},
      note="keyword as an alias of name; other fields untouched")
    c("set-config-server-typo", "set_config", p={"section": "servers", "name": "backup2", "connections": 1},
      note="a slightly wrong name creates a second server instead of failing")
    c("set-config-category-create", "set_config",
      p={"section": "categories", "name": "anime", "dir": "Anime", "pp": 2, "priority": 1, "script": "ok.sh", "newzbin": "Anime*, TV > Anime"})
    c("set-config-rss-create", "set_config",
      p={"section": "rss", "name": "rigfeed", "uri": f"{NEWS}/nzb/feed.xml", "cat": "tv", "pp": 3, "enable": 0, "priority": 1})
    c("set-config-sorter-create", "set_config",
      p={"section": "sorters", "name": "rigsort", "sort_string": "%sn/Season %s/%sn - S%0sE%0e.%ext", "sort_cats": "tv",
         "sort_type": 1, "is_active": 1, "min_size": "50M"})
    c("get-config-after-creates", "get_config", note="whole config with every list section populated; secrets as SABnzbd returns them")
    c("get-cats-after-create", "get_cats")
    c("set-config-default", "set_config_default", p=[("keyword", "history_limit"), ("keyword", "bandwidth_max"), ("keyword", "bogus")],
      note="repeatable keyword; unknown ones skipped")
    c("get-config-after-default", "get_config", p={"section": "misc", "keyword": "history_limit"})
    for section, keyword in (("servers", "backup"), ("categories", "anime"), ("rss", "rigfeed"), ("sorters", "rigsort")):
        c(f"del-config-{section}", "del_config", p={"section": section, "keyword": keyword})
    rig.quiet("del_config", p={"section": "servers", "keyword": "backup2"})
    for keyword in ("unwanted_extensions", "email_account"):
        rig.quiet("set_config", p={"section": "misc", "keyword": keyword, "value": ""})
    for section, settings in SECRETS["settings"].items():
        for keyword in settings:
            if keyword not in KEY_FIELDS.values():
                rig.quiet("set_config", p={"section": section, "keyword": keyword, "value": ""})
    c("get-config-after-deletes", "get_config", note="back to one server and the default categories")

    c("speedlimit-percent-no-max", "config", "speedlimit", p={"value": 50}, note="a percentage with no bandwidth_max set")
    header("queue-after-speedlimit-percent-no-max")
    rig.quiet("set_config", p={"section": "misc", "keyword": "bandwidth_max", "value": "10M"})
    c("speedlimit-percent", "config", "speedlimit", p={"value": 50}, note="50% of bandwidth_max 10M")
    header("queue-after-speedlimit-percent")
    c("speedlimit-percent-sign", "config", "speedlimit", p={"value": "25%"})
    header("queue-after-speedlimit-percent-sign")
    c("speedlimit-absolute", "config", "speedlimit", p={"value": "400K"})
    header("queue-after-speedlimit-absolute")
    c("speedlimit-bytes", "config", "speedlimit", p={"value": 204800})
    header("queue-after-speedlimit-bytes")
    c("speedlimit-zero", "config", "speedlimit", p={"value": 0})
    header("queue-after-speedlimit-zero")
    c("speedlimit-no-value", "config", "speedlimit")
    header("queue-after-speedlimit-no-value")
    rig.quiet("set_config", p={"section": "misc", "keyword": "bandwidth_max", "value": ""})
    c("set-pause", "config", "set_pause", p={"value": 10})
    header("queue-after-set-pause")
    c("set-pause-not-a-number", "config", "set_pause", p={"value": "soon"}, note="becomes 0 and resumes")
    header("queue-after-set-pause-not-a-number")
    c("set-pause-zero", "config", "set_pause", p={"value": 0})
    c("test-server", "config", "test_server", p={"host": "fakenews", "port": 1119, "ssl": 0, "connections": 1},
      note="undocumented; result under value")
    c("test-server-by-name", "config", "test_server", p={"server": "fakenews", "host": "fakenews", "port": 1119})
    c("test-server-unreachable", "config", "test_server", p={"host": "127.0.0.1", "port": 119, "timeout": 5})
    c("test-server-wrong-password", "config", "test_server",
      p={"host": "fakenews", "port": 1119, "username": "rig-user", "password": "wrong"})
    c("test-server-no-host", "config", "test_server")
    c("create-backup", "config", "create_backup", note="result and the backup path under value")
    c("purge-log-files", "config", "purge_log_files")
    c("regenerate-certs", "config", "regenerate_certs", note="reports under value, not status")
    old_nzb, old_api = rig.keys["nzb"], rig.keys["api"]
    reply = c("set-nzbkey", "config", "set_nzbkey", note="rotates the NZB key")
    rig.keys["nzb"] = reply.json["nzbkey"]
    c("old-nzb-key-refused", "addurl", key=old_nzb, note="the old NZB key stops working at once")
    reply = c("set-apikey", "config", "set_apikey", note="rotates the API key")
    rig.keys["api"] = reply.json["apikey"]
    c("old-api-key-refused", "queue", key=old_api, p={"limit": 1}, note="the old API key stops working at once")
    c("new-api-key-accepted", "queue", p={"limit": 1})
    rig.quiet("warnings", "clear")
    rig.clean()


def resets(rig):
    """Config writes that reset something the request did not name: a server's quota usage, and the suggested categories."""
    rig.begin("65-config-resets")
    rig.clean()
    c = rig.cap
    quota_server = {"section": "servers", "name": "quotanews"}
    categories = {"section": "categories"}

    def total():
        return rig.quiet("server_stats")["servers"].get("quotanews", {}).get("total", 0)

    def traffic(label):
        """Download one small job through quotanews and wait for its running total to settle."""
        before = total()
        rig.finished([rig.add("small.nzb", nzbname=f"Rig.Quota.{label}")])
        rig.wait("the running total to grow", lambda: total() > before, 60)
        time.sleep(3)
        c(f"server-stats-{label.lower()}", "server_stats", note="servers.quotanews.total is the running total")

    # The only enabled server is one with a quota, so every byte counts against it.
    rig.quiet("set_config", p={"section": "servers", "name": "fakenews", "enable": 0})
    try:
        c("set-config-server-create-with-quota", "set_config",
          p={**quota_server, "host": "fakenews", "port": 1119, "connections": 2, "ssl": 0, "enable": 1, "quota": "100G"},
          note="a new server with a quota: usage_at_start is its running total at that moment")
        traffic("First")
        c("set-config-server-same-quota", "set_config", p={**quota_server, "connections": 3, "quota": "100G"},
          note="the save repeats the quota as stored: usage_at_start is left alone")
        c("set-config-server-without-quota", "set_config", p={**quota_server, "connections": 4},
          note="the save names connections and not quota: usage_at_start becomes the running total")
        c("get-config-server-after-save-without-quota", "get_config", p={"section": "servers", "keyword": "quotanews"},
          note="the quota itself is unchanged")
        traffic("Second")
        c("set-config-server-same-amount-other-spelling", "set_config", p={**quota_server, "quota": "107374182400"},
          note="100G written as bytes: compared as text, so it counts as a change")
        traffic("Third")
        c("set-config-server-quota-cleared", "set_config", p={**quota_server, "quota": ""},
          note="an empty quota is a change too")
        traffic("Fourth")
        c("set-config-server-without-quota-none-stored", "set_config", p={**quota_server, "connections": 2},
          note="no quota stored and none sent: usage_at_start is left alone")
    finally:
        rig.quiet("del_config", p={"section": "servers", "keyword": "quotanews"})
        rig.quiet("set_config", p={"section": "servers", "name": "fakenews", "enable": 1})

    # Give the categories something to lose: `tv` and `*` changed, `anime` added, `audio` deleted.
    rig.quiet("set_config", p={**categories, "name": "tv", "dir": "Rig-TV", "pp": 1, "script": "ok.sh", "priority": 1,
                               "newzbin": "TV*"})
    rig.quiet("set_config", p={**categories, "name": "*", "pp": 1, "script": "ok.sh", "priority": 1})
    rig.quiet("set_config", p={**categories, "name": "anime", "dir": "Anime", "pp": 2, "priority": 1})
    rig.quiet("del_config", p={**categories, "keyword": "audio"})
    c("get-config-categories-before", "get_config", p=categories, note="tv and * changed, anime added, audio deleted")
    c("del-config-category-star", "del_config", p={**categories, "keyword": "*"}, note="not refused")
    c("get-config-category-star-after-delete", "get_config", p={**categories, "keyword": "*"},
      note="a read by name does not rebuild anything")
    c("get-config-category-tv-after-delete", "get_config", p={**categories, "keyword": "tv"},
      note="tv still holds its settings until the list is next read")
    c("get-config-categories-after-delete", "get_config", p=categories,
      note="reading the list recreates * and rebuilds movies, tv, audio and software")
    c("get-config-category-tv-after-rebuild", "get_config", p={**categories, "keyword": "tv"})
    c("get-cats-after-rebuild", "get_cats")
    rig.quiet("del_config", p={**categories, "keyword": "anime"})
    print(rig.quiet("get_config", p=categories))
    rig.clean()


def odd_values(rig):
    """Values that are unusual and valid: dates ahead of the clock, a quota below zero, sizes that are not numbers."""
    rig.begin("67-odd-values")
    rig.clean()
    c = rig.cap

    future = rig.add("future.nzb", nzbname="Rig.Future.Job", priority=-2)
    c("queue-future-date", "queue", note="a paused job whose articles are dated two days ahead: avg_age is negative")
    c("get-files-future-date", "get_files", p={"value": future}, note="the same date per file")
    rig.quiet("queue", "delete", {"value": future, "del_files": 1})

    def quota(size):
        rig.quiet("set_config", p={"section": "misc", "keyword": "quota_size", "value": size})

    # Download about 200 KiB inside a 1 MiB quota, then lower the quota below what was used.
    quota("1M")
    rig.quiet("reset_quota")
    rig.finished([rig.add("small.nzb", nzbname="Rig.Quota.Overspent")])
    time.sleep(3)
    quota("100K")
    time.sleep(2)
    c("queue-overspent-quota", "queue", note="left_quota is negative")
    c("status-overspent-quota", "status", p={"skip_dashboard": 1}, note="the same field")
    quota("")
    rig.quiet("reset_quota")

    c("set-config-server-unreadable-quota", "set_config",
      p={"section": "servers", "name": "oddnews", "host": "127.0.0.1", "enable": 0, "quota": "unlimited"},
      note="stored as sent; SABnzbd reads text without a number as 0")
    c("get-config-server-unreadable-quota", "get_config", p={"section": "servers", "keyword": "oddnews"})
    rig.quiet("del_config", p={"section": "servers", "keyword": "oddnews"})
    c("set-config-sorter-unreadable-min-size", "set_config",
      p={"section": "sorters", "name": "oddsorter", "min_size": "any", "sort_string": "%sn", "sort_cats": "tv",
         "sort_type": "0", "is_active": 0}, note="stored as sent")
    c("get-config-sorter-unreadable-min-size", "get_config", p={"section": "sorters", "keyword": "oddsorter"})
    rig.quiet("del_config", p={"section": "sorters", "keyword": "oddsorter"})

    c("get-config-category-other-case", "get_config", p={"section": "categories", "keyword": "Movies"},
      note="stored as movies: a read by name is case-sensitive")
    rig.clean()


def control(rig):
    """Information and control calls, notification tests, restart and shutdown."""
    rig.begin("70-control")
    rig.clean()
    c = rig.cap
    c("translate", "translate", p={"value": "Paused"}, note="English locale: the input comes back")
    c("translate-unknown", "translate", p={"value": "No such phrase"})
    c("get-cats", "get_cats")
    c("get-scripts", "get_scripts", note="script folder configured")
    c("showlog", "showlog", note="not JSON: an attachment; ignores output=")
    c("browse", "browse", note="undocumented; filesystem root")
    c("browse-path", "browse", "/config")
    c("browse-compact", "browse", "/config", p={"compact": 1})
    c("browse-files", "browse", "/config", p={"show_files": 1})
    c("browse-hidden", "browse", "/config", p={"show_hidden_folders": 1})
    c("browse-missing", "browse", "/no/such/folder")
    c("eval-sort", "eval_sort", p={"sort_string": "%sn/Season %s/%sn - S%0sE%0e.%ext",
                                   "job_name": "Rig.Show.S01E02.1080p.WEB-RIG", "multipart_label": ""}, note="undocumented")
    c("gc-stats", "gc_stats", note="undocumented, internal")
    c("test-email", "test_email", p={"email_server": "fakenews:2525", "email_from": "rig@rig.invalid", "email_to": "rig@rig.invalid"},
      note="undocumented; free-form error text")
    c("test-windows", "test_windows", note="undocumented; on Linux")
    c("test-notif", "test_notif", note="undocumented; macOS only")
    c("test-osd", "test_osd", note="undocumented; no desktop in the container")
    c("test-prowl", "test_prowl", note="undocumented; no credentials sent")
    c("test-pushover", "test_pushover", note="undocumented; no credentials sent")
    c("test-pushbullet", "test_pushbullet", note="undocumented; no credentials sent")
    c("test-apprise", "test_apprise", note="undocumented; no URLs sent")
    c("test-nscript", "test_nscript", p={"nscript_script": "ok.sh", "nscript_parameters": "rig"}, note="undocumented; runs a script")
    c("test-nscript-missing", "test_nscript", p={"nscript_script": "nope.sh"})
    c("rss-now", "rss_now")
    c("watched-now", "watched_now")
    c("disconnect", "disconnect")
    c("reset-quota", "reset_quota")
    c("pause-pp", "pause_pp")
    c("resume-pp", "resume_pp")
    c("restart", "restart", note="answers before the restart begins")
    wait_up(rig)
    c("version-after-restart", "version", key=None)
    c("restart-repair", "restart_repair")
    wait_up(rig)
    c("warnings-after-restarts", "warnings")
    c("shutdown", "shutdown", note="answers, then the process exits")
    time.sleep(8)
    try:
        c("version-after-shutdown", "version", key=None, note="does the container bring SABnzbd back by itself?")
    except Exception as error:
        raise RuntimeError("missing version reply after shutdown") from error
    rig.rig("stop")
    rig.rig("start")


def locked(rig):
    """Failure class: config locked."""
    rig.begin("90-config-locked")
    c = rig.cap
    c("set-config-lock", "set_config", p={"section": "misc", "keyword": "config_lock", "value": 1}, note="turning the lock on")
    c("set-config", "set_config", p={"section": "misc", "keyword": "history_limit", "value": 30}, note="failure class: config locked")
    c("set-config-unlock", "set_config", p={"section": "misc", "keyword": "config_lock", "value": 0},
      note="the lock cannot be turned off through the API")
    c("set-config-default", "set_config_default", p={"keyword": "history_limit"})
    c("del-config", "del_config", p={"section": "categories", "keyword": "audio"})
    c("config-speedlimit", "config", "speedlimit", p={"value": 50}, note="level 2 calls under mode=config are locked too")
    c("config-set-pause", "config", "set_pause", p={"value": 5})
    c("config-test-server", "config", "test_server", p={"host": "fakenews", "port": 1119}, note="locked, though the docs do not say so")
    c("config-set-apikey", "config", "set_apikey")
    c("config-create-backup", "config", "create_backup")
    c("config-unknown-name", "config", "bogus", note="the lock is checked before the name")
    c("get-config", "get_config", p={"section": "misc", "keyword": "config_lock"}, note="reads are not locked")
    c("pause", "pause", note="queue control is not locked")
    c("resume", "resume")
    c("get-cats", "get_cats", note="other reads work as usual")
    rig.rig("stop")
    rig.rig("ini", "config_lock", "0")
    rig.rig("start")


def silent(rig):
    """Gate failures with api_warnings off: empty 403 bodies."""
    rig.rig("stop")
    rig.rig("ini", "api_warnings", "0")
    rig.rig("start")
    rig.begin("95-api-warnings-off")
    c = rig.cap
    rig.quiet("warnings", "clear")
    c("missing-key", "queue", key=None, note="empty body")
    c("wrong-key", "queue", key="wrong")
    c("nzb-key-on-queue", "queue", key="nzb")
    c("host-not-whitelisted", "queue", skip_host=True, headers=[("Host", "sabnzbd.example.com")])
    c("forwarded-external", "queue", headers=[("X-Forwarded-For", "8.8.8.8")])
    c("unknown-mode", "bogus", note="application errors are unaffected")
    c("set-config-protected", "set_config", p={"section": "misc", "keyword": "api_warnings", "value": 1},
      note="api_warnings is protected: the write is ignored")
    c("warnings", "warnings", note="are refusals still logged as warnings?")
    rig.rig("stop")
    rig.rig("ini", "api_warnings", "1")
    rig.rig("start")


def exposed(rig):
    """External clients at inet_exposure 2, and a configured url_base."""
    rig.rig("stop")
    rig.rig("ini", "inet_exposure", "2")
    rig.rig("ini", "url_base", "/sabnzbd")
    rig.rig("start")
    rig.begin("96-exposure-and-url-base")
    c = rig.cap
    outside = [("X-Forwarded-For", "8.8.8.8")]
    c("external-version", "version", key=None, headers=outside, note="inet_exposure 2: level 1 allowed for an external client")
    c("external-queue", "queue", p={"limit": 1}, headers=outside, note="level 2 allowed")
    c("external-get-config", "get_config", p={"section": "misc", "keyword": "port"}, headers=outside, note="level 3 refused")
    c("external-unknown-mode", "bogus", headers=outside, note="an unknown mode is level 4: refused, not `not implemented`")
    c("external-wrong-key", "queue", key="wrong", headers=outside, note="allowed level, wrong key")
    c("local-get-config", "get_config", p={"section": "misc", "keyword": "inet_exposure"}, note="local clients are unaffected")
    c("url-base-api", "version", key=None, path="/sabnzbd/api", note="url_base = /sabnzbd")
    c("root-api-still-works", "version", key=None, path="/api", note="the root mount remains")
    c("url-base-trailing-slash", "version", key=None, path="/sabnzbd/api/")
    c("other-prefix", "version", key=None, path="/other/api", note="any other prefix is a 404")
    c("status-url-base", "status", p={"skip_dashboard": 1}, note="status reports url_base")
    rig.quiet("warnings", "clear")
    rig.rig("stop")
    rig.rig("ini", "inet_exposure", "0")
    rig.rig("ini", "url_base", '""')
    rig.rig("start")


PHASES = {
    "fresh": fresh,
    "setup": setup,
    "gates": gates,
    "errors": errors,
    "queue": queue,
    "files": files,
    "history": history,
    "status": status,
    "config": config,
    "resets": resets,
    "odd": odd_values,
    "control": control,
    "locked": locked,
    "silent": silent,
    "exposed": exposed,
}
