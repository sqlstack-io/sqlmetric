//! The shop project, copied and broken one way at a time.

use std::path::{Path, PathBuf};

use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::DiagnosticCode;

use crate::test_types::{ProjectSource, ShopEdit};

/// The shop project's root.
pub(crate) fn shop_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/projects/shop")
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

/// A copy of the shop project with one edit.
pub(crate) fn edited_shop(edit: &ShopEdit) -> tempfile::TempDir {
    let directory = shop_copy();
    apply(directory.path(), edit);
    directory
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

/// Every diagnostic the project at `root` reports.
pub(crate) fn diagnostics(root: &Path) -> Vec<Diagnostic> {
    let loaded = sqlmetric::load_project(root).expect("the project loads");
    sqlmetric::project_diagnostics(&loaded)
}

/// The expected fragments each diagnostic's message lacks, paired in order.
pub(crate) fn missing_fragments(
    found: &[Diagnostic],
    expected: &[(DiagnosticCode, &str)],
) -> Vec<String> {
    found
        .iter()
        .zip(expected)
        .filter(|(diagnostic, (_, fragment))| !diagnostic.message.contains(fragment))
        .map(|(diagnostic, (_, fragment))| {
            format!("{:?} does not contain {fragment:?}", diagnostic.message)
        })
        .collect()
}
