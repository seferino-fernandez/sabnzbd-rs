# Capture rig

A disposable SABnzbd 5.1.3 container, a fake news server, and tools to regenerate the raw API exchanges and core's settings table.

**Never point these tools at a real instance.** The phases delete every job, rotate both keys and rewrite configuration.

## Parts

| File | Role |
|---|---|
| `compose.yaml` | Three services from one pinned image (`lscr.io/linuxserver/sabnzbd:5.1.3-ls282`, by digest): `sabnzbd`, published on `127.0.0.1:18080`, via the fixed-destination `api-port` relay, and `fakenews`, which only borrows the image's Python. Only the relay joins the ingress network. Both application containers share an internal Docker network without a default route. |
| `rig.sh` | `capture`, `settings-table`, `up` (fresh state), `down` (delete everything), `stop`/`start` (keep state), `ini KEY VALUE` (edit the stopped instance's `sabnzbd.ini`). |
| `fake_news.py` | NNTP on 1119 and HTTP on 8000, standard library only. Stateless: the message id says what to serve. |
| `make_rig.py` | Writes the payload files and the NZB files. |
| `capture.py` | Sends requests with `http.client` and writes each exchange to `../captures/`. |
| `phases.py` | The scenario, one function per capture directory. |
| `settings_table.py` | Parses the pinned SABnzbd source and writes core's settings table. |
| `scripts/` | Post-processing scripts mounted at `/scripts`: `ok.sh` returns at once, `sleep.sh` holds a job in `Running` for 90 seconds. |

Requirements: Docker with Compose, Python 3.9 or newer, `curl`. No Python packages.

## Running it

```sh
./rig/rig.sh capture
```

Run this command from the repository root. It brings up fresh state and tears the rig down on exit. Internally, `fresh` runs first, against the untouched container. `setup` (not captured) adds the fake news server and the script folder. The remaining phases each start by emptying the queue and history, so they can be re-run one at a time; `locked`, `silent` and `exposed` stop the container, edit `sabnzbd.ini` and start it again, because the settings they need (`config_lock` off, `api_warnings`, `inet_exposure`) cannot be changed through the API.

A full run takes about 25 minutes, most of it waiting on post-processing scripts and slow downloads.

To add or redo one directory without rewriting the others, start a fresh rig with `./rig/rig.sh up` from the repository root. Run `setup` and the phase you want, for example `python3 rig/capture.py setup resets`. Run `./rig/rig.sh down` when finished. Use the full command for a committed set.

State lives in `rig/.state/` (ignored by git) unless `RIG_STATE` points elsewhere. `RIG_PORT` moves the published port.

## Running the core live suite

Run `just integration` from the workspace root with BuildKit and Docker Compose with `!override` support. CI does not run it. Each run creates a separate Compose project with Docker-assigned loopback ports and removes its containers, networks and state on exit. A job container can run it with just the Docker socket and its own checkout.

Docker builds the Rust test binary using the version in `rust-toolchain.toml`. The suite reaches the HTTP and HTTPS relays on their shared loopback interface and reads the config and NZB volumes read-only. Before sending the generated key, it checks that SABnzbd serves the random marker for this run. The HTTPS trust test uses SABnzbd's own listener and generated `server.cert`.

Each call has one check: SABnzbd accepts the request that the client sends. SABnzbd refuses a mode it does not know, but it can ignore an argument it does not know. So a check for a call with arguments also reads back what the call changed. No check waits for SABnzbd to finish a download, a script or a scan. The news servers in the rig stay disabled, and history gets its jobs by stopping them in the queue.

The checks do not depend on each other. When adding a client method, add its check to `check_for` in `crates/sabnzbd-core/tests/live.rs`. An offline test fails while a call has none. Calls that end the SABnzbd process belong in `LAST`.

When the suite fails, the rig prints the state and output of the SABnzbd container and its `sabnzbd.log` to stderr before teardown. The suite's exit code is preserved.

## Regenerating the settings table

Run `./rig/rig.sh settings-table` from the repository root when replacing the capture set. This command reads the tagged SABnzbd 5.1.3 `cfg.py` from the pinned image in a short-lived container and uses the workspace's `rustfmt` to format [settings_table.rs](../crates/sabnzbd-core/src/instance_config/settings_table.rs). Regeneration is independent of the capture run.

The table records the underlying kind for each of the 307 public flat settings. The secret flag marks the text settings that core handles as secrets, and the protected flag comes from SABnzbd's declarations. Commit the generated file with any generator changes.

SABnzbd declares `misc.port` as `OptionStr` with an integer default. The table gives it the text kind, and the [fresh port capture](../captures/00-fresh/13-get-config-misc-port.json) shows the numeric wire form.

## How jobs reach each state without a real news server

`make_rig.py` writes NZB files whose message ids are instructions to `fake_news.py`:

```text
<BEHAVIOUR-PART-TOTAL-PARTSIZE-FILE@rig.invalid>
```

| Behaviour | Effect | Used for |
|---|---|---|
| `ok` | The article is served, yEnc-encoded from a slice of `payload/FILE` | Completed jobs |
| `gone` | `430 no such article` | Failed jobs; one missing part of an archive forces a par2 repair |
| `slowN` | Sleep N seconds, then serve | Jobs that stay in the queue long enough to act on |

The payload is three seeded random files plus `pack.7z` with a par2 set, built by the `7z` and `par2` binaries inside the SABnzbd image.

| State | How the rig reaches it |
|---|---|
| Queue `Downloading`, waiting | `slow4` jobs; only two connections, so the rest wait |
| Queue `Paused` | `priority=-2` on add, or `queue`/`pause` |
| Queue `Queued` | Any unpaused job while the whole queue is paused |
| Queue `Grabbing` | `addurl` of `http://fakenews:8000/slow/600/…`, which answers after ten minutes |
| Queue `Propagating` | `misc.propagation_delay = 120` and `fresh.nzb`, whose articles are dated "now" |
| Label `ALTERNATIVE` | `misc.no_dupes = 2` and the same NZB twice |
| Label `TOO LARGE` | `misc.size_limit = 1M` |
| History `Completed` | `ok` jobs: plain, with a script, with a password, unpacked from 7z, repaired with par2 |
| History `Failed` | `gone` jobs; a URL that answers 404; a URL that serves garbage; a job stopped with priority `-4` |
| History `Running`, `Queued` | Three jobs with `script=sleep.sh` |
| Orphaned folder | `queue`/`delete` without `del_files` on a partly downloaded job |
| Blocked server, warnings | A second server on a closed loopback port |

Not reached: `Checking`, `Fetching`, `QuickCheck`, `Verifying`, `Repairing`, `Extracting` and `Moving` are real but pass in well under a second on this payload, so no listing caught them. The labels `ENCRYPTED`, `INCOMPLETE`, `UNWANTED`, `DUPLICATE` and `WAIT n sec`, and a non-null `direct_unpack`, were not produced.

## Capture format

Each exchange is two files in `../captures/<phase>/`:

- `NN-slug.http`: a note, the request (lines starting `>`), and the response status line and headers (lines starting `<`). Multipart file parts are summarised, not included.
- `NN-slug.json` (or `.html`, `.xml`, `.bin`): the response body with any container key replaced, with no added newline. Absent when the body is empty.


`../captures/INDEX.md` lists every exchange and its recorded call label. Run `python3 rig/capture.py --index-only` from the repository root to rebuild it offline.

The recorder replaces every generation of each container key before writing requests, headers or bodies, including gzip responses and the downloaded log. The 32-character API placeholder is `aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa`. The NZB placeholder is `bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb`. The HTTP headers and byte counts describe the exchange on the wire. Recompressing a redacted gzip response can change its stored length.

`secret-values.json` is the list for the offline secret test. Its `settings` object uses SABnzbd section and option names. The config phase sets these options and reads them back in the section captures and in `60-config/32-get-config-after-creates.json`. SABnzbd masks the two nonempty passwords with ten asterisks. The `other` object lists the URL key and job and server passwords used by the scenario.

A reply the rig cannot produce is written by hand as its own file and marked as hand-written where it sits.
