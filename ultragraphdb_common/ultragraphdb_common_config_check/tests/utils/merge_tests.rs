/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_common_config_check::{TargetFiles, instances};
use ultragraphdb_tool_bdd::{Context, TestResult};

/// An instance is a role's name, `compute` or `storage`, alone or with `_` and a label of a-z, 0-9 and `_`; any other key,
/// the retired `frontend` among them, names none.
#[test]
fn test_an_instance_label_is_lowercase_digits_and_underscores() {
    let mut target = TargetFiles::new("ci");
    for key in [
        "compute",
        "frontend",
        "frontend_1",
        "storage_a_1",
        "storage_A",
        "storage_",
        "storages",
    ] {
        target.insert(key, key, b"".to_vec());
    }
    let names: Vec<String> = instances(&target)
        .iter()
        .map(|instance| instance.name().to_string())
        .collect();
    assert_eq!(names, ["compute", "storage_a_1"]);
}

/// Merged settings render as canonical TOML, a basic string escaping what TOML 1.0 requires: `"`, `\`, and the control
/// characters, by their short escape where one exists and as `\uXXXX` otherwise.
#[test]
fn test_merged_settings_render_canonically() -> TestResult {
    let mut target = TargetFiles::new("ci");
    target.insert(
        "storage",
        "storage.toml",
        b"[storage]\ndata_dir = \"a\\u0001b\\tc\\\"d\\\\e\"\n".to_vec(),
    );
    let all = instances(&target);
    let storage = all.first().context("the storage instance")?;
    assert_eq!(
        storage.rendered(),
        "[storage]\ndata_dir = \"a\\u0001b\\tc\\\"d\\\\e\"\n"
    );
    assert_eq!(
        storage
            .config()
            .context("its settings")?
            .storage()
            .data_dir(),
        Some("a\u{1}b\tc\"d\\e")
    );
    Ok(())
}

/// A line feed and a carriage return render by their short escapes, and read back as themselves.
#[test]
fn test_line_breaks_render_by_their_short_escapes() -> TestResult {
    let mut target = TargetFiles::new("ci");
    let written = "[storage]\ndata_dir = \"a\\nb\\rc\"\n";
    target.insert("storage", "storage.toml", written.as_bytes().to_vec());
    let all = instances(&target);
    let storage = all.first().context("the storage instance")?;
    assert_eq!(storage.rendered(), written);
    assert_eq!(
        storage
            .config()
            .context("its settings")?
            .storage()
            .data_dir(),
        Some("a\nb\rc")
    );
    Ok(())
}

/// An instance one of whose layers is not TOML has no merged settings, though the other layer renders.
#[test]
fn test_a_layer_that_is_not_toml_leaves_no_settings() -> TestResult {
    let mut target = TargetFiles::new("ci");
    target.insert("storage", "storage.toml", b"[storage\n".to_vec());
    target.insert(
        "storage_1",
        "storage_1.toml",
        b"[storage]\npartition_first = 1\n".to_vec(),
    );
    let all = instances(&target);
    let storage = all.first().context("storage_1")?;
    assert_eq!(storage.name(), "storage_1");
    assert_eq!(storage.rendered(), "[storage]\npartition_first = 1\n");
    assert!(storage.config().is_none());
    Ok(())
}

/// An array of strings renders on one line, its strings in the order written and escaped as any string, and an instance's
/// list stands over its role's whole, never merged with it.
#[test]
fn test_an_array_of_strings_renders_on_one_line() -> TestResult {
    let mut target = TargetFiles::new("ci");
    target.insert(
        "compute",
        "compute.toml",
        b"[compute]\ntags = [\"query\"]\n".to_vec(),
    );
    target.insert(
        "compute_1",
        "compute_1.toml",
        b"[compute]\ntags = [ \"high_memory\", \"a\\\"b\", ]\nadvertised_address = \"tcp://c1:7080\"\n".to_vec(),
    );
    target.insert(
        "compute_2",
        "compute_2.toml",
        b"[compute]\ntags = []\n".to_vec(),
    );
    let all = instances(&target);
    let first = all.first().context("compute_1")?;
    assert_eq!(
        first.rendered(),
        "[compute]\nadvertised_address = \"tcp://c1:7080\"\ntags = [\"high_memory\", \"a\\\"b\"]\n"
    );
    assert_eq!(
        first.config().context("its settings")?.compute().tags(),
        ["high_memory", "a\"b"]
    );
    let second = all.get(1).context("compute_2")?;
    assert_eq!(second.rendered(), "[compute]\ntags = []\n");
    Ok(())
}
