//! Public-client requests and replies exercised over HTTP.

mod support;
mod tracer {
    mod captures;
    mod errors;
    mod history;
    mod instance;
    mod instance_config;
    mod proxy_address;
    mod queue;
    mod redaction;
    mod requests;
    mod servers;
    mod transport;
}
