//! Decisions about connections that need no engine.
use crate::navigation::WebUrl;
use ferrum_contract::{SecureDns, Settings};
use std::net::{IpAddr, Ipv6Addr};

/// Servers in this computer or network rarely have a certificate. Names without a dot
/// and names with these endings only exist there.
pub fn is_local(host: &str) -> bool {
    if let Ok(address) = host.parse::<IpAddr>() {
        let v4 = match address {
            IpAddr::V4(v4) => Some(v4),
            IpAddr::V6(v6) => v6.to_ipv4_mapped(),
        };
        return match (v4, address) {
            (Some(v4), _) => {
                let [a, b, ..] = v4.octets();
                let shared = a == 100 && (64..128).contains(&b);
                v4.is_loopback() || v4.is_private() || v4.is_link_local() || a == 0 || shared
            }
            (None, IpAddr::V6(v6)) => {
                v6.is_loopback()
                    || v6 == Ipv6Addr::UNSPECIFIED
                    || v6.is_unique_local()
                    || v6.is_unicast_link_local()
            }
            _ => false,
        };
    }
    let host = host.trim_end_matches('.');
    !host.contains('.')
        || [".localhost", ".local", ".internal", ".home.arpa", ".lan"]
            .iter()
            .any(|end| host.ends_with(end))
}

/// The encrypted address to try first for one that the user typed without encryption.
pub fn upgrade(url: &WebUrl) -> Option<WebUrl> {
    let rest = url.as_str().strip_prefix("http://")?;
    // An unusual port serves one protocol only.
    let plain = !crate::navigation::origin(url.as_str())?
        .trim_start_matches("http://")
        .trim_end_matches(']')
        .rsplit(']')
        .next()?
        .contains(':')
        || rest.starts_with('[') && rest.split('/').next()?.ends_with(']');
    (plain && !is_local(url.host())).then(|| WebUrl::parse(&format!("https://{rest}")))?
}

/// The same page without encryption.
pub fn downgrade(url: &WebUrl) -> Option<WebUrl> {
    let rest = url.as_str().strip_prefix("https://")?;
    WebUrl::parse(&format!("http://{rest}"))
}

/// Mode and server for Chromium.
pub fn dns(settings: &Settings, template: &str) -> (&'static str, String) {
    match settings.secure_dns {
        SecureDns::Off => ("off", String::new()),
        SecureDns::Automatic => ("automatic", String::new()),
        SecureDns::Cloudflare => ("secure", "https://cloudflare-dns.com/dns-query".into()),
        SecureDns::Quad9 => ("secure", "https://dns.quad9.net/dns-query".into()),
        SecureDns::Custom if !template.is_empty() => ("secure", template.into()),
        SecureDns::Custom => ("automatic", String::new()),
    }
}

/// The address of an encrypted DNS server, if Chromium can use it.
pub fn dns_server(text: &str) -> Option<String> {
    let text = text.trim();
    let whole = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    };
    let url = WebUrl::parse(&whole)?;
    (url.as_str().starts_with("https://") && !whole.contains(['{', '}', ' ', '#']))
        .then(|| url.into_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_servers_are_recognized() {
        for host in [
            "localhost",
            "app.localhost",
            "printer",
            "nas.local",
            "127.9.9.9",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.0.1",
        ] {
            assert!(is_local(host), "{host}");
        }
        for host in [
            "example.org",
            "8.8.8.8",
            "172.32.0.1",
            "2001:db8::1",
            "a.locals",
        ] {
            assert!(!is_local(host), "{host}");
        }
    }

    #[test]
    fn only_public_addresses_on_the_usual_port_are_upgraded() {
        let up = |url: &str| upgrade(&WebUrl::parse(url).unwrap()).map(WebUrl::into_string);
        assert_eq!(
            up("http://example.org/a?b=http://c:80/").as_deref(),
            Some("https://example.org/a?b=http://c:80/")
        );
        assert_eq!(
            up("http://example.org:80/").as_deref(),
            Some("https://example.org/")
        );
        assert_eq!(
            up("http://[2001:db8::1]/").as_deref(),
            Some("https://[2001:db8::1]/")
        );
        for url in [
            "https://example.org/",
            "http://example.org:8080/",
            "http://[2001:db8::1]:81/",
            "http://192.168.0.1/",
            "http://router/",
        ] {
            assert_eq!(up(url), None, "{url}");
        }
        let back = downgrade(&WebUrl::parse("https://example.org/a").unwrap()).unwrap();
        assert_eq!(back.as_str(), "http://example.org/a");
    }

    #[test]
    fn a_dns_server_needs_an_encrypted_address() {
        let server = dns_server("dns.example.org/dns-query").unwrap();
        assert_eq!(server, "https://dns.example.org/dns-query");
        for text in [
            "",
            "http://dns.example.org/",
            "https://a.test/{?dns}",
            "1 2",
        ] {
            assert!(dns_server(text).is_none(), "{text}");
        }
        let mut settings = Settings {
            secure_dns: SecureDns::Custom,
            ..Default::default()
        };
        assert_eq!(dns(&settings, &server), ("secure", server.clone()));
        assert_eq!(dns(&settings, "").0, "automatic");
        settings.secure_dns = SecureDns::Off;
        assert_eq!(dns(&settings, &server), ("off", String::new()));
    }
}
