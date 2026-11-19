/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! An advertised address and a tag, `PROTOCOL.md` §5.4: laws L1.8 and L1.9. The generator draws a text from labelled
//! parts, each part well formed or broken by construction, and the expectation is the conjunction of the labels.

use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_protocol_wire::{is_advertised_address, is_tag};

use crate::utils::layout::within;
use crate::utils::node_lists::{dns_name, drawn_text, ipv4, ipv6};

/// A drawn host and whether §5.4 takes it: a DNS name of 1 to 260 bytes, an IPv4 or an IPv6 literal, or one of those
/// broken by an upper-case letter, a byte outside a name's, a leading zero, a number past 255, an IPv6 literal out of
/// RFC 5952's form or out of its brackets, or a wildcard.
fn host(tc: &TestCase) -> (String, bool) {
    match within(tc, 0, 11) {
        0 => {
            let name = dns_name(tc, 260);
            let fits = name.len() <= 253;
            (name, fits)
        }
        1 => (ipv4(tc), true),
        2 => (ipv6(tc), true),
        3 => (format!("{}A", dns_name(tc, 20)), false),
        4 => (format!("{}_x", dns_name(tc, 20)), false),
        5 => (format!("192.0.2.0{}", within(tc, 1, 255)), false),
        6 => (format!("{}.0.2.7", within(tc, 256, 999)), false),
        7 => (format!("[2001:DB8::{:x}]", within(tc, 1, 0xFFFF)), false),
        8 => (
            format!("[2001:db8:0:0:0:0:0:{:x}]", within(tc, 1, 0xFFFF)),
            false,
        ),
        9 => (format!("2001:db8::{:x}", within(tc, 1, 0xFFFF)), false),
        10 => ("0.0.0.0".to_string(), false),
        _ => ("[::]".to_string(), false),
    }
}

/// A drawn port text and whether §5.4 takes it: 0 to 99,999 with or without a leading zero, or no port at all.
fn port(tc: &TestCase) -> (String, bool) {
    match within(tc, 0, 2) {
        0 => {
            let number = within(tc, 0, 99_999);
            (format!(":{number}"), (1..=65_535).contains(&number))
        }
        1 => (format!(":0{}", within(tc, 0, 65_535)), false),
        _ => (String::new(), false),
    }
}

/// L1.8: an advertised address is accepted exactly when its scheme is `tcp://`, its host of a stated form and its port
/// 1 to 65,535 in decimal without a leading zero; no accepted address passes 265 bytes.
#[hegel::test]
fn test_an_address_is_accepted_exactly_in_its_one_encoding(tc: TestCase) {
    let (scheme, scheme_ok) = tc.draw(gs::sampled_from(vec![
        ("tcp://", true),
        ("unix://", false),
        ("TCP://", false),
        ("tcp:/", false),
        ("", false),
    ]));
    let (host, host_ok) = host(&tc);
    let (port, port_ok) = port(&tc);
    let address = format!("{scheme}{host}{port}");
    let accepted = is_advertised_address(&address);
    assert_eq!(accepted, scheme_ok && host_ok && port_ok, "{address:?}");
    assert!(!accepted || address.len() <= 265, "{address:?}");
}

/// L1.9: a tag is accepted exactly when it is 1 to 32 bytes of `a` to `z`, `0` to `9` and `_`.
#[hegel::test]
fn test_a_tag_is_accepted_exactly_in_its_bytes(tc: TestCase) {
    let allowed = b"abcdefghijklmnopqrstuvwxyz0123456789_";
    let text = if tc.draw(gs::booleans()) {
        drawn_text(&tc, allowed, 0, 40)
    } else {
        let parts: Vec<&str> = tc.draw(
            gs::vecs(gs::sampled_from(vec![
                "a", "z", "0", "_", "-", "A", " ", "é", ".",
            ]))
            .max_size(40),
        );
        parts.concat()
    };
    let expected =
        (1..=32).contains(&text.len()) && text.bytes().all(|byte| allowed.contains(&byte));
    assert_eq!(is_tag(&text), expected, "{text:?}");
}
