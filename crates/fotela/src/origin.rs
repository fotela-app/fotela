//! An origin the server is reached by: `scheme://host[:port]`, as `--origin` names it.

/// One origin the server is reached by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// As a browser sends it in `Origin`: `scheme://host[:port]`, lower case, default port left out.
    pub text: String,
    /// As a browser sends it in `Host`: `host[:port]`, lower case, default port left out.
    pub host: String,
    pub https: bool,
    /// The host is `localhost`, `127.0.0.1` or `[::1]`.
    pub loopback: bool,
    /// The port it is reached on: the one written, or the scheme's.
    pub port: u16,
    /// The host without its port.
    name: String,
}

impl Origin {
    /// `http://host[:port]` or `https://host[:port]`, with at most one trailing `/`.
    pub fn parse(s: &str) -> Result<Self, String> {
        let refused = || format!("{s} is not an origin: write it as https://name or http://name:port");
        let lower = s.to_ascii_lowercase();
        let (https, rest) = if let Some(rest) = lower.strip_prefix("https://") {
            (true, rest)
        } else if let Some(rest) = lower.strip_prefix("http://") {
            (false, rest)
        } else {
            return Err(refused());
        };
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        let (name, port) = if rest.starts_with('[') {
            let end = rest.find(']').ok_or_else(refused)?;
            let name = &rest[..=end];
            let inner = &name[1..name.len() - 1];
            if inner.is_empty() || !inner.chars().all(|c| c.is_ascii_hexdigit() || c == ':') {
                return Err(refused());
            }
            let after = &rest[end + 1..];
            match after {
                "" => (name, None),
                _ => (name, Some(after.strip_prefix(':').ok_or_else(refused)?)),
            }
        } else {
            let (name, port) = match rest.split_once(':') {
                Some((name, port)) => (name, Some(port)),
                None => (rest, None),
            };
            if name.is_empty() || name.len() > 253 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
                return Err(refused());
            }
            (name, port)
        };
        let port = match port {
            None => None,
            Some(digits) => {
                if digits.is_empty() || digits.len() > 5 || !digits.chars().all(|c| c.is_ascii_digit()) {
                    return Err(refused());
                }
                match digits.parse::<u16>() {
                    Ok(port) if port > 0 => Some(port),
                    _ => return Err(refused()),
                }
            }
        };
        let default = if https { 443 } else { 80 };
        let host = match port {
            Some(port) if port != default => format!("{name}:{port}"),
            _ => name.to_owned(),
        };
        let scheme = if https { "https" } else { "http" };
        Ok(Self {
            text: format!("{scheme}://{host}"),
            loopback: matches!(name, "localhost" | "127.0.0.1" | "[::1]"),
            host,
            https,
            port: port.unwrap_or(default),
            name: name.to_owned(),
        })
    }

    /// The same scheme and name on `port`; `None` for port 0.
    pub fn with_port(&self, port: u16) -> Option<Origin> {
        let scheme = if self.https { "https" } else { "http" };
        Origin::parse(&format!("{scheme}://{}:{port}", self.name)).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_origin_is_a_scheme_a_host_and_maybe_a_port() {
        let o = Origin::parse("https://photos.example").unwrap();
        assert_eq!(o.text, "https://photos.example");
        assert_eq!(o.host, "photos.example");
        assert!(o.https && !o.loopback);
        let o = Origin::parse("http://nas.local:8470").unwrap();
        assert_eq!(o.text, "http://nas.local:8470");
        assert_eq!(o.host, "nas.local:8470");
        assert!(!o.https && !o.loopback);
        let o = Origin::parse("http://[fe80::1]:9000").unwrap();
        assert_eq!(o.host, "[fe80::1]:9000");
    }

    #[test]
    fn the_default_port_is_left_out_as_a_browser_leaves_it_out() {
        assert_eq!(Origin::parse("http://nas.local:80").unwrap().text, "http://nas.local");
        assert_eq!(Origin::parse("https://photos.example:443").unwrap().host, "photos.example");
        assert_eq!(Origin::parse("https://photos.example:80").unwrap().host, "photos.example:80");
        assert_eq!(Origin::parse("http://nas.local:443").unwrap().host, "nas.local:443");
    }

    #[test]
    fn an_origin_moved_to_another_port_keeps_its_scheme_and_name() {
        let at = |text: &str| Origin::parse(text).unwrap();
        assert_eq!(
            (at("http://nas.local:8470").port, at("https://photos.example").port),
            (8470, 443)
        );
        assert_eq!(at("http://nas.local:8470").with_port(9000), Some(at("http://nas.local:9000")));
        assert_eq!(at("http://nas.local").with_port(9000).unwrap().port, 9000);
        assert_eq!(
            at("https://photos.example:8443").with_port(443).unwrap().text,
            "https://photos.example"
        );
        assert_eq!(at("http://[::1]:8470").with_port(9000).unwrap().text, "http://[::1]:9000");
        assert!(at("http://[::1]:8470").with_port(9000).unwrap().loopback);
        assert_eq!(at("http://nas.local:8470").with_port(0), None);
    }

    #[test]
    fn case_does_not_matter_and_one_trailing_slash_is_dropped() {
        let o = Origin::parse("HTTPS://Photos.Example/").unwrap();
        assert_eq!(o.text, "https://photos.example");
        assert_eq!(o.host, "photos.example");
        assert!(Origin::parse("https://photos.example//").is_err());
    }

    #[test]
    fn a_path_a_query_a_user_or_another_scheme_is_refused() {
        for bad in [
            "photos.example",
            "photos.example/path",
            "https://photos.example/path",
            "https://photos.example/?a=b",
            "https://photos.example?a=b",
            "https://anna@photos.example",
            "ftp://photos.example",
            "https://",
            "https://:8470",
            "https://photos.example:",
            "https://photos.example:0",
            "https://photos.example:65536",
            "https://photos.example:+80",
            "https://photos_example",
            "https://[]",
            "https://[xyz]",
            "https://[::1",
            "",
        ] {
            let message = Origin::parse(bad).unwrap_err();
            assert_eq!(
                message,
                format!("{bad} is not an origin: write it as https://name or http://name:port")
            );
        }
        assert!(Origin::parse(&format!("https://{}", "a".repeat(254))).is_err());
        assert!(Origin::parse(&format!("https://{}", "a".repeat(253))).is_ok());
    }

    #[test]
    fn loopback_names_are_known() {
        assert!(Origin::parse("http://localhost:8470").unwrap().loopback);
        assert!(Origin::parse("http://127.0.0.1:8470").unwrap().loopback);
        assert!(Origin::parse("http://[::1]:8470").unwrap().loopback);
        assert!(!Origin::parse("http://nas.local").unwrap().loopback);
        assert!(!Origin::parse("http://127.0.0.2").unwrap().loopback);
    }
}
