//! Running `sqlmetric` on the shop project and broken copies of it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::test_types::{ProjectSource, ShopEdit};

/// The shop project's root.
pub(crate) fn shop_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/projects/shop")
}

/// The exit code, stdout and stderr of `sqlmetric` run on `project`.
pub(crate) fn sqlmetric(project: &Path, arguments: &[&str]) -> (i32, String, String) {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_sqlmetric"))
        .arg("--project-dir")
        .arg(project)
        .args(arguments)
        .output()
        .expect("sqlmetric runs");
    (
        output.status.code().expect("exit code"),
        String::from_utf8(output.stdout).expect("utf-8 stdout"),
        String::from_utf8(output.stderr).expect("utf-8 stderr"),
    )
}

/// A copy of the shop project's `sqlmetric.toml` and `semantic/` files.
fn shop_copy() -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("temporary directory");
    let semantic = directory.path().join("semantic");
    std::fs::create_dir_all(&semantic).expect("semantic directory");
    std::fs::copy(
        shop_root().join("sqlmetric.toml"),
        directory.path().join("sqlmetric.toml"),
    )
    .expect("copy");
    for entry in std::fs::read_dir(shop_root().join("semantic")).expect("read semantic") {
        let path = entry.expect("entry").path();
        std::fs::copy(&path, semantic.join(path.file_name().expect("name"))).expect("copy");
    }
    directory
}

/// Replaces `edit.from` with `edit.to` in `edit.file` under `root`, where it occurs once.
fn apply(root: &Path, edit: &ShopEdit) {
    let path = root.join(edit.file);
    let text = std::fs::read_to_string(&path).expect("read fixture");
    assert_eq!(
        text.matches(edit.from).count(),
        1,
        "{} contains {:?} exactly once",
        edit.file,
        edit.from
    );
    std::fs::write(&path, text.replacen(edit.from, edit.to, 1)).expect("write fixture");
}

/// A directory holding `source`: the shop project, with its edits applied and its removed files gone.
pub(crate) fn project(source: &ProjectSource) -> tempfile::TempDir {
    let directory = shop_copy();
    source
        .edits
        .iter()
        .for_each(|edit| apply(directory.path(), edit));
    source
        .removed
        .iter()
        .for_each(|file| std::fs::remove_file(directory.path().join(file)).expect("remove file"));
    directory
}

/// The shop project with one edit.
pub(crate) fn edited(edit: ShopEdit) -> ProjectSource {
    ProjectSource {
        edits: vec![edit],
        removed: Vec::new(),
    }
}

/// The shop project without `file`.
pub(crate) fn without(file: &'static str) -> ProjectSource {
    ProjectSource {
        edits: Vec::new(),
        removed: vec![file],
    }
}

/// The texts of `texts` that `haystack` contains, or lacks when `wanted` is false.
pub(crate) fn mismatched(haystack: &str, texts: &[&str], wanted: bool) -> Vec<String> {
    texts
        .iter()
        .filter(|text| haystack.contains(**text) != wanted)
        .map(|text| (*text).to_owned())
        .collect()
}

/// The strings at `field` of each diagnostic in a `compile --json` report.
pub(crate) fn diagnostic_field(report: &serde_json::Value, field: &[&str]) -> Vec<String> {
    report["diagnostics"]
        .as_array()
        .map(|diagnostics| {
            diagnostics
                .iter()
                .map(|diagnostic| string_at(diagnostic, field))
                .collect()
        })
        .unwrap_or_default()
}

fn string_at(value: &serde_json::Value, field: &[&str]) -> String {
    field
        .iter()
        .fold(value, |value, key| &value[*key])
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// The exit code, stdout and stderr of `sqlmetric arguments`, run from the repository's `tests` directory.
pub(crate) fn sqlmetric_in_tests(arguments: &[&str]) -> (i32, String, String) {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_sqlmetric"))
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests"))
        .args(arguments)
        .output()
        .expect("sqlmetric runs");
    (
        output.status.code().expect("exit code"),
        String::from_utf8(output.stdout).expect("utf-8 stdout"),
        String::from_utf8(output.stderr).expect("utf-8 stderr"),
    )
}
