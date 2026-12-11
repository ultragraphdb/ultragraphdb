/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use std::pin::pin;
use std::time::Duration;

use compio::runtime::Runtime;
use futures::FutureExt;
use oxrdf::NamedNode;
use ultragraphdb_cluster_metadata::{MetadataConfig, MetadataState};
use ultragraphdb_common_system::{DropStep, ReportAsked, SystemHandle};
use ultragraphdb_core_catalog::CatalogContents;
use ultragraphdb_core_ids::Tenant;
use ultragraphdb_core_mapping::{Declaration, PredicateDeclaration};
use ultragraphdb_protocol_wire::{Declared, DeclaredPredicate, ErrorCode};
use ultragraphdb_store_sim::LogCapture;
use ultragraphdb_tool_bdd::{TestError, TestResult};
use ultragraphdb_transactions_log::SimStorage;

use super::{
    TestClock, closed_until, closing, ended, heard, recovered, refused, running, sent, starting,
};

const P: &str = "http://ex.org/p";
const Q: &str = "http://ex.org/q";
const AT_FAULT: &str = "<http://ex.org/a>";

/// How many millisecond polls a wait takes before it fails.
const POLLS_MAX: u32 = 5_000;

fn plain(iri: &str) -> Declared {
    Declared::Predicate(DeclaredPredicate::new(iri))
}

fn single(iri: &str) -> Declared {
    Declared::Predicate(DeclaredPredicate::new(iri).with_single(true))
}

/// The version of tenant 0 above `after`, once a close has assigned its epoch: its number.
async fn assigned(handle: &SystemHandle, clock: &TestClock, after: u64) -> TestResult<u64> {
    closed_until(handle, clock, || async {
        Ok(handle
            .catalog(0, 0)
            .await
            .ok()
            .filter(|held| held.version() > after && held.epoch() != 0)
            .map(|held| held.version()))
    })
    .await
}

/// Partition 1's report that its data refuses `version` of tenant 0, `p` not holding of the term at fault.
fn refusing(version: u64) -> ReportAsked {
    ReportAsked::new(
        Tenant::new(0),
        version,
        1,
        Some((P.to_string(), AT_FAULT.to_string())),
    )
}

/// `p` and `q` declared on tenant 0 and in effect: the version holding them.
async fn both_declared(handle: &SystemHandle, clock: &TestClock) -> TestResult<u64> {
    let _first = heard(
        closing(
            handle,
            clock,
            handle.declare(0, 0, vec![plain(P), plain(Q)]),
        )
        .await?,
    )?;
    assigned(handle, clock, 0).await
}

/// Whether `capture` holds an event saying `words`.
fn logged(capture: &LogCapture, words: &str) -> bool {
    capture
        .events()
        .iter()
        .any(|event| event.to_string().contains(words))
}

/// A tightening a partition's data refuses is withdrawn by a version restoring what it changed, and its Commit is refused with
/// code 7 naming the predicate and the term at fault; a declaration it left as it was stays.
#[test]
fn test_a_refused_tightening_is_withdrawn_and_its_commit_told() -> TestResult {
    let clock = TestClock::new();
    let storage = SimStorage::new(8);
    let capture = LogCapture::new();
    capture.capture(|| -> TestResult {
        Runtime::new()?.block_on(async {
            let owner = recovered(&storage, &starting(MetadataConfig::new())?, &clock).await?;
            let (handle, run) = running(owner, &clock);
            let held = both_declared(&handle, &clock).await?;
            let (answer, reported) =
                futures::join!(handle.declare(0, held, vec![single(P)]), async {
                    let tightening = assigned(&handle, &clock, held).await?;
                    heard(handle.report(refusing(tightening)).await)
                });
            reported?;
            let refusal = refused(answer)?;
            assert_eq!(refusal.code(), ErrorCode::Refused);
            assert!(refusal.message().contains(P), "{}", refusal.message());
            assert!(
                refusal.message().contains(AT_FAULT),
                "{}",
                refusal.message()
            );
            let restoring = heard(handle.catalog(0, 0).await)?;
            assert_eq!(
                restoring.version(),
                held + 2,
                "the tightening, then the version restoring it"
            );
            drop(handle);
            ended(run).await??;
            Ok(())
        })
    })?;
    assert!(logged(
        &capture,
        "a partition reported on a catalog version"
    ));
    assert!(logged(&capture, "a tightening is withdrawn"));
    Ok(())
}

/// A restarted owner withdraws a tightening its log holds being checked, though no Commit waits on it any more.
#[test]
fn test_a_restarted_owner_withdraws_a_tightening_no_commit_waits_on() -> TestResult {
    let clock = TestClock::new();
    let storage = SimStorage::new(9);
    Runtime::new()?.block_on(async {
        let start = starting(MetadataConfig::new())?;
        let owner = recovered(&storage, &start, &clock).await?;
        let (handle, run) = running(owner, &clock);
        let held = both_declared(&handle, &clock).await?;
        // The Commit is sent and its wait given up at once, as a process stopped after it would.
        let sent = handle.declare(0, held, vec![single(P)]).now_or_never();
        assert!(sent.is_none(), "the tightening waits on its check");
        let tightening = assigned(&handle, &clock, held).await?;
        drop(handle);
        ended(run).await??;
        let restarted = recovered(&storage, &start, &clock).await?;
        let (again, rerun) = running(restarted, &clock);
        heard(again.report(refusing(tightening)).await)?;
        let restoring = assigned(&again, &clock, tightening).await?;
        assert_eq!(restoring, tightening + 1);
        drop(again);
        ended(rerun).await??;
        Ok(())
    })
}

/// A withdrawal the group refuses while its pending versions are full waits, says so, and is offered again once a close has
/// announced them; the Commit is then refused.
#[test]
fn test_a_restoring_version_waits_for_room_among_the_pending() -> TestResult {
    let clock = TestClock::new();
    let storage = SimStorage::new(10);
    let capture = LogCapture::new();
    capture.capture(|| -> TestResult {
        Runtime::new()?.block_on(async {
            let tenants = (1..=MetadataState::PENDING_MAX as u64).collect();
            let start = starting(MetadataConfig::new())?.with_tenants(tenants);
            let owner = recovered(&storage, &start, &clock).await?;
            let (handle, run) = running(owner, &clock);
            let held = both_declared(&handle, &clock).await?;
            let (answer, filled) =
                futures::join!(handle.declare(0, held, vec![single(P)]), async {
                    let tightening = assigned(&handle, &clock, held).await?;
                    // The report and the offers filling the pending versions are sent in one poll, so one turn takes them all.
                    let filling_tenants = 1..=MetadataState::PENDING_MAX as u64;
                    let mut offers = pin!(futures::future::join(
                        handle.report(refusing(tightening)),
                        futures::future::join_all(filling_tenants.map(|tenant| handle.declare(
                            tenant,
                            0,
                            vec![plain(P)]
                        )))
                    ));
                    sent(offers.as_mut()).await?;
                    // The clock stays put while the restoring version waits: no close announces the offers before then.
                    let mut waited = false;
                    for _ in 0..POLLS_MAX {
                        waited = logged(&capture, "a restoring version waits");
                        if waited {
                            break;
                        }
                        compio::time::sleep(Duration::from_millis(1)).await;
                    }
                    assert!(waited, "the restoring version waits");
                    let (reported, offered) = closing(&handle, &clock, offers).await?;
                    heard(reported)?;
                    assert!(offered.iter().all(Result::is_ok), "every offer stands");
                    Ok::<_, TestError>(())
                });
            filled?;
            assert_eq!(refused(answer)?.code(), ErrorCode::Refused);
            drop(handle);
            ended(run).await??;
            Ok(())
        })
    })
}

/// The declarations version `version` of tenant 0 holds, in their order.
async fn held_in(handle: &SystemHandle, version: u64) -> TestResult<Vec<Declaration>> {
    let catalog = heard(handle.catalog(0, version).await)?;
    Ok(CatalogContents::decode(0, version, catalog.bytes())?.into_declarations())
}

/// The version restoring a refused tightening holds what the version before it held: the predicate it tightened returned, and the
/// predicate it added gone.
#[test]
fn test_a_restoring_version_returns_what_the_withdrawn_one_changed() -> TestResult {
    const R: &str = "http://ex.org/r";
    let clock = TestClock::new();
    let storage = SimStorage::new(11);
    Runtime::new()?.block_on(async {
        let owner = recovered(&storage, &starting(MetadataConfig::new())?, &clock).await?;
        let (handle, run) = running(owner, &clock);
        let held = both_declared(&handle, &clock).await?;
        let (answer, reported) =
            futures::join!(handle.declare(0, held, vec![single(P), plain(R)]), async {
                let tightening = assigned(&handle, &clock, held).await?;
                heard(handle.report(refusing(tightening)).await)
            });
        reported?;
        let _refusal = refused(answer)?;
        let restoring = heard(handle.catalog(0, 0).await)?.version();
        assert_eq!(restoring, held + 2);
        assert_eq!(
            held_in(&handle, restoring).await?,
            held_in(&handle, held).await?
        );
        drop(handle);
        ended(run).await??;
        Ok(())
    })
}

/// A restoring version is built on the current version, a Drop's taken while the check ran: what the Drop removed stays removed,
/// and what the withdrawn version changed returns.
#[test]
fn test_a_restoring_version_keeps_a_drop_built_during_the_check() -> TestResult {
    let clock = TestClock::new();
    let storage = SimStorage::new(12);
    Runtime::new()?.block_on(async {
        let owner = recovered(&storage, &starting(MetadataConfig::new())?, &clock).await?;
        let (handle, run) = running(owner, &clock);
        let held = both_declared(&handle, &clock).await?;
        let (answer, reported) = futures::join!(handle.declare(0, held, vec![single(P)]), async {
            let tightening = assigned(&handle, &clock, held).await?;
            let dropped = heard(
                handle
                    .drop_version(0, DropStep::Predicate(Q.to_string()))
                    .await,
            )?;
            assert_eq!(
                dropped,
                tightening + 1,
                "a Drop's version is built while the check runs"
            );
            heard(handle.report(refusing(tightening)).await)
        });
        reported?;
        let _refusal = refused(answer)?;
        let restoring = heard(handle.catalog(0, 0).await)?.version();
        assert_eq!(
            restoring,
            held + 3,
            "the tightening, the Drop's version, then the restoring one"
        );
        let plain_p = Declaration::Predicate(PredicateDeclaration::new(NamedNode::new(P)?));
        assert_eq!(held_in(&handle, restoring).await?, vec![plain_p]);
        drop(handle);
        ended(run).await??;
        Ok(())
    })
}
