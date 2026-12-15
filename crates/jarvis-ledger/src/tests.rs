use super::*;
use std::cell::RefCell;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

fn signed_payload(root: &Path, key: &[u8; 32]) -> serde_json::Value {
    let envelope: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("state.json")).unwrap()).unwrap();
    let payload = envelope["payload"].as_str().unwrap();
    let mac = envelope["signature"].as_str().unwrap();
    assert_eq!(mac.len(), 64);
    assert!(integrity::verify(key, payload.as_bytes(), mac.as_bytes()));
    serde_json::from_str(payload).unwrap()
}

fn legacy_files(store: &LedgerStore, name: &str, sig: &str) {
    let root = store.root_dir();
    let mut state = signed_payload(root, &store.key);
    let session = state["active_session"].take();
    state["active_session"] = session["session_id"].clone();
    if name != "state.json" {
        fs::remove_file(root.join("state.json")).unwrap();
    }
    for (data, sidecar, value) in [(name, sig, state), ("session.lock", "session.sig", session)] {
        let bytes = serde_json::to_vec(&value).unwrap();
        fs::write(root.join(data), &bytes).unwrap();
        fs::write(root.join(sidecar), integrity::sign(&store.key, &bytes)).unwrap();
    }
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "jarvis-ledger-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn open(&self) -> LedgerStore {
        LedgerStore::open(&self.0).unwrap()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn record(cp: Option<&LedgerCheckpoint>) -> NewLedgerRecord {
    NewLedgerRecord {
        checkpoint_id: cp.map(|c| c.id.clone()),
        category: LedgerCategory::PowerPlan,
        title: "电源计划".into(),
        target: "active".into(),
        previous_value: Some("balanced".into()),
        applied_value: "performance".into(),
        reversible: true,
        auto_restore_on_crash: true,
    }
}

fn unexpected(_: &LedgerEntry) -> Result<String, String> {
    panic!("restore must not be called")
}

#[test]
fn reopen_preserves_order_and_membership_and_excludes_other_writers() {
    let tmp = Temp::new();
    let store = tmp.open();
    assert!(LedgerStore::open(&tmp.0).is_err());
    let root = store.root_dir();
    let lock = &signed_payload(root, &store.key)["active_session"];
    assert_eq!(lock["session_id"], store.session_id());
    assert_eq!(lock["pid"], std::process::id());
    assert!(lock["started_at_ms"].as_u64().unwrap() > 0);
    let cp = store.create_checkpoint("first").unwrap();
    let cp2 = store.create_checkpoint("second").unwrap();
    let a = store.record_applied(record(Some(&cp))).unwrap();
    let b = store.record_applied(record(None)).unwrap();
    assert!(a.id < b.id);
    let snapshot = store.snapshot();
    assert_eq!(snapshot.entries, [b.clone(), a.clone()]);
    assert_eq!(snapshot.checkpoints[0], cp2);
    assert_eq!(snapshot.checkpoints[1].entry_ids, [a.id]);
    store.mark_clean_shutdown().unwrap();
    assert!(!root.join("session.lock").exists());
    assert!(signed_payload(root, &store.key)["active_session"].is_null());
    assert!(!root.join("state.json.tmp").exists());
    assert!(!root.join("session.lock.tmp").exists());
    assert!(store.record_applied(record(None)).is_err());
    fs::write(root.join("state.json.tmp"), b"interrupted").unwrap();
    let reopened = tmp.open();
    store.mark_clean_shutdown().unwrap();
    assert_eq!(
        signed_payload(root, &reopened.key)["active_session"]["session_id"],
        reopened.session_id()
    );
    assert_ne!(reopened.session_id(), store.session_id());
    assert_eq!(reopened.snapshot().entries, snapshot.entries);
    assert_eq!(reopened.snapshot().checkpoints, snapshot.checkpoints);
    assert!(reopened.record_applied(record(None)).unwrap().id > b.id);
}

#[test]
fn corrupted_state_is_preserved_before_rebuilding() {
    let tmp = Temp::new();
    let root = tmp.0.join("ledger");
    let store = tmp.open();
    let key = store.key;
    drop(store);
    let bad = b"{broken";
    fs::write(root.join("state.json"), bad).unwrap();
    fs::write(root.join("state.sig"), integrity::sign(&key, bad)).unwrap();
    let store = tmp.open();
    assert!(store.snapshot().entries.is_empty());
    let backup = fs::read_dir(&root)
        .unwrap()
        .flatten()
        .find(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with("state.json.corrupt-")
        })
        .unwrap();
    assert_eq!(fs::read(backup.path()).unwrap(), bad);
    let entry = store.record_applied(record(None)).unwrap();
    drop(store);
    assert_eq!(tmp.open().snapshot().entries, [entry]);
}

#[test]
fn write_failure_does_not_publish_partial_state() {
    let tmp = Temp::new();
    let store = tmp.open();
    let cp = store.create_checkpoint("before").unwrap();
    let before = store.snapshot();
    let path = store.root_dir().join("state.json");
    let bytes = fs::read(&path).unwrap();
    let blocker = store.root_dir().join("state.json.tmp");
    fs::create_dir(&blocker).unwrap();
    assert!(matches!(
        store.record_applied(record(Some(&cp))),
        Err(LedgerError::Io(_))
    ));
    assert_eq!(store.snapshot(), before);
    assert_eq!(fs::read(path).unwrap(), bytes);
    fs::remove_dir(blocker).unwrap();
    store.record_applied(record(Some(&cp))).unwrap();
}

#[test]
fn single_rollback_failure_survives_reopen_and_can_be_retried_once() {
    let tmp = Temp::new();
    let store = tmp.open();
    let id = store.record_applied(record(None)).unwrap().id;
    let result = store.rollback_entry(&id, |_| Err("denied".into())).unwrap();
    assert_eq!(result.errors, [format!("{id}: denied")]);
    assert!(result.rolled_back_ids.is_empty());
    drop(store);
    let store = tmp.open();
    let failed = store.get_entry(&id).unwrap();
    assert_eq!(failed.status, LedgerStatus::Applied);
    assert_eq!(failed.error.as_deref(), Some("denied"));
    let result = store
        .rollback_entry(&id, |e| {
            assert_eq!(store.get_entry(&id).unwrap(), *e);
            Ok("ok".into())
        })
        .unwrap();
    assert_eq!(result.rolled_back_ids, std::slice::from_ref(&id));
    assert_eq!(
        store.get_entry(&id).unwrap().status,
        LedgerStatus::RolledBack
    );
    assert_eq!(store.get_entry(&id).unwrap().error, None);
    assert_eq!(
        store.rollback_entry(&id, unexpected).unwrap().skipped_ids,
        [id]
    );
    let fixed = store
        .record_applied(NewLedgerRecord {
            reversible: false,
            ..record(None)
        })
        .unwrap();
    assert!(matches!(
        store.rollback_entry(&fixed.id, unexpected),
        Err(LedgerError::NotReversible(_))
    ));
    assert!(matches!(
        store.rollback_entry("missing", unexpected),
        Err(LedgerError::NotFound(_))
    ));
}

#[test]
fn checkpoint_runs_in_reverse_and_retries_only_outstanding_entries() {
    let tmp = Temp::new();
    let store = tmp.open();
    let cp = store.create_checkpoint("set").unwrap();
    let add = || store.record_applied(record(Some(&cp))).unwrap().id;
    let (a, b, c) = (add(), add(), add());
    let calls = RefCell::new(Vec::new());
    let outcome = store
        .rollback_checkpoint(&cp.id, |e| {
            calls.borrow_mut().push(e.id.clone());
            if e.id == b {
                Err("locked".into())
            } else {
                Ok("ok".into())
            }
        })
        .unwrap();
    assert_eq!(calls.into_inner(), [c.clone(), b.clone(), a.clone()]);
    assert_eq!(outcome.rolled_back_ids, [c.clone(), a.clone()]);
    assert_eq!(outcome.errors, [format!("{b}: locked")]);
    assert!(!store.get_checkpoint(&cp.id).unwrap().rolled_back);
    assert!(store.mark_checkpoint_rolled_back(&cp.id).is_err());
    let outcome = store
        .rollback_checkpoint(&cp.id, |e| {
            assert_eq!(e.id, b);
            Ok("ok".into())
        })
        .unwrap();
    assert_eq!(outcome.skipped_ids, [c, a]);
    assert_eq!(outcome.rolled_back_ids, [b]);
    assert!(store.get_checkpoint(&cp.id).unwrap().rolled_back);
    assert!(store.record_applied(record(Some(&cp))).is_err());
    assert!(matches!(
        store.rollback_checkpoint("missing", unexpected),
        Err(LedgerError::NotFound(_))
    ));
    drop(store);
    assert!(tmp.open().get_checkpoint(&cp.id).unwrap().rolled_back);
}

#[test]
fn checkpoint_skips_irreversible_entries_without_claiming_full_restore() {
    let tmp = Temp::new();
    let store = tmp.open();
    let cp = store.create_checkpoint("mixed").unwrap();
    let entry = store
        .record_applied(NewLedgerRecord {
            reversible: false,
            ..record(Some(&cp))
        })
        .unwrap();
    let outcome = store.rollback_checkpoint(&cp.id, unexpected).unwrap();
    assert_eq!(outcome.skipped_ids, [entry.id]);
    assert!(!store.get_checkpoint(&cp.id).unwrap().rolled_back);
    assert!(store
        .record_applied(NewLedgerRecord {
            checkpoint_id: Some("unknown".into()),
            ..record(None)
        })
        .is_err());
}

#[test]
fn crash_recovery_filters_by_session_and_flags_and_preserves_report_on_clean_boot() {
    let tmp = Temp::new();
    let old = tmp.open();
    old.record_applied(record(None)).unwrap();
    old.mark_clean_shutdown().unwrap();
    let crashed = tmp.open();
    let id = crashed.session_id().to_owned();
    let a = crashed.record_applied(record(None)).unwrap();
    crashed
        .record_applied(NewLedgerRecord {
            reversible: false,
            ..record(None)
        })
        .unwrap();
    crashed
        .record_applied(NewLedgerRecord {
            auto_restore_on_crash: false,
            ..record(None)
        })
        .unwrap();
    let done = crashed.record_applied(record(None)).unwrap();
    crashed.mark_rolled_back(&done.id).unwrap();
    let b = crashed.record_applied(record(None)).unwrap();
    drop(crashed);
    let store = tmp.open();
    store.record_applied(record(None)).unwrap();
    assert_eq!(store.pending_crash_entries(), [b.clone(), a.clone()]);
    let calls = RefCell::new(Vec::new());
    let report = store
        .run_crash_recovery(|e| {
            calls.borrow_mut().push(e.id.clone());
            Ok("restored".into())
        })
        .unwrap();
    assert_eq!(calls.into_inner(), [b.id, a.id]);
    assert!(report.had_unclean_shutdown);
    assert_eq!(report.previous_session_id, Some(id));
    assert_eq!((report.recovered_count, report.failed_count), (2, 0));
    assert!(store.pending_crash_entries().is_empty());
    store.mark_clean_shutdown().unwrap();
    let clean = tmp.open();
    assert!(
        !clean
            .run_crash_recovery(unexpected)
            .unwrap()
            .had_unclean_shutdown
    );
    assert_eq!(clean.snapshot().last_crash_recovery, Some(report));
}

#[test]
fn recovery_failure_retains_only_unfinished_work() {
    let tmp = Temp::new();
    let first = tmp.open();
    let a = first.record_applied(record(None)).unwrap();
    first.record_applied(record(None)).unwrap();
    drop(first);
    let second = tmp.open();
    let report = second
        .run_crash_recovery(|e| {
            if e.id == a.id {
                Err("busy".into())
            } else {
                Ok("ok".into())
            }
        })
        .unwrap();
    assert_eq!((report.recovered_count, report.failed_count), (1, 1));
    drop(second);
    let third = tmp.open();
    assert_eq!(third.snapshot().last_crash_recovery, Some(report));
    let pending = third.pending_crash_entries();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, a.id);
    assert_eq!(pending[0].error.as_deref(), Some("busy"));
    assert_eq!(
        third
            .run_crash_recovery(|_| Ok("fixed".into()))
            .unwrap()
            .recovered_count,
        1
    );
}

#[test]
fn interrupted_recovery_does_not_replay_committed_steps() {
    let tmp = Temp::new();
    let store = tmp.open();
    let a = store.record_applied(record(None)).unwrap();
    let b = store.record_applied(record(None)).unwrap();
    drop(store);
    let recovering = tmp.open();
    let interrupted = std::panic::catch_unwind(|| {
        recovering.run_crash_recovery(|e| {
            if e.id == a.id {
                panic!("simulated interruption");
            }
            Ok("ok".into())
        })
    });
    assert!(interrupted.is_err());
    drop(recovering);
    let reopened = tmp.open();
    assert_eq!(reopened.pending_crash_entries(), [a]);
    assert_eq!(
        reopened.get_entry(&b.id).unwrap().status,
        LedgerStatus::RolledBack
    );
}

#[test]
fn invalid_checkpoint_membership_is_quarantined_before_restore() {
    let tmp = Temp::new();
    let store = tmp.open();
    let cp = store.create_checkpoint("group").unwrap();
    let unrelated = store.record_applied(record(None)).unwrap();
    let path = store.root_dir().join("state.json");
    let key = store.key;
    drop(store);
    let mut state: PersistedState =
        serde_json::from_value(signed_payload(path.parent().unwrap(), &key)).unwrap();
    state.checkpoints[0].entry_ids.push(unrelated.id);
    state.save(path.parent().unwrap(), &key).unwrap();
    let reopened = tmp.open();
    assert!(matches!(
        reopened.rollback_checkpoint(&cp.id, unexpected),
        Err(LedgerError::NotFound(_))
    ));
    assert!(fs::read_dir(reopened.root_dir())
        .unwrap()
        .flatten()
        .any(|f| f
            .file_name()
            .to_string_lossy()
            .starts_with("state.json.corrupt-")));
}

#[test]
fn pruning_keeps_active_entries_and_removes_dangling_checkpoint_links() {
    let tmp = Temp::new();
    let store = tmp.open();
    let cp = store.create_checkpoint("history").unwrap();
    let active = store.record_applied(record(Some(&cp))).unwrap();
    let mut history = active.clone();
    history.status = LedgerStatus::RolledBack;
    store
        .commit(|state| {
            for _ in 0..501 {
                history.id = state.allocate("le")?.0;
                state
                    .checkpoint_mut(&cp.id)?
                    .entry_ids
                    .push(history.id.clone());
                state.entries.push(history.clone());
            }
            Ok(())
        })
        .unwrap();
    drop(store);
    let snapshot = tmp.open().snapshot();
    assert_eq!(snapshot.entries.len(), 501);
    assert_eq!(snapshot.entries.last(), Some(&active));
    assert_eq!(
        snapshot.checkpoints[0].entry_ids,
        snapshot
            .entries
            .iter()
            .rev()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn concurrent_writers_do_not_lose_records_or_restore_twice() {
    let tmp = Temp::new();
    let store = tmp.open();
    let id = store.record_applied(record(None)).unwrap().id;
    let calls = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                store.record_applied(record(None)).unwrap();
                store
                    .rollback_entry(&id, |_| {
                        calls.fetch_add(1, Ordering::Relaxed);
                        Ok("ok".into())
                    })
                    .unwrap();
            });
        }
    });
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    drop(store);
    let snapshot = tmp.open().snapshot();
    assert_eq!(snapshot.entries.len(), 9);
    assert!(snapshot.entries.windows(2).all(|w| w[0].id > w[1].id));
}

#[test]
fn signed_files_roundtrip_and_tampering_blocks_all_restore_routes() {
    for target in ["state.json", "signature", "missing", "ledger.key"] {
        let tmp = Temp::new();
        let store = tmp.open();
        let cp = store.create_checkpoint("signed").unwrap();
        let entry = store.record_applied(record(Some(&cp))).unwrap();
        let root = store.root_dir().to_owned();
        key::assert_restricted(&root.join("ledger.key"));
        let mut sealed = fs::read(root.join("ledger.key")).unwrap();
        assert!(sealed.len() > store.key.len());
        assert!(key::unseal(&mut sealed).unwrap() == store.key);
        let payload = signed_payload(&root, &store.key);
        assert_eq!(payload["active_session"]["session_id"], store.session_id());
        let path = root.join("state.json");
        if target == "missing" {
            let mut envelope: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            envelope.as_object_mut().unwrap().remove("signature");
            fs::write(&path, serde_json::to_vec(&envelope).unwrap()).unwrap();
        } else if target == "ledger.key" {
            let (_, other) = key::generate().unwrap();
            fs::write(root.join(target), other).unwrap();
        } else {
            let mut bytes = fs::read(&path).unwrap();
            let pos = if target == "state.json" {
                bytes.windows(8).position(|w| w == b"balanced").unwrap()
            } else {
                bytes.len() - 3
            };
            bytes[pos] ^= 1;
            fs::write(&path, bytes).unwrap();
        }
        assert!(store.rollback_entry(&entry.id, unexpected).is_err());
        drop(store);
        let before = fs::read(root.join("state.json")).unwrap();
        let reopened = tmp.open();
        assert!(reopened.snapshot().entries.is_empty());
        assert!(reopened.rollback_entry(&entry.id, unexpected).is_err());
        assert!(reopened.rollback_checkpoint(&cp.id, unexpected).is_err());
        assert_eq!(
            reopened
                .run_crash_recovery(unexpected)
                .unwrap()
                .recovered_count,
            0
        );
        let isolated = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .find(|f| {
                f.file_name()
                    .to_string_lossy()
                    .starts_with("state.json.tampered-")
            })
            .unwrap();
        assert_eq!(fs::read(isolated.path()).unwrap(), before);
    }
}

#[test]
fn forged_or_replayed_session_cannot_trigger_recovery() {
    for mode in ["forged", "missing", "replayed"] {
        let tmp = Temp::new();
        let first = tmp.open();
        let entry = first.record_applied(record(None)).unwrap();
        let root = first.root_dir().to_owned();
        let lock =
            serde_json::to_vec(&signed_payload(&root, &first.key)["active_session"]).unwrap();
        let sig = integrity::sign(&first.key, &lock);
        first.mark_clean_shutdown().unwrap();
        assert!(!root.join("session.sig").exists());
        let second = tmp.open();
        second.record_applied(record(None)).unwrap();
        legacy_files(&second, "state.json", "state.sig");
        drop(second);
        match mode {
            "missing" => fs::remove_file(root.join("session.sig")).unwrap(),
            "replayed" => {
                fs::write(root.join("session.lock"), lock).unwrap();
                fs::write(root.join("session.sig"), sig).unwrap();
            }
            _ => fs::write(root.join("session.lock"), lock).unwrap(),
        }
        let next = tmp.open();
        assert_eq!(next.get_entry(&entry.id).unwrap(), entry);
        assert!(next.pending_crash_entries().is_empty());
        assert!(
            !next
                .run_crash_recovery(unexpected)
                .unwrap()
                .had_unclean_shutdown
        );
    }
}

#[test]
fn verified_legacy_pairs_migrate_and_stale_sidecars_cannot_override_state() {
    for (name, sig) in [
        ("state.json", "state.sig"),
        ("ledger.json", "ledger.sig"),
        ("ledger.json", "ledger.json.sig"),
    ] {
        let tmp = Temp::new();
        let store = tmp.open();
        let entry = store.record_applied(record(None)).unwrap();
        let root = store.root_dir().to_owned();
        legacy_files(&store, name, sig);
        drop(store);
        let migrated = tmp.open();
        assert_eq!(migrated.pending_crash_entries(), [entry]);
        assert_eq!(
            signed_payload(&root, &migrated.key)["active_session"]["session_id"],
            migrated.session_id()
        );
        for file in [sig, "session.sig", "session.lock"] {
            assert!(!root.join(file).exists());
        }
        migrated.run_crash_recovery(|_| Ok("done".into())).unwrap();
        migrated.mark_clean_shutdown().unwrap();
        for file in [sig, "session.sig", "session.lock"] {
            fs::write(root.join(file), b"stale").unwrap();
        }
        let next = tmp.open();
        assert!(next.pending_crash_entries().is_empty());
        assert_eq!(next.snapshot().entries.len(), 1);
    }
}

#[test]
fn failed_open_or_clean_commit_keeps_last_durable_session_and_writer_exclusion() {
    let tmp = Temp::new();
    let store = tmp.open();
    let entry = store.record_applied(record(None)).unwrap();
    let root = store.root_dir();
    let blocker = root.join("state.json.tmp");
    let before = fs::read(root.join("state.json")).unwrap();
    fs::create_dir(&blocker).unwrap();
    assert!(store.mark_clean_shutdown().is_err());
    fs::remove_dir(&blocker).unwrap();
    assert!(LedgerStore::open(&tmp.0).is_err());
    fs::create_dir(&blocker).unwrap();
    drop(store);
    assert!(LedgerStore::open(&tmp.0).is_err());
    fs::remove_dir(&blocker).unwrap();
    assert_eq!(fs::read(tmp.0.join("ledger/state.json")).unwrap(), before);
    let interrupted = tmp.open();
    assert_eq!(
        interrupted.pending_crash_entries(),
        std::slice::from_ref(&entry)
    );
    drop(interrupted);
    assert_eq!(tmp.open().pending_crash_entries(), [entry]);
}

#[test]
fn unverified_legacy_state_never_triggers_recovery() {
    let tmp = Temp::new();
    let store = tmp.open();
    store.record_applied(record(None)).unwrap();
    legacy_files(&store, "state.json", "state.sig");
    fs::write(store.root_dir().join("state.sig"), [0; 64]).unwrap();
    drop(store);
    let reopened = tmp.open();
    assert!(reopened.snapshot().entries.is_empty());
    assert!(
        !reopened
            .run_crash_recovery(unexpected)
            .unwrap()
            .had_unclean_shutdown
    );
}

#[test]
fn clean_exit_after_failed_recovery_keeps_only_previous_unfinished_entries() {
    let tmp = Temp::new();
    let first = tmp.open();
    let entry = first.record_applied(record(None)).unwrap();
    drop(first);
    let second = tmp.open();
    assert_eq!(
        second
            .run_crash_recovery(|_| Err("retry".into()))
            .unwrap()
            .failed_count,
        1
    );
    second.record_applied(record(None)).unwrap();
    second.mark_clean_shutdown().unwrap();
    let next = tmp.open();
    let pending = next.pending_crash_entries();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, entry.id);
}

#[test]
fn interrupted_legacy_upgrade_retries_without_losing_signed_session() {
    let tmp = Temp::new();
    let store = tmp.open();
    let entry = store.record_applied(record(None)).unwrap();
    let root = store.root_dir().to_owned();
    legacy_files(&store, "state.json", "state.sig");
    drop(store);
    let blocker = root.join("state.json.tmp");
    fs::create_dir(&blocker).unwrap();
    assert!(LedgerStore::open(&tmp.0).is_err());
    for name in ["state.json", "state.sig", "session.lock", "session.sig"] {
        assert!(root.join(name).is_file());
    }
    fs::remove_dir(blocker).unwrap();
    let migrated = tmp.open();
    assert_eq!(migrated.pending_crash_entries(), [entry]);
}
