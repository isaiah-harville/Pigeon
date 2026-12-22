// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::wire_proto as proto;

use super::*;
use crate::vault::{crash, TEST_COST};

/// Generation `generation` of a client with one contact for each of
/// `relays`, whose relay url stands for everything a chat holds.
fn state(generation: u64, relays: &[&str]) -> proto::ClientCheckpoint {
    proto::ClientCheckpoint {
        version: 3,
        generation,
        pairwise_contacts: relays
            .iter()
            .enumerate()
            .map(|(index, relay)| proto::StoredPairwiseContact {
                member_id: vec![index as u8; 48],
                relay_url: (*relay).into(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

fn store_in(dir: &std::path::Path) -> SealedCheckpointStore {
    let vault = match Vault::exists(dir) || dir.join("vault.json").exists() {
        true => Vault::open(dir, "pw"),
        false => Vault::create(dir, "pw", TEST_COST),
    };
    SealedCheckpointStore::new(Arc::new(vault.unwrap()))
}

fn commit(
    store: &mut SealedCheckpointStore,
    previous: &proto::ClientCheckpoint,
    next: &proto::ClientCheckpoint,
) -> Result<(), StorageError> {
    store.replace(previous.generation, &NextCheckpoint::new(previous, next))
}

/// The contacts of what the store holds, read as the core reads them.
fn held(store: &SealedCheckpointStore) -> Option<proto::ClientCheckpoint> {
    let StoredCheckpoint::Parts { main, parts, .. } = store.load().unwrap()? else {
        panic!("expected parts");
    };
    let main = proto::CheckpointMain::decode(main.as_slice()).unwrap();
    let mut state = main.state.unwrap();
    for id in &main.part_ids {
        let part = parts.iter().find(|part| part.id == *id).unwrap();
        let part = proto::CheckpointPart::decode(part.bytes.as_slice()).unwrap();
        state.pairwise_contacts.extend(part.contact);
    }
    Some(state)
}

fn part_files(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with(PART_LABEL))
        .collect();
    names.sort();
    names
}

#[test]
fn a_commit_writes_only_the_parts_that_changed() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_in(dir.path());
    let (empty, first) = (state(0, &[]), state(1, &["a", "b", "c"]));
    commit(&mut store, &empty, &first).unwrap();
    let before = part_files(dir.path());

    let second = state(2, &["a", "moved", "c"]);
    commit(&mut store, &first, &second).unwrap();

    let after = part_files(dir.path());
    assert_eq!((before.len(), after.len()), (3, 3));
    let kept = after.iter().filter(|name| before.contains(name)).count();
    assert_eq!(
        kept, 2,
        "the changed part got a new file and lost its old one"
    );
    assert_eq!(held(&store), Some(second));
}

#[test]
fn a_part_that_is_gone_leaves_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_in(dir.path());
    let (first, second) = (state(1, &["a", "b"]), state(2, &["a"]));
    commit(&mut store, &state(0, &[]), &first).unwrap();
    commit(&mut store, &first, &second).unwrap();
    assert_eq!(part_files(dir.path()).len(), 1);
    assert_eq!(held(&store), Some(second));
}

#[test]
fn a_stale_generation_is_refused_also_after_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let states: Vec<_> = (0..4).map(|generation| state(generation, &["a"])).collect();
    let mut store = store_in(dir.path());
    assert_eq!(
        commit(&mut store, &states[2], &states[3]),
        Err(StorageError::Conflict)
    );
    commit(&mut store, &states[0], &states[1]).unwrap();
    commit(&mut store, &states[1], &states[2]).unwrap();
    for _ in 0..2 {
        assert_eq!(
            commit(&mut store, &states[1], &states[2]),
            Err(StorageError::Conflict)
        );
    }
    drop(store);

    let mut store = store_in(dir.path());
    assert_eq!(
        commit(&mut store, &states[1], &states[2]),
        Err(StorageError::Conflict)
    );
    commit(&mut store, &states[2], &states[3]).unwrap();
    assert_eq!(held(&store).as_ref(), Some(&states[3]));
}

#[test]
fn successive_commits_do_not_unseal_what_is_stored() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_in(dir.path());
    commit(&mut store, &state(0, &[]), &state(1, &["a"])).unwrap();
    let before = crate::vault::LOADS.with(|count| count.get());
    for generation in 1..10 {
        let (previous, next) = (state(generation, &["a"]), state(generation + 1, &["a"]));
        commit(&mut store, &previous, &next).unwrap();
    }
    assert_eq!(crate::vault::LOADS.with(|count| count.get()), before);
}

/// Every generation is whole after a crash at any write, and the commit can be
/// made again.
fn crash_everywhere(
    set_up: impl Fn(&std::path::Path),
    first: &proto::ClientCheckpoint,
    second: &proto::ClientCheckpoint,
    reads: impl Fn(&SealedCheckpointStore) -> u64,
) {
    for steps in 0.. {
        let dir = tempfile::tempdir().unwrap();
        set_up(dir.path());
        let mut store = store_in(dir.path());
        let (done, crashed) = crash::after(steps, || commit(&mut store, first, second));
        drop(store);

        let mut store = store_in(dir.path());
        let generation = reads(&store);
        if done.is_ok() {
            assert_eq!(generation, second.generation, "{steps}");
        } else {
            assert_eq!(generation, first.generation, "{steps}");
            commit(&mut store, first, second).unwrap();
        }
        assert_eq!(held(&store).as_ref(), Some(second), "{steps}");
        assert_eq!(
            part_files(dir.path()).len(),
            second.pairwise_contacts.len(),
            "{steps}: nothing is left of the other generation"
        );
        if !crashed {
            assert!(steps > 3, "the commit took only {steps} writes");
            return;
        }
    }
}

#[test]
fn a_crash_at_any_write_leaves_one_whole_generation() {
    let first = state(1, &["a", "b", "c"]);
    let second = state(2, &["a", "moved", "moved too"]);
    crash_everywhere(
        |dir| commit(&mut store_in(dir), &state(0, &[]), &first).unwrap(),
        &first,
        &second,
        |store| {
            let held = held(store).unwrap();
            let expected = if held.generation == 1 {
                &first
            } else {
                &second
            };
            assert_eq!(&held, expected);
            held.generation
        },
    );
}

#[test]
fn a_checkpoint_sealed_whole_is_taken_apart_once_also_after_a_crash() {
    let first = state(1, &["a", "b", "c"]);
    let whole = NextCheckpoint::new(&state(0, &[]), &first).whole().unwrap();
    crash_everywhere(
        |dir| store_in(dir).adopt(whole.clone()).unwrap(),
        &first,
        &state(2, &["a", "b", "moved"]),
        |store| match store.load().unwrap().unwrap() {
            StoredCheckpoint::Whole(checkpoint) => {
                assert_eq!(checkpoint, whole);
                checkpoint.generation
            }
            StoredCheckpoint::Parts { generation, .. } => generation,
        },
    );
}

#[test]
fn a_missing_part_or_one_from_another_file_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = store_in(dir.path());
    commit(&mut store, &state(0, &[]), &state(1, &["a", "b"])).unwrap();
    let files = part_files(dir.path());
    let path = |index: usize| dir.path().join(&files[index]);
    let first = std::fs::read(path(0)).unwrap();

    std::fs::copy(path(1), path(0)).unwrap();
    assert_eq!(store.load(), Err(StorageError::Unavailable));
    std::fs::remove_file(path(0)).unwrap();
    assert_eq!(store.load(), Err(StorageError::Corrupt));
    std::fs::write(path(0), first).unwrap();
    assert!(store.load().is_ok());
}
