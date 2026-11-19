#
# SPDX-License-Identifier: Apache-2.0
# Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
#

Feature: Wire protocol: the node list's frames
  openspec/changes/stage-5-9-compute-role/specs/wire-protocol/spec.md, "The node list's frames are bodies of the
  protocol": Nodes (27) and Roster (537), a Join's `state`, advertised address and tags, an EpochClose's `nodes`, and
  Members for storage alone. These are the scenarios whose decision this crate makes: each body's bytes, read and
  built, its checks in its Order line's order. Which role may send what is the receiving session's to enforce.

  Scenario: A Nodes frame's addresses match its nodes
    When a Nodes frame holds three nodes and two addresses, or an address that is not `tcp://host:port`
    Then the first is refused with `CountMismatch` naming `addresses`, the second with `FieldValue` naming `address` and the node's index

  Scenario: A list within its bounds fits one frame
    When a list of 1,024 nodes, each with an address of 265 bytes and eight tags out of 256 of 32 bytes, is built
    Then the Nodes frame is at most 524,288 bytes

  Scenario: A Roster reply may hold no node
    When the last compute node has left the list at version 30, and a Roster is read
    Then the reply holds `version` 30, no node and `self` `ABSENT`, and decodes

  Scenario: A compute Join names no role address
    When a Join of kind 2 holds a role address in section 0, or no advertised address
    Then the first is refused with `CountMismatch` naming `address`, the second with `FieldValue` naming `advertised`

  Scenario: Members holds no compute node
    When a Members reply holds a member of kind 2
    Then it is refused with `FieldValue` naming `kind`

  Scenario: Each changed body has a golden frame
    When the golden frames of Nodes, Roster, a compute node's Join, a storage process's Join and an EpochClose naming a change are decoded and built again
    Then each decodes to the fields its generator names and builds to the same bytes
