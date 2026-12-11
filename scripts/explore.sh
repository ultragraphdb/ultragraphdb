#!/usr/bin/env bash
#
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 Carver Automation Corporation.
#
# Explorations of the write-ahead log (ultragraphdb_transactions_wal): every state of a short run within its bounds,
# on longshore's simulator, walked by longshore's explorer (longshore_explore, from carverauto/longshore, with
# stateright). Built and run by Bazel under `--config=explore` (.bazelrc): in release, every crate with
# `--cfg longshore_explore`, which compiles longshore_common's diagnostics out, as an exploration runs its scenario's
# steps again and again.
#
#   scripts/explore.sh            the log model's test with its explorations and a pool's creation (`:wal_model`)
#   scripts/explore.sh --mutants  also each deliberate bug, built into a library of its own (`:wal_mutant_<bug>`), whose
#                                 exploration must find it by the check of the rule it breaks (`:explore`)
#
# A run walks its tree on one thread, so the explorations run side by side, one to a core. Runs anywhere the
# simulator does, macOS included; run it in a Linux container too, where the allocator places memory differently and
# a digest that depends on an address shows.
#
# LONGSHORE_EXPLORE_TIME_SCALE=n multiplies every exploration's time limit, for a machine slower than the ones the
# bounds were set on; it is passed to the tests when set.

set -o errexit
set -o nounset
set -o pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

PACKAGE=//ultragraphdb_transactions/ultragraphdb_transactions_wal
target="$PACKAGE:wal_model"
case "${1:-}" in
    '') ;;
    --mutants) target="$PACKAGE:explore" ;;
    *)
        echo "usage: $0 [--mutants]" >&2
        exit 2
        ;;
esac

flags=(--config=explore)
if [ -n "${LONGSHORE_EXPLORE_TIME_SCALE:-}" ]; then
    flags+=("--test_env=LONGSHORE_EXPLORE_TIME_SCALE=$LONGSHORE_EXPLORE_TIME_SCALE")
fi

bazel test "${flags[@]}" "$target"
