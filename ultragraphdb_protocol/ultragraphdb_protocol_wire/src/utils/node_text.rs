/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The two texts a compute node is known by (`PROTOCOL.md` §5.4): its advertised address and its tags, each in one
//! encoding. A Join's view, a Nodes' and a Roster's view and their builders check through these, and so does the
//! config service's Compute check, so the rule is written once.

use std::net::{Ipv4Addr, Ipv6Addr};

/// The most bytes an advertised address takes: `tcp://`, a DNS name of 253 bytes, `:` and five digits.
const ADVERTISED_MAX: usize = 265;

/// The most bytes a DNS name takes.
const DNS_NAME_MAX: usize = 253;

/// The most bytes a tag takes.
const TAG_MAX: usize = 32;

/// Whether `address` is an advertised address in its one encoding (`PROTOCOL.md` §5.4): `tcp://host:port`, at most
/// 265 bytes, where `host` is a DNS name of 1 to 253 bytes of `a` to `z`, `0` to `9`, `-` and `.`; an IPv4 literal,
/// four numbers of 0 to 255 without a leading zero; or an IPv6 literal in square brackets in RFC 5952's form; neither
/// wildcard, `0.0.0.0` or `[::]`; and `port` 1 to 65,535 in decimal without a leading zero.
#[must_use]
pub fn is_advertised_address(address: &str) -> bool {
    if address.len() > ADVERTISED_MAX {
        return false;
    }
    let Some(rest) = address.strip_prefix("tcp://") else {
        return false;
    };
    let (host_ok, port) = match rest.strip_prefix('[') {
        Some(bracketed) => match bracketed.split_once("]:") {
            Some((literal, port)) => (is_ipv6(literal), port),
            None => return false,
        },
        None => match rest.split_once(':') {
            Some((host, port)) => (is_ipv4_or_dns(host), port),
            None => return false,
        },
    };
    host_ok && is_port(port)
}

/// Whether `tag` is a tag (`PROTOCOL.md` §5.4): 1 to 32 bytes of `a` to `z`, `0` to `9` and `_`.
#[must_use]
pub fn is_tag(tag: &str) -> bool {
    (1..=TAG_MAX).contains(&tag.len())
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// An IPv6 literal without its brackets: RFC 5952's text form, which is how `Ipv6Addr` writes an address, and not the
/// wildcard.
fn is_ipv6(literal: &str) -> bool {
    literal
        .parse::<Ipv6Addr>()
        .is_ok_and(|ip| !ip.is_unspecified() && ip.to_string() == literal)
}

/// A host of digits and dots alone is an IPv4 literal of four numbers without a leading zero, not the wildcard; any
/// other host is a DNS name of 1 to 253 bytes of `a` to `z`, `0` to `9`, `-` and `.`.
fn is_ipv4_or_dns(host: &str) -> bool {
    if host
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return host
            .parse::<Ipv4Addr>()
            .is_ok_and(|ip| !ip.is_unspecified() && ip.to_string() == host);
    }
    (1..=DNS_NAME_MAX).contains(&host.len())
        && host.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'.'
        })
}

/// A port of 1 to 65,535 in decimal without a leading zero.
fn is_port(port: &str) -> bool {
    !port.starts_with('0')
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|number| number >= 1)
}
