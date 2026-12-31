use crate::form::FormParams;
use crate::input::{CertificateVerification, NonBlank, ServerPassword};

/// Settings for a connection test against a Server.
#[derive(Clone, Debug)]
#[must_use]
pub struct ServerTest {
    host: NonBlank,
    port: Option<u16>,
    username: Option<String>,
    password: Option<Password>,
    connections: Option<u32>,
    tls: Option<bool>,
    certificate_verification: Option<CertificateVerification>,
    tls_ciphers: Option<String>,
    articles_per_request: Option<u32>,
}

#[derive(Clone, Debug)]
enum Password {
    Provided(ServerPassword),
    Saved(NonBlank),
}

impl ServerTest {
    /// Creates a test of the given host.
    ///
    /// Omitted settings use the instance's defaults.
    pub fn new(host: NonBlank) -> Self {
        Self {
            host,
            port: None,
            username: None,
            password: None,
            connections: None,
            tls: None,
            certificate_verification: None,
            tls_ciphers: None,
            articles_per_request: None,
        }
    }

    /// Sets the server port.
    pub const fn port(mut self, port: u16) -> Self {
        self.port = Some(port);
        self
    }

    /// Sets the username.
    pub fn username(mut self, username: impl Into<String>) -> Self {
        self.username = Some(username.into());
        self
    }

    /// Sets a password, replacing any saved password selection.
    pub fn password(mut self, password: ServerPassword) -> Self {
        self.password = Some(Password::Provided(password));
        self
    }

    /// Selects the password stored under this server's configuration name.
    ///
    /// This replaces a previously supplied password. The host and other connection settings
    /// still come from this test.
    pub fn saved_password_of(mut self, name: NonBlank) -> Self {
        self.password = Some(Password::Saved(name));
        self
    }

    /// Sets the number of connections.
    pub const fn connections(mut self, connections: u32) -> Self {
        self.connections = Some(connections);
        self
    }

    /// Sets whether to use TLS.
    pub const fn tls(mut self, tls: bool) -> Self {
        self.tls = Some(tls);
        self
    }

    /// Sets the Server's TLS certificate verification level.
    pub fn certificate_verification(mut self, level: CertificateVerification) -> Self {
        self.certificate_verification = Some(level);
        self
    }

    /// Sets the Server's TLS cipher list.
    pub fn tls_ciphers(mut self, ciphers: impl Into<String>) -> Self {
        self.tls_ciphers = Some(ciphers.into());
        self
    }

    /// Sets the number of articles per pipelined request.
    pub const fn articles_per_request(mut self, count: u32) -> Self {
        self.articles_per_request = Some(count);
        self
    }

    pub(super) fn form(&self) -> FormParams {
        let mut form = FormParams::single("host", &self.host);
        form.push_opt("port", self.port)
            .push_opt("username", self.username.as_deref());
        match &self.password {
            Some(Password::Provided(password)) => {
                form.push("password", password);
            }
            Some(Password::Saved(name)) => {
                form.push("server", name)
                    .push("password", crate::MASKED_VALUE);
            }
            None => {}
        }
        form.push_opt("connections", self.connections)
            .push_opt("ssl", self.tls)
            .push_opt("ssl_verify", self.certificate_verification)
            .push_opt("ssl_ciphers", self.tls_ciphers.as_deref())
            .push_opt("pipelining_requests", self.articles_per_request);
        form
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Secret;

    fn test_of(host: &str) -> ServerTest {
        ServerTest::new(NonBlank::new(host).unwrap())
    }

    fn password(text: &str) -> ServerPassword {
        Secret::from(text).try_into().unwrap()
    }

    #[test]
    fn a_server_test_sends_only_what_was_set() {
        assert_eq!(test_of("news").form().text_pairs(), [("host", "news")]);
        let options = test_of("news")
            .port(1119)
            .username("user")
            .password(password("pass+word&"))
            .connections(1)
            .tls(false)
            .certificate_verification(CertificateVerification::Disabled)
            .tls_ciphers("HIGH:!aNULL")
            .articles_per_request(4);
        assert_eq!(
            options.form().text_pairs(),
            [
                ("host", "news"),
                ("port", "1119"),
                ("username", "user"),
                ("password", "pass+word&"),
                ("connections", "1"),
                ("ssl", "0"),
                ("ssl_verify", "0"),
                ("ssl_ciphers", "HIGH:!aNULL"),
                ("pipelining_requests", "4"),
            ]
        );
    }

    #[test]
    fn the_last_of_a_password_and_a_saved_one_wins() {
        let saved = || NonBlank::new("saved server").unwrap();
        let from_saved = test_of("news")
            .password(password("x"))
            .saved_password_of(saved());
        assert_eq!(
            from_saved.form().text_pairs()[1..],
            [("server", "saved server"), ("password", "********")]
        );
        for text in ["", " ********** "] {
            let given = test_of("news")
                .saved_password_of(saved())
                .password(password(text));
            assert_eq!(given.form().text_pairs()[1..], [("password", text)]);
        }
    }

    #[test]
    fn a_server_test_hides_its_password_in_debug_output() {
        let options = test_of("news").password(password("supplied-secret"));
        assert!(!format!("{options:?}").contains("supplied-secret"));
    }
}
