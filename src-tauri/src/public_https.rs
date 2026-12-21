//! Public image hosts: check all addresses and pin the checked set for this connection.
use reqwest::ClientBuilder;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

/// Image policy, not a general reachability test. Compare the IANA IPv4/IPv6
/// special-purpose registries (offline reference: CPython 3.14.3 `ipaddress`).
/// Keep protocol blocks (including their anycasts), legacy 6to4 and the
/// platform service address blocked. Only native 2000::/3 candidates qualify
/// for IPv6, excluding e.g. mapped addresses and the well-known NAT64 prefix.
pub(crate) fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => !matches!(
            v.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 168, ..]
                | [192, 88, 99, _]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
                | [168, 63, 129, 16]
        ),
        IpAddr::V6(v) => {
            // RFC 9637 reserves 3fff::/20 for documentation, not the entire /16.
            matches!(v.segments()[0], 0x2000..=0x3fff)
                && !matches!(
                    v.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0x0fff, ..]
                )
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Issue {
    Blocked,
    Unavailable,
}

pub(crate) fn pin(
    builder: ClientBuilder,
    host: &str,
    addresses: &[SocketAddr],
) -> Result<ClientBuilder, Issue> {
    if addresses.is_empty() || addresses.iter().any(|addr| !public(addr.ip())) {
        return Err(Issue::Blocked);
    }
    Ok(builder.https_only(true).resolve_to_addrs(host, addresses))
}

pub(crate) async fn resolve(
    builder: ClientBuilder,
    host: &str,
    port: u16,
) -> Result<ClientBuilder, Issue> {
    let addresses = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::net::lookup_host((host, port)),
    )
    .await
    .map_err(|_| Issue::Unavailable)?
    .map_err(|_| Issue::Unavailable)?
    .collect::<Vec<_>>();
    pin(builder, host, &addresses)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn z32_ipv4_target_boundaries() {
        // Check both ends and the nearest eligible neighbors, not just example hosts.
        for (i, (first, last)) in [
            ("0.0.0.0", "0.255.255.255"),
            ("10.0.0.0", "10.255.255.255"),
            ("100.64.0.0", "100.127.255.255"),
            ("127.0.0.0", "127.255.255.255"),
            ("168.63.129.16", "168.63.129.16"),
            ("169.254.0.0", "169.254.255.255"),
            ("172.16.0.0", "172.31.255.255"),
            ("192.0.0.0", "192.0.0.255"),
            ("192.0.2.0", "192.0.2.255"),
            ("192.88.99.0", "192.88.99.255"),
            ("192.168.0.0", "192.168.255.255"),
            ("198.18.0.0", "198.19.255.255"),
            ("198.51.100.0", "198.51.100.255"),
            ("203.0.113.0", "203.0.113.255"),
            ("224.0.0.0", "255.255.255.255"),
        ]
        .into_iter()
        .enumerate()
        {
            let first = first.parse::<Ipv4Addr>().unwrap().to_bits();
            let last = last.parse::<Ipv4Addr>().unwrap().to_bits();
            for addr in [first, last] {
                assert!(!public(Ipv4Addr::from_bits(addr).into()), "range {i}");
            }
            for addr in [first.checked_sub(1), last.checked_add(1)]
                .into_iter()
                .flatten()
            {
                assert!(public(Ipv4Addr::from_bits(addr).into()), "neighbor {i}");
            }
        }
        for addr in [
            "192.0.0.9",
            "192.0.0.10",
            "192.0.0.170",
            "192.88.99.2",
            "239.255.255.255",
            "240.0.0.0",
        ] {
            assert!(!public(addr.parse().unwrap()));
        }
        assert!(public("192.0.255.255".parse().unwrap()));
    }

    #[test]
    fn z32_ipv6_target_boundaries() {
        for (prefix, bits) in [
            ("2001::", 23),
            ("2001:db8::", 32),
            ("2002::", 16),
            ("3fff::", 20),
        ] {
            let first = prefix.parse::<Ipv6Addr>().unwrap().to_bits();
            let last = first | (u128::MAX >> bits);
            for (addr, allowed) in [
                (first - 1, true),
                (first, false),
                (last, false),
                (last + 1, true),
            ] {
                assert_eq!(
                    public(Ipv6Addr::from_bits(addr).into()),
                    allowed,
                    "prefix length {bits}"
                );
            }
        }
        for addr in ["2000::", "3fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"] {
            assert!(public(addr.parse().unwrap()));
        }
        for addr in [
            "::",
            "::1",
            "::192.0.1.1",
            "::ffff:127.0.0.1",
            "::ffff:192.0.1.1",
            "::ffff:0:192.0.1.1",
            "64:ff9b::192.0.1.1",
            "64:ff9b:1::1",
            "100::1",
            "1fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
            "2001:1::1",
            "2001:3::1",
            "2001:20::1",
            "4000::",
            "fc00::",
            "fdff::1",
            "fe80::1",
            "fec0::1",
            "ff00::1",
        ] {
            assert!(!public(addr.parse().unwrap()));
        }
    }

    #[test]
    fn z32_mixed_resolution_is_atomic() {
        let check = |answers: &[SocketAddr]| {
            pin(
                ClientBuilder::new().no_proxy(),
                "images.example.invalid",
                answers,
            )
        };
        let v4 = "192.0.1.8:443".parse().unwrap();
        let v6 = "[2001:db9::8]:443".parse().unwrap();
        assert!(matches!(check(&[]), Err(Issue::Blocked)));
        assert!(check(&[v4, v6]).is_ok());
        for rejected in [
            "192.0.2.8:443",
            "[::ffff:192.0.1.8]:443",
            "[fc00::8]:443",
            "[3fff:fff::8]:443",
        ] {
            let bad = rejected.parse().unwrap();
            for answers in [[bad, v4, v6], [v4, bad, v6], [v6, v4, bad]] {
                assert!(matches!(check(&answers), Err(Issue::Blocked)));
            }
        }
    }
}
