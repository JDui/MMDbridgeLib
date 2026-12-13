use std::{
    cmp::Ordering as CmpOrdering,
    collections::BinaryHeap,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::Value;
use uuid::Uuid;

use crate::{CoreError, CoreResult, Library};

const MAX_WORKERS: usize = 24;
const TERMINAL_STATUSES: [&str; 3] = ["Completed", "Failed", "Cancelled"];

pub(crate) const LATEST_THUMBNAIL_JOBS: &str = "WITH latest_thumbnail_jobs AS (
    SELECT id,ROW_NUMBER() OVER (PARTITION BY asset_id ORDER BY updated_at DESC,created_at DESC,id DESC) current_rank
    FROM jobs WHERE kind='thumbnail')";

static WORKER: OnceLock<Result<Arc<ThumbnailQueue>, String>> = OnceLock::new();
static NEXT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct ThumbnailQueue {
    pending: Mutex<BinaryHeap<ThumbnailTask>>,
    changed: Condvar,
}

struct ThumbnailTask {
    library: Library,
    job_id: String,
    priority: i64,
    sequence: u64,
}

impl PartialEq for ThumbnailTask {
    fn eq(&self, other: &Self) -> bool { self.sequence == other.sequence }
}
impl Eq for ThumbnailTask {}
impl PartialOrd for ThumbnailTask {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> { Some(self.cmp(other)) }
}
impl Ord for ThumbnailTask {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        self.priority.cmp(&other.priority)
            .then_with(|| other.sequence.cmp(&self.sequence))
    }
}

pub(crate) fn start_worker(library: Library) -> CoreResult<()> {
    let queue = worker_queue()?;
    let pending = {
        let connection = library.connection()?;
        recover_abandoned_jobs(&connection)?;
        let mut statement = connection.prepare(
            "SELECT id,priority FROM jobs WHERE kind='thumbnail' AND status='Pending'
             ORDER BY priority DESC,created_at ASC",
        )?;
        statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
    };
    for (job_id, priority) in pending {
        queue.enqueue_blocking(new_task(library.clone(), job_id, priority))?;
    }
    Ok(())
}

pub(crate) fn enqueue_thumbnail(
    library: &Library,
    asset_id: &str,
    priority: i32,
) -> CoreResult<Value> {
    Ok(enqueue_thumbnails(library, &[asset_id.to_owned()], priority)?.remove(0))
}

fn active_job(connection: &Connection, asset_id: &str) -> CoreResult<Option<String>> {
    Ok(connection.query_row(
        "SELECT id FROM jobs WHERE asset_id=?1 AND kind='thumbnail'
         AND status IN ('Pending','Parsing','Rendering','Encoding','Cancelling')
         ORDER BY created_at,id LIMIT 1",
        [asset_id], |row| row.get(0),
    ).optional()?)
}

fn reserve_thumbnails(library: &Library, asset_ids: &[String], priority: i32) -> CoreResult<Vec<(String, bool)>> {
    let mut connection = library.connection()?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let reserved = asset_ids.iter().map(|id| reserve_thumbnail_on(&transaction, id, priority)).collect::<CoreResult<Vec<_>>>()?;
    transaction.commit()?;
    Ok(reserved)
}

#[cfg(test)]
fn reserve_thumbnail(library: &Library, asset_id: &str, priority: i32) -> CoreResult<(String, bool)> {
    Ok(reserve_thumbnails(library, &[asset_id.to_owned()], priority)?.remove(0))
}

fn reserve_thumbnail_on(connection: &Connection, asset_id: &str, priority: i32) -> CoreResult<(String, bool)> {
    let visible: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM assets WHERE id=?1 AND retired_format=0 AND visibility='normal')",
        [asset_id], |row| row.get(0),
    )?;
    if !visible { return Err(CoreError::AssetNotFound(asset_id.to_owned())); }
    if let Some(id) = active_job(connection, asset_id)? { return Ok((id, false)); }
    if crate::operations::is_asset_operation_active_on(connection, asset_id)? {
        return Err(CoreError::ThumbnailQueue("该资产正在执行文件操作，暂时不能生成缩略图".to_owned()));
    }
    let id = Uuid::new_v4().to_string();
    connection.execute(
        "INSERT INTO jobs(id,asset_id,kind,priority,status,progress,error_json,created_at,updated_at)
         VALUES (?1,?2,'thumbnail',?3,'Pending',0,NULL,?4,?4)",
        params![id, asset_id, priority, Utc::now().to_rfc3339()],
    )?;
    Ok((id, true))
}

fn recover_abandoned_jobs(connection: &Connection) -> CoreResult<()> {
    let active = connection.prepare(
        "SELECT id,status,claim_owner,updated_at FROM jobs WHERE kind='thumbnail'
         AND status IN ('Parsing','Rendering','Encoding','Cancelling')",
    )?.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<i64>>(2)?, row.get::<_, String>(3)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let legacy_cutoff = (Utc::now() - chrono::Duration::minutes(10)).to_rfc3339();
    for (id, status, owner, updated_at) in active {
        if crate::scan_queue::claim_owner_is_live(owner) || (owner.is_none() && updated_at >= legacy_cutoff) { continue; }
        let recovered = if status == "Cancelling" { "Cancelled" } else { "Pending" };
        connection.execute(
            "UPDATE jobs SET status=?2,claim_owner=NULL,progress=CASE WHEN ?2='Pending' THEN 0 ELSE progress END,updated_at=?3
             WHERE id=?1 AND status=?4 AND claim_owner IS ?5",
            params![id, recovered, Utc::now().to_rfc3339(), status, owner],
        )?;
    }
    Ok(())
}

pub(crate) fn enqueue_thumbnails(
    library: &Library,
    asset_ids: &[String],
    priority: i32,
) -> CoreResult<Vec<Value>> {
    enqueue_thumbnail_ids(library, asset_ids, priority)?.iter()
        .map(|id| get_job(library, id)).collect()
}

pub(crate) fn enqueue_thumbnail_ids(
    library: &Library,
    asset_ids: &[String],
    priority: i32,
) -> CoreResult<Vec<String>> {
    // Reservation already checks visibility and active operations atomically.
    // Do not deserialize the full asset and card manifest just to queue its ID.
    let reserved = reserve_thumbnails(library, asset_ids, priority)?;
    let tasks = reserved.iter().filter(|(_, created)| *created)
        .map(|(id, _)| new_task(library.clone(), id.clone(), i64::from(priority))).collect::<Vec<_>>();
    if !tasks.is_empty() {
        if let Err(error) = worker_queue().and_then(|queue| queue.try_enqueue_many(tasks).map_err(CoreError::ThumbnailQueue)) {
            for (id, created) in &reserved {
                if *created { update_terminal(library, id, "Failed", &error.to_string())?; }
            }
            return Err(error);
        }
    }
    Ok(reserved.into_iter().map(|(id, _)| id).collect())
}

pub(crate) fn cancel_job(library: &Library, job_id: &str) -> CoreResult<bool> {
    let now = Utc::now().to_rfc3339();
    let connection = library.connection()?;
    let changed = connection.execute(
        "UPDATE jobs SET status=CASE WHEN status='Pending' THEN 'Cancelled' ELSE 'Cancelling' END,updated_at=?1,
         error_json=json_object('message','Cancelled by user')
         WHERE id=?2 AND kind='thumbnail' AND status IN ('Pending','Parsing','Rendering','Encoding')",
        params![now, job_id],
    )?;
    if changed == 0 {
        let exists: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE id=?1)",
            [job_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(CoreError::JobNotFound(job_id.to_owned()));
        }
    }
    Ok(changed > 0)
}

pub(crate) fn retry_job(library: &Library, job_id: &str) -> CoreResult<Value> {
    retry_job_inner(library, job_id, false)
}

fn retry_job_inner(library: &Library, job_id: &str, failed_only: bool) -> CoreResult<Value> {
    let (id, priority, queued) = reserve_retry_expected(library, job_id, failed_only)?;
    if !queued {
        let mut job = get_job(library, &id)?;
        job["queued"] = Value::Bool(false);
        return Ok(job);
    }
    let task = new_task(library.clone(), id.clone(), priority);
    if let Err(error) = worker_queue().and_then(|queue| queue.try_enqueue_many(vec![task]).map_err(CoreError::ThumbnailQueue)) {
        update_terminal(library, &id, "Failed", &error.to_string())?;
        return Err(error);
    }
    let mut job = get_job(library, &id)?;
    job["queued"] = Value::Bool(true);
    Ok(job)
}

#[cfg(test)]
fn reserve_retry(library: &Library, job_id: &str) -> CoreResult<(String, i64, bool)> {
    reserve_retry_expected(library, job_id, false)
}

fn reserve_retry_expected(library: &Library, job_id: &str, failed_only: bool) -> CoreResult<(String, i64, bool)> {
    let mut connection = library.connection()?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let job: Option<(String, i64, String, String, String)> = {
        transaction
            .query_row(
                "SELECT asset_id,priority,status,created_at,updated_at FROM jobs WHERE id=?1 AND kind='thumbnail'",
                [job_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .optional()?
    };
    let Some((asset_id, priority, status, created_at, updated_at)) = job else {
        return Err(CoreError::JobNotFound(job_id.to_owned()));
    };
    if failed_only && status != "Failed" {
        return Err(CoreError::ThumbnailQueue("任务已不再处于失败状态，请刷新后重试".to_owned()));
    }
    if crate::operations::is_asset_operation_active_on(&transaction, &asset_id)? {
        return Err(CoreError::ThumbnailQueue(
            "该资产正在执行文件操作，暂时不能重试缩略图任务".to_owned(),
        ));
    }
    if let Some(id) = active_job(&transaction, &asset_id)? { return Ok((id, priority, false)); }
    if !matches!(status.as_str(), "Failed" | "Cancelled") {
        return Err(CoreError::ThumbnailQueue(format!(
            "只能重试 Failed 或 Cancelled 任务，当前状态为 {status}"
        )));
    }
    // A confirmed failure can become obsolete while a newer task completes.
    // Recheck under the reservation's write transaction, including direct retries.
    let newer: Option<(String, i64)> = transaction.query_row(
        "SELECT id,priority FROM jobs WHERE asset_id=?1 AND kind='thumbnail'
         AND (updated_at>?2 OR (updated_at=?2 AND created_at>?3)
              OR (updated_at=?2 AND created_at=?3 AND id>?4))
         ORDER BY updated_at DESC,created_at DESC,id DESC LIMIT 1",
        params![asset_id, updated_at, created_at, job_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    if let Some((id, priority)) = newer { return Ok((id, priority, false)); }
    let visible: bool = transaction.query_row(
        "SELECT EXISTS(SELECT 1 FROM assets WHERE id=?1 AND retired_format=0 AND visibility='normal')",
        [&asset_id], |row| row.get(0),
    )?;
    if !visible { return Err(CoreError::AssetNotFound(asset_id)); }
    transaction.execute(
        "UPDATE jobs SET status='Pending',progress=0,error_json=NULL,claim_owner=NULL,updated_at=?1 WHERE id=?2",
        params![Utc::now().to_rfc3339(), job_id],
    )?;
    transaction.commit()?;
    Ok((job_id.to_owned(), priority, true))
}

pub(crate) fn failed_thumbnail_job_ids(library: &Library) -> CoreResult<Vec<String>> {
    let connection = library.connection()?;
    let mut statement = connection.prepare(&format!("{LATEST_THUMBNAIL_JOBS}
        SELECT j.id FROM jobs j JOIN latest_thumbnail_jobs latest ON latest.id=j.id AND latest.current_rank=1
        JOIN assets a ON a.id=j.asset_id AND a.retired_format=0 AND a.visibility='normal'
        WHERE j.kind='thumbnail' AND j.status='Failed' ORDER BY j.created_at,j.id"))?;
    let rows = statement.query_map([], |row| row.get(0))?;
    rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
}

pub(crate) fn retry_failed_jobs(library: &Library, job_ids: &[String]) -> CoreResult<Value> {
    let (mut queued, mut skipped, mut failed) = (0, 0, 0);
    let mut seen = std::collections::HashSet::new();
    for id in job_ids {
        if !seen.insert(id) { continue; }
        match get_job(library, id) {
            Ok(job) if job["kind"] == "thumbnail" && job["status"] == "Failed" => {},
            _ => { skipped += 1; continue; }
        }
        match retry_job_inner(library, id, true) {
            Ok(job) if job["queued"] == true => queued += 1,
            Ok(_) => skipped += 1,
            Err(_) => failed += 1,
        }
    }
    Ok(serde_json::json!({"queued":queued,"skipped":skipped,"failed":failed}))
}

pub(crate) fn wait_for_job(
    library: &Library,
    job_id: &str,
    timeout: Duration,
) -> CoreResult<Value> {
    let deadline = Instant::now() + timeout;
    loop {
        let job = get_job(library, job_id)?;
        let status = job
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if TERMINAL_STATUSES.contains(&status) || Instant::now() >= deadline {
            return Ok(job);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn worker_queue() -> CoreResult<Arc<ThumbnailQueue>> {
    WORKER
        .get_or_init(|| {
            let queue = Arc::new(ThumbnailQueue {
                pending: Mutex::new(BinaryHeap::new()),
                changed: Condvar::new(),
            });
            for worker_id in 0..MAX_WORKERS {
                let worker_queue = Arc::clone(&queue);
                thread::Builder::new()
                    .name(format!("mmdbridge-thumbnail-worker-{worker_id:02}"))
                    .stack_size(8 * 1024 * 1024)
                    .spawn(move || worker_loop(worker_queue))
                    .map_err(|error| error.to_string())?;
            }
            Ok(queue)
        })
        .clone()
        .map_err(|error| CoreError::ThumbnailQueue(error.clone()))
}

fn new_task(library: Library, job_id: String, priority: i64) -> ThumbnailTask {
    ThumbnailTask {
        library,
        job_id,
        priority,
        sequence: NEXT_SEQUENCE.fetch_add(1, Ordering::Relaxed),
    }
}

impl ThumbnailQueue {
    fn try_enqueue_many(&self, tasks: Vec<ThumbnailTask>) -> Result<(), String> {
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| "缩略图队列锁不可用".to_owned())?;
        pending.extend(tasks);
        self.changed.notify_all();
        Ok(())
    }

    fn enqueue_blocking(&self, task: ThumbnailTask) -> CoreResult<()> {
        let mut pending = self.pending.lock().map_err(|_| CoreError::LockPoisoned)?;
        pending.push(task);
        self.changed.notify_one();
        Ok(())
    }
}

fn worker_loop(queue: Arc<ThumbnailQueue>) {
    loop {
        let task = {
            let Ok(pending) = queue.pending.lock() else {
                return;
            };
            let mut pending = match queue
                .changed
                .wait_while(pending, |pending| pending.is_empty())
            {
                Ok(pending) => pending,
                Err(_) => return,
            };
            let task = pending.pop().expect("nonempty thumbnail queue");
            queue.changed.notify_all();
            task
        };
        run_task(task);
    }
}

fn run_task(task: ThumbnailTask) {
    let job_id = task.job_id.clone();
    let library = task.library.clone();
    if !claim_job(&library, &job_id).unwrap_or(false) {
        return;
    }
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_claimed_task(task))).is_err() {
        let _ = update_terminal(&library, &job_id, "Failed", "缩略图工作线程发生异常");
    }
    let _ = acknowledge_cancellation(&library, &job_id);
}

fn run_claimed_task(task: ThumbnailTask) {
    let ThumbnailTask {
        library, job_id, ..
    } = task;
    let result = asset_id_for_job(&library, &job_id).and_then(|asset_id| {
        let asset = library.inspect_asset(&asset_id)?;
        let extension = std::path::Path::new(&asset.primary_source)
            .extension()
            .and_then(|extension| extension.to_str());
        if !extension
            .is_some_and(|extension| asset.asset_type.supports_thumbnail_extension(extension))
        {
            return Err(CoreError::ThumbnailRender(
                "当前队列渲染器支持 PMX 模型/场景、PMD 场景，以及配置了 Motion Preview Model 的 VMD/VPD 动作".to_owned(),
            ));
        }
        let mut snapshot_retries = 0;
        let mut database_retries = 0;
        loop {
            let mut progress_error = None;
            let mut result = library.create_card_with_thumbnail_progress(&asset_id, &mut |status, progress| {
                match update_progress(&library, &job_id, status, progress) {
                    Ok(true) => match is_cancelled(&library, &job_id) {
                        Ok(cancelled) => !cancelled,
                        Err(error) => { progress_error = Some(error); false }
                    },
                    Ok(false) => false,
                    Err(error) => { progress_error = Some(error); false }
                }
            });
            if let Some(error) = progress_error { result = Err(error); }
            if result.as_ref().is_err_and(|error| error.is_database_contention()) && database_retries < 2 {
                database_retries += 1;
                if is_cancelled(&library, &job_id)? { return Err(CoreError::ThumbnailCancelled); }
                thread::sleep(Duration::from_millis(100 * database_retries));
                continue;
            }
            if result.as_ref().is_err_and(|error| error.is_thumbnail_snapshot_change())
                && snapshot_retries == 0
            {
                snapshot_retries += 1;
                if !update_progress(&library, &job_id, "Parsing", 0.02)?
                    || is_cancelled(&library, &job_id)?
                {
                    return Err(CoreError::ThumbnailCancelled);
                }
                continue;
            }
            return result;
        }
    });
    finish_job(&library, &job_id, result.map(|_| ()))
}

fn finish_job(library: &Library, job_id: &str, result: CoreResult<()>) {
    match result {
        Ok(_) => {
            if is_cancelled(&library, &job_id).unwrap_or(true) {
                return;
            }
            let _ = update_progress(&library, &job_id, "Completed", 1.0);
        }
        Err(error) => {
            if !is_cancelled(&library, &job_id).unwrap_or(true) {
                let status = if matches!(error, CoreError::ThumbnailCancelled) { "Cancelled" } else { "Failed" };
                let code = match &error { CoreError::InvalidModelSource { code, .. } => Some(*code), _ => None };
                let details = serde_json::json!({"message":error.to_string(),"code":code,"recoverable":error.is_recoverable()});
                let _ = update_terminal_details(&library, &job_id, status, &details);
            }
        }
    }
}

fn update_progress(
    library: &Library,
    job_id: &str,
    status: &str,
    progress: f64,
) -> CoreResult<bool> {
    let now = Utc::now().to_rfc3339();
    let connection = library.connection()?;
    let progress = progress.clamp(0.0, 1.0);
    let current: Option<(String, f64, String)> = connection.query_row(
        "SELECT status,progress,updated_at FROM jobs WHERE id=?1 AND kind='thumbnail'
         AND status NOT IN ('Completed','Failed','Cancelled','Cancelling')",
        [job_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional()?;
    let Some((current_status, current_progress, updated_at)) = current else { return Ok(false); };
    // Stage permits poll cancellation every 100 ms. Waiting is not new
    // progress: avoid a durable SQLite write from every waiting worker. Coalesce
    // small same-stage updates to reduce contention with concurrent scans.
    let update_age_ms = chrono::DateTime::parse_from_rfc3339(&updated_at)
        .ok()
        .map(|updated| Utc::now().timestamp_millis().saturating_sub(updated.timestamp_millis()));
    let progress_was_recently_persisted = update_age_ms.is_some_and(|age| (0..200).contains(&age));
    if current_status == status && (current_progress == progress
        || (progress < 1.0 && progress_was_recently_persisted)) { return Ok(true); }
    let changed = connection.execute(
        "UPDATE jobs SET status=?1,progress=?2,updated_at=?3
         ,claim_owner=CASE WHEN ?1='Completed' THEN NULL ELSE claim_owner END
         WHERE id=?4 AND kind='thumbnail' AND status NOT IN ('Completed','Failed','Cancelled','Cancelling')",
        params![status, progress, now, job_id],
    )?;
    Ok(changed > 0)
}

fn claim_job(library: &Library, job_id: &str) -> CoreResult<bool> {
    let now = Utc::now().to_rfc3339();
    let connection = library.connection()?;
    let changed = connection.execute(
        "UPDATE jobs SET status='Parsing',progress=0.02,updated_at=?1,claim_owner=?3
         WHERE id=?2 AND kind='thumbnail' AND status='Pending'",
        params![now, job_id, i64::from(std::process::id())],
    )?;
    Ok(changed > 0)
}

fn update_terminal(library: &Library, job_id: &str, status: &str, message: &str) -> CoreResult<()> {
    update_terminal_details(library, job_id, status, &serde_json::json!({"message":message}))
}

fn update_terminal_details(library: &Library, job_id: &str, status: &str, details: &Value) -> CoreResult<()> {
    let now = Utc::now().to_rfc3339();
    let connection = library.connection()?;
    connection.execute(
        "UPDATE jobs SET status=?1,error_json=?2,updated_at=?3,claim_owner=NULL
         WHERE id=?4 AND status NOT IN ('Completed','Failed','Cancelled','Cancelling')",
        params![status, details.to_string(), now, job_id],
    )?;
    Ok(())
}

fn acknowledge_cancellation(library: &Library, job_id: &str) -> CoreResult<()> {
    library.connection()?.execute(
        "UPDATE jobs SET status='Cancelled',claim_owner=NULL,updated_at=?2
         WHERE id=?1 AND status='Cancelling' AND claim_owner=?3",
        params![job_id, Utc::now().to_rfc3339(), i64::from(std::process::id())],
    )?;
    Ok(())
}

fn is_cancelled(library: &Library, job_id: &str) -> CoreResult<bool> {
    let connection = library.connection()?;
    connection
        .query_row(
            "SELECT status IN ('Cancelled','Cancelling') FROM jobs WHERE id=?1",
            [job_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::JobNotFound(job_id.to_owned()))
}

fn asset_id_for_job(library: &Library, job_id: &str) -> CoreResult<String> {
    let connection = library.connection()?;
    connection
        .query_row(
            "SELECT asset_id FROM jobs WHERE id=?1 AND kind='thumbnail'",
            [job_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| CoreError::JobNotFound(job_id.to_owned()))
}

fn get_job(library: &Library, job_id: &str) -> CoreResult<Value> {
    let connection = library.connection()?;
    connection.query_row(
        "SELECT id,asset_id,kind,priority,status,progress,error_json,created_at,updated_at
         FROM jobs WHERE id=?1",
        [job_id],
        |row| {
            let error_json: Option<String> = row.get(6)?;
            Ok(serde_json::json!({
                "id":row.get::<_,String>(0)?, "asset_id":row.get::<_,Option<String>>(1)?,
                "kind":row.get::<_,String>(2)?, "priority":row.get::<_,i64>(3)?,
                "status":row.get::<_,String>(4)?, "progress":row.get::<_,f64>(5)?,
                "error":error_json.and_then(|value| serde_json::from_str::<Value>(&value).ok()),
                "created_at":row.get::<_,String>(7)?, "updated_at":row.get::<_,String>(8)?
            }))
        },
    ).optional()?
        .ok_or_else(|| CoreError::JobNotFound(job_id.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Barrier;

    fn seed(library: &Library) {
        library.connection().unwrap().execute_batch(
            "INSERT INTO roots(id,asset_type,path,path_key,display_name,created_at)
             VALUES ('r','model','/models','/models','Models','now');
             INSERT INTO assets(id,root_id,asset_type,name,primary_source,asset_directory,created_at,updated_at,last_seen_at)
             VALUES ('a','r','model','A','/models/a.pmx','/models','now','now','now'),
                    ('b','r','model','B','/models/b.pmx','/models','now','now','now'),
                    ('c','r','model','C','/models/c.pmx','/models','now','now','now');"
        ).unwrap();
    }

    #[test]
    fn latest_job_lookup_preserves_null_assets_ties_and_visibility() {
        let library = Library::in_memory().unwrap(); seed(&library);
        library.connection().unwrap().execute_batch(
            "INSERT INTO jobs(id,asset_id,kind,status,created_at,updated_at) VALUES
             ('a1','a','thumbnail','Failed','1','1'),
             ('a2','a','thumbnail','Completed','1','1'),
             ('null1',NULL,'thumbnail','Failed','1','1'),
             ('null2',NULL,'thumbnail','Completed','1','1'),
             ('hidden','b','thumbnail','Failed','1','1'),
             ('other','a','scan','Completed','1','1');
             UPDATE assets SET visibility='auxiliary' WHERE id='b';"
        ).unwrap();
        let jobs = library.list_jobs().unwrap();
        for (id, expected) in [("a1",false),("a2",true),("null1",false),("null2",true),("hidden",false),("other",true)] {
            assert_eq!(jobs.iter().find(|job| job["id"] == id).unwrap()["is_current"], expected, "{id}");
        }
    }

    #[test]
    fn compatibility_cancellation_is_terminal_without_counting_as_failure() {
        let library = Library::in_memory().unwrap(); seed(&library);
        let (id, _) = reserve_thumbnail(&library, "a", 0).unwrap();
        finish_job(&library, &id, Err(CoreError::ThumbnailCancelled));
        assert_eq!(get_job(&library, &id).unwrap()["status"], "Cancelled");
        let (next, created) = reserve_thumbnail(&library, "a", 0).unwrap();
        assert!(created); assert_ne!(id,next);
        finish_job(&library, &next, Err(CoreError::ThumbnailRender("invalid mesh".into())));
        assert_eq!(get_job(&library, &next).unwrap()["status"], "Failed");
    }

    #[test]
    fn residual_failure_snapshot_covers_all_assets_and_excludes_other_states() {
        let library = Library::in_memory().unwrap();
        seed(&library);
        let mut ids = Vec::new();
        for index in 0..105 {
            let asset_id = format!("failed-{index}");
            library.connection().unwrap().execute(
                "INSERT INTO assets(id,root_id,asset_type,name,primary_source,asset_directory,created_at,updated_at,last_seen_at)
                 VALUES (?1,'r','model',?1,?2,'/models','now','now','now')", params![asset_id,format!("/models/{asset_id}.pmx")],
            ).unwrap();
            let (id, _) = reserve_thumbnail(&library, &asset_id, 0).unwrap();
            update_terminal(&library, &id, "Failed", "fixture").unwrap();
            ids.push(id);
        }
        let (cancelled, _) = reserve_thumbnail(&library, "b", 0).unwrap();
        update_terminal(&library, &cancelled, "Cancelled", "fixture").unwrap();
        let (completed, _) = reserve_thumbnail(&library, "c", 0).unwrap();
        update_terminal(&library, &completed, "Completed", "").unwrap();
        let snapshot = failed_thumbnail_job_ids(&library).unwrap();
        assert_eq!(snapshot.len(), 105);
        assert!(!snapshot.contains(&cancelled));
        assert!(!snapshot.contains(&completed));
        // A task that changes state after confirmation must not be retried.
        library.connection().unwrap().execute("UPDATE jobs SET status='Cancelled' WHERE id=?1", [&ids[0]]).unwrap();
        assert!(reserve_retry_expected(&library, &ids[0], true).is_err());
        let result = retry_failed_jobs(&library, &[ids[0].clone(), cancelled, completed, "missing".into()]).unwrap();
        assert_eq!(result, serde_json::json!({"queued":0,"skipped":4,"failed":0}));
        assert_eq!(get_job(&library, &ids[0]).unwrap()["status"], "Cancelled");
    }

    #[test]
    fn residual_failure_history_and_confirmation_races_do_not_regenerate_recovered_assets() {
        let library = Library::in_memory().unwrap(); seed(&library);
        library.connection().unwrap().execute_batch(
            "INSERT INTO jobs(id,asset_id,kind,status,created_at,updated_at) VALUES
             ('old-a','a','thumbnail','Failed','1','1'),
             ('done-a','a','thumbnail','Completed','2','2'),
             ('old-b','b','thumbnail','Failed','1','1'),
             ('failed-b','b','thumbnail','Failed','2','2');"
        ).unwrap();
        assert_eq!(failed_thumbnail_job_ids(&library).unwrap(), vec!["failed-b"]);
        let listed = library.list_jobs().unwrap();
        assert_eq!(listed[0]["id"], "failed-b");
        assert_eq!(listed.iter().find(|job| job["id"] == "old-a").unwrap()["is_current"], false);
        assert_eq!(library.job_summary().unwrap()["Failed"], 3);
        let result = retry_failed_jobs(&library, &["old-a".into(),"old-b".into()]).unwrap();
        assert_eq!(result, serde_json::json!({"queued":0,"skipped":2,"failed":0}));
        // Completion after the failure snapshot was confirmed must win atomically.
        library.connection().unwrap().execute_batch(
            "INSERT INTO jobs(id,asset_id,kind,status,created_at,updated_at)
             VALUES ('done-b','b','thumbnail','Completed','3','3');"
        ).unwrap();
        assert_eq!(reserve_retry_expected(&library, "failed-b", true).unwrap(), ("done-b".into(),0,false));
        assert!(failed_thumbnail_job_ids(&library).unwrap().is_empty());
        let (id, _) = reserve_thumbnail(&library, "c", 0).unwrap();
        finish_job(&library, &id, Err(CoreError::InvalidModelSource { code:"ModelSourceTruncated",message:"restore source".into() }));
        let job = get_job(&library, &id).unwrap();
        assert_eq!(job["error"]["code"], "ModelSourceTruncated");
        assert_eq!(job["error"]["recoverable"], false);
    }

    #[test]
    fn concurrent_clients_reserve_one_thumbnail() {
        let directory = std::env::temp_dir().join(format!("mmdbridge-queue-{}", Uuid::new_v4()));
        let path = directory.join("library.sqlite3");
        let library = Library::open(&path).unwrap();
        seed(&library);
        let clients = (0..8).map(|_| Library::open(&path).unwrap()).collect::<Vec<_>>();
        let barrier = Arc::new(Barrier::new(clients.len()));
        let workers = clients.into_iter().map(|client| {
            let barrier = barrier.clone();
            thread::spawn(move || { barrier.wait(); reserve_thumbnail(&client, "a", 0).unwrap() })
        }).collect::<Vec<_>>();
        let reservations = workers.into_iter().map(|worker| worker.join().unwrap()).collect::<Vec<_>>();
        assert_eq!(reservations.iter().filter(|(_, created)| *created).count(), 1);
        assert_eq!(reservations.iter().map(|(id, _)| id).collect::<HashSet<_>>().len(), 1);
        drop(library);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn running_cancellation_holds_reservation_until_worker_acknowledges() {
        let library = Library::in_memory().unwrap();
        seed(&library);
        let (id, _) = reserve_thumbnail(&library, "a", 0).unwrap();
        assert!(claim_job(&library, &id).unwrap());
        let (writes, timestamp) = {
            let connection = library.connection().unwrap();
            (connection.total_changes(), connection.query_row(
                "SELECT updated_at FROM jobs WHERE id=?1", [&id], |row| row.get::<_, String>(0),
            ).unwrap())
        };
        for _ in 0..100 { assert!(update_progress(&library, &id, "Parsing", 0.02).unwrap()); }
        {
            let connection = library.connection().unwrap();
            assert_eq!(connection.total_changes(), writes);
            assert_eq!(connection.query_row("SELECT updated_at FROM jobs WHERE id=?1", [&id],
                |row| row.get::<_, String>(0)).unwrap(), timestamp);
        }
        assert!(cancel_job(&library, &id).unwrap());
        assert!(!update_progress(&library, &id, "Parsing", 0.02).unwrap());
        assert_eq!(get_job(&library, &id).unwrap()["status"], "Cancelling");
        run_task(new_task(library.clone(), id.clone(), 0));
        assert_eq!(get_job(&library, &id).unwrap()["status"], "Cancelling");
        assert!(!update_progress(&library, &id, "Completed", 1.0).unwrap());
        assert_eq!(reserve_thumbnail(&library, "a", 0).unwrap(), (id.clone(), false));
        assert!(!reserve_retry(&library, &id).unwrap().2);
        acknowledge_cancellation(&library, &id).unwrap();
        assert_eq!(get_job(&library, &id).unwrap()["status"], "Cancelled");
        assert!(reserve_retry(&library, &id).unwrap().2);
        assert_eq!(get_job(&library, &id).unwrap()["status"], "Pending");
    }

    #[test]
    fn pending_cancellation_never_starts_a_worker() {
        let library = Library::in_memory().unwrap();
        seed(&library);
        let (id, _) = reserve_thumbnail(&library, "a", 0).unwrap();
        assert!(cancel_job(&library, &id).unwrap());
        assert!(!claim_job(&library, &id).unwrap());
        assert_eq!(get_job(&library, &id).unwrap()["status"], "Cancelled");
    }

    #[test]
    fn retry_reuses_another_active_job_for_the_same_asset() {
        let library = Library::in_memory().unwrap();
        seed(&library);
        let (old, _) = reserve_thumbnail(&library, "a", 0).unwrap();
        update_terminal(&library, &old, "Failed", "fixture failure").unwrap();
        let (active, _) = reserve_thumbnail(&library, "a", 1).unwrap();
        let (id, _, queued) = reserve_retry(&library, &old).unwrap();
        assert_eq!(id, active);
        assert!(!queued);
        assert_eq!(get_job(&library, &old).unwrap()["status"], "Failed");
    }

    #[test]
    fn invalid_batch_rolls_back_all_new_reservations() {
        let library = Library::in_memory().unwrap();
        seed(&library);
        assert!(reserve_thumbnails(&library, &["a".to_owned(), "missing".to_owned()], 0).is_err());
        assert!(active_job(&library.connection().unwrap(), "a").unwrap().is_none());
        let reserved = reserve_thumbnails(&library, &["a".to_owned(), "a".to_owned(), "b".to_owned()], 0).unwrap();
        assert_eq!(reserved[0].0, reserved[1].0);
        assert_eq!(reserved.iter().filter(|(_, created)| *created).count(), 2);
        library.connection().unwrap().execute("UPDATE assets SET visibility='auxiliary' WHERE id='a'", []).unwrap();
        assert!(matches!(reserve_thumbnail(&library, "a", 0), Err(CoreError::AssetNotFound(_))));
    }

    #[test]
    fn restart_preserves_live_workers_and_recovers_dead_workers_immediately() {
        let library = Library::in_memory().unwrap();
        seed(&library);
        let (live, _) = reserve_thumbnail(&library, "a", 0).unwrap();
        let (dead, _) = reserve_thumbnail(&library, "b", 0).unwrap();
        let (cancelled, _) = reserve_thumbnail(&library, "c", 0).unwrap();
        let connection = library.connection().unwrap();
        connection.execute("UPDATE jobs SET status='Rendering',claim_owner=?2,updated_at='2000-01-01T00:00:00Z' WHERE id=?1",
            params![live, i64::from(std::process::id())]).unwrap();
        connection.execute("UPDATE jobs SET status='Rendering',claim_owner=2147483647 WHERE id=?1", [&dead]).unwrap();
        connection.execute("UPDATE jobs SET status='Cancelling',claim_owner=2147483647 WHERE id=?1", [&cancelled]).unwrap();
        recover_abandoned_jobs(&connection).unwrap();
        drop(connection);
        assert_eq!(get_job(&library, &live).unwrap()["status"], "Rendering");
        assert_eq!(get_job(&library, &dead).unwrap()["status"], "Pending");
        assert_eq!(get_job(&library, &cancelled).unwrap()["status"], "Cancelled");
    }
}
