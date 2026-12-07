//! Shared request-local SQLite access, refusal mapping and operator sessions.
use axum::{
    Json,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use rusqlite::{
    Connection, OpenFlags, params_from_iter,
    types::{Value as SqlValue, ValueRef},
};
use serde_json::{Map, Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

pub type Record = Map<String, Value>;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct Error {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
}
impl Error {
    pub fn refusal(code: &str, message: &str) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: code.into(),
            message: message.into(),
        }
    }
    pub fn validation(message: &str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: "VALIDATION_ERROR".into(),
            message: message.into(),
        }
    }
    pub fn store(message: impl ToString) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: "STORE_ERROR".into(),
            message: message.to_string(),
        }
    }
}
impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::store(error)
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({"error":{"code":self.code,"message":self.message}})),
        )
            .into_response()
    }
}

/// Keep framework-level path/query decoding failures in the contract's JSON refusal shape.
pub async fn normalize_rejection(response: Response) -> Response {
    if matches!(
        response.status(),
        StatusCode::BAD_REQUEST
            | StatusCode::UNPROCESSABLE_ENTITY
            | StatusCode::UNSUPPORTED_MEDIA_TYPE
    ) && !response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("application/json"))
    {
        return Error::validation("Malformed request").into_response();
    }
    response
}

pub struct AppState {
    pub data: PathBuf,
    /// Availability of the transient report sort; no customer data is cached.
    pub report_sort_available: std::sync::atomic::AtomicBool,
    operator: Mutex<Option<String>>,
}
impl AppState {
    /// Enter stock, retaining first-use defaults even when the selected operation refuses.
    pub fn stock<T>(
        &self,
        headers: &HeaderMap,
        operation: impl FnOnce(&Connection, &Record) -> Result<T>,
    ) -> Result<T> {
        self.stock_request(headers, true, operation)
    }

    /// Enquiries initialize required default rows without advancing menu file-status metadata.
    pub fn stock_enquiry<T>(
        &self,
        headers: &HeaderMap,
        operation: impl FnOnce(&Connection, &Record) -> Result<T>,
    ) -> Result<T> {
        self.stock_request(headers, false, operation)
    }

    fn stock_request<T>(
        &self,
        headers: &HeaderMap,
        menu: bool,
        operation: impl FnOnce(&Connection, &Record) -> Result<T>,
    ) -> Result<T> {
        self.sales(headers, |connection, system| {
            let analysis_status = integer(system, "file_status__15");
            let value_status = integer(system, "file_status__13");
            crate::defaults::ensure_stock_defaults(connection, &self.data, system)?;
            let system = one(connection, "SELECT * FROM system WHERE slot=1", &[])?
                .ok_or_else(system_setup)?;
            let answer = operation(connection, &system);
            let abandoned = answer.as_ref().err().is_some_and(|error| {
                matches!(
                    error.code.as_str(),
                    "ST005"
                        | "ST104"
                        | "ST105"
                        | "ST106"
                        | "ST112"
                        | "ST201"
                        | "ST202"
                        | "ST301"
                        | "ST304"
                        | "ST305"
                        | "ST306"
                        | "ST307"
                        | "ST308"
                        | "STORE_ERROR"
                )
            });
            if !menu || abandoned {
                connection.execute(
                    "UPDATE system SET file_status__15=?1,file_status__13=?2 WHERE slot=1",
                    [analysis_status, value_status],
                )?;
            }
            answer
        })
        .map_err(|error| match error.code.as_str() {
            "SYSTEM_FILE_IN_USE" => Error::refusal(
                "ST004",
                "ST004 Problem with opening system file. Hit return to clear",
            ),
            "SYSTEM_SET_UP" => Error::refusal(
                "SYSTEM_SET_UP",
                "Stock (3.01.19)      ACAS System Setup Routine - Level 1",
            ),
            _ => error,
        })
    }

    pub fn new(data: PathBuf) -> Self {
        Self {
            data,
            report_sort_available: std::sync::atomic::AtomicBool::new(true),
            operator: Mutex::new(None),
        }
    }

    /// Serialize operations and retain only the menu's operator hold, never a database connection.
    pub fn sales<T>(
        &self,
        headers: &HeaderMap,
        operation: impl FnOnce(&Connection, &Record) -> Result<T>,
    ) -> Result<T> {
        let operator = headers
            .get("operator")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("a");
        if !matches!(operator, "a" | "b") {
            return Err(Error::validation("Operator must be a or b"));
        }
        let stays = match headers
            .get("operator-stays")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("false")
        {
            "true" => true,
            "false" => false,
            _ => return Err(Error::validation("Operator-Stays must be true or false")),
        };
        let mut held = self
            .operator
            .lock()
            .map_err(|_| Error::store("Operator lock unavailable"))?;
        if held.as_deref().is_some_and(|owner| owner != operator) {
            return Err(system_in_use());
        }
        // Leaving the menu releases the hold even if this request encounters a store fault.
        if !stays {
            *held = None;
        }
        let path = self.data.join("system.db");
        if !path.is_file() {
            return Err(system_setup());
        }
        require_store(&path, true).map_err(|_| system_in_use())?;
        let connection = open(&path, true).map_err(|_| system_in_use())?;
        let system =
            one(&connection, "SELECT * FROM system WHERE slot=1", &[])?.ok_or_else(system_setup)?;
        if integer(&system, "cyclea") == 0 {
            return Err(system_setup());
        }
        if integer(&system, "level_3") != 1 {
            return Err(Error::refusal(
                "T-001",
                "T-001 **Unauthorised Usage Aborting** / S-015 Press Return To Continue",
            ));
        }
        *held = Some(operator.into());
        let answer = operation(&connection, &system);
        if !stays {
            *held = None;
        }
        answer
    }
}

pub fn system_in_use() -> Error {
    Error::refusal(
        "SYSTEM_FILE_IN_USE",
        "Problem with opening system file. Hit return to clear",
    )
}
pub fn system_setup() -> Error {
    Error::refusal(
        "SYSTEM_SET_UP",
        "Sales (3.01.18)      ACAS System Setup Routine - Level 1",
    )
}

/// Read existing stores at startup so hot rollback journals are recovered before serving.
pub fn recover(data: &Path) {
    if let Ok(entries) = std::fs::read_dir(data) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|extension| extension == "db")
                && let Ok(connection) = open(&path, true).or_else(|_| open(&path, false))
            {
                let _ = connection.query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
                    row.get::<_, i64>(0)
                });
            }
        }
    }
}

pub fn require_store(path: &Path, write: bool) -> Result<()> {
    let metadata = std::fs::metadata(path).map_err(Error::store)?;
    if !metadata.is_file() {
        return Err(Error::store("Store is not a file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode();
        if mode & 0o444 == 0 || (write && mode & 0o222 == 0) {
            return Err(Error::store("Store access denied"));
        }
    }
    Ok(())
}
pub fn open(path: &Path, write: bool) -> Result<Connection> {
    require_store(path, write)?;
    let flags = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let connection = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_URI)?;
    connection.busy_timeout(Duration::from_secs(2))?;
    if write {
        connection.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;")?;
    }
    Ok(connection)
}

/// Attach only stores used by this request. URI mode prevents SQLite creating absent files.
pub fn attach(connection: &Connection, data: &Path, name: &str, write: bool) -> Result<()> {
    if !name
        .bytes()
        .all(|letter| letter.is_ascii_alphanumeric() || letter == b'_')
    {
        return Err(Error::store("Invalid store name"));
    }
    let path = data.join(format!("{name}.db"));
    require_store(&path, write)?;
    let encoded = path
        .to_string_lossy()
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    connection.execute(
        &format!("ATTACH DATABASE ?1 AS {name}"),
        [format!(
            "file:{encoded}?mode={}",
            if write { "rw" } else { "ro" }
        )],
    )?;
    if write {
        connection.execute_batch(&format!(
            "PRAGMA {name}.journal_mode=DELETE; PRAGMA {name}.synchronous=FULL;"
        ))?;
    }
    Ok(())
}

/// Roll back every attached store on all error paths, and use a disk-backed main database.
pub fn atomic<T>(connection: &Connection, operation: impl FnOnce() -> Result<T>) -> Result<T> {
    connection.execute_batch("BEGIN IMMEDIATE")?;
    match operation() {
        Ok(answer) => match connection.execute_batch("COMMIT") {
            Ok(()) => Ok(answer),
            Err(error) => {
                let _ = connection.execute_batch("ROLLBACK");
                Err(error.into())
            }
        },
        Err(error) => {
            let _ = connection.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

pub fn rows(connection: &Connection, sql: &str, parameters: &[SqlValue]) -> Result<Vec<Record>> {
    let mut statement = connection.prepare(sql)?;
    let names: Vec<String> = statement
        .column_names()
        .iter()
        .map(|name| (*name).into())
        .collect();
    let result = statement
        .query_map(params_from_iter(parameters), |row| {
            let mut record = Map::new();
            for (index, name) in names.iter().enumerate() {
                let value = match row.get_ref(index)? {
                    ValueRef::Integer(number) => json!(number),
                    ValueRef::Real(number) => json!(number),
                    ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
                    _ => Value::Null,
                };
                record.insert(name.clone(), value);
            }
            Ok(record)
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(result)
}
pub fn one(connection: &Connection, sql: &str, parameters: &[SqlValue]) -> Result<Option<Record>> {
    Ok(rows(connection, sql, parameters)?.into_iter().next())
}
pub fn text<'a>(record: &'a Record, field: &str) -> &'a str {
    record.get(field).and_then(Value::as_str).unwrap_or("")
}
pub fn integer(record: &Record, field: &str) -> i64 {
    record.get(field).and_then(Value::as_i64).unwrap_or(0)
}
pub fn sql_value(value: &Value) -> SqlValue {
    match value {
        Value::Number(number) => SqlValue::Integer(number.as_i64().unwrap_or(0)),
        Value::String(text) => SqlValue::Text(text.clone()),
        _ => SqlValue::Null,
    }
}

/// Write a complete elementary-item record without introducing any extra state tables.
pub fn save(
    connection: &Connection,
    table: &str,
    record: &Record,
    insert: bool,
    key: &str,
) -> Result<()> {
    let columns: Vec<&str> = record.keys().map(String::as_str).collect();
    let mut values: Vec<SqlValue> = record.values().map(sql_value).collect();
    let sql = if insert {
        format!(
            "INSERT INTO {table} ({}) VALUES ({})",
            columns.join(","),
            vec!["?"; columns.len()].join(",")
        )
    } else {
        values.push(sql_value(&record[key]));
        format!(
            "UPDATE {table} SET {} WHERE {key}=?",
            columns
                .iter()
                .map(|name| format!("{name}=?"))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    connection.execute(&sql, params_from_iter(values))?;
    Ok(())
}

/// Form decoding precedes all business and store checks.
pub fn body(
    body: std::result::Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Result<Record> {
    body.map_err(|_| Error::validation("Expected a JSON object"))?
        .0
        .as_object()
        .cloned()
        .ok_or_else(|| Error::validation("Expected a JSON object"))
}
pub fn ascii(value: &str, width: usize) -> bool {
    value.len() <= width && value.bytes().all(|byte| (32..=126).contains(&byte))
}
pub fn validate_code(code: &str, width: usize) -> Result<()> {
    if !ascii(code, width) {
        return Err(Error::validation("Invalid customer code"));
    }
    Ok(())
}

pub fn day(number: i64) -> Value {
    use chrono::NaiveDate;
    if number == 0 {
        return Value::Null;
    }
    NaiveDate::from_ymd_opt(1600, 12, 31)
        .and_then(|base| base.checked_add_signed(chrono::Duration::days(number)))
        .map(|date| json!(date.format("%d/%m/%Y").to_string()))
        .unwrap_or(Value::Null)
}
