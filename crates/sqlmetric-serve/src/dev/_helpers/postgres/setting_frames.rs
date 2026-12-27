//! `setting_frames`: a connection's settings as they stood when its transaction block began, by `BEGIN` or implicitly for a simple query of several statements, and at each savepoint, which `ROLLBACK` and `ROLLBACK TO SAVEPOINT` restore, and the values `SET LOCAL` replaced, which the end of the block restores, as PostgreSQL 17 keeps them. They are kept in the connection's metadata under `SETTING_FRAMES_METADATA`, as JSON, beside the settings themselves.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::dev::constants::{
    PARAMETER_SETTINGS, SETTING_FRAMES_METADATA, STATEMENT_TIMEOUT_METADATA, TIME_ZONE_METADATA,
    TRANSACTION_BLOCK_METADATA,
};

/// The settings at one point of a transaction block, and the values its `SET LOCAL`s replaced by then.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Frame {
    /// The savepoint's name; none for the start of the block.
    savepoint: Option<String>,
    settings: BTreeMap<String, String>,
    local: BTreeMap<String, Option<String>>,
}

/// A transaction block's frames, its start first, and the value each setting a `SET LOCAL` changed had before it, which `COMMIT` restores; no frame outside a block.
#[derive(Debug, Default, Deserialize, Serialize)]
struct Frames {
    frames: Vec<Frame>,
    local: BTreeMap<String, Option<String>>,
}

/// Why a savepoint statement changes nothing.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SavepointRefusal {
    /// It was sent outside a transaction block.
    OutsideBlock,
    /// No savepoint of its name was set in the block.
    Missing,
}

/// Whether `key`, a connection's metadata key, holds a setting a transaction block restores: one of `PARAMETER_SETTINGS`, in any case, as a client may give it on connecting, the time zone or the `statement_timeout`.
fn is_setting(key: &str) -> bool {
    let key: String = key.to_ascii_lowercase();
    key == TIME_ZONE_METADATA
        || key == STATEMENT_TIMEOUT_METADATA
        || PARAMETER_SETTINGS
            .iter()
            .any(|(setting, _)| *setting == key)
}

/// A connection's metadata, its settings and setting frames among it.
type Metadata = HashMap<String, String>;

/// The settings `metadata` holds now.
fn settings(metadata: &Metadata) -> BTreeMap<String, String> {
    metadata
        .iter()
        .filter(|(key, _)| is_setting(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// `metadata` with its settings replaced by `kept`.
fn restore(mut metadata: Metadata, kept: &BTreeMap<String, String>) -> Metadata {
    metadata.retain(|key, _| !is_setting(key));
    metadata.extend(kept.iter().map(|(key, value)| (key.clone(), value.clone())));
    metadata
}

/// The frames `metadata` keeps; none outside a block, or for text dev did not write.
fn read(metadata: &Metadata) -> Frames {
    match metadata.get(SETTING_FRAMES_METADATA) {
        Some(text) => match serde_json::from_str::<Frames>(text) {
            Ok(frames) => frames,
            Err(unread) if unread.is_syntax() || unread.is_data() || unread.is_eof() => {
                Frames::default()
            }
            Err(_) => Frames::default(),
        },
        None => Frames::default(),
    }
}

/// `metadata` keeping `frames`, or without them once no block is open.
fn write(mut metadata: Metadata, frames: &Frames) -> Metadata {
    match serde_json::to_string(frames) {
        Ok(text) if !frames.frames.is_empty() => {
            metadata.insert(SETTING_FRAMES_METADATA.to_owned(), text);
        }
        _ => {
            metadata.remove(SETTING_FRAMES_METADATA);
        }
    }
    metadata
}

/// Whether a transaction block is open on a connection with `metadata`, as its frames say.
pub(crate) fn in_block(metadata: &Metadata) -> bool {
    metadata.contains_key(SETTING_FRAMES_METADATA)
}

/// `metadata` with a block's start kept, for a `BEGIN`; unchanged inside a block, where PostgreSQL only warns.
pub(crate) fn begun(metadata: Metadata) -> Metadata {
    if in_block(&metadata) {
        return metadata;
    }
    let start: Frame = Frame {
        savepoint: None,
        settings: settings(&metadata),
        local: BTreeMap::new(),
    };
    let frames: Frames = Frames {
        frames: vec![start],
        local: BTreeMap::new(),
    };
    write(metadata, &frames)
}

/// `metadata` with its block ended: by `COMMIT`, the settings `SET LOCAL` changed restored to their values before it, and by `ROLLBACK`, every setting restored to the block's start.
pub(crate) fn ended(mut metadata: Metadata, committed: bool) -> Metadata {
    let frames: Frames = read(&metadata);
    metadata.remove(SETTING_FRAMES_METADATA);
    match (committed, frames.frames.first()) {
        (true, _) => {
            for (key, value) in frames.local {
                match value {
                    Some(value) => metadata.insert(key, value),
                    None => metadata.remove(&key),
                };
            }
            metadata
        }
        (false, Some(start)) => restore(metadata, &start.settings),
        (false, None) => metadata,
    }
}

/// `metadata` with the implicit block a simple query of several statements runs in ended, once its last statement has run or one failed: its settings kept but for `SET LOCAL`s when `succeeded`, else restored to its start, as `COMMIT` and `ROLLBACK` end a block; unchanged once a `BEGIN` among its statements has made the block explicit, which only `COMMIT` or `ROLLBACK` ends.
pub(crate) fn implicit_ended(metadata: Metadata, succeeded: bool) -> Metadata {
    if metadata.contains_key(TRANSACTION_BLOCK_METADATA) {
        return metadata;
    }
    ended(metadata, succeeded)
}

/// `metadata` with the savepoint `name` set, for `SAVEPOINT name`.
pub(crate) fn saved(metadata: Metadata, name: &str) -> Result<Metadata, SavepointRefusal> {
    let mut frames: Frames = read(&metadata);
    if !metadata.contains_key(TRANSACTION_BLOCK_METADATA) {
        return Err(SavepointRefusal::OutsideBlock);
    }
    frames.frames.push(Frame {
        savepoint: Some(name.to_owned()),
        settings: settings(&metadata),
        local: frames.local.clone(),
    });
    Ok(write(metadata, &frames))
}

/// The position of the latest savepoint `name` among the frames of a connection with `metadata`, inside a block a `BEGIN` opened.
fn position(metadata: &Metadata, frames: &Frames, name: &str) -> Result<usize, SavepointRefusal> {
    if !metadata.contains_key(TRANSACTION_BLOCK_METADATA) {
        return Err(SavepointRefusal::OutsideBlock);
    }
    frames
        .frames
        .iter()
        .rposition(|frame: &Frame| frame.savepoint.as_deref() == Some(name))
        .ok_or(SavepointRefusal::Missing)
}

/// `metadata` without the latest savepoint `name` and those set after it, for `RELEASE name`; the settings stay as they are.
pub(crate) fn released(metadata: Metadata, name: &str) -> Result<Metadata, SavepointRefusal> {
    let mut frames: Frames = read(&metadata);
    let at: usize = position(&metadata, &frames, name)?;
    frames.frames.truncate(at);
    Ok(write(metadata, &frames))
}

/// `metadata` with its settings, and the values `SET LOCAL` replaced, as they stood at the latest savepoint `name`, which stays, and the savepoints after it dropped, for `ROLLBACK TO name`.
pub(crate) fn rolled_back_to(metadata: Metadata, name: &str) -> Result<Metadata, SavepointRefusal> {
    let mut frames: Frames = read(&metadata);
    let at: usize = position(&metadata, &frames, name)?;
    frames.frames.truncate(at + 1);
    let kept: Frame = frames.frames.get(at).cloned().unwrap_or_default();
    frames.local = kept.local;
    Ok(write(restore(metadata, &kept.settings), &frames))
}

/// `metadata` noting that the setting `key` changed from `before`, by `SET LOCAL` when `local`: inside a block, a `SET LOCAL` keeps the value it replaced for `COMMIT` to restore, unless an earlier one did, and any other change replaces that value, since it outlasts the block.
pub(crate) fn noted(
    metadata: Metadata,
    key: &str,
    before: Option<String>,
    local: bool,
) -> Metadata {
    let mut frames: Frames = read(&metadata);
    if frames.frames.is_empty() {
        return metadata;
    }
    let now: Option<String> = metadata.get(key).cloned();
    match (local, frames.local.get_mut(key)) {
        (true, None) => {
            frames.local.insert(key.to_owned(), before);
        }
        (false, Some(kept)) => *kept = now,
        (true, Some(_)) | (false, None) => return metadata,
    }
    write(metadata, &frames)
}
