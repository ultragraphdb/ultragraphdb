/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The Compute check (config-service, "The config service validates every setting before it serves one"): laws L2.1,
//! L2.2 and L2.5 of `openspec/changes/stage-5-9-compute-role/notes/laws.md`. Each verdict is the specification's rule
//! applied to what the test drew: an address or a tag drawn from a list labelled by hand from `PROTOCOL.md` §5.4, and
//! the counts, repeats and shares the test made. Each drawn target is accepted but for what the test drew, so every defect
//! is the Compute check's, and the setting each names says so.

use std::collections::{BTreeMap, BTreeSet};

use hegel::TestCase;
use ultragraphdb_protocol_wire::{BodyBuilder, Command, Header, Join, NodeState};

use crate::utils::drawn_target::{Instances, Settings, coin, defects, named, of, valid, within};

/// Addresses `PROTOCOL.md` §5.4 accepts, each in its one encoding: a DNS name, the port's bounds, an IPv4 literal and
/// IPv6 literals in RFC 5952's form.
const ACCEPTED: [&str; 7] = [
    "tcp://c1.db.example:7080",
    "tcp://h:1",
    "tcp://h:65535",
    "tcp://db-2.example:7081",
    "tcp://192.0.2.7:7080",
    "tcp://[2001:db8::7]:7080",
    "tcp://[::1]:7080",
];

/// Addresses §5.4 refuses: a port of 0, past 65,535 or with a leading zero; no port or no host; another scheme; a
/// wildcard; an upper-case letter or an underscore in a name; a leading zero or a number past 255 in an IPv4 literal; an
/// IPv6 literal unbracketed, in upper case or with its zero groups written out; a path after the port.
const REFUSED: [&str; 14] = [
    "tcp://h:0",
    "tcp://h:65536",
    "tcp://h:07080",
    "tcp://h",
    "tcp://:7080",
    "unix:///run/c.sock",
    "tcp://0.0.0.0:7080",
    "tcp://[::]:7080",
    "tcp://DB.example:7080",
    "tcp://c_1:7080",
    "tcp://192.0.2.07:7080",
    "tcp://256.0.0.1:1",
    "tcp://[2001:DB8::7]:1",
    "tcp://h:1/",
];

/// Tags §5.4 refuses: empty, 33 bytes, an upper-case letter, a `-`, a space, a byte past ASCII.
const MALFORMED_TAGS: [&str; 6] = [
    "",
    "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
    "Query",
    "high-memory",
    "gpu 1",
    "é",
];

/// What a drawn instance's `[compute]` table holds, beside the verdict its parts carry.
#[derive(Debug, Clone, Default)]
struct Drawn {
    /// The address, absent when `None`, and whether §5.4 accepts it.
    address: Option<(String, bool)>,
    /// The tags as written; `None` when the table names none.
    tags: Option<Vec<String>>,
}

impl Drawn {
    /// Whether the instance's own settings break a rule: no address, a refused one, or a tag list empty, past eight,
    /// repeated or holding a malformed tag.
    fn broken(&self) -> bool {
        let address = !matches!(self.address, Some((_, true)));
        let tags = self.tags.as_ref().is_some_and(|tags| {
            let distinct: BTreeSet<&String> = tags.iter().collect();
            tags.is_empty()
                || tags.len() > 8
                || distinct.len() != tags.len()
                || tags
                    .iter()
                    .any(|tag| MALFORMED_TAGS.contains(&tag.as_str()))
        });
        address || tags
    }

    /// The tags the instance carries: those written, or `query` alone.
    fn carried(&self) -> Vec<String> {
        self.tags
            .clone()
            .unwrap_or_else(|| vec!["query".to_string()])
    }

    /// Writes the table into `settings`.
    fn write(&self, settings: &mut Settings) {
        settings.remove("compute", "advertised_address");
        if let Some((address, _)) = &self.address {
            settings.text("compute", "advertised_address", address);
        }
        if let Some(tags) = &self.tags {
            let written: Vec<String> = tags.iter().map(|tag| format!("\"{tag}\"")).collect();
            settings.bare("compute", "tags", &format!("[{}]", written.join(", ")));
        }
    }
}

/// One of `list`.
fn one_of<'a>(tc: &TestCase, list: &[&'a str]) -> &'a str {
    let last = u64::try_from(list.len())
        .unwrap_or_default()
        .saturating_sub(1);
    let at = within(tc, 0, last);
    list.get(usize::try_from(at).unwrap_or_default())
        .copied()
        .unwrap_or_default()
}

/// A well-formed tag: `t` and a number below `pool`, so tags repeat across instances as often as `pool` is small.
fn tag(tc: &TestCase, pool: u64) -> String {
    format!("t{}", within(tc, 0, pool))
}

/// A tag list: none, empty, or 1 to 9 tags, now and then with a repeat or a malformed tag.
fn tags(tc: &TestCase) -> Option<Vec<String>> {
    match within(tc, 0, 5) {
        0 => None,
        1 => Some(Vec::new()),
        _ => {
            let count = within(tc, 1, 9);
            let mut tags: BTreeSet<String> = BTreeSet::new();
            for _ in 0..count {
                let _new = tags.insert(tag(tc, 40));
            }
            let mut tags: Vec<String> = tags.into_iter().collect();
            if coin(tc) && within(tc, 0, 3) == 0 {
                let repeated = tags.first().cloned().unwrap_or_default();
                tags.push(repeated);
            }
            if coin(tc) && within(tc, 0, 3) == 0 {
                tags.push(one_of(tc, &MALFORMED_TAGS).to_string());
            }
            Some(tags)
        }
    }
}

/// An instance's address: absent, accepted or refused.
fn address(tc: &TestCase) -> Option<(String, bool)> {
    match within(tc, 0, 5) {
        0 => None,
        1 => Some((one_of(tc, &REFUSED).to_string(), false)),
        _ => Some((one_of(tc, &ACCEPTED).to_string(), true)),
    }
}

/// Every defect of `instances`, a target otherwise accepted, so a defect of any other check, a file refused whole among
/// them, fails the law that reads it.
fn target_defects(instances: &Instances) -> Vec<String> {
    defects(instances, None)
}

/// Whether two of `drawn` advertise one address, compared as written.
fn shared(drawn: &[Drawn]) -> bool {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for (address, _) in drawn.iter().filter_map(|one| one.address.as_ref()) {
        *seen.entry(address.as_str()).or_default() += 1;
    }
    seen.values().any(|count| *count > 1)
}

/// The distinct tags `drawn` carry together.
fn distinct_tags(drawn: &[Drawn]) -> usize {
    drawn
        .iter()
        .flat_map(Drawn::carried)
        .collect::<BTreeSet<String>>()
        .len()
}

/// Writes `drawn` into a valid target of one storage instance, compute instance `index + 1` taking `drawn[index]`.
fn target(drawn: &[Drawn]) -> Instances {
    let mut instances = valid(u64::try_from(drawn.len()).unwrap_or_default(), 1);
    for (index, one) in drawn.iter().enumerate() {
        one.write(of(&mut instances, &format!("compute_{}", index + 1)));
    }
    instances
}

/// L2.1: over a target of 1 to 4 compute instances, each with an address absent, accepted or refused, a tag list absent,
/// empty or of 1 to 9 tags with now and then a repeat or a malformed tag, and two instances drawn sharing an address or
/// not, the Compute check refuses exactly the targets with an instance breaking a rule of its own or two instances
/// sharing an address; and each refusal names the target, the instance, the setting and the rule.
#[hegel::test]
fn test_the_compute_check_refuses_exactly_the_broken_targets(tc: TestCase) {
    let count = within(&tc, 1, 4);
    let mut drawn: Vec<Drawn> = (0..count)
        .map(|_| Drawn {
            address: address(&tc),
            tags: tags(&tc),
        })
        .collect();
    if count > 1 && coin(&tc) {
        let copied = drawn.first().and_then(|first| first.address.clone());
        if let Some(last) = drawn.last_mut() {
            last.address = copied;
        }
    }
    let expected = drawn.iter().any(Drawn::broken) || shared(&drawn);
    let instances = target(&drawn);
    let found = target_defects(&instances);
    assert_eq!(!found.is_empty(), expected, "{found:?} of {drawn:?}");
    for defect in &found {
        let (instance, setting) = named(defect);
        assert!(defect.contains("target ci, "), "{defect}");
        assert!(instance.starts_with("compute_"), "{defect}");
        assert!(
            ["compute.advertised_address", "compute.tags"].contains(&setting.as_str()),
            "{defect}"
        );
        let rule = defect
            .rsplit_once("; ")
            .map(|(_, rule)| rule)
            .unwrap_or_default();
        assert!(!rule.is_empty(), "{defect}");
    }
}

/// L2.1's bound: 31 to 34 compute instances of eight well-formed tags each, every address its own, the tags taken in turn
/// from a pool of 240 to 280, so the target carries the fewer of the pool and eight per instance: the check refuses
/// exactly the targets carrying more than 256 distinct tags.
#[hegel::test]
fn test_the_compute_check_refuses_exactly_past_256_distinct_tags(tc: TestCase) {
    let count = within(&tc, 31, 34);
    let pool = within(&tc, 240, 280);
    let drawn: Vec<Drawn> = (0..count)
        .map(|index| Drawn {
            address: Some((format!("tcp://c{index}.db.example:7080"), true)),
            tags: Some(
                (0..8)
                    .map(|at| format!("t{}", (index * 8 + at) % pool))
                    .collect(),
            ),
        })
        .collect();
    let expected = distinct_tags(&drawn) > 256;
    let found = target_defects(&target(&drawn));
    assert_eq!(
        !found.is_empty(),
        expected,
        "{} distinct: {found:?}",
        distinct_tags(&drawn)
    );
    assert!(found.len() <= 1, "{found:?}");
}

/// The defects L2.2 plants, each in the setting it names.
#[derive(Debug, Clone, Copy)]
enum Planted {
    NoAddress,
    RefusedAddress,
    NoTag,
    NineTags,
    Repeat,
    MalformedTag,
}

impl Planted {
    const ALL: [Self; 6] = [
        Self::NoAddress,
        Self::RefusedAddress,
        Self::NoTag,
        Self::NineTags,
        Self::Repeat,
        Self::MalformedTag,
    ];

    /// The setting the defect stands in.
    fn setting(self) -> &'static str {
        match self {
            Self::NoAddress | Self::RefusedAddress => "compute.advertised_address",
            Self::NoTag | Self::NineTags | Self::Repeat | Self::MalformedTag => "compute.tags",
        }
    }

    /// Plants the defect in `drawn`, a well-formed instance holding the two tags `query` and `gpu`.
    fn plant(self, tc: &TestCase, drawn: &mut Drawn) {
        let nine: Vec<String> = (0..9).map(|at| format!("n{at}")).collect();
        match self {
            Self::NoAddress => drawn.address = None,
            Self::RefusedAddress => {
                drawn.address = Some((one_of(tc, &REFUSED).to_string(), false));
            }
            Self::NoTag => drawn.tags = Some(Vec::new()),
            Self::NineTags => drawn.tags = Some(nine),
            Self::Repeat => drawn.tags = Some(["query", "gpu", "query"].map(String::from).to_vec()),
            Self::MalformedTag => {
                drawn.tags = Some(vec![
                    "query".to_string(),
                    one_of(tc, &MALFORMED_TAGS).to_string(),
                ]);
            }
        }
    }
}

/// L2.2: an accepted target of 1 to 4 compute instances with 1 to 4 defects planted, at most one in each instance's
/// address and one in its tags: the refusal lists every planted defect, by instance and setting, and no other.
#[hegel::test]
fn test_the_compute_check_lists_every_planted_defect_and_no_other(tc: TestCase) {
    let count = within(&tc, 1, 4);
    let mut drawn: Vec<Drawn> = (1..=count)
        .map(|index| Drawn {
            address: Some((format!("tcp://c{index}.db.example:7080"), true)),
            tags: Some(["query", "gpu"].map(String::from).to_vec()),
        })
        .collect();
    let plants = within(&tc, 1, 4);
    let mut expected: BTreeSet<(String, &str)> = BTreeSet::new();
    for _ in 0..plants {
        let index = within(&tc, 1, count);
        let kind = *Planted::ALL
            .get(usize::try_from(within(&tc, 0, 5)).unwrap_or_default())
            .unwrap_or(&Planted::NoAddress);
        let slot = (format!("compute_{index}"), kind.setting());
        if expected.insert(slot)
            && let Some(one) = drawn.get_mut(usize::try_from(index - 1).unwrap_or_default())
        {
            kind.plant(&tc, one);
        }
    }
    let found: BTreeSet<(String, String)> = target_defects(&target(&drawn))
        .iter()
        .map(|defect| named(defect))
        .collect();
    let expected: BTreeSet<(String, String)> = expected
        .into_iter()
        .map(|(instance, setting)| (instance, setting.to_string()))
        .collect();
    assert_eq!(found, expected, "{drawn:?}");
    assert_eq!(
        target_defects(&target(&drawn)).len(),
        expected.len(),
        "one defect per planted rule"
    );
}

/// L2.5: an address and 1 to 9 tags, drawn well formed or with one rule broken: the Compute check accepts the pair
/// exactly when the wire's builder builds a compute node's Join of it, the tags sorted by their bytes, so nothing the
/// config service serves is refused at a node's Join for its form; and a pair the specification accepts, by the lists
/// labelled by hand, is accepted, so the two never agree by refusing everything.
#[hegel::test]
fn test_the_compute_check_accepts_what_a_join_carries(tc: TestCase) {
    let well_formed = coin(&tc);
    let drawn_address = if well_formed {
        one_of(&tc, &ACCEPTED)
    } else {
        one_of(&tc, &REFUSED)
    };
    let count = within(&tc, 1, 9);
    let mut written: Vec<String> = (0..count).map(|_| tag(&tc, 12)).collect();
    if coin(&tc) && within(&tc, 0, 3) == 0 {
        written.push(one_of(&tc, &MALFORMED_TAGS).to_string());
    }
    let one = Drawn {
        address: Some((drawn_address.to_string(), well_formed)),
        tags: Some(written.clone()),
    };
    // Neither side may agree with the other by refusing everything: a pair the specification accepts is accepted by both.
    let specified = !one.broken();
    let accepted = target_defects(&target(&[one])).is_empty();
    let mut sorted = written;
    sorted.sort();
    let built = Join::compute(NodeState::Serving, drawn_address, sorted)
        .frame(Header::new(7, Command::Join))
        .is_ok();
    assert_eq!(accepted, built, "{drawn_address}");
    if specified {
        assert!(accepted, "{drawn_address}");
    }
}
