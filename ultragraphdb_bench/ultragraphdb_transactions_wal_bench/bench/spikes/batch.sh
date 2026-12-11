#!/usr/bin/env bash
# Copyright 2026 Carver Automation Corporation.
#
# Licensed under the Apache License, Version 2.0 (the "License").
# SPDX-License-Identifier: Apache-2.0
#
# How much a sync should cover: the drive's own figures for a batch of
# bytes written directly and then synced, by the size of the batch, and
# the log's at the same sizes. Run on the machine whose drive is measured.
#
#   batch.sh <dir of file_bench and ultragraphdb_transactions_wal_bench> <work dir on the drive> [part...]
#
# file_bench is longshore's (carverauto/longshore), built there.
#
# Parts: control (does the drive treat zeros as other bytes), drive (the
# yardstick), wal-batch (the log, a sync for a batch of a chosen size),
# wal-own (the log as it runs, a sync for what landed during the last) and
# wal-top (the largest batches), rounds (entries the size of
# UltraGraphDB's rounds), compare (one sync for all logs against one a
# log, and against durable writes) and opening (time to open by what the
# pool holds). The first four when none is named. One JSON line a row
# on stdout, each with the part and what the row was asked to be; SECS a
# row (3), REST seconds before each (4): this drive is slower for a while
# after a row that wrote much. BACKEND is uring (the default) or posix. The work dir is made, and removed at the
# end; one that exists already is refused, as is a missing parent.
set -u
bin=$1
work=$2
shift 2
parts=${*:-control drive wal-batch wal-own}
secs=${SECS:-3}
rest=${REST:-4}
mkdir "$work" || exit 1
trap 'rm -rf "$work"' EXIT

# One row of file_bench: a write of $1 bytes, $2 in flight, a sync after
# every $3 writes (0: none but the last).
drive() {
    sleep "$rest"
    "$bin/file_bench" --backend "${BACKEND:-uring}" --api raw --phase write --direct \
        --write-size "$1" --depth "$2" --sync-every "$3" \
        --file-size 2g --secs "$secs" --runs 1 --path "$work/drive.dat" |
        sed "s/^{/{\"part\":\"drive\",/"
}

# One row of ultragraphdb_transactions_wal_bench: $1 logs, entries of $2 bytes, $3 in flight, a
# window of $4 entries, a log's room in chunks of $5 bytes (four of them),
# and what else the row is to have.
wal() {
    sleep "$rest"
    logs=$1 entry=$2 depth=$3 window=$4 chunk=$5
    shift 5
    "$bin/ultragraphdb_transactions_wal_bench" --backend "${BACKEND:-uring}" --logs "$logs" --entry "$entry" \
        --depth "$depth" --window "$window" --chunk "$chunk" --quota 4 \
        --secs "$secs" --runs 1 --dir "$work" "$@" |
        sed "s/^{/{\"part\":\"$part\",/"
}

# A sync for exactly $2 entries of $1 bytes, one log: the room is eight
# batches, and 16 MiB at least.
batch() {
    bytes=$(($1 * $2))
    chunk=$((bytes * 2))
    [ "$chunk" -lt 4194304 ] && chunk=4194304
    depth=$2
    [ "$depth" -gt "$3" ] && depth=$3
    wal 1 "$1" "$depth" "$2" "$chunk" --batch "$2"
}

for part in $parts; do
    case $part in
    control)
        # 1 GiB of zeros and 1 GiB of bytes drawn at random, each written
        # directly in writes of 1 MiB and synced once.
        head -c 1073741824 /dev/urandom >"$work/random.src"
        for src in /dev/zero "$work/random.src"; do
            sleep "$rest"
            t0=$(date +%s.%N)
            dd if="$src" of="$work/control.dat" bs=1M count=1024 \
                oflag=direct conv=fdatasync 2>/dev/null
            t1=$(date +%s.%N)
            echo "{\"part\":\"control\",\"source\":\"$(basename "$src")\",\"secs\":$(echo "$t0 $t1" | awk '{printf "%.3f", $2 - $1}')}"
        done
        rm -f "$work/random.src" "$work/control.dat"
        ;;
    drive)
        # A sync as soon as the last is done, by what is in flight.
        drive 4k 1 1
        drive 4k 16 1
        drive 4k 64 1
        drive 64k 16 1
        drive 1m 8 1
        drive 1m 32 1
        # A sync a batch, by the size of the batch: 64 KiB to 256 MiB.
        for n in 4 16 64 256 1024 4096; do drive 64k 16 "$n"; done
        for n in 4 16 64 256 1024; do drive 1m 16 "$n"; done
        # No sync but the last: what the drive takes in order.
        drive 1m 16 0
        drive 1m 64 0
        ;;
    wal-batch)
        # One log, a sync a batch, by the entry and the size of the batch:
        # 4 KiB to 64 MiB a sync.
        for n in 2 16 64 256 1024; do batch 4096 "$n" 256; done
        for n in 2 4 16 64 256 1024; do batch 65536 "$n" 64; done
        for n in 2 4 16 64; do batch 1048576 "$n" 32; done
        ;;
    wal-own)
        # The log as it runs: a sync as soon as the last is done, for
        # what landed meanwhile. One log, by the entry and what is in
        # flight; then sixteen under one sync.
        for d in 1 16 64 256; do wal 1 4k "$d" $((d * 4 + 64)) 16m; done
        for d in 16 64 256; do wal 1 64k "$d" $((d * 4)) 64m; done
        for d in 8 32; do wal 1 1m "$d" 128 256m; done
        wal 16 4k 256 64 4m
        wal 16 4k 1024 256 16m
        wal 16 64k 256 64 16m
        wal 16 1m 64 16 64m
        ;;
    wal-top)
        # Towards the drive's limit: a sync for 256 MiB and for 1 GiB, and
        # a hundred logs of small entries under one sync.
        batch 1048576 256 32
        batch 1048576 256 64
        batch 65536 4096 64
        batch 1048576 1024 64
        wal 100 4k 2048 64 4m
        ;;
    rounds)
        # Entries the size of UltraGraphDB's rounds, 1 MiB at most and
        # 256 KiB on a drive with power-loss protection: one in flight a
        # log, as a partition that waits for each round's sync has; a
        # sync for a few; and many logs, a partition each, under one sync.
        wal 1 1m 1 64 16m
        wal 1 256k 1 64 4m
        batch 1048576 2 2
        for n in 2 4 16 64; do batch 262144 "$n" 64; done
        wal 16 1m 16 16 16m
        wal 64 1m 64 16 16m
        wal 16 256k 16 16 4m
        wal 64 256k 64 16 4m
        ;;
    compare)
        # One sync for every log against a set and a sync a log, and group
        # syncs against durable writes, with a window and room that do not
        # bind: what the first measurements could not separate.
        for flags in "" "--per-log" "--dsync"; do
            # $flags is a list of words.
            # shellcheck disable=SC2086
            {
                wal 16 4k 256 1024 16m $flags
                wal 100 4k 1000 256 4m $flags
            }
        done
        for flags in "" "--dsync"; do
            # shellcheck disable=SC2086
            {
                wal 1 4k 16 1024 16m $flags
                wal 1 64k 16 1024 64m $flags
            }
        done
        ;;
    opening)
        # How long an opening takes by what the pool holds: a log keeps
        # about half its room, four chunks, so the chunk sets the entries
        # held. One log, then sixteen walked four and sixteen at once.
        for c in 1m 4m 16m 64m; do wal 1 4k 64 256 "$c"; done
        for c in 4m 16m 64m 256m; do wal 1 64k 64 256 "$c"; done
        for c in 64m 256m; do wal 1 1m 16 64 "$c"; done
        wal 16 4k 256 80 16m --reads 4
        wal 16 4k 256 80 16m --reads 16
        ;;
    compare-posix)
        # The comparison on the portable backend, where durable writes are
        # refused on macOS: one sync for every log against one a log.
        for flags in "" "--per-log"; do
            # shellcheck disable=SC2086
            {
                wal 16 4k 256 1024 16m $flags
                wal 100 4k 1000 256 4m $flags
            }
        done
        wal 1 4k 16 1024 16m
        wal 1 64k 16 1024 64m
        wal 1 1m 8 64 256m
        ;;
    *)
        echo "no part $part" >&2
        exit 2
        ;;
    esac
done
