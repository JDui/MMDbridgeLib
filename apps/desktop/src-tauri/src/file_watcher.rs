use std::{
    collections::{HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc::{self, RecvTimeoutError}},
    thread,
    time::{Duration, Instant},
};

use mmdbridge_core::{Library, ScanChange, ScanChangeKind};
use notify::{RecursiveMode, Watcher, event::{EventKind, ModifyKind}};
use tauri::{AppHandle, Emitter};

const EVENT_DEBOUNCE: Duration = Duration::from_millis(900);
const ROOT_SYNC_INTERVAL: Duration = Duration::from_secs(2);
const EVENT_POLL_INTERVAL: Duration = Duration::from_millis(200);
const MAX_BUFFERED_EVENTS: usize = 1024;
const MAX_PENDING_PATHS: usize = 256;

struct WatchedRoot {
    path: PathBuf,
    path_key: String,
    recursive: bool,
}

struct PendingRootChanges {
    changed_at: Instant,
    changes: Vec<ScanChange>,
}

impl PendingRootChanges {
    fn merge(&mut self, changes: Vec<ScanChange>, now: Instant) {
        // A root snapshot covers every later path. Keep its original deadline
        // so a continuous event stream cannot postpone reconciliation forever.
        if self.changes.iter().any(|change| change.kind == ScanChangeKind::Root) { return; }
        for change in changes {
            if change.kind == ScanChangeKind::Root || self.changes.len() >= MAX_PENDING_PATHS {
                self.changes = vec![ScanChange { path: String::new(), kind: ScanChangeKind::Root }];
                self.changed_at = now;
                return;
            }
            if !self.changes.iter().any(|pending| pending.path == change.path && pending.kind == change.kind) {
                self.changes.push(change);
                self.changed_at = now;
            }
        }
    }
}

pub fn start(app: AppHandle, library: Library) -> io::Result<()> {
    let (sender, receiver) = mpsc::sync_channel(MAX_BUFFERED_EVENTS);
    let overflowed = Arc::new(AtomicBool::new(false));
    let callback_overflow = Arc::clone(&overflowed);
    let watcher = notify::recommended_watcher(move |event| {
        // Never block the native watcher callback. Lost events request a full
        // metadata reconciliation instead of retaining an unbounded backlog.
        if matches!(sender.try_send(event), Err(mpsc::TrySendError::Full(_))) {
            callback_overflow.store(true, Ordering::Release);
        }
    })
    .map_err(|error| io::Error::other(format!("无法初始化文件监视器：{error}")))?;

    thread::Builder::new()
        .name("mmdbridge-file-watcher".to_owned())
        .spawn(move || watch_loop(app, library, watcher, receiver, overflowed))
        .map(|_| ())
}

fn watch_loop(
    app: AppHandle,
    library: Library,
    mut watcher: notify::RecommendedWatcher,
    receiver: mpsc::Receiver<notify::Result<notify::Event>>,
    overflowed: Arc<AtomicBool>,
) {
    let mut watched = HashMap::<String, WatchedRoot>::new();
    let mut reported_watch_errors = HashSet::<String>::new();
    let mut reconciled_roots = HashSet::<String>::new();
    let mut reported_startup_scan_errors = HashSet::<String>::new();
    let mut reported_change_scan_errors = HashSet::<String>::new();
    let mut pending_roots = HashMap::<String, PendingRootChanges>::new();
    let mut last_root_sync = Instant::now() - ROOT_SYNC_INTERVAL;

    loop {
        match receiver.recv_timeout(EVENT_POLL_INTERVAL) {
            Ok(Ok(event)) => {
                if !matches!(&event.kind, EventKind::Access(_)) {
                    let now = Instant::now();
                    let fallback = event.paths.is_empty()
                        || matches!(&event.kind, EventKind::Any | EventKind::Other)
                        || matches!(&event.kind, EventKind::Modify(ModifyKind::Name(_)));
                    let affected_roots = if fallback {
                        if event.paths.is_empty() { watched.keys().cloned().collect() }
                        else { roots_for_event(&event, &watched) }
                    } else {
                        roots_for_event(&event, &watched)
                    };
                    for root_id in affected_roots {
                        let changes = if fallback {
                            vec![ScanChange { path: String::new(), kind: ScanChangeKind::Root }]
                        } else {
                            event.paths.iter().filter(|path| !is_mmdrcv_sidecar(path))
                            .filter(|path| !is_directory_metadata_event(&event.kind, path)).map(|path| {
                                let kind = if matches!(&event.kind, EventKind::Remove(_)) {
                                    ScanChangeKind::Removed
                                } else if path.is_dir() {
                                    ScanChangeKind::Subtree
                                } else {
                                    ScanChangeKind::File
                                };
                                ScanChange { path: path.to_string_lossy().into_owned(), kind }
                            }).collect()
                        };
                        if !changes.is_empty() {
                            let pending = pending_roots.entry(root_id).or_insert_with(|| PendingRootChanges {
                                changed_at: now,
                                changes: Vec::new(),
                            });
                            pending.merge(changes, now);
                        }
                    }
                }
            }
            Ok(Err(error)) => {
                eprintln!("MMDbridgeLib 文件监视事件失败：{error}");
                let now = Instant::now();
                for root_id in watched.keys() {
                    pending_roots.entry(root_id.clone()).or_insert_with(|| PendingRootChanges {
                        changed_at: now, changes: Vec::new(),
                    }).merge(vec![ScanChange { path: String::new(), kind: ScanChangeKind::Root }], now);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }

        if overflowed.swap(false, Ordering::AcqRel) {
            let now = Instant::now();
            for root_id in watched.keys() {
                pending_roots.entry(root_id.clone()).or_insert_with(|| PendingRootChanges {
                    changed_at: now, changes: Vec::new(),
                }).merge(vec![ScanChange { path: String::new(), kind: ScanChangeKind::Root }], now);
            }
        }

        if last_root_sync.elapsed() >= ROOT_SYNC_INTERVAL {
            match sync_roots(
                &app,
                &library,
                &mut watcher,
                &mut watched,
                &mut reported_watch_errors,
                &mut reconciled_roots,
                &mut reported_startup_scan_errors,
            ) {
                Ok(()) => {
                    pending_roots.retain(|root_id, _| watched.contains_key(root_id));
                }
                Err(error) => eprintln!("MMDbridgeLib 根目录监视同步失败：{error}"),
            }
            last_root_sync = Instant::now();
        }

        let now = Instant::now();
        let ready = pending_roots
            .iter()
            .filter_map(|(root_id, pending)| {
                (now.duration_since(pending.changed_at) >= EVENT_DEBOUNCE).then(|| root_id.clone())
            })
            .collect::<Vec<_>>();
        for root_id in ready {
            let Some(pending) = pending_roots.remove(&root_id) else { continue; };
            // Rename/overflow events may be our own atomic resource-card writes.
            // Reuse the durable metadata baseline before requesting a whole-root scan.
            let result = if pending.changes.iter().any(|change| change.kind == ScanChangeKind::Root) {
                library.reconcile_root_changes(&root_id)
            } else {
                library.enqueue_scan_changes(&root_id, &pending.changes)
            };
            match result {
                Ok(_) => { reported_change_scan_errors.remove(&root_id); }
                Err(error) => {
                    if matches!(
                        &error,
                        mmdbridge_core::CoreError::RootDisabled(_)
                            | mmdbridge_core::CoreError::RootNotFound(_)
                    ) {
                        reported_change_scan_errors.remove(&root_id);
                    } else {
                        pending_roots.insert(root_id.clone(), PendingRootChanges {
                            changed_at: Instant::now(),
                            changes: pending.changes,
                        });
                    }
                    if !matches!(
                        &error,
                        mmdbridge_core::CoreError::RootDisabled(_)
                            | mmdbridge_core::CoreError::RootNotFound(_)
                    ) && reported_change_scan_errors.insert(root_id.clone()) {
                        eprintln!("MMDbridgeLib 自动扫描失败：{error}");
                        let _ = app.emit(
                            "library-watch-error",
                            serde_json::json!({"rootId": root_id, "message": error.to_string()}),
                        );
                    }
                }
            }
        }
    }
}

fn sync_roots(
    app: &AppHandle,
    library: &Library,
    watcher: &mut notify::RecommendedWatcher,
    watched: &mut HashMap<String, WatchedRoot>,
    reported_errors: &mut HashSet<String>,
    reconciled_roots: &mut HashSet<String>,
    reported_startup_scan_errors: &mut HashSet<String>,
) -> Result<(), String> {
    library.resume_scan_jobs().map_err(|error| error.to_string())?;
    let roots = library.list_roots().map_err(|error| error.to_string())?;
    let desired = roots
        .into_iter()
        .filter(|root| root.enabled)
        .map(|root| (root.id.clone(), root))
        .collect::<HashMap<_, _>>();

    let remove_ids = watched
        .iter()
        .filter_map(|(root_id, current)| {
            let still_matches = desired.get(root_id).is_some_and(|root| {
                current.path_key == path_key(Path::new(&root.path))
                    && current.recursive == root.scan_recursive
            });
            (!still_matches).then(|| root_id.clone())
        })
        .collect::<Vec<_>>();
    for root_id in remove_ids {
        if let Some(root) = watched.remove(&root_id) {
            if let Err(error) = watcher.unwatch(&root.path) {
                eprintln!(
                    "MMDbridgeLib 停止监视目录失败：{}：{error}",
                    root.path.display()
                );
            }
        }
        reported_errors.remove(&root_id);
        reconciled_roots.remove(&root_id);
        reported_startup_scan_errors.remove(&root_id);
    }

    for (root_id, root) in desired {
        if watched.contains_key(&root_id) && Path::new(&root.path).is_dir() {
            if !reconciled_roots.contains(&root_id) {
                match library.reconcile_root_changes(&root_id) {
                    Ok(_) => {
                        reconciled_roots.insert(root_id.clone());
                        reported_startup_scan_errors.remove(&root_id);
                    }
                    Err(error) if reported_startup_scan_errors.insert(root_id.clone()) => {
                        eprintln!("MMDbridgeLib 启动差量检查失败（{root_id}）：{error}");
                    }
                    Err(_) => {}
                }
            }
            continue;
        }
        if let Some(current) = watched.remove(&root_id) {
            let _ = watcher.unwatch(&current.path);
        }
        let path = PathBuf::from(&root.path);
        // Watch dependencies in nested folders too; Core still limits which primary files
        // a non-recursive Root may discover.
        match watcher.watch(&path, RecursiveMode::Recursive) {
            Ok(()) => {
                watched.insert(
                    root_id.clone(),
                    WatchedRoot {
                        path_key: path_key(&path),
                        path,
                        recursive: root.scan_recursive,
                    },
                );
                let recovered = reported_errors.remove(&root_id);
                if recovered { reconciled_roots.remove(&root_id); }
                if !reconciled_roots.contains(&root_id) {
                    match library.reconcile_root_changes(&root_id) {
                        Ok(_) => {
                            reconciled_roots.insert(root_id.clone());
                            reported_startup_scan_errors.remove(&root_id);
                        }
                        Err(error) if reported_startup_scan_errors.insert(root_id.clone()) => {
                            eprintln!("MMDbridgeLib 启动差量检查失败（{root_id}）：{error}");
                        }
                        Err(_) => {}
                    }
                }
            }
            Err(error) => {
                if reported_errors.insert(root_id.clone()) {
                    let _ = app.emit(
                        "library-watch-error",
                        serde_json::json!({"rootId": root_id, "message": error.to_string()}),
                    );
                }
                if !reconciled_roots.contains(&root_id) {
                    match library.reconcile_root_changes(&root_id) {
                        Ok(_) => {
                            reconciled_roots.insert(root_id.clone());
                            reported_startup_scan_errors.remove(&root_id);
                        }
                        Err(scan_error) if reported_startup_scan_errors.insert(root_id.clone()) => {
                            eprintln!("MMDbridgeLib 监视失败后的差量检查失败（{root_id}）：{scan_error}");
                        }
                        Err(_) => {}
                    }
                }
            }
        }
    }
    Ok(())
}

fn roots_for_event(
    event: &notify::Event,
    watched: &HashMap<String, WatchedRoot>,
) -> HashSet<String> {
    event
        .paths
        .iter()
        .filter(|path| !is_mmdrcv_sidecar(path))
        .flat_map(|path| {
            let changed_path = path_key(path);
            watched.iter().filter_map(move |(root_id, root)| {
                path_is_within(&changed_path, &root.path_key).then(|| root_id.clone())
            })
        })
        .collect()
}

fn is_mmdrcv_sidecar(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mmdrcv"))
        || path.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
            let name = name.to_ascii_lowercase();
            name.starts_with(".mmdrcv-") && name.ends_with(".tmp")
        })
}

fn is_directory_metadata_event(kind: &EventKind, path: &Path) -> bool {
    // Child creation/removal is delivered separately. A directory's last-write
    // update does not imply that its source assets changed.
    matches!(kind, EventKind::Modify(ModifyKind::Any | ModifyKind::Data(_) | ModifyKind::Metadata(_)))
        && path.is_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_storm_coalesces_without_postponing_root_reconciliation() {
        let start = Instant::now();
        let mut pending = PendingRootChanges { changed_at: start, changes: Vec::new() };
        for index in 0..10_000 {
            pending.merge(vec![ScanChange { path: format!("{index}.pmx"), kind: ScanChangeKind::File }],
                start + Duration::from_millis(index as u64));
            assert!(pending.changes.len() <= MAX_PENDING_PATHS);
        }
        assert_eq!(pending.changes.len(), 1);
        assert_eq!(pending.changes[0].kind, ScanChangeKind::Root);
        assert_eq!(pending.changed_at, start + Duration::from_millis(MAX_PENDING_PATHS as u64));
    }

    #[test]
    fn repeated_file_events_keep_deletes_and_a_bounded_deadline() {
        let start = Instant::now();
        let mut pending = PendingRootChanges { changed_at: start, changes: Vec::new() };
        for index in 0..10_000 {
            pending.merge(vec![ScanChange { path: "a.pmx".to_owned(), kind: ScanChangeKind::File }],
                start + Duration::from_millis(index));
        }
        assert_eq!(pending.changes.len(), 1);
        assert_eq!(pending.changed_at, start);
        pending.merge(vec![ScanChange { path: "a.pmx".to_owned(), kind: ScanChangeKind::Removed }], start);
        assert_eq!(pending.changes.len(), 2);
    }

    #[test]
    fn resource_card_publication_does_not_trigger_indexing() {
        let directory = std::env::temp_dir().join(format!("mmdbridge-watch-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&directory).unwrap();
        let mut watched = HashMap::new();
        watched.insert("root".to_owned(), WatchedRoot {
            path: directory.clone(), path_key: path_key(&directory), recursive: true,
        });
        let event = notify::Event::new(EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Both)))
            .add_path(directory.join(".MMDRCV-test.tmp"))
            .add_path(directory.join("model.MMDRCV"));
        assert!(roots_for_event(&event, &watched).is_empty());
        assert!(is_directory_metadata_event(&EventKind::Modify(ModifyKind::Any), &directory));
        assert!(!is_directory_metadata_event(&EventKind::Create(notify::event::CreateKind::Folder), &directory));
        assert!(!is_directory_metadata_event(&EventKind::Modify(ModifyKind::Any), &directory.join("model.pmx")));
        let rename = notify::Event::new(EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Both)))
            .add_path(directory.join("old.pmx")).add_path(directory.join("new.pmx"));
        assert!(roots_for_event(&rename, &watched).contains("root"));
        std::fs::remove_dir(&directory).unwrap();
    }
}

fn path_key(path: &Path) -> String {
    let mut normalized = path.to_string_lossy().replace('/', "\\").to_lowercase();
    if let Some(path_without_prefix) = normalized.strip_prefix("\\\\?\\unc\\") {
        normalized = format!("\\\\{path_without_prefix}");
    } else if let Some(path_without_prefix) = normalized.strip_prefix("\\\\?\\") {
        normalized = path_without_prefix.to_owned();
    }
    normalized.trim_end_matches('\\').to_owned()
}

fn path_is_within(changed_path: &str, root_path: &str) -> bool {
    changed_path == root_path
        || changed_path
            .strip_prefix(root_path)
            .is_some_and(|suffix| suffix.starts_with('\\'))
}
