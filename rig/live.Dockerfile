ARG RUST_VERSION=1
FROM rust:${RUST_VERSION}-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
ARG CARGO_BUILD_JOBS
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo test --locked -p sabnzbd-core --test live --no-run --message-format=json-render-diagnostics > artifacts.jsonl
RUN python3 - <<'PY'
import json
import shutil

with open("artifacts.jsonl") as stream:
    [binary] = [artifact["executable"] for artifact in map(json.loads, stream)
                if artifact.get("executable") and artifact["target"]["name"] == "live"]
shutil.copy2(binary, "/live-test")
PY

FROM debian:trixie-slim
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /live-test /usr/local/bin/live-test
COPY rig/live-tests.sh /usr/local/bin/live-tests
WORKDIR /live
ENTRYPOINT ["sh", "/usr/local/bin/live-tests"]
