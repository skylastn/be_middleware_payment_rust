//! URL safety checks (`App\Http\Helper\UrlHelper`).
//!
//! A merchant-supplied callback URL is later fetched by the server, so it must
//! not become an SSRF pivot into the internal network or the container itself.

use std::net::IpAddr;

pub struct UrlHelper;

impl UrlHelper {
    /// Whether the URL is HTTPS and its host resolves only to public IPs.
    ///
    /// The host is rejected when it is a loopback, private, link-local, or
    /// reserved address, or a name that clearly points inside a private
    /// network (`localhost`, `.local`, `.internal`, `.home.arpa`).
    pub fn is_public_https_url(url: &str) -> bool {
        let Ok(parsed) = url::Url::parse(url) else {
            return false;
        };

        if parsed.scheme() != "https" {
            return false;
        }

        let Some(host) = parsed.host_str() else {
            return false;
        };
        let host = host.trim_matches(['[', ']']).to_lowercase();

        if host == "localhost"
            || host.ends_with(".localhost")
            || host.ends_with(".local")
            || host.ends_with(".internal")
            || host.ends_with(".home.arpa")
        {
            return false;
        }

        // A literal IP needs no DNS lookup.
        if let Ok(address) = host.parse::<IpAddr>() {
            return is_public_address(address);
        }

        // Resolving the name is left to the caller's runtime; a name that
        // cannot be resolved or yields no addresses is rejected.
        match std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), 443)) {
            Ok(addresses) => {
                let ips: Vec<IpAddr> = addresses.map(|address| address.ip()).collect();
                !ips.is_empty() && ips.into_iter().all(is_public_address)
            }
            Err(_) => false,
        }
    }
}

/// Whether an address is routable on the public internet.
fn is_public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ipv4) => {
            !(ipv4.is_loopback()
                || ipv4.is_private()
                || ipv4.is_link_local()
                || ipv4.is_broadcast()
                || ipv4.is_documentation()
                || ipv4.is_unspecified()
                || ipv4.octets()[0] == 0)
        }
        IpAddr::V6(ipv6) => {
            !(ipv6.is_loopback()
                || ipv6.is_unspecified()
                || ipv6.is_unique_local()
                || ipv6.is_unicast_link_local())
        }
    }
}
