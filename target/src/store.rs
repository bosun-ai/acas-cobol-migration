//! Existing-store access and rollback-journal transactions across SQLite files.
use rusqlite::{
    Connection, OpenFlags,
    types::{Value as SqlValue, ValueRef},
};
use serde_json::{Map, Value};
use std::{fs, path::Path};

#[derive(Debug)]
pub struct Error {
    pub code: String,
    pub message: String,
}
impl Error {
    pub fn refusal(code: &str, message: &str) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
    pub fn validation() -> Self {
        Self::refusal("VALIDATION_ERROR", "")
    }
}
impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::refusal("STORE_ERROR", &error.to_string())
    }
}
impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::refusal("STORE_ERROR", &error.to_string())
    }
}
pub type Record = Map<String, Value>;

/// A request-scoped transaction; dropping an unfinished request rolls back all stores.
pub struct Stores {
    pub connection: Connection,
}
impl Stores {
    pub fn open(data: &Path, stores: &[(&str, bool)]) -> Result<Self, Error> {
        for (name, write) in stores {
            let path = data.join(format!("{name}.db"));
            let metadata = fs::metadata(&path)?;
            if !metadata.is_file() {
                return Err(Error::refusal("STORE_ERROR", "Not a store file"));
            }
            if *write {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if metadata.permissions().mode() & 0o222 == 0 {
                        return Err(Error::refusal("STORE_ERROR", "Store is read-only"));
                    }
                }
                fs::OpenOptions::new().write(true).open(&path)?;
            }
        }
        let (main, write) = stores[0];
        let flags = if write {
            OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            OpenFlags::SQLITE_OPEN_READ_ONLY
        };
        let connection = Connection::open_with_flags(
            data.join(format!("{main}.db")),
            flags | OpenFlags::SQLITE_OPEN_URI,
        )?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        for (name, writable) in &stores[1..] {
            let path = data.join(format!("{name}.db"));
            let escaped = path
                .to_string_lossy()
                .replace('%', "%25")
                .replace('?', "%3F")
                .replace('#', "%23");
            let uri = format!(
                "file:{escaped}?mode={}",
                if *writable { "rw" } else { "ro" }
            );
            connection.execute(&format!("ATTACH DATABASE ?1 AS {name}"), [uri])?;
        }
        for (index, (name, writable)) in stores.iter().enumerate() {
            let alias = if index == 0 { "main" } else { name };
            if *writable {
                connection.execute_batch(&format!(
                    "PRAGMA {alias}.journal_mode=DELETE; PRAGMA {alias}.synchronous=FULL;"
                ))?;
            }
        }
        connection.execute_batch("BEGIN")?;
        Ok(Self { connection })
    }
    pub fn finish(self) -> Result<(), Error> {
        self.connection.execute_batch("COMMIT")?;
        Ok(())
    }
}

/// Recover any hot journal before accepting requests, without creating absent stores.
pub fn recover(data: &Path) {
    if let Ok(entries) = fs::read_dir(data) {
        for entry in entries.flatten() {
            if entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "db")
                && let Ok(connection) =
                    Connection::open_with_flags(entry.path(), OpenFlags::SQLITE_OPEN_READ_WRITE)
            {
                let _ = connection.query_row("SELECT count(*) FROM sqlite_master", [], |row| {
                    row.get::<_, i64>(0)
                });
            }
        }
    }
}

pub fn rows(
    connection: &Connection,
    sql: &str,
    parameters: &[&dyn rusqlite::ToSql],
) -> Result<Vec<Record>, Error> {
    let mut statement = connection.prepare(sql)?;
    let names = statement
        .column_names()
        .iter()
        .map(|name| name.to_string())
        .collect::<Vec<_>>();
    let mut cursor = statement.query(parameters)?;
    let mut records = Vec::new();
    while let Some(row) = cursor.next()? {
        let mut record = Record::new();
        for (index, name) in names.iter().enumerate() {
            let value = match row.get_ref(index)? {
                ValueRef::Integer(number) => Value::from(number),
                ValueRef::Real(number) => Value::from(number),
                ValueRef::Text(text) => {
                    Value::from(String::from_utf8_lossy(text).trim_end().to_string())
                }
                _ => Value::Null,
            };
            record.insert(name.clone(), value);
        }
        records.push(record);
    }
    Ok(records)
}

pub fn insert(connection: &Connection, table: &str, record: &Record) -> Result<(), Error> {
    let columns = record.keys().cloned().collect::<Vec<_>>();
    let placeholders = vec!["?"; columns.len()].join(",");
    let values = record
        .values()
        .map(|value| match value {
            Value::Number(number) => SqlValue::Integer(number.as_i64().unwrap_or(0)),
            Value::String(text) => SqlValue::Text(text.clone()),
            _ => SqlValue::Null,
        })
        .collect::<Vec<_>>();
    connection.execute(
        &format!(
            "INSERT OR REPLACE INTO {table} ({}) VALUES ({placeholders})",
            columns.join(",")
        ),
        rusqlite::params_from_iter(values),
    )?;
    Ok(())
}
pub fn text<'a>(record: &'a Record, field: &str) -> &'a str {
    record.get(field).and_then(Value::as_str).unwrap_or("")
}
pub fn number(record: &Record, field: &str) -> i64 {
    record.get(field).and_then(Value::as_i64).unwrap_or(0)
}
