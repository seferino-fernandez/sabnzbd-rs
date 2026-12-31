//! Public-client requests and replies exercised over HTTP.

mod support;
mod tracer {
    mod calls;
    mod connection;
    mod errors;
    mod instance_config;
}
