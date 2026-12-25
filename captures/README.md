# Live captures from a throwaway SABnzbd 5.1.3

- **Capture set.** The [index](INDEX.md) lists 491 exchanges with `lscr.io/linuxserver/sabnzbd:5.1.3-ls282`, pinned by digest. `67-odd-values` was recorded on 2026-12-24 from fresh state. The other 482 come from a single clean run. Each record includes the request, response head and any response body.
- **Reproduction.** Run `./rig/rig.sh capture` from the repository root. The [rig instructions](../rig/README.md) describe the isolated services, placeholder keys and capture format.
- **Offline tests.** The index names each exchange's call label. The [secret values](../rig/secret-values.json) list what the rig sets. A test checks that the settings and the server password in it stay out of errors and debug output.

Everything below is an observation with the capture that shows it. Nothing here is a design decision.

## Coverage

| Directory | Exchanges | Contents |
|---|---|---|
| `00-fresh` | 16 | Read calls before any configuration: what a fresh container holds |
| `10-gates` | 48 | Keys, network level, hostname check, paths, methods, duplicate parameters, gzip, output formats |
| `20-errors` | 81 | Unknown mode, every missing-parameter case, every nonexistent-job case, config errors, rejected uploads |
| `30-queue` | 98 | Eleven add variants, the listing in every reachable slot state, all filters, every queue action |
| `35-files` | 2 | `get_files` on a partly downloaded job with a par2 set |
| `40-history` | 54 | Listing and filters, post-processing in flight, `cancel_pp`, `retry`, `retry_all`, archive and delete |
| `50-status` | 24 | Status with a live and an unreachable server, benchmarks, orphans, `server_stats`, warnings |
| `60-config` | 72 | `get_config` per section, `set_config` and `del_config` per section kind, every `mode=config` call, key rotation |
| `65-config-resets` | 18 | A server save with and without its quota, and a delete of the `*` category |
| `67-odd-values` | 9 | Dates ahead of the clock, an overspent quota, sizes without a number, a category name in another case |
| `70-control` | 35 | `translate`, `browse`, `showlog`, `eval_sort`, notification tests, restart, shutdown |
| `90-config-locked` | 15 | Failure class: config locked |
| `95-api-warnings-off` | 8 | Gate failures with `api_warnings` off |
| `96-exposure-and-url-base` | 11 | An external client at `inet_exposure` 2, and `url_base = /sabnzbd` |

All 77 `mode`/`name` calls were exercised at least once.

Failure classes:

| Failure class | Capture |
|---|---|
| Missing key | `10-gates/06-missing-key`, `07-empty-key` |
| Wrong key | `10-gates/08-wrong-key` |
| NZB key on a forbidden mode | `10-gates/09-nzb-key-on-queue`, `10-nzb-key-on-get-config`, `12-nzb-key-on-unknown-mode` |
| Unknown mode | `20-errors/01-unknown-mode`, `02-empty-mode`, `03-absent-mode` |
| Missing parameter | `20-errors/08` to `34` |
| Nonexistent job | `20-errors/39` to `56` |
| Config locked | `90-config-locked/02` to `11` |

Two more classes turned up and were captured: hostname refused (`10-gates/24`) and external access denied (`10-gates/29`).

## Facts that correct or extend the source reading

These were not predicted, or were predicted otherwise.

1. **Job ids are UUIDs.** Every `nzo_id` is of the form `21e8388e-5fe5-4ab2-b4a9-4197ae7724dc` (`30-queue/02-addfile`), not `SABnzbd_nzo_xxxxxxxx`. File ids keep the old form: `SABnzbd_nzf_b80zmxh5` (`30-queue/35-get-files`). Treat both as opaque strings.
2. **The body is compact JSON.** The image uses `orjson` 3.11.9, so the bytes are `{"status":false,"error":"not implemented"}` with no spaces (`20-errors/01-unknown-mode`). The stdlib encoder would produce a spaced form.
3. **Config booleans have two encodings.** An option nobody has written reads `0` or `1`. After a `set_config` call names it, that call's echo and every later `get_config` read `true` or `false`: `pre_check` in `60-config/20-set-config-bool` and `32-get-config-after-creates`; `config_lock` in `90-config-locked/12-get-config`. Even a write that is ignored flips the encoding: `api_warnings` in `95-api-warnings-off/07-set-config-protected`. Other booleans in the same response stay `0`/`1`.
4. **`status=Downloading` is not empty.** It returns the job that holds a connection (`30-queue/27`); `status=Queued` returns the jobs that are waiting, which the listing also shows as `Downloading`, plus the `Propagating` job (`30-queue/28`). So the filter does follow the internal state, but one job at a time is really `Downloading`.
5. **Refused requests become server warnings.** Each 403 adds an entry to `mode=warnings` naming the client address and User-Agent (`20-errors/81-warnings-after-bad-adds`), and `have_warnings` reached its cap of 20 within one phase. With `api_warnings` off nothing is logged (`95-api-warnings-off/08-warnings`). A client that probes with a bad key leaves a visible trace.
6. **A missing `Host` header is HTTP 400**, an HTML page from CherryPy with a traceback (`10-gates/27-host-missing`), not the 403 hostname refusal.
7. **A repeated `mode` is HTTP 500 wherever it is repeated**, including twice in the query string (`10-gates/21`, `22`). The body is an HTML page carrying a full Python traceback with file paths.
8. **`showlog` is `text/html;charset=utf-8`** with `Content-Disposition: attachment;filename="sabnzbd.log"` (`70-control/05-showlog`), not `application/x-download`. Its sanitised config keeps the last seven characters of each key (a `<HASH>` prefix followed by seven hexadecimal digits) and replaces usernames, passwords and notification tokens with `<REMOVED>`.
9. **The duplicate label seen was `ALTERNATIVE`**, on a paused job, with `misc.no_dupes = 2` (`30-queue/16-queue-paused`). `DUPLICATE` did not appear.
10. **`duplicate_key` uses a space**, for example `rig show/1/3` for `Rig.Show.S01E03.720p.HDTV-RIG` (`40-history/03-history-limit`). URL jobs get a key derived from the URL: `fakenews/80/0`.
11. **`translate` with no `value` returns gettext's header block**, the translation catalogue's metadata (`20-errors/35-translate-no-value`).
12. **An upload with an unsupported file name is accepted.** `small.txt` holding a valid NZB answered `status: true` and downloaded (`20-errors/78-addfile-wrong-extension`). A file that is not an NZB, and an NZB with no files, answer `{"status":false,"nzo_ids":[]}` and raise a warning (`76`, `77`).
13. **`history`/`delete` on a job that is post-processing did nothing**: it answered `true`, the job kept running and finished `Completed` (`40-history/26`, `27`). The source reading expected it to be removed.
14. **`history`/`delete` with `value=all&archive=0` empties the archive too** (`40-history/51` before, `54` after).
15. **`set_config` with a value of the wrong type resets the option to its default**: `history_limit=many` stored `10` (`20-errors/68`). An out-of-range number is clamped: `-5` stored `0` (`67`).
16. **The config lock can be switched on through the API but not off** (`90-config-locked/01`, `03`). Unlocking needs an edit of `sabnzbd.ini` and a restart.
17. **`shutdown` can drop its own reply.** In an earlier run the response headers arrived with `Content-Length: 15` and the connection closed before any body byte. The current run records the reply in `70-control/34-shutdown`. In this image SABnzbd is restarted by the container's supervisor a few seconds later (`35-version-after-shutdown`).
18. **`browse` of a path that does not exist returns the filesystem root**, not an error (`70-control/11-browse-missing`).
19. **`add_orphan` gives the job a new id.** It answers `{"status":true}` either way; the job comes back under a fresh `nzo_id` with its old priority, or goes straight to history if nothing is left to download (`50-status/14` to `16`). A folder with no job data in it also answers `true`.

## Config writes that reset what the request did not name

Captured in `65-config-resets`. Both behaviours were read from the source first (`config.py:466-467` and `1140-1149` at tag `5.1.3`), and both happen as read.

**A server save that leaves out the quota restarts the quota's count.** `quotanews` was the only enabled server and had `quota = 100G`. Each row is one `set_config` on it, with the server's running total (`server_stats`, `servers.quotanews.total`) just before the call:

| Capture | The save sent | Running total | `quota` after | `usage_at_start` after |
|---|---|---|---|---|
| `01` | every setting, `quota=100G` (the server is new) | 0 | `100G` | 0 |
| `03` | `connections=3`, `quota=100G` | 214532 | `100G` | 0 |
| `04` | `connections=4` | 214532 | `100G` | 214532 |
| `07` | `quota=107374182400` | 429084 | `107374182400` | 429084 |
| `09` | `quota=` (empty) | 643656 | empty | 643656 |
| `11` | `connections=2` | 858208 | empty | 643656 |

- A save that does not name `quota` leaves the quota as it was and sets `usage_at_start` to the running total (`04`, read back in `05`).
- A save that repeats the quota exactly as stored leaves `usage_at_start` alone (`03`).
- The comparison is of text. `107374182400` is the same amount as `100G`, yet it counts as a change: `usage_at_start` moves and the stored text becomes the byte count (`07`).
- A server with no quota is not touched by a save that names none (`11`).
- The reply is the usual echo of the server, with nothing to say the count moved.
- Not captured, from the source: the instance checks every ten minutes whether `quota + usage_at_start` is below the running total, and when it is, warns and empties the quota (`downloader.py:1119-1130`). So moving `usage_at_start` to the running total gives the server its whole quota again.

**Deleting the `*` category resets the four suggested categories.** Before the delete, `tv` and `*` had been changed, `anime` added and `audio` deleted (`12`).

- `del_config` with `section=categories&keyword=*` answers `{"status":true}` (`13`).
- Nothing is rebuilt until the category list is read. A read of `*` by name answers `{"config":{}}` (`14`), and `tv` by name still holds its settings (`15`).
- The next read of the whole section recreates `*` with the values of a fresh install and replaces `movies`, `tv`, `audio` and `software` with their defaults: `tv` lost its `dir`, `pp`, `script`, `newzbin` and `priority`, and the deleted `audio` came back (`16`, `17`).
- A category that is not one of those four is left alone: `anime` kept everything (`16`).
- By the source, anything that asks for the category list triggers the rebuild, not only `get_config`: `get_cats`, adding a job, post-processing and the watched folder (the callers of `get_categories`, `config.py:1129-1150`).

## Unusual values that are valid

Captured in `67-odd-values`.

- **Ages can be negative.** Articles dated two days ahead of the clock give `"avg_age":"-2d"` (`01`) and `"age":"-2d"` (`02`). By the source, days round down, so any date less than a day ahead reads as `-1d` (`calc_age`, `misc.py`).
- **The quota left can be negative.** With 210 KB downloaded against a quota of 100 KB, the queue and the status answer `"left_quota":"-110 KB"` (`03`, `04`).
- **A size setting keeps any text.** A server quota of `unlimited` (`05`, `06`) and a sorter `min_size` of `any` (`07`, `08`) are stored and returned as sent. By the source, both count as zero (`from_units`, `misc.py`).
- **A category read by name is case-sensitive.** `Movies` answers `{"config":{}}` although `movies` exists (`09`).

## Twelve predictions from the source reading

| # | Prediction | Result | Capture |
|---|---|---|---|
| 1 | 403 with a plain-text body; empty when `api_warnings` is off | Confirmed | `10-gates/06`, `08`; `95-api-warnings-off/01` |
| 2 | `queue`/`priority` `-2`: slot `priority` is the integer `0` and the job is not paused | Confirmed | `30-queue/42`, `43` |
| 2 | A priority change resumes a paused job | Confirmed | `30-queue/44`, `45` |
| 2 | `-100` sorts the job to the bottom while its label reads `Normal` | Confirmed | `30-queue/46`, `47` |
| 3 | `retry` of a failed URL fetch returns a nested array | Confirmed: `{"status":true,"nzo_id":["OK",["<id>"]]}` | `40-history/33-retry-url` |
| 3 | `retry_all` returns a list mixing strings and that array | Confirmed | `40-history/36-retry-all` |
| 4 | `cancel_pp` only acts on the first post-processing job | Confirmed: `item does not exist` for the second and third, `true` for the first | `40-history/22` to `24` |
| 5 | `status=Downloading` selects almost nothing | Half right, see fact 4 | `30-queue/27`, `28` |
| 6 | `history_limit = 0` with no `limit` returns no database entries | Confirmed: `slots: []`, `noofslots: 22` | `40-history/16` |
| 7 | `to_units` output for zero | `"0"` where the field has no `B` (`speed`, `serverbps`, history totals), `"0 B"` where it has. No trailing space anywhere | `00-fresh/03`, `04` |
| 8 | `speedlimit_abs` is an integer in a string | Confirmed: `"409600"`, `"0"` when unset | `30-queue/86` |
| 9 | `serverssl` and `serveroptional` are `0`/`1` | Confirmed | `50-status/01-status` |
| 10 | `misc.port` string or int on a fresh install | Int: `8080` | `00-fresh/13` |
| 11 | List sections absent from a fresh `get_config` | `servers`, `rss`, `sorters` absent; `categories` present with five items. A named empty section answers `{"config":{}}` | `00-fresh/12`, `60-config/13`, `14` |
| 12 | The container's JSON encoder | `orjson` 3.11.9 | `70-control/05-showlog`, any body |

Not predicted, same area: a priority outside the table (`7`) answers `{"position":0}` and the label reads `Normal` (`30-queue/48`, `49`).

## Seven open items about the wire format

| # | Item | Result | Capture |
|---|---|---|---|
| 1 | Bytes and `Content-Type` of the 403 bodies | `Content-Type: text/html;charset=utf-8`. Bodies exactly `API Key Required` (16 bytes), `API Key Incorrect` (17), `External internet access denied - https://sabnzbd.org/access-denied` (67), `Access denied - Hostname verification failed: https://sabnzbd.org/hostname-check` (80), no trailing newline. With `api_warnings` off: `Content-Length: 0`, same content type | `10-gates/06`, `08`, `24`, `29`; `95-api-warnings-off` |
| 2 | Content of a 500 | CherryPy's HTML error page with a full Python traceback, `text/html;charset=utf-8`, 2057 bytes | `10-gates/21` |
| 3 | `/api/`, HEAD, OPTIONS | `/api/` works. HEAD answers 200 with the headers and `Content-Length` of the GET and no body. OPTIONS, PUT and DELETE are served like GET; there is no `Allow` header and no preflight handling beyond `Access-Control-Allow-Origin: *` | `10-gates/34`, `37` to `40` |
| 4 | Duplicate parameters | `apikey` twice (query and body, or twice in the query): 403 `API Key Incorrect`. `mode` twice: 500. `value` twice: the first value wins | `10-gates/19` to `23` |
| 5 | The two upstream quirks | Both confirmed, see predictions 3 and 4 | |
| 6 | How a published container sees the client | The relay connects from the rig’s internal bridge, which the instance classifies as local. At `inet_exposure` 0, a forwarded public address (`X-Forwarded-For: 8.8.8.8`) is refused and a forwarded private address (`X-Forwarded-For: 192.168.1.20`) counts as local. On a fresh container `host_whitelist` is `["sabnzbd"]` (the container hostname) and `url_base` is `""` | `00-fresh/14` to `16`; `10-gates/29`, `33` |
| 7 | Gzip | Only when the request carries `Accept-Encoding: gzip`, and then on everything, including a 19-byte body and a 403 | `10-gates/41` to `44` |

Also confirmed there: gate order is network, then hostname, then key (`10-gates/28`, `31`, `32`); the NZB key passes on an add call and fails with `API Key Incorrect` elsewhere (`09` to `12`); a JSON request body and an `X-Api-Key` header both read as a missing key (`17`, `18`); `output=xml` on a gate failure changes nothing (`14`); an unknown `output` value and a `callback` parameter are ignored (`46`, `48`); with `inet_exposure = 2` an external client reaches levels 1 and 2 and is refused on level 3 and on an unknown mode (`96-exposure-and-url-base/01` to `04`); with `url_base = /sabnzbd` both `/sabnzbd/api` and `/api` answer (`07`, `08`).

## Other observations

**Speed limit** (`60-config/41` to `54`). `speedlimit` is a percentage and `speedlimit_abs` is bytes per second, both strings:

| Call | `bandwidth_max` | `speedlimit` | `speedlimit_abs` |
|---|---|---|---|
| `value=50` | unset | `"50"` | `"0"` |
| `value=50` | `10M` | `"50"` | `"5242880"` |
| `value=25%` | `10M` | `"25"` | `"2621440"` |
| `value=400K` | `10M` | `"3"` | `"409600"` |
| `value=204800` | `10M` | `"1"` | `"204800"` |
| `value=0`, or no value | `10M` | `"0"` | `"0"` |
| `value=0` (seen in `30-queue/16`) | unset | `"100"` | `"0"` |

Only `speedlimit_abs == "0"` reliably means "no limit".

**Secrets seen in responses.** `status.apikey` (`50-status/01`); `misc.api_key` and `misc.nzb_key` (`60-config/01`); the new key in the reply to `set_apikey` and `set_nzbkey` (`60-config/68`, `70`); job passwords in queue slots (`30-queue/53`); server `username`, `misc.email_account` and `prowl.prowl_apikey` in clear (`60-config/24`, `25`, `26`). Masked as ten asterisks: server `password` and `misc.email_pwd` (`60-config/23`, `26`). The API placeholder appears in authenticated query strings. The queue also records a `Grabbing` job with the indexer key in its URL (`30-queue/12-addurl-slow`, `16-queue-paused`).

**Statuses that say less than they seem.** `queue`/`pause` on an unknown id answers `{"status":true,"nzo_ids":["<that id>"]}` (`20-errors/42`). `history`/`delete`, `mark_as_completed`, `unblock_server`, `delete_orphan`, `del_config` and `set_config_default` answer `true` for targets that do not exist (`20-errors/53`, `54`, `57`, `59`, `70`, `72`). `change_cat` to a category that does not exist answers `true` (`30-queue/60`); `change_script` to a script that does not exist answers `false` (`63`). `set_config` on a protected option echoes the old value with no error (`20-errors/66`). A slightly wrong server name in `set_config` creates a second server (`60-config/28`).

**Job lifecycle.** A URL job starts as a `Grabbing` slot named `Trying to fetch NZB from <url>` with `cat: "None"` and `avg_age: "-"` (`30-queue/16`). A URL that answers 404 or serves garbage ends in history as `Failed` with `report: "future"`, `pp: ""` and `retry: true` (`40-history/03`). Stopping a job with priority `-4` answers `{"status":true}` and the job ends `Failed` (`30-queue/89`, `90`). `cancel_pp` on a job running its script ends it `Failed` with `Post-processing was aborted` (`40-history/27`). `mark_as_completed` turns `Failed` into `Completed` with `retry: false` (`40-history/40`). `retry` replaces the history entry with a queue job under a new id (`40-history/29` to `31`).

**`get_files`.** `status` is `finished`, `active` or `queued`; `set` is present only on `queued` par2 volumes, and only once the par2 index has been downloaded. Before that every file reads `active` (`35-files/01`, `30-queue/36`).

**Benchmarks.** `pystone` is an int; `downloaddirspeed`, `completedirspeed` and `internetbandwidth` are the int `0` before the benchmark and floats afterwards. The isolated network returns `0.0` for internet bandwidth (`50-status/01`, `07`).

**Not settled.** `server_stats` showed `articles_tried: 106` and `articles_success: 22` for the fake server (`50-status/08`). The rig did not isolate what that counter counts, so the reading that it counts failed articles is neither confirmed nor refuted.

## What was not captured

- Slot states that pass in under a second on this payload: `Checking`, `Fetching`, `QuickCheck`, `Verifying`, `Repairing`, `Extracting`, `Moving`.
- Labels `DUPLICATE`, `ENCRYPTED`, `INCOMPLETE`, `UNWANTED`, `WAIT n sec`; a non-null `direct_unpack`.
- HTTPS. The capture tool speaks plain HTTP only.
- RSS feeds with real items, and `rss` filter edits through `set_config`.
- Notification tests with credentials. They were called with none, so no third-party service was contacted.
- Windows and macOS behaviour.
- A non-English locale: every translated string here is the English form.

## Edits made to the raw data

- The rig replaces every complete API and NZB key with its fixed 32-character placeholder in request records and response bodies. The isolated instance reports a null public address.
- The `showlog` body is stored gzip-compressed (`70-control/05-showlog.html.gz`). It is SABnzbd's own log text, and the repository's spelling gate would otherwise read it as prose.
- Wire gzip bodies have a `.gzip` suffix. When a body contains a key, the recorder decompresses it, replaces the key and recompresses it. The headers retain the wire length.
