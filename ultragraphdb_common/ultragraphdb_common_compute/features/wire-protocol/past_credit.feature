# SPDX-License-Identifier: Apache-2.0
# Copyright (c) 2026. Marvin Hansen. All Rights Reserved.

Feature: Compute as a receiver of Entries frames, the reads on one connection
  openspec/changes/stage-5-9-compute-role/specs/wire-protocol/spec.md, "A frame past its stream's credit is refused": a
  core's reads share its link to a partition (design D2), so a frame past one stream's credit ends them all. The link is
  driven through a probe, a tap in front of the partition double granting a Scan more credit than compute sent.

  Scenario: An Entries frame past its credit ends every read its connection carried
    When a partition sends a Scan's stream an Entries frame with the stream's credit spent, a second read's Scan being open on the connection
    Then compute closes the role connection and answers both reads code 17
