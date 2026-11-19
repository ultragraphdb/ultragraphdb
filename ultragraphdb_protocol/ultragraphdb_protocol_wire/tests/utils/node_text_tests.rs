/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! An advertised address and a tag, `PROTOCOL.md` §5.4: cases C1.1 to C1.16 of
//! `openspec/changes/stage-5-9-compute-role/notes/corner-cases.md` and the cases its settled items 3 and 9 add. Every
//! expectation is the text of §5.4.

use ultragraphdb_protocol_wire::{is_advertised_address, is_tag};
use ultragraphdb_tool_bdd::TestResult;

/// Every address of `addresses` is accepted when `accepted`, refused otherwise.
fn each(addresses: &[&str], accepted: bool) {
    for address in addresses {
        assert_eq!(is_advertised_address(address), accepted, "{address:?}");
    }
}

/// A DNS name of `len` bytes: `a`s with a dot every 60 bytes, which §5.4's grammar takes.
fn dns_name(len: usize) -> String {
    (0..len)
        .map(|at| if at % 60 == 59 { '.' } else { 'a' })
        .collect()
}

/// C1.1, C1.2, C1.8, C1.9: a DNS name, the ports at both ends, an IPv4 literal and IPv6 literals in RFC 5952's form.
#[test]
fn test_an_address_of_each_host_form_is_accepted() -> TestResult {
    each(
        &[
            "tcp://c1.db.example:7080",
            "tcp://h:1",
            "tcp://h:65535",
            "tcp://192.0.2.7:7080",
            "tcp://[2001:db8::7]:7080",
            "tcp://[::1]:7080",
        ],
        true,
    );
    Ok(())
}

/// C1.3, C1.4, C1.5: a port of 0 or past 65,535, a leading zero, no port and no host.
#[test]
fn test_a_port_out_of_range_or_absent_is_refused() -> TestResult {
    each(
        &[
            "tcp://h:0",
            "tcp://h:65536",
            "tcp://h:99999",
            "tcp://h:07080",
            "tcp://h:00",
            "tcp://h",
            "tcp://h:",
            "tcp://:7080",
        ],
        false,
    );
    Ok(())
}

/// C1.6, C1.7: a DNS name of 253 bytes and port 65535 is 265 bytes in all and accepted; a name of 254 bytes is refused.
#[test]
fn test_a_dns_name_is_at_most_253_bytes() -> TestResult {
    let longest = format!("tcp://{}:65535", dns_name(253));
    assert_eq!(longest.len(), 265, "6 + 253 + 6 bytes");
    assert!(is_advertised_address(&longest));
    assert!(!is_advertised_address(&format!(
        "tcp://{}:65535",
        dns_name(254)
    )));
    assert!(!is_advertised_address(&format!(
        "tcp://{}:1",
        dns_name(254)
    )));
    Ok(())
}

/// C1.10: an IPv6 literal without its brackets, without its closing bracket, or empty.
#[test]
fn test_an_ipv6_literal_out_of_its_brackets_is_refused() -> TestResult {
    each(
        &[
            "tcp://2001:db8::7:7080",
            "tcp://[2001:db8::7:7080",
            "tcp://[]:7080",
        ],
        false,
    );
    Ok(())
}

/// C1.11, C1.12: another scheme, an upper-case scheme, no scheme, the empty text, and bytes after the port.
#[test]
fn test_another_scheme_or_a_tail_is_refused() -> TestResult {
    each(
        &[
            "unix:///run/c.sock",
            "TCP://h:1",
            "h:1",
            "",
            "tcp://h:1/",
            "tcp://h:1 ",
            "tcp://h:1:2",
        ],
        false,
    );
    Ok(())
}

/// Settled item 3: an upper-case letter, a character outside a DNS name's, an IPv4 number with a leading zero or past
/// 255, an IPv6 literal not in RFC 5952's lower-case, shortened form; item 9: the wildcards.
#[test]
fn test_a_host_in_another_encoding_or_a_wildcard_is_refused() -> TestResult {
    each(
        &[
            "tcp://C1:1",
            "tcp://c_1:1",
            "tcp://192.0.2.07:1",
            "tcp://256.0.0.1:1",
            "tcp://[2001:DB8::7]:1",
            "tcp://[2001:db8:0:0:0:0:0:7]:1",
            "tcp://0.0.0.0:7080",
            "tcp://[::]:7080",
        ],
        false,
    );
    // A host of digits and dots alone is an IPv4 literal of four numbers: three numbers is not a DNS name either.
    each(&["tcp://192.0.2:1", "tcp://1.2.3.4.5:1"], false);
    Ok(())
}

/// C1.14: the tags `a`, `query`, `high_memory`, 32 bytes of `z`, `0` and `_`.
#[test]
fn test_a_tag_of_the_stated_bytes_is_accepted() -> TestResult {
    let longest = "z".repeat(32);
    for tag in ["a", "query", "high_memory", longest.as_str(), "0", "_"] {
        assert!(is_tag(tag), "{tag:?}");
    }
    Ok(())
}

/// C1.15, C1.16: the empty tag, 33 bytes, and a byte outside `a` to `z`, `0` to `9` and `_`.
#[test]
fn test_a_tag_out_of_its_bytes_or_length_is_refused() -> TestResult {
    let past = "z".repeat(33);
    for tag in ["", past.as_str(), "Query", "high-memory", "gpu 1", "é"] {
        assert!(!is_tag(tag), "{tag:?}");
    }
    Ok(())
}
