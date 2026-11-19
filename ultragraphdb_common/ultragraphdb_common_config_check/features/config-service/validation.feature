# SPDX-License-Identifier: Apache-2.0
# Copyright (c) 2026. Marvin Hansen. All Rights Reserved.

Feature: Validating settings before anything serves them
  openspec/changes/stage-5-5-three-role-refactor/specs/config-service/spec.md, with the System, System address, Data and
  Fixed rules of openspec/changes/stage-5-8-system-group/specs/config-service/spec.md and the Roles, Tables and Compute
  rules and the retired role's settings of openspec/changes/stage-5-9-compute-role/specs/config-service/spec.md

  Scenario: An instance's file overrides its role's
    When target `ci` holds `storage` with `partition_count = 2` and `storage_2` with `partition_first = 3`
    Then `storage_2` receives both settings, and `storage_1`, whose file names `partition_first = 1`, receives its own

  Scenario: A broken file refuses the revision
    When a revision's `storage_1` lacks `data_dir` and whose `compute_1` names `partiton`
    Then every defect is listed, each naming its instance and setting

  Scenario: A partition held twice is refused
    When `storage_1` and `storage_2` both hold partition 2
    Then the revision is refused naming partition 2 and both instances

  Scenario: A partition no one holds is refused
    When `partition_count` is 4 and the storage instances hold partitions 1 to 3
    Then the revision is refused naming partition 4

  Scenario: Two hosting instances are refused
    When `storage_1` and `storage_2` both hold a `[system]` table
    Then the revision is refused naming `system` and both instances

  Scenario: A target with no hosting instance is refused
    When no storage instance holds a `[system]` table
    Then the revision is refused naming `system` and the target

  Scenario: The retired role's settings are refused by name
    When any file holds a `[frontend]` table, `compute.role_address` or `cluster.frontend_address`
    Then the revision is refused naming the table or the setting as unknown

  Scenario: Another role's table is refused by name
    When `storage_1` holds a `[compute]` table
    Then the revision is refused naming `compute` and the instance

  Scenario: A compute instance without tags is refused
    When `compute_1` holds `compute.tags = []`
    Then the revision is refused naming `compute.tags` and the instance

  Scenario: An advertised address a Join would refuse is refused
    When `compute_1` holds `compute.advertised_address` of `tcp://0.0.0.0:7080`, of `tcp://DB.example:7080` or of `tcp://192.0.2.07:7080`
    Then each revision is refused naming `compute.advertised_address` and the instance

  Scenario: Two compute instances advertising one address are refused
    When `compute_1` and `compute_2` both hold `compute.advertised_address = "tcp://db.example:7080"`
    Then the revision is refused naming the address and both instances

  Scenario: A target of several compute instances is accepted
    When a target holds `compute_1`, `compute_2` and `storage_1`, each compute instance with its own advertised address
    Then the revision is stored

  Scenario: The books' directory inside a partition's is refused
    When `storage_1` holds `storage.data_dir = "/data/storage"` and `system.data_dir = "/data/storage/system"`
    Then the revision is refused naming both settings and the instance

  Scenario: A system address that differs is refused
    When `compute_1` names a `cluster.system_address` whose port differs from `storage_1`'s `system.role_address`
    Then the revision is refused naming both addresses and both instances

  Scenario: Two listeners on one address are refused
    When `storage_1`'s second partition derives the address `compute_1` listens at
    Then the revision is refused naming the address and both instances

  Scenario: A changed cluster identity is refused
    When a revision names a `cluster.id` other than the active revision's
    Then it is refused naming both values

  Scenario: No central file stops the start
    When the central file does not exist
    Then the error names the setting and the path it looked at

  Scenario: A central file declaring nothing stops the start
    When the central file holds no target, or a target with no file
    Then the error names the central file and says what it must declare, with the target when one is empty

  Scenario: A declared file that is absent stops the start
    When target `ci` declares `storage_1 = "ci_storage_1.toml"` and no such file exists
    Then the error names the target, the instance, the value as written and the path it resolved to

  Scenario: Every absent file is named at once
    When two declared files are absent and a third is malformed
    Then the check lists all three

  Scenario: The check finds what the service would refuse
    When an administrator checks settings that fail
    Then the report lists the defects, and does not pass

  Scenario: The check passes what the service would take
    When an administrator checks valid settings
    Then the report lists each target with its instances, and passes

  Scenario: A stray file is pointed out
    When the directory holds `ci_storge_1.toml`, which no target declares
    Then the check warns naming the file, and still passes

  Scenario: A value out of bounds says what it requires
    When `ci_storage_1.toml` sets `storage.partition_count = 0`
    Then the entry names the file, its line, the target, the instance, the setting, the value and the bound

  Scenario: A Scan's stall of no time is refused
    When `ci_storage_1.toml` sets `storage.scan_stall_ms = 0`
    Then the entry names `storage.scan_stall_ms`, the value 0 and the bound it must meet

  Scenario: A stall past what the client's read timeout covers is refused
    When `ci_storage_1.toml` sets `storage.scan_stall_ms = 30001`
    Then the entry names `storage.scan_stall_ms`, the value 30001 and the bound it must meet

  Scenario: A hung partition's stall of no time is refused
    When `ci_compute.toml` sets `storage.scan_stall_ms = 0`
    Then the entry names `storage.scan_stall_ms`, the value 0 and the bound it must meet

  Scenario: A retention of no time is refused
    When `ci_storage_1.toml` sets `storage.read_retain_ms = 0`
    Then the entry names `storage.read_retain_ms`, the value 0 and the bound it must meet

  Scenario: A held-bytes bound of nothing is refused
    When `ci_compute.toml` sets `endpoint.held_bytes = 0`
    Then the entry names `endpoint.held_bytes`, the value 0 and the bound it must meet

  Scenario: A parked-bytes bound of nothing is refused
    When `ci_storage_1.toml` sets `storage.held_bytes = 0`
    Then the entry names `storage.held_bytes`, the value 0 and the bound it must meet

  Scenario: A misspelled setting is named where it stands
    When `ci_storage.toml` holds `partiton_count = 4` under `[storage]`
    Then the entry names the file, the line, `storage.partiton_count`, and says no such setting exists
