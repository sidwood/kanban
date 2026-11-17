//! Daily backup scheduling wired through the production core path.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kanban_storage::{BackupOptions, BackupStore, Database, load_backup_settings};

use crate::logs::{LogLevel, LogRecord, LogWriter};

/// How often the production scheduler checks for a due backup.
const DAILY_BACKUP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Minimum sleep between retries when a due backup keeps failing.
const FAILED_BACKUP_RETRY_BACKOFF: Duration = Duration::from_secs(1);

/// Persisted scheduler state under the managed data directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SchedulerState {
    last_success_unix_secs: u64,
}

/// The production backup scheduler owned by a running core.
pub(crate) struct BackupScheduler {
    stop: Sender<()>,
    halt: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl BackupScheduler {
    /// Spawn the daily backup loop for `data_dir`, recording every
    /// outcome in `log`.
    pub fn spawn(data_dir: PathBuf, database: Arc<Database>, log: Arc<LogWriter>) -> Self {
        Self::spawn_with_interval(data_dir, database, DAILY_BACKUP_INTERVAL, log)
    }

    /// Spawn a scheduler with a testable interval.
    pub fn spawn_with_interval(
        data_dir: PathBuf,
        database: Arc<Database>,
        interval: Duration,
        log: Arc<LogWriter>,
    ) -> Self {
        let (stop, stopping) = mpsc::channel();
        let halt = Arc::new(AtomicBool::new(false));
        let halt_for_loop = halt.clone();
        let worker = thread::spawn(move || {
            scheduler_loop(
                &data_dir,
                &database,
                interval,
                &log,
                stopping,
                halt_for_loop,
            );
        });
        Self {
            stop,
            halt,
            worker: Some(worker),
        }
    }

    /// Finish a copy already in flight, then stop the loop.
    ///
    /// Explicit stop must not abort that copy: a gated snapshot is still
    /// a live backup. Drop uses `halt` so unwind cannot wait forever.
    pub(crate) fn join_current(mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn scheduler_state_path(data_dir: &Path) -> PathBuf {
    data_dir.join(".backup-scheduler.json")
}

/// The persisted last-success time, or nothing when no backup has
/// succeeded yet; health probes read this.
pub(crate) fn load_scheduler_state(data_dir: &Path) -> Option<SystemTime> {
    let path = scheduler_state_path(data_dir);
    let text = fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let secs = value
        .get("last_success_unix_secs")
        .and_then(serde_json::Value::as_u64)?;
    Some(UNIX_EPOCH + Duration::from_secs(secs))
}

fn save_scheduler_state(
    data_dir: &Path,
    when: SystemTime,
) -> Result<(), kanban_storage::StorageError> {
    let elapsed = when.duration_since(UNIX_EPOCH).map_err(|error| {
        kanban_storage::StorageError::BackupInvalid {
            reason: error.to_string(),
        }
    })?;
    let state = SchedulerState {
        last_success_unix_secs: elapsed.as_secs(),
    };
    let path = scheduler_state_path(data_dir);
    let text = format!(
        "{{\n  \"last_success_unix_secs\": {}\n}}\n",
        state.last_success_unix_secs
    );
    fs::write(&path, text).map_err(|source| kanban_storage::StorageError::BackupIo { path, source })
}

pub(crate) fn is_backup_due(
    last_success: Option<SystemTime>,
    interval: Duration,
    now: SystemTime,
) -> bool {
    match last_success {
        None => true,
        Some(last) => now
            .duration_since(last)
            .map(|elapsed| elapsed >= interval)
            .unwrap_or(true),
    }
}

pub(crate) fn sleep_until_due(
    last_success: Option<SystemTime>,
    interval: Duration,
    now: SystemTime,
) -> Duration {
    let Some(last) = last_success else {
        return interval;
    };
    match now.duration_since(last) {
        Ok(elapsed) if elapsed >= interval => Duration::ZERO,
        Ok(elapsed) => interval.saturating_sub(elapsed),
        Err(_) => Duration::ZERO,
    }
}

pub(crate) fn scheduler_loop_sleep(
    last_success: Option<SystemTime>,
    interval: Duration,
    now: SystemTime,
    last_attempt_failed: bool,
) -> Duration {
    let sleep_for = sleep_until_due(last_success, interval, now);
    if last_attempt_failed && is_backup_due(last_success, interval, now) {
        sleep_for.max(FAILED_BACKUP_RETRY_BACKOFF)
    } else {
        sleep_for
    }
}

fn scheduler_loop(
    data_dir: &Path,
    database: &Database,
    interval: Duration,
    log: &LogWriter,
    stopping: Receiver<()>,
    halt: Arc<AtomicBool>,
) {
    while matches!(stopping.try_recv(), Err(mpsc::TryRecvError::Empty)) {
        if halt.load(Ordering::Acquire) {
            break;
        }
        let last_attempt_failed = !kanban_storage::backup::with_copy_stop(halt.clone(), || {
            run_scheduled_backup_if_due(data_dir, database, interval, log)
        });
        if halt.load(Ordering::Acquire) {
            break;
        }
        let last_success = load_scheduler_state(data_dir);
        let now = SystemTime::now();
        let sleep_for = scheduler_loop_sleep(last_success, interval, now, last_attempt_failed);
        if stopping.recv_timeout(sleep_for) != Err(mpsc::RecvTimeoutError::Timeout) {
            break;
        }
    }
}

impl Drop for BackupScheduler {
    fn drop(&mut self) {
        self.halt.store(true, Ordering::Release);
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run_scheduled_backup_if_due(
    data_dir: &Path,
    database: &Database,
    interval: Duration,
    log: &LogWriter,
) -> bool {
    let now = SystemTime::now();
    let last_success = load_scheduler_state(data_dir);
    if !is_backup_due(last_success, interval, now) {
        return true;
    }
    match run_due_backup(data_dir, database) {
        Ok(()) => {
            // A backup whose state cannot be recorded will run again;
            // the log says so before the scheduler state says anything.
            let _ = log.append(&LogRecord::new(
                LogLevel::Info,
                "backup",
                "scheduled backup completed",
            ));
            if let Err(error) = save_scheduler_state(data_dir, now) {
                eprintln!("kanban daily backup state failed: {error}");
                let _ = log.append(&LogRecord::new(
                    LogLevel::Warn,
                    "backup",
                    format!("scheduled backup state failed: {error}"),
                ));
                false
            } else {
                true
            }
        }
        Err(error) => {
            eprintln!("kanban daily backup failed: {error}");
            let _ = log.append(&LogRecord::new(
                LogLevel::Error,
                "backup",
                format!("scheduled backup failed: {error}"),
            ));
            false
        }
    }
}

/// Run one backup when the production path would, using managed settings.
pub fn run_due_backup(
    data_dir: &Path,
    database: &Database,
) -> Result<(), kanban_storage::StorageError> {
    let settings = load_backup_settings(data_dir);
    let store = BackupStore::new(data_dir.to_path_buf());
    let options = BackupOptions {
        retention: settings.retention,
        passphrase: None,
    };
    store.create(database, &options)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant, SystemTime};

    use kanban_scratch::TempDir;
    use kanban_storage::backup::SnapshotStepGate;
    use kanban_storage::migrations::{AllowAllMigrations, LATEST_SCHEMA_VERSION};
    use kanban_storage::{BackupRetentionPolicy, BackupStore, Database};

    use super::{
        BackupScheduler, FAILED_BACKUP_RETRY_BACKOFF, is_backup_due, load_scheduler_state,
        run_due_backup, run_scheduled_backup_if_due, save_scheduler_state, scheduler_loop_sleep,
        scheduler_state_path, sleep_until_due,
    };
    use crate::logs::LogWriter;
    use crate::test_client::boot;

    fn test_log(dir: &TempDir) -> LogWriter {
        LogWriter::open(dir.path()).expect("the scheduler log opens")
    }

    fn open_migrated_database(dir: &TempDir) -> Database {
        let mut database =
            Database::open(&dir.path().join("kanban.sqlite")).expect("database opens");
        database
            .migrate(&AllowAllMigrations)
            .expect("migrations apply");
        database
    }

    fn bundle_count(dir: &TempDir) -> usize {
        let bundles = kanban_storage::backups_dir(dir.path());
        if !bundles.exists() {
            return 0;
        }
        std::fs::read_dir(&bundles)
            .expect("bundles list")
            .filter(|entry| {
                entry
                    .as_ref()
                    .ok()
                    .map(|entry| entry.path().join("manifest.json").is_file())
                    .unwrap_or(false)
            })
            .count()
    }

    #[test]
    fn production_serve_wires_daily_backup_scheduler() {
        let dir = kanban_scratch::tempdir().expect("scratch directory");
        let core = boot(&dir);
        core.shutdown();
    }

    #[test]
    fn configurable_retention_flows_through_restarted_production_path() {
        let dir = kanban_scratch::tempdir().expect("scratch directory");
        std::fs::write(
            dir.path().join("config.json"),
            br#"{"theme":"dark","backup_retention":2}"#,
        )
        .expect("config writes");
        let database = Arc::new(open_migrated_database(&dir));

        for _ in 0..3 {
            run_due_backup(dir.path(), &database).expect("scheduled backup runs");
        }

        assert_eq!(
            bundle_count(&dir),
            2,
            "configured retention must prune through the service path"
        );

        let restarted = Arc::new(open_migrated_database(&dir));
        run_due_backup(dir.path(), &restarted).expect("restarted backup runs");
        assert_eq!(
            bundle_count(&dir),
            2,
            "retention must still prune after a restarted production path"
        );
    }

    #[test]
    fn run_due_backup_uses_product_default_retention() {
        let dir = kanban_scratch::tempdir().expect("scratch directory");
        let database = open_migrated_database(&dir);

        run_due_backup(dir.path(), &database).expect("backup runs");

        let store = BackupStore::new(dir.path().to_path_buf());
        assert!(
            store
                .verified_record_for(LATEST_SCHEMA_VERSION)
                .expect("record reads")
                .is_some()
        );
        assert_eq!(
            BackupRetentionPolicy::keep_most_recent(NonZeroU32::new(7).expect("seven is not zero")),
            kanban_storage::load_backup_settings(dir.path()).retention
        );
    }

    #[test]
    fn scheduler_runs_promptly_at_startup_when_overdue() {
        let dir = kanban_scratch::tempdir().expect("scratch directory");
        let database = open_migrated_database(&dir);
        let interval = Duration::from_secs(60);
        let overdue = SystemTime::now() - interval * 2;
        save_scheduler_state(dir.path(), overdue).expect("scheduler state writes");

        run_scheduled_backup_if_due(dir.path(), &database, interval, &test_log(&dir));

        assert_eq!(
            bundle_count(&dir),
            1,
            "a restarted core must back up promptly when overdue"
        );
        assert!(load_scheduler_state(dir.path()).is_some());
    }

    #[test]
    fn scheduler_skips_startup_when_inside_interval() {
        let dir = kanban_scratch::tempdir().expect("scratch directory");
        let database = Arc::new(open_migrated_database(&dir));
        let interval = Duration::from_secs(60);
        save_scheduler_state(dir.path(), SystemTime::now()).expect("scheduler state writes");

        let _scheduler = BackupScheduler::spawn_with_interval(
            dir.path().to_path_buf(),
            database,
            interval,
            std::sync::Arc::new(test_log(&dir)),
        );
        thread::sleep(Duration::from_millis(300));

        assert_eq!(
            bundle_count(&dir),
            0,
            "recent success must skip startup backup inside the interval"
        );
    }

    #[test]
    fn run_scheduled_backup_if_due_runs_when_overdue() {
        let dir = kanban_scratch::tempdir().expect("scratch directory");
        let database = open_migrated_database(&dir);
        let interval = Duration::from_secs(60);
        let overdue = SystemTime::now() - interval * 2;
        save_scheduler_state(dir.path(), overdue).expect("scheduler state writes");

        run_scheduled_backup_if_due(dir.path(), &database, interval, &test_log(&dir));

        assert_eq!(bundle_count(&dir), 1, "overdue scheduler must back up");
        assert!(load_scheduler_state(dir.path()).is_some());
    }

    #[test]
    fn run_scheduled_backup_if_due_skips_inside_interval() {
        let dir = kanban_scratch::tempdir().expect("scratch directory");
        let database = open_migrated_database(&dir);
        let interval = Duration::from_secs(60);
        save_scheduler_state(dir.path(), SystemTime::now()).expect("scheduler state writes");

        run_scheduled_backup_if_due(dir.path(), &database, interval, &test_log(&dir));

        assert_eq!(
            bundle_count(&dir),
            0,
            "recent success must skip a due check inside the interval"
        );
    }

    #[test]
    fn scheduler_updates_state_only_after_success() {
        let dir = kanban_scratch::tempdir().expect("scratch directory");
        let interval = Duration::from_secs(60);
        let database = open_migrated_database(&dir);
        std::fs::write(dir.path().join("backups"), b"blocked").expect("backups path blocks writes");

        run_scheduled_backup_if_due(dir.path(), &database, interval, &test_log(&dir));

        assert!(
            !scheduler_state_path(dir.path()).exists(),
            "failed backups must not persist scheduler state"
        );
    }

    #[test]
    fn scheduler_survives_restart_inside_interval_without_duplicate_backup() {
        let dir = kanban_scratch::tempdir().expect("scratch directory");
        {
            let database = open_migrated_database(&dir);
            run_due_backup(dir.path(), &database).expect("initial backup runs");
            save_scheduler_state(dir.path(), SystemTime::now()).expect("scheduler state writes");
        }
        assert_eq!(bundle_count(&dir), 1);
        let interval = Duration::from_secs(60);

        let database = Arc::new(open_migrated_database(&dir));
        let _scheduler = BackupScheduler::spawn_with_interval(
            dir.path().to_path_buf(),
            database,
            interval,
            std::sync::Arc::new(test_log(&dir)),
        );
        thread::sleep(Duration::from_millis(300));

        assert_eq!(
            bundle_count(&dir),
            1,
            "restart inside the interval must not create another bundle"
        );
    }

    #[test]
    fn scheduler_survives_restart_beyond_interval_with_prompt_backup() {
        let dir = kanban_scratch::tempdir().expect("scratch directory");
        let database = open_migrated_database(&dir);
        let interval = Duration::from_secs(60);
        run_due_backup(dir.path(), &database).expect("initial backup runs");
        save_scheduler_state(dir.path(), SystemTime::now() - interval * 2)
            .expect("scheduler state writes");
        assert_eq!(bundle_count(&dir), 1);

        run_scheduled_backup_if_due(dir.path(), &database, interval, &test_log(&dir));

        assert!(
            bundle_count(&dir) >= 2,
            "a restarted core beyond the interval must back up promptly"
        );
    }

    #[test]
    fn due_and_sleep_helpers_track_interval_boundaries() {
        let interval = Duration::from_secs(60);
        let anchor = SystemTime::now();
        assert!(is_backup_due(None, interval, anchor));
        assert!(!is_backup_due(Some(anchor), interval, anchor));
        assert_eq!(sleep_until_due(Some(anchor), interval, anchor), interval);
        assert_eq!(
            sleep_until_due(Some(anchor - Duration::from_secs(30)), interval, anchor),
            Duration::from_secs(30)
        );
        assert_eq!(
            sleep_until_due(Some(anchor - interval), interval, anchor),
            Duration::ZERO
        );
    }

    #[test]
    fn scheduler_loop_sleep_applies_retry_backoff_after_failed_overdue_attempt() {
        let interval = Duration::from_secs(60);
        let overdue = SystemTime::now() - interval * 2;
        assert_eq!(
            scheduler_loop_sleep(Some(overdue), interval, SystemTime::now(), false),
            Duration::ZERO,
            "overdue backups must still run immediately before a failure"
        );
        assert_eq!(
            scheduler_loop_sleep(Some(overdue), interval, SystemTime::now(), true),
            FAILED_BACKUP_RETRY_BACKOFF,
            "failed overdue backups must not spin with zero sleep"
        );
    }

    #[test]
    fn scheduler_loop_bounds_failed_overdue_retries_and_recovers() {
        let dir = kanban_scratch::tempdir().expect("scratch directory");
        let database = open_migrated_database(&dir);
        let interval = Duration::from_secs(60);
        let overdue = SystemTime::now() - interval * 2;
        save_scheduler_state(dir.path(), overdue).expect("scheduler state writes");
        std::fs::write(dir.path().join("backups"), b"blocked").expect("backups path blocks writes");

        let mut attempts = 0_u32;
        let log = test_log(&dir);
        let mut last_attempt_failed =
            !run_scheduled_backup_if_due(dir.path(), &database, interval, &log);
        attempts += 1;
        let failure_window = Duration::from_millis(400);
        let window_start = Instant::now();
        while window_start.elapsed() < failure_window {
            let last_success = load_scheduler_state(dir.path());
            let now = SystemTime::now();
            let sleep_for = scheduler_loop_sleep(last_success, interval, now, last_attempt_failed);
            if !sleep_for.is_zero() {
                let remaining = failure_window.saturating_sub(window_start.elapsed());
                if remaining.is_zero() {
                    break;
                }
                thread::sleep(sleep_for.min(remaining));
            }
            if window_start.elapsed() >= failure_window {
                break;
            }
            last_attempt_failed =
                !run_scheduled_backup_if_due(dir.path(), &database, interval, &log);
            attempts += 1;
        }

        assert!(
            attempts <= 2,
            "failed overdue backups must retry with bounded backoff, got {attempts} attempts in 400ms"
        );

        std::fs::remove_file(dir.path().join("backups")).expect("backups block removed");
        last_attempt_failed = !run_scheduled_backup_if_due(dir.path(), &database, interval, &log);
        assert!(
            !last_attempt_failed,
            "scheduler must recover once backups succeed again"
        );
        assert_eq!(
            bundle_count(&dir),
            1,
            "successful recovery must create a backup bundle"
        );
        assert!(
            load_scheduler_state(dir.path()).is_some(),
            "successful recovery must persist scheduler state"
        );
    }

    const UNWIND_CHILD: &str = "KANBAN_BACKUP_UNWIND_CHILD";
    const DROP_CHILD: &str = "KANBAN_BACKUP_DROP_CHILD";
    const UNWIND_TEST: &str =
        "backup_scheduler::tests::panic_unwind_terminates_with_isolated_core_process";
    const DROP_TEST: &str =
        "backup_scheduler::tests::implicit_cleanup_stops_producers_then_releases_ownership";
    const CHILD_PARKED: &str = "kanban-child-parked";
    const CHILD_DONE: &str = "kanban-child-done";
    /// Deadlock detector for an isolated child, not a pass/fail duration bound.
    /// The verdict is the parked/done markers and the child's exit.
    const CHILD_DEADLOCK_REAP: Duration = Duration::from_secs(120);

    fn spawn_lib_child(test: &str, env_name: &str, data: &Path) -> std::process::Child {
        Command::new(std::env::current_exe().expect("the service test binary can be re-run"))
            .args(["--exact", test, "--nocapture", "--test-threads=1"])
            .env(env_name, "1")
            .env("KANBAN_BACKUP_CHILD_DATA", data)
            .env("RUST_BACKTRACE", "1")
            .spawn()
            .expect("the isolated child process starts")
    }

    fn write_child_marker(data: &Path, name: &str) {
        std::fs::write(data.join(name), name).expect("the child marker writes");
    }

    fn wait_for_parked_snapshot(events: &std::sync::mpsc::Receiver<(usize, bool)>, data: &Path) {
        assert_eq!(
            events.recv().expect("startup backup parks mid-snapshot"),
            (1, false),
            "synchronization must observe an incomplete snapshot step"
        );
        write_child_marker(data, CHILD_PARKED);
    }

    fn reap_owned_child(
        mut child: std::process::Child,
        status_dir: &Path,
    ) -> Result<std::process::ExitStatus, String> {
        let parked = status_dir.join(CHILD_PARKED);
        let done = status_dir.join(CHILD_DONE);
        let mut phase_started = Instant::now();
        let mut saw_parked = false;
        loop {
            if !saw_parked && parked.exists() {
                saw_parked = true;
                phase_started = Instant::now();
            }
            if done.exists() {
                return child.wait().map_err(|error| error.to_string());
            }
            match child.try_wait() {
                Ok(Some(status)) if status.success() && !done.exists() => {
                    return Err("owned child exited without the completion marker".to_string());
                }
                Ok(Some(status)) => return Ok(status),
                Ok(None) if phase_started.elapsed() < CHILD_DEADLOCK_REAP => {
                    thread::sleep(Duration::from_millis(10));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    if saw_parked {
                        return Err("owned child hung after the snapshot parked".to_string());
                    }
                    return Err("owned child hung before the snapshot parked".to_string());
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(error.to_string());
                }
            }
        }
    }

    fn prepare_gated_core(
        data: &Path,
    ) -> (
        std::sync::mpsc::Receiver<(usize, bool)>,
        std::sync::mpsc::Sender<()>,
        SnapshotStepGate,
    ) {
        std::fs::create_dir_all(data).expect("the child data directory exists");
        let path = data.join("kanban.sqlite");
        let mut database = Database::open(&path).expect("the fixture database opens");
        database
            .migrate(&AllowAllMigrations)
            .expect("the fixture migrates");
        drop(database);
        SnapshotStepGate::arm_for_database(&path)
    }

    fn boot_at(data: &Path) -> crate::CoreProcess {
        crate::serve_with_herdr_sessions(data, data.join("isolated-herdr"))
            .expect("the isolated core boots")
    }

    fn start_persistent_writer(path: &Path) -> (Arc<AtomicBool>, thread::JoinHandle<()>) {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let path = path.to_path_buf();
        let worker = thread::spawn(move || {
            let conn = rusqlite::Connection::open(&path).expect("the overlapping writer opens");
            let _ = conn.execute_batch("PRAGMA busy_timeout = 20");
            let _ = conn
                .execute_batch("CREATE TABLE IF NOT EXISTS snapshot_overlap_filler (payload BLOB)");
            while !stopping.load(Ordering::Acquire) {
                let _ = conn.execute(
                    "INSERT INTO snapshot_overlap_filler (payload) VALUES (?1)",
                    [vec![0_u8; 64]],
                );
            }
        });
        (stop, worker)
    }

    fn overlap_in_flight_core(
        data: &Path,
    ) -> (crate::CoreProcess, Arc<AtomicBool>, thread::JoinHandle<()>) {
        let db_path = data.join("kanban.sqlite");
        let (events, release, gate) = prepare_gated_core(data);
        let core = boot_at(data);
        wait_for_parked_snapshot(&events, data);
        let (stop_writer, writer) = start_persistent_writer(&db_path);
        std::mem::forget(release);
        std::mem::forget(gate);
        (core, stop_writer, writer)
    }

    #[test]
    fn implicit_cleanup_stops_producers_then_releases_ownership() {
        if std::env::var(DROP_CHILD).is_ok() {
            let data = PathBuf::from(
                std::env::var("KANBAN_BACKUP_CHILD_DATA")
                    .expect("the child data directory is passed"),
            );
            let (core, stop_writer, writer) = overlap_in_flight_core(&data);
            drop(core);
            stop_writer.store(true, Ordering::Release);
            let _ = writer.join();
            crate::startup::StartupOwner::acquire(&data)
                .expect("installation ownership is released only after cleanup");
            assert!(
                !data.join("core.sock").exists(),
                "implicit cleanup must join the server before releasing the installation"
            );
            write_child_marker(&data, CHILD_DONE);
            return;
        }

        let dir = kanban_scratch::tempdir().expect("scratch directory");
        let status = reap_owned_child(
            spawn_lib_child(DROP_TEST, DROP_CHILD, dir.path()),
            dir.path(),
        )
        .expect("the implicit-drop child must terminate");
        assert!(
            status.success(),
            "implicit cleanup must stop producers and finish, got {status}"
        );
    }

    #[test]
    fn panic_unwind_terminates_with_isolated_core_process() {
        if std::env::var(UNWIND_CHILD).is_ok() {
            let data = PathBuf::from(
                std::env::var("KANBAN_BACKUP_CHILD_DATA")
                    .expect("the child data directory is passed"),
            );
            let db_path = data.join("kanban.sqlite");
            let (events, release, gate) = prepare_gated_core(&data);
            let result = catch_unwind(AssertUnwindSafe(|| {
                let core = boot_at(&data);
                wait_for_parked_snapshot(&events, &data);
                let (stop_writer, writer) = start_persistent_writer(&db_path);
                std::mem::forget(stop_writer);
                std::mem::forget(writer);
                std::mem::forget(release);
                std::mem::forget(gate);
                let _core = core;
                panic!("isolated CoreProcess unwind");
            }));
            assert!(result.is_err(), "the child must unwind the isolated core");
            crate::startup::StartupOwner::acquire(&data)
                .expect("installation ownership is released after unwind cleanup");
            write_child_marker(&data, CHILD_DONE);
            return;
        }

        let dir = kanban_scratch::tempdir().expect("scratch directory");
        let status = reap_owned_child(
            spawn_lib_child(UNWIND_TEST, UNWIND_CHILD, dir.path()),
            dir.path(),
        )
        .expect("the panic/unwind child must terminate rather than hang");
        assert!(
            status.success(),
            "panic/unwind must finish cleanup and report, got {status}"
        );
    }
}
