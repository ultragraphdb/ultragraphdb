/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The Compute check (config-service, "The config service validates every setting before it serves one"): cases C2.1 to
//! C2.16 of `openspec/changes/stage-5-9-compute-role/notes/corner-cases.md`, each reached through `check_target`. Every
//! address and tag is the specification's own example or laid out by hand from `PROTOCOL.md` §5.4's rule, as its comment
//! says.

use ultragraphdb_common_config_check::{Defect, TargetFiles, check_target};
use ultragraphdb_tool_bdd::TestResult;

/// What every instance of a target holds: its cluster, its secret and the system group's address.
const JOINED: &str = "[cluster]\nid = 7\nrole_secret_file = \"/run/secret\"\nsystem_address = \"tcp://10.0.0.2:7100\"\n";

/// The one storage instance, hosting the system group over its one partition.
const STORAGE_1: &str = "[observability]\naddress = \"tcp://10.0.0.2:8080\"\n[metadata]\n[sequencer]\nepoch_ms_min = 2\nepoch_ms_max = 10\n[system]\nrole_address = \"tcp://10.0.0.2:7100\"\ndata_dir = \"/data/system\"\n[storage]\npartition_first = 1\npartition_count = 1\nrole_address = \"tcp://10.0.0.2:7000\"\ndata_dir = \"/data/storage\"\n";

/// The address compute instance `index` advertises in an accepted target: a DNS name other than its endpoint's host (C2.14).
fn advertised(index: usize) -> String {
    format!("tcp://c{index}.db.example:7080")
}

/// Compute instance `index`'s file: its own observability and client endpoint, and a `[compute]` table of `lines`.
fn compute(index: usize, lines: &str) -> String {
    format!(
        "[observability]\naddress = \"tcp://10.0.1.{index}:8080\"\n[endpoint]\naddress = \"tcp://10.0.1.{index}:7080\"\nplaintext = true\n[compute]\n{lines}"
    )
}

/// The `[compute]` lines of an instance advertising `address` and holding `tags`, each written as a TOML string.
fn lines(address: &str, tags: &[&str]) -> String {
    let written: Vec<String> = tags.iter().map(|tag| format!("\"{tag}\"")).collect();
    format!(
        "advertised_address = \"{address}\"\ntags = [{}]\n",
        written.join(", ")
    )
}

/// A target of `storage_1` and one compute instance per entry of `computes`, its `[compute]` lines.
fn target_of(computes: &[String]) -> TargetFiles {
    let mut target = TargetFiles::new("ci");
    target.insert("compute", "ci_compute.toml", JOINED.as_bytes().to_vec());
    target.insert("storage", "ci_storage.toml", JOINED.as_bytes().to_vec());
    target.insert(
        "storage_1",
        "ci_storage_1.toml",
        format!("[cluster]\npartition_count = 1\n{STORAGE_1}").into_bytes(),
    );
    for (at, compute_lines) in computes.iter().enumerate() {
        let index = at + 1;
        target.insert(
            format!("compute_{index}").as_str(),
            format!("ci_compute_{index}.toml"),
            compute(index, compute_lines).into_bytes(),
        );
    }
    target
}

/// A target of one compute instance holding `compute_lines`.
fn one(compute_lines: &str) -> TargetFiles {
    target_of(&[compute_lines.to_string()])
}

/// Every defect of `target`, one per line, as an administrator reads them.
fn checked(target: &TargetFiles) -> String {
    check_target(target, None)
        .iter()
        .map(Defect::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

fn says(listing: &str, words: &[&str]) {
    for word in words {
        assert!(listing.contains(word), "{word} in:\n{listing}");
    }
}

/// The text naming a defect of `setting` of `instance` of target `ci`.
fn naming(instance: &str, setting: &str) -> String {
    format!("target ci, instance {instance}, setting {setting}: ")
}

/// A DNS name of `bytes` bytes: labels of 50 `a`s joined by `.`, the last one shortened to fit.
fn dns_name(bytes: usize) -> String {
    let mut name = String::new();
    while name.len() < bytes {
        if !name.is_empty() {
            name.push('.');
        }
        let room = bytes - name.len();
        name.push_str(&"a".repeat(room.min(50)));
    }
    name
}

/// C2.3, C2.5, C2.14: an instance advertising an address of each accepted form, naming no tags, passes; the address need
/// not be its endpoint's.
#[test]
fn test_every_accepted_form_of_an_address_passes() -> TestResult {
    // PROTOCOL.md §5.4: a DNS name, the port's bounds 1 and 65535, a name of 253 bytes making 265 in all with the port
    // 65535 (6 + 253 + 6), an IPv4 literal and two IPv6 literals in RFC 5952's form.
    let longest = format!("tcp://{}:65535", dns_name(253));
    assert_eq!(longest.len(), 265);
    for address in [
        "tcp://c1.db.example:7080",
        "tcp://h:1",
        "tcp://h:65535",
        longest.as_str(),
        "tcp://192.0.2.7:7080",
        "tcp://[2001:db8::7]:7080",
        "tcp://[::1]:7080",
    ] {
        let target = one(&format!("advertised_address = \"{address}\"\n"));
        assert_eq!(checked(&target), "", "{address}");
    }
    Ok(())
}

/// C2.1: a compute instance naming no address is refused naming the setting and the instance.
#[test]
fn test_an_instance_without_an_address_is_refused() -> TestResult {
    let listing = checked(&one(""));
    says(
        &listing,
        &[&naming("compute_1", "compute.advertised_address")],
    );
    assert_eq!(listing.lines().count(), 1, "{listing}");
    Ok(())
}

/// C2.2 and the scenario "An advertised address a Join would refuse is refused": each form `PROTOCOL.md` §5.4 refuses is
/// refused naming the setting, the instance and the value.
#[test]
fn test_every_refused_form_of_an_address_is_refused() -> TestResult {
    // C1.3 to C1.5, C1.7, C1.10 to C1.12, and the forms the ruling of 2026-11-18 refuses: a wildcard, an upper-case
    // letter, an underscore, a leading zero or a number past 255 in an IPv4 literal, an IPv6 literal in upper case or
    // with its zero groups written out.
    let too_long = format!("tcp://{}:1", dns_name(254));
    let refused = [
        "tcp://h:0",
        "tcp://h:65536",
        "tcp://h:99999",
        "tcp://h:07080",
        "tcp://h:00",
        "tcp://h",
        "tcp://h:",
        "tcp://:7080",
        too_long.as_str(),
        "tcp://2001:db8::7:7080",
        "tcp://[2001:db8::7:7080",
        "tcp://[]:7080",
        "unix:///run/c.sock",
        "TCP://h:1",
        "h:1",
        "",
        "tcp://h:1/",
        "tcp://h:1 ",
        "tcp://h:1:2",
        "tcp://0.0.0.0:7080",
        "tcp://[::]:7080",
        "tcp://DB.example:7080",
        "tcp://C1:1",
        "tcp://c_1:1",
        "tcp://192.0.2.07:7080",
        "tcp://256.0.0.1:1",
        "tcp://[2001:DB8::7]:1",
        "tcp://[2001:db8:0:0:0:0:0:7]:1",
    ];
    for address in refused {
        let listing = checked(&one(&format!("advertised_address = \"{address}\"\n")));
        says(
            &listing,
            &[&format!(
                "{}it holds {address}",
                naming("compute_1", "compute.advertised_address")
            )],
        );
        assert_eq!(listing.lines().count(), 1, "{address}: {listing}");
    }
    Ok(())
}

/// C2.4: a list written empty is refused naming `compute.tags` and the instance.
#[test]
fn test_an_empty_tag_list_is_refused() -> TestResult {
    let listing = checked(&one(&lines(&advertised(1), &[])));
    says(&listing, &[&naming("compute_1", "compute.tags")]);
    assert_eq!(listing.lines().count(), 1, "{listing}");
    Ok(())
}

/// C2.6, C2.9, C2.10: one tag, eight, a tag of 32 bytes and tags out of their bytes' order pass.
#[test]
fn test_one_to_eight_well_formed_tags_pass() -> TestResult {
    let longest = "z".repeat(32);
    let lists: [&[&str]; 5] = [
        &["query"],
        &["a", "b", "c", "d", "e", "f", "g", "h"],
        &[longest.as_str()],
        &["query", "high_memory"],
        &["0", "_", "a"],
    ];
    for tags in lists {
        assert_eq!(checked(&one(&lines(&advertised(1), tags))), "", "{tags:?}");
    }
    Ok(())
}

/// C2.7 to C2.9: nine tags, a repeat, and each malformed tag are refused naming `compute.tags` and the instance.
#[test]
fn test_too_many_repeated_or_malformed_tags_are_refused() -> TestResult {
    let too_long = "z".repeat(33);
    let lists: [&[&str]; 6] = [
        &["a", "b", "c", "d", "e", "f", "g", "h", "i"],
        &["gpu", "gpu"],
        &[too_long.as_str()],
        &[""],
        &["Query"],
        &["high-memory"],
    ];
    for tags in lists {
        let listing = checked(&one(&lines(&advertised(1), tags)));
        says(&listing, &[&naming("compute_1", "compute.tags")]);
        assert_eq!(listing.lines().count(), 1, "{tags:?}: {listing}");
    }
    Ok(())
}

/// C2.11 and the scenario "Two compute instances advertising one address are refused": the refusal names the address and
/// both instances.
#[test]
fn test_two_instances_advertising_one_address_are_refused() -> TestResult {
    let shared = "tcp://db.example:7080";
    let target = target_of(&[
        format!("advertised_address = \"{shared}\"\n"),
        format!("advertised_address = \"{shared}\"\n"),
    ]);
    let listing = checked(&target);
    says(
        &listing,
        &[
            &naming("compute_2", "compute.advertised_address"),
            shared,
            "compute_1",
        ],
    );
    assert_eq!(listing.lines().count(), 1, "{listing}");
    Ok(())
}

/// C2.12 and the scenario "A target of several compute instances is accepted": two instances on one host and two ports
/// pass, as do three on hosts of their own.
#[test]
fn test_instances_advertising_addresses_of_their_own_pass() -> TestResult {
    let two_ports = target_of(&[
        "advertised_address = \"tcp://db.example:7080\"\n".to_string(),
        "advertised_address = \"tcp://db.example:7081\"\n".to_string(),
    ]);
    assert_eq!(checked(&two_ports), "");
    let three: Vec<String> = (1..=3)
        .map(|index| format!("advertised_address = \"{}\"\n", advertised(index)))
        .collect();
    assert_eq!(checked(&target_of(&three)), "");
    Ok(())
}

/// C2.13: 32 instances of eight tags each, 256 distinct, pass; a 33rd adding a 257th is refused naming the bound.
#[test]
fn test_the_target_holds_at_most_256_distinct_tags() -> TestResult {
    // Instance `index` holds the tags t<index>_0 to t<index>_7: eight of its own, so n instances hold 8n distinct tags.
    let instance = |index: usize| {
        let tags: Vec<String> = (0..8).map(|tag| format!("t{index}_{tag}")).collect();
        let named: Vec<&str> = tags.iter().map(String::as_str).collect();
        lines(&advertised(index), &named)
    };
    let full: Vec<String> = (1..=32).map(instance).collect();
    assert_eq!(checked(&target_of(&full)), "");
    let mut past = full;
    past.push(lines(&advertised(33), &["t33_0"]));
    let listing = checked(&target_of(&past));
    says(&listing, &["setting compute.tags: ", "256"]);
    assert_eq!(listing.lines().count(), 1, "{listing}");
    Ok(())
}

/// The bound counts the tag a node carries without naming any: 32 instances of eight tags of their own and a 33rd naming
/// none, which carries `query`, hold 257 distinct tags (phase 3: the tag counted and the tag written differ here alone).
#[test]
fn test_the_bound_counts_query_for_a_node_naming_no_tags() -> TestResult {
    let instance = |index: usize| {
        let tags: Vec<String> = (0..8).map(|tag| format!("t{index}_{tag}")).collect();
        let named: Vec<&str> = tags.iter().map(String::as_str).collect();
        lines(&advertised(index), &named)
    };
    let mut past: Vec<String> = (1..=32).map(instance).collect();
    past.push(format!("advertised_address = \"{}\"\n", advertised(33)));
    let listing = checked(&target_of(&past));
    says(&listing, &["setting compute.tags: ", "256"]);
    assert_eq!(listing.lines().count(), 1, "{listing}");
    Ok(())
}

/// The bound counts distinct tags: 33 instances sharing their tags pass.
#[test]
fn test_shared_tags_count_once_toward_the_bound() -> TestResult {
    let shared: Vec<String> = (1..=33)
        .map(|index| lines(&advertised(index), &["query", "gpu"]))
        .collect();
    assert_eq!(checked(&target_of(&shared)), "");
    Ok(())
}

/// C2.15: one revision whose `compute_1` lacks an address and whose `compute_2` holds nine tags lists both.
#[test]
fn test_every_compute_defect_is_listed() -> TestResult {
    let nine = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
    let target = target_of(&[String::new(), lines(&advertised(2), &nine)]);
    let listing = checked(&target);
    says(
        &listing,
        &[
            &naming("compute_1", "compute.advertised_address"),
            &naming("compute_2", "compute.tags"),
        ],
    );
    assert_eq!(listing.lines().count(), 2, "{listing}");
    Ok(())
}

/// C2.16: an address and tags changed against the active revision pass: the Fixed rule names neither.
#[test]
fn test_an_address_and_tags_may_change() -> TestResult {
    let active = one(&lines(&advertised(1), &["query"]));
    let changed = one(&lines("tcp://c9.db.example:7090", &["gpu", "query"]));
    let defects = check_target(&changed, Some(&active));
    assert!(defects.is_empty(), "{defects:?}");
    Ok(())
}

/// A compute instance's role file may name the tags its instances share; each instance still advertises its own address.
#[test]
fn test_tags_shared_through_the_role_file_pass() -> TestResult {
    let mut target = target_of(&[
        format!("advertised_address = \"{}\"\n", advertised(1)),
        format!("advertised_address = \"{}\"\n", advertised(2)),
    ]);
    target.insert(
        "compute",
        "ci_compute.toml",
        format!("{JOINED}[compute]\ntags = [\"query\", \"gpu\"]\n").into_bytes(),
    );
    assert_eq!(checked(&target), "");
    Ok(())
}
