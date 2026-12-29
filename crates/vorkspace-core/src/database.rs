//! A database is either created in full or opened as is.
use rusqlite::{Connection, OpenFlags};
use std::{fs::File, os::unix::fs::FileExt, path::Path, sync::LazyLock, time::Duration};

// SQLite application_id occupies bytes 68..72 (big endian). Set it before
// enabling WAL so we can reject files that aren't ours without creating any
// side files.
const SIGNATURE: i32 = 0x56534B0A;
const SCHEMA: &str = include_str!("store/schema.sql");

pub(crate) enum Access {
    Create,
    Existing,
    ReadOnly,
}

pub(crate) fn open(path: &Path, access: Access) -> Result<Connection, String> {
    if path == Path::new(":memory:") {
        let mut conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
        configure(&conn)?;
        initialize(&mut conn)?;
        return Ok(conn);
    }
    if matches!(access, Access::Create) && !path.try_exists().map_err(|e| e.to_string())? {
        create(path)?;
    }
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut header = [0; 72];
    if file.read_exact_at(&mut header, 0).is_err()
        || &header[..16] != b"SQLite format 3\0"
        || header[68..72] != SIGNATURE.to_be_bytes()
    {
        return Err(format!(
            "{} is not a Vorkspace database. The file is unchanged.",
            path.display()
        ));
    }
    let flags = if matches!(access, Access::ReadOnly) {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let conn = Connection::open_with_flags(path, flags).map_err(|e| e.to_string())?;
    configure(&conn)?;
    check_schema(&conn)?;
    Ok(conn)
}

/// sqlite_schema stores our CREATE statements without the trailing semicolon.
/// Check every required table, index, view and trigger against the sole DDL.
pub(super) fn check_schema(conn: &Connection) -> Result<(), String> {
    // Search only at statement starts. Opening a background reader used to
    // make SQLite scan the entire schema string once for every definition.
    // Each slice includes the rest of the script so a trigger can contain
    // semicolons. The byte immediately after the stored SQL must be its ';'.
    static STARTS: LazyLock<Vec<&str>> = LazyLock::new(|| {
        SCHEMA
            .match_indices("CREATE ")
            .map(|(start, _)| &SCHEMA[start..])
            .collect()
    });
    let mut query = conn
        .prepare("SELECT sql FROM main.sqlite_schema WHERE sql IS NOT NULL")
        .map_err(|e| e.to_string())?;
    let mut rows = query.query([]).map_err(|e| e.to_string())?;
    let mut found = 0;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let ddl = row
            .get_ref(0)
            .map_err(|e| e.to_string())?
            .as_str()
            .map_err(|e| e.to_string())?;
        if STARTS.iter().any(|source| {
            source
                .strip_prefix(ddl)
                .is_some_and(|rest| rest.starts_with(';'))
        }) {
            found += 1;
        }
    }
    if found != STARTS.len() {
        return Err("Required tables, indexes, views or history revision triggers are missing or damaged. The database was not modified.".into());
    }
    Ok(())
}

pub(crate) const SAVE_WAIT: Duration = Duration::from_secs(5);

fn configure(conn: &Connection) -> Result<(), String> {
    conn.busy_timeout(SAVE_WAIT).map_err(|e| e.to_string())?;
    conn.execute_batch("PRAGMA foreign_keys=ON;")
        .map_err(|e| e.to_string())
}

fn initialize(conn: &mut Connection) -> Result<(), String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
    tx.pragma_update(None, "application_id", SIGNATURE)
        .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

const INIT_PREFIX: &str = ".vorkspace-init-";
pub fn initialization_file(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .and_then(|n| n.strip_prefix(INIT_PREFIX))
        .is_some_and(|suffix| {
            let token = suffix.strip_suffix("-journal").unwrap_or(suffix);
            token.len() == 6 && token.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

// A crash during creation must never leave an empty file at the selected path.
// Close SQLite before publishing so there are no side files to rename.
fn create(path: &Path) -> Result<(), String> {
    let directory = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let file = tempfile::Builder::new()
        .prefix(INIT_PREFIX)
        .tempfile_in(directory)
        .map_err(|e| e.to_string())?
        .into_temp_path();
    let mut conn = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .map_err(|e| e.to_string())?;
    initialize(&mut conn)?;
    conn.execute_batch("PRAGMA journal_mode=WAL;")
        .map_err(|e| e.to_string())?;
    conn.close().map_err(|(_, e)| e.to_string())?;
    match file.persist_noclobber(path) {
        Ok(()) => Ok(()),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    #[test]
    fn require_exact_definitions_independent_of_order_and_extra_objects() {
        let conn = open(Path::new(":memory:"), Access::Create).unwrap();
        let index: String = conn
            .query_row(
                "SELECT sql FROM sqlite_schema WHERE name='local_submissions_session_idx'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        conn.execute_batch(
            "DROP INDEX local_submissions_session_idx;
             CREATE TABLE unrelated(note TEXT);
             CREATE INDEX local_submissions_session_idx ON local_submissions(session_id);",
        )
        .unwrap();
        assert!(check_schema(&conn).is_err());
        conn.execute_batch("DROP INDEX local_submissions_session_idx")
            .unwrap();
        conn.execute_batch(&index).unwrap();
        check_schema(&conn).unwrap();
    }

    #[test]
    fn foreign_store_is_refused_before_sqlite_can_touch_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE sessions(id TEXT); INSERT INTO sessions VALUES('preserve'); PRAGMA journal_mode=WAL;").unwrap();
        drop(conn);
        let before = std::fs::read(&path).unwrap();
        // Another creator can publish a file between existence check and rename.
        create(&path).unwrap();
        assert!(open(&path, Access::Existing).is_err());
        for attempt in [Store::open_vorkspace(&path), Store::read_vorkspace(&path)] {
            assert!(attempt
                .err()
                .unwrap()
                .contains("is not a Vorkspace database"));
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
