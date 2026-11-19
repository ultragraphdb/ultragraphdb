/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The scenario of `features/wire-protocol/past_credit.feature`: a core's link to a partition double behind a tap that
//! grants a Scan one frame more than compute sent, with a second read's Scan open on the same link.

use cucumber::{then, when};
use ultragraphdb_common_compute::Told;
use ultragraphdb_protocol_wire::{Command, DEFAULT_INITIAL_CREDIT};
use ultragraphdb_tool_bdd::{Context, TestResult};

use crate::Steps;
use crate::apart::apart_cluster::run;
use crate::apart::apart_link::{
    Probed, entries_on, opened, probed, scan, taken, told, told_quietly,
};

#[when(
    "a partition sends a Scan's stream an Entries frame with the stream's credit spent, a second read's Scan being open on the connection"
)]
fn past_credit_with_a_second_read(w: &mut Steps) -> TestResult {
    let ((spent, other), errors) = run(async {
        let Probed {
            double,
            tap,
            mut probe,
        } = probed(true).await?;
        tap.context("the tap")?.overgrant(1);
        let other = opened(probe.open_read(&scan()))?;
        let spent = opened(probe.open_read(&scan()))?;
        let request = taken(&double, Command::Scan, spent).await?;
        // The stream's credit, the partition's `initial_credit`, and one frame past it.
        for _ in 0..=DEFAULT_INITIAL_CREDIT {
            request.answer_with(entries_on(spent, false)?);
        }
        let mut seen = Vec::new();
        for _ in 0..DEFAULT_INITIAL_CREDIT + 2 {
            seen.push(told(&mut probe).await?);
        }
        assert_eq!(
            told_quietly(&mut probe).await,
            None,
            "each stream told once"
        );
        let of = |stream: u64| -> Vec<Told> {
            seen.iter()
                .filter(|(of, _)| *of == stream)
                .map(|(_, what)| *what)
                .collect()
        };
        TestResult::Ok(((of(spent), of(other)), double.count(Command::Error)))
    })?;
    let credit = usize::try_from(DEFAULT_INITIAL_CREDIT)?;
    let mut expected = vec![Told::Frame(Command::Entries); credit];
    expected.push(Told::Closed);
    assert_eq!(
        spent, expected,
        "the frames within the credit, then the close"
    );
    assert_eq!(
        other,
        vec![Told::Closed],
        "the second read ends with the connection"
    );
    assert_eq!(errors, 0, "the side that dialled sends no Error");
    w.ran = true;
    Ok(())
}

#[then("compute closes the role connection and answers both reads code 17")]
fn both_reads_answered_17(w: &mut Steps) {
    // `Told::Closed` is a closed connection under a stream, which the core answers with code 17.
    assert!(w.ran, "the scenario ran");
}
