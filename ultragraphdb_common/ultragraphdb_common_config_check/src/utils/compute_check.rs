/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The Compute check (config-service, "The config service validates every setting before it serves one"): what the node
//! list holds of each compute instance, its advertised address and its tags, in the forms a node's Join carries
//! (`PROTOCOL.md` §5.4, §13.1), so nothing the config service serves is refused at a node's Join. The forms are the wire's
//! own predicates, so the rule is written once.

use std::collections::{BTreeMap, BTreeSet};

use ultragraphdb_protocol_wire::{is_advertised_address, is_tag};

use crate::types::instance::Instance;
use crate::utils::cross_checks::Checking;

/// The most tags a compute node carries (`PROTOCOL.md` §13.1).
const NODE_TAGS_MAX: usize = 8;

/// The most distinct tags a cluster's compute nodes carry together (`PROTOCOL.md` §5.4).
const CLUSTER_TAGS_MAX: usize = 256;

/// The Compute check over every compute instance of `held`: each advertises an address in its one encoding, of its own,
/// and carries one to eight well-formed tags without repeat; together they carry at most 256 distinct tags. An instance
/// whose settings do not parse is refused by its file's check, and carries nothing here.
pub(crate) fn compute(checking: &mut Checking<'_>, held: &[Instance]) {
    let mut advertisers: BTreeMap<&str, &str> = BTreeMap::new();
    let mut carried: BTreeSet<&str> = BTreeSet::new();
    let mut passed_at: Option<&str> = None;
    for instance in held.iter().filter(|instance| instance.role() == "compute") {
        let Some(config) = instance.config() else {
            continue;
        };
        let name = instance.name();
        let table = config.compute();
        match table.advertised_address() {
            None => checking.report(
                name,
                "compute.advertised_address",
                "it is absent".to_string(),
                "a compute instance advertises the address its clients reach it at, tcp://host:port",
            ),
            Some(address) => advertised(checking, &mut advertisers, name, address),
        }
        let tags = table.tags();
        tag_list(checking, name, &tags);
        carried.extend(tags);
        if passed_at.is_none() && carried.len() > CLUSTER_TAGS_MAX {
            passed_at = Some(name);
        }
    }
    if let Some(name) = passed_at {
        checking.report(
            name,
            "compute.tags",
            format!(
                "the target's compute instances carry {} distinct tags, past the bound from this instance on",
                carried.len()
            ),
            format!("a cluster's compute nodes carry at most {CLUSTER_TAGS_MAX} distinct tags"),
        );
    }
}

/// The address `name` advertises: in its one encoding, and, when it is, advertised by no instance before it in
/// `advertisers`, which it then joins. An address no Join takes identifies no node, so it is compared with none.
fn advertised<'a>(
    checking: &mut Checking<'_>,
    advertisers: &mut BTreeMap<&'a str, &'a str>,
    name: &'a str,
    address: &'a str,
) {
    if !is_advertised_address(address) {
        checking.report(
            name,
            "compute.advertised_address",
            format!("it holds {address}"),
            "it must be tcp://host:port in one encoding: a host that is a DNS name of a-z, 0-9, - and . of at most 253 \
             bytes, an IPv4 literal without leading zeros, or an IPv6 literal in brackets in RFC 5952's form, and no \
             wildcard; a port of 1 to 65535 without a leading zero",
        );
        return;
    }
    match advertisers.get(address) {
        Some(first) => checking.report(
            name,
            "compute.advertised_address",
            format!("it holds {address}, which {first} advertises too"),
            "each compute instance advertises an address of its own",
        ),
        None => {
            let _none = advertisers.insert(address, name);
        }
    }
}

/// The tags `name` carries: one to eight, each once and each well formed, every rule broken named once.
fn tag_list(checking: &mut Checking<'_>, name: &str, tags: &[&str]) {
    let required = "a compute instance carries 1 to 8 tags, each once, each 1 to 32 bytes of a-z, 0-9 and _; \
                    with compute.tags left out it carries query alone";
    if tags.is_empty() {
        checking.report(
            name,
            "compute.tags",
            "it holds no tag".to_string(),
            required,
        );
    }
    if tags.len() > NODE_TAGS_MAX {
        checking.report(
            name,
            "compute.tags",
            format!("it holds {} tags", tags.len()),
            required,
        );
    }
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let repeated: BTreeSet<&str> = tags
        .iter()
        .copied()
        .filter(|tag| !seen.insert(tag))
        .collect();
    if !repeated.is_empty() {
        checking.report(
            name,
            "compute.tags",
            format!("it holds {} more than once", quoted(&repeated)),
            required,
        );
    }
    let malformed: BTreeSet<&str> = tags.iter().copied().filter(|tag| !is_tag(tag)).collect();
    if !malformed.is_empty() {
        checking.report(
            name,
            "compute.tags",
            format!("it holds the malformed {}", quoted(&malformed)),
            required,
        );
    }
}

/// `tags`, each in quotes, so an empty tag shows.
fn quoted(tags: &BTreeSet<&str>) -> String {
    tags.iter()
        .map(|tag| format!("\"{tag}\""))
        .collect::<Vec<_>>()
        .join(", ")
}
