//! The storage error type.

use std::path::PathBuf;

/// Everything that can go wrong inside the storage layer.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    /// The user home directory cannot be determined, so managed
    /// application data has no location.
    #[error("the user home directory cannot be determined")]
    HomeUnknown,
    /// Managed application data could not be created.
    #[error("managed application data at {path} is unusable: {source}")]
    ManagedDir {
        /// The managed application data directory.
        path: PathBuf,
        /// The underlying filesystem error.
        source: std::io::Error,
    },
    /// The database file could not be opened or created.
    #[error("opening the database at {path} failed: {source}")]
    Open {
        /// The database file that was requested.
        path: PathBuf,
        /// The underlying SQLite failure.
        source: rusqlite::Error,
    },
    /// SQLite refused to switch the database into WAL journal mode.
    #[error("the database refused WAL journal mode (reported {mode:?})")]
    WalRefused {
        /// The journal mode SQLite reported instead.
        mode: String,
    },
    /// The pre-migration hook refused to let the run proceed.
    #[error("the pre-migration hook refused: {reason}")]
    HookRefused {
        /// Why the hook refused.
        reason: String,
    },
    /// The database holds applied migrations this build does not
    /// recognise as the start of its own list.
    #[error("applied migration history {applied:?} does not extend this build's known migrations")]
    HistoryMismatch {
        /// The applied versions, ascending, at the failure.
        applied: Vec<i64>,
    },
    /// The database was migrated past what this build can read, so
    /// opening it could corrupt it.
    #[error(
        "this build understands database schema versions up to {build}, but the database was migrated past what it can read and needs version {minimum} or newer; run a newer build, or restore the verified backup taken before that migration from {}",
        backups.display()
    )]
    BuildTooOld {
        /// The oldest schema version that may open the database.
        minimum: i64,
        /// The newest schema version this build knows.
        build: i64,
        /// The directory holding the verified pre-migration backups.
        backups: PathBuf,
    },
    /// A migration's SQL failed.
    #[error("migration {version} ({name}) failed: {source}")]
    Migration {
        /// The failing migration version.
        version: i64,
        /// The failing migration name.
        name: &'static str,
        /// The underlying SQLite failure.
        source: rusqlite::Error,
    },
    /// A migration left a foreign key reference dangling, so its
    /// transaction was refused rather than committed.
    #[error("migration {version} ({name}) left {table} row {rowid} referencing a missing parent")]
    ForeignKeyCheck {
        /// The refusing migration version.
        version: i64,
        /// The refusing migration name.
        name: &'static str,
        /// The child table holding the dangling reference.
        table: String,
        /// The child row holding the dangling reference.
        rowid: i64,
    },
    /// A SQLite statement failed outside a named operation.
    #[error("a SQLite operation failed: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// A timeline write or query carried invalid inputs.
    #[error("invalid timeline input: {reason}")]
    InvalidTimeline {
        /// Why the input was rejected.
        reason: String,
    },
    /// A backup bundle could not be read or written.
    #[error("backup I/O at {path:?} failed: {source}")]
    BackupIo {
        /// The path that failed.
        path: PathBuf,
        /// The underlying filesystem error.
        source: std::io::Error,
    },
    /// A restore committed its replacement set but could not remove
    /// staging or quarantine data.
    #[error("backup restore committed, but cleanup failed: {source}")]
    BackupRestoreCleanup {
        /// Cleanup failures do not make the committed live tree safe
        /// to roll back.
        #[source]
        source: Box<StorageError>,
    },
    /// A restore failed before commit and its rollback also failed.
    #[error("backup restore failed: {restore_error}; rollback also failed: {rollback_errors:?}")]
    BackupRestoreRollback {
        /// The error that began the rollback.
        #[source]
        restore_error: Box<StorageError>,
        /// Every rollback failure, in attempted order.
        rollback_errors: Vec<StorageError>,
    },
    /// A backup snapshot could not be opened.
    #[error("opening backup snapshot at {path:?} failed: {source}")]
    BackupOpen {
        /// The snapshot path.
        path: PathBuf,
        /// The underlying SQLite failure.
        source: rusqlite::Error,
    },
    /// A backup manifest or payload was invalid.
    #[error("invalid backup bundle: {reason}")]
    BackupInvalid {
        /// Why the bundle was rejected.
        reason: String,
    },
    /// A backup file hash did not match its manifest.
    #[error("backup hash mismatch for {path}: expected {expected}, got {actual}")]
    BackupHashMismatch {
        /// The manifest path entry.
        path: String,
        /// The hash recorded in the manifest.
        expected: String,
        /// The hash recomputed from disk.
        actual: String,
    },
    /// A backup file size did not match its manifest.
    #[error("backup size mismatch for {path}: expected {expected}, got {actual}")]
    BackupSizeMismatch {
        /// The manifest path entry.
        path: String,
        /// The size recorded in the manifest.
        expected: u64,
        /// The size read from disk.
        actual: u64,
    },
    /// A backup database failed integrity checks.
    #[error("backup database integrity check failed: {detail}")]
    BackupIntegrity {
        /// The integrity check output.
        detail: String,
    },
    /// A snapshot copy stopped or stalled before capturing a complete page set.
    #[error("backup snapshot did not complete: {reason}")]
    BackupIncomplete {
        /// Why the snapshot ended without a complete copy.
        reason: String,
    },
}

#[cfg(test)]
mod tests {
    use super::StorageError;

    #[test]
    fn home_unknown_renders_a_stable_message() {
        assert_eq!(
            StorageError::HomeUnknown.to_string(),
            "the user home directory cannot be determined"
        );
    }
}
