//! Dedicated synchronous FerrousDB worker threads bridging async `pfip_app::ports::Store`.
//!
//! FERROUSDB(FDB-16): `AsyncDatabase` opens an ephemeral connection per call without persistent
//! multi-statement transactions, `execute_with`, or `ExecutionLimits`. Therefore `pfip-store`
//! owns dedicated synchronous `Database` connections on OS threads:
//! - 1 writer thread (`allow_schema: false`, `allow_unfiltered_write: false`, `allow_drop: false`)
//! - N reader threads (`allow_write: false`, `allow_schema: false`, `allow_drop: false`)
//! - 1 restricted `sql_query` thread (`allow_read: true`, `allow_write: false`, `allow_schema: false`)

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

use ferrous_db::{Connection, DataType, Database, ErrorCode, ExecutionLimits, Output};
use pfip_app::{AppError, AppErrorCode, BoxedResult, ReadFn, SqlQueryResult, WriteFn};
use serde_json::Value;

use crate::repo::{FerrousReadTx, FerrousWriteTx};

/// Default row cap for `sql_query` when `max_rows` is omitted or zero.
pub const SQL_QUERY_DEFAULT_MAX_ROWS: usize = 100;

/// Hard upper bound for `sql_query` row returns.
pub const SQL_QUERY_MAX_ROWS: usize = 500;

/// Number of reader worker threads in the read pool.
pub const READER_POOL_SIZE: usize = 2;

/// Engine-enforced limits for the application writer connection.
pub fn writer_limits() -> ExecutionLimits {
    ExecutionLimits {
        allow_read: true,
        allow_write: true,
        allow_schema: false,
        allow_unfiltered_write: false,
        allow_drop: false,
        max_rows_affected: None,
    }
}

/// Engine-enforced limits for application reader connections.
pub fn reader_limits() -> ExecutionLimits {
    ExecutionLimits {
        allow_read: true,
        allow_write: false,
        allow_schema: false,
        allow_unfiltered_write: false,
        allow_drop: false,
        max_rows_affected: None,
    }
}

/// Engine-enforced limits for the dedicated `sql_query` read-only connection.
pub fn sql_query_limits() -> ExecutionLimits {
    ExecutionLimits {
        allow_read: true,
        allow_write: false,
        allow_schema: false,
        allow_unfiltered_write: false,
        allow_drop: false,
        max_rows_affected: None,
    }
}

struct ReadJob {
    work: ReadFn,
    reply: tokio::sync::oneshot::Sender<BoxedResult>,
}

struct WriteJob {
    dry_run: bool,
    work: WriteFn,
    reply: tokio::sync::oneshot::Sender<BoxedResult>,
}

struct SyncWriteJob {
    dry_run: bool,
    work: WriteFn,
    reply: mpsc::SyncSender<BoxedResult>,
}

enum WriterMessage {
    Async(WriteJob),
    Sync(SyncWriteJob),
}

pub(crate) struct SqlQueryJob {
    sql: String,
    max_rows: usize,
    reply: mpsc::SyncSender<Result<SqlQueryResult, AppError>>,
}

/// Cloneable handle for dispatching restricted read-only SQL queries to the dedicated worker thread.
#[derive(Clone)]
pub(crate) struct SqlQueryHandle {
    tx: mpsc::Sender<SqlQueryJob>,
}

impl SqlQueryHandle {
    pub(crate) fn execute(&self, sql: &str, max_rows: usize) -> Result<SqlQueryResult, AppError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx
            .send(SqlQueryJob {
                sql: sql.to_string(),
                max_rows,
                reply: reply_tx,
            })
            .map_err(|_| {
                AppError::internal(
                    "sql-query-channel",
                    "Canal de consulta SQL indisponível no momento.",
                )
            })?;
        reply_rx.recv().map_err(|_| {
            AppError::internal(
                "sql-query-recv",
                "Falha ao receber resposta da thread de consulta SQL.",
            )
        })?
    }
}

/// Dedicated thread runtime owning the FerrousDB handle and worker channels.
pub struct StoreRuntime {
    db: Database,
    db_path: Option<PathBuf>,
    encryption_key: Option<[u8; 32]>,
    writer_tx: Option<mpsc::Sender<WriterMessage>>,
    reader_tx: Option<mpsc::Sender<ReadJob>>,
    sql_query_tx: Option<mpsc::Sender<SqlQueryJob>>,
    handles: Vec<JoinHandle<()>>,
}

impl std::fmt::Debug for StoreRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreRuntime")
            .field("db_path", &self.db_path)
            .field("encrypted", &self.encryption_key.is_some())
            .field("workers", &self.handles.len())
            .finish()
    }
}

impl Drop for StoreRuntime {
    fn drop(&mut self) {
        // Drop channels first so worker loops observe disconnect and exit deterministically.
        self.writer_tx.take();
        self.reader_tx.take();
        self.sql_query_tx.take();
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

impl StoreRuntime {
    /// Starts the dedicated writer, reader pool, and `sql_query` worker threads.
    pub fn start(
        db: Database,
        db_path: Option<PathBuf>,
        encryption_key: Option<[u8; 32]>,
    ) -> Result<Self, AppError> {
        let (sql_query_tx, sql_query_rx) = mpsc::channel::<SqlQueryJob>();
        let (writer_tx, writer_rx) = mpsc::channel::<WriterMessage>();
        let (reader_tx, reader_rx) = mpsc::channel::<ReadJob>();

        let sql_handle = SqlQueryHandle {
            tx: sql_query_tx.clone(),
        };
        let mut handles = Vec::with_capacity(READER_POOL_SIZE + 2);

        // 1. Dedicated restricted `sql_query` thread.
        {
            let db_sql = db.clone();
            let handle = thread::Builder::new()
                .name("pfip-db-sql-query".to_string())
                .spawn(move || {
                    let mut conn = db_sql.connect_with_limits(sql_query_limits());
                    while let Ok(job) = sql_query_rx.recv() {
                        let res = execute_sql_query_on_conn(&mut conn, &job.sql, job.max_rows);
                        let _ = job.reply.send(res);
                    }
                })
                .map_err(|err| {
                    tracing::error!(error = %err, "failed to spawn sql_query worker thread");
                    AppError::internal(
                        "runtime-spawn-sql",
                        "Falha ao iniciar thread dedicada de consulta SQL.",
                    )
                })?;
            handles.push(handle);
        }

        // 2. Dedicated single writer thread.
        {
            let db_writer = db.clone();
            let writer_sql_handle = sql_handle.clone();
            let handle = thread::Builder::new()
                .name("pfip-db-writer".to_string())
                .spawn(move || {
                    let mut conn = db_writer.connect_with_limits(writer_limits());
                    while let Ok(msg) = writer_rx.recv() {
                        match msg {
                            WriterMessage::Async(job) => {
                                let res = run_write_tx(
                                    &mut conn,
                                    &writer_sql_handle,
                                    job.dry_run,
                                    job.work,
                                );
                                let _ = job.reply.send(res);
                            }
                            WriterMessage::Sync(job) => {
                                let res = run_write_tx(
                                    &mut conn,
                                    &writer_sql_handle,
                                    job.dry_run,
                                    job.work,
                                );
                                let _ = job.reply.send(res);
                            }
                        }
                    }
                })
                .map_err(|err| {
                    tracing::error!(error = %err, "failed to spawn writer worker thread");
                    AppError::internal(
                        "runtime-spawn-writer",
                        "Falha ao iniciar thread dedicada de escrita no banco.",
                    )
                })?;
            handles.push(handle);
        }

        // 3. Dedicated reader pool.
        let shared_reader_rx = Arc::new(Mutex::new(reader_rx));
        for idx in 0..READER_POOL_SIZE {
            let db_reader = db.clone();
            let rx = Arc::clone(&shared_reader_rx);
            let reader_sql_handle = sql_handle.clone();
            let handle = thread::Builder::new()
                .name(format!("pfip-db-reader-{idx}"))
                .spawn(move || {
                    let conn = db_reader.connect_with_limits(reader_limits());
                    loop {
                        let job = {
                            let Ok(guard) = rx.lock() else {
                                break;
                            };
                            guard.recv()
                        };
                        let Ok(job) = job else {
                            break;
                        };
                        let tx = FerrousReadTx::with_sql_query(&conn, reader_sql_handle.clone());
                        let res = (job.work)(&tx);
                        let _ = job.reply.send(res);
                    }
                })
                .map_err(|err| {
                    tracing::error!(error = %err, idx, "failed to spawn reader worker thread");
                    AppError::internal(
                        "runtime-spawn-reader",
                        "Falha ao iniciar thread dedicada de leitura no banco.",
                    )
                })?;
            handles.push(handle);
        }

        Ok(Self {
            db,
            db_path,
            encryption_key,
            writer_tx: Some(writer_tx),
            reader_tx: Some(reader_tx),
            sql_query_tx: Some(sql_query_tx),
            handles,
        })
    }

    /// Returns a reference to the underlying FerrousDB handle.
    pub fn database(&self) -> &Database {
        &self.db
    }

    /// Returns the database file path when file-backed (`None` for in-memory stores).
    pub fn db_path(&self) -> Option<&Path> {
        self.db_path.as_deref()
    }

    /// Returns the encryption key if the store was opened with encryption at rest.
    pub fn encryption_key(&self) -> Option<[u8; 32]> {
        self.encryption_key
    }

    /// Subscribes to committed change-data-capture events on the underlying FerrousDB handle.
    pub fn subscribe_cdc_bounded(&self, capacity: usize) -> ferrous_db::CdcSubscription {
        self.db.subscribe_cdc_bounded(capacity)
    }

    /// Executes a read-only closure on one of the dedicated reader threads.
    pub async fn with_read_boxed(&self, f: ReadFn) -> BoxedResult {
        let Some(tx) = &self.reader_tx else {
            return Err(AppError::internal(
                "runtime-closed",
                "Conexão de leitura do banco encerrada.",
            ));
        };
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel::<BoxedResult>();
        tx.send(ReadJob {
            work: f,
            reply: reply_tx,
        })
        .map_err(|_| {
            AppError::internal(
                "reader-send",
                "Thread de leitura do banco indisponível no momento.",
            )
        })?;
        reply_rx.await.map_err(|_| {
            AppError::internal(
                "reader-recv",
                "Falha ao aguardar resultado da thread de leitura do banco.",
            )
        })?
    }

    /// Executes a read-only closure on a fresh reader connection, on the calling thread.
    ///
    /// For synchronous callers that already run inside another store's read (`scenario_diff`
    /// reads a scenario copy while it reads the main database).
    pub(crate) fn with_read_direct(&self, f: ReadFn) -> BoxedResult {
        let Some(sql_tx) = &self.sql_query_tx else {
            return Err(AppError::internal(
                "runtime-closed",
                "Conexão de leitura do banco encerrada.",
            ));
        };
        let conn = self.db.connect_with_limits(reader_limits());
        let tx = FerrousReadTx::with_sql_query(&conn, SqlQueryHandle { tx: sql_tx.clone() });
        f(&tx)
    }

    /// Executes a read-write closure inside a single FerrousDB transaction on the writer thread.
    ///
    /// Commits when `dry_run == false` and the closure returns `Ok`; rolls back otherwise.
    pub async fn with_write_boxed(&self, dry_run: bool, f: WriteFn) -> BoxedResult {
        let Some(tx) = &self.writer_tx else {
            return Err(AppError::internal(
                "runtime-closed",
                "Conexão de escrita do banco encerrada.",
            ));
        };
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel::<BoxedResult>();
        tx.send(WriterMessage::Async(WriteJob {
            dry_run,
            work: f,
            reply: reply_tx,
        }))
        .map_err(|_| {
            AppError::internal(
                "writer-send",
                "Thread de escrita do banco indisponível no momento.",
            )
        })?;
        reply_rx.await.map_err(|_| {
            AppError::internal(
                "writer-recv",
                "Falha ao aguardar resultado da thread de escrita do banco.",
            )
        })?
    }

    /// Executes a synchronous read-write closure on the dedicated writer thread.
    pub(crate) fn with_write_sync_boxed(&self, dry_run: bool, f: WriteFn) -> BoxedResult {
        let Some(tx) = &self.writer_tx else {
            return Err(AppError::internal(
                "runtime-closed",
                "Conexão de escrita do banco encerrada.",
            ));
        };
        let (reply_tx, reply_rx) = mpsc::sync_channel::<BoxedResult>(1);
        tx.send(WriterMessage::Sync(SyncWriteJob {
            dry_run,
            work: f,
            reply: reply_tx,
        }))
        .map_err(|_| {
            AppError::internal(
                "writer-sync-send",
                "Thread de escrita do banco indisponível no momento.",
            )
        })?;
        reply_rx.recv().map_err(|_| {
            AppError::internal(
                "writer-sync-recv",
                "Falha ao receber resultado síncrono da thread de escrita.",
            )
        })?
    }

    /// Runs an arbitrary read-only SQL query on the dedicated `sql_query` worker thread.
    ///
    /// Enforces `max_rows` (default 100, cap 500), masks `BLOB` cells as `"<BLOB: N bytes>"`,
    /// and preserves FerrousDB's full `Diagnostic` (`hint`, `suggestions`) on error.
    pub fn execute_sql_query(
        &self,
        sql: &str,
        max_rows: usize,
    ) -> Result<SqlQueryResult, AppError> {
        let Some(tx) = &self.sql_query_tx else {
            return Err(AppError::internal(
                "sql-query-closed",
                "Conexão de consulta SQL encerrada.",
            ));
        };
        let handle = SqlQueryHandle { tx: tx.clone() };
        handle.execute(sql, max_rows)
    }
}

fn run_write_tx(
    conn: &mut Connection,
    sql_handle: &SqlQueryHandle,
    dry_run: bool,
    work: WriteFn,
) -> BoxedResult {
    if let Err(err) = conn.begin() {
        let diag = conn.diagnose(&err, None);
        tracing::error!(
            code = diag.code,
            variant = diag.variant,
            message = %diag.message,
            "failed to begin FerrousDB transaction"
        );
        return Err(AppError::internal(
            "tx-begin",
            "Falha ao iniciar transação de escrita no banco.",
        ));
    }

    let (result, pending_restore_points) = {
        let mut tx = FerrousWriteTx::with_sql_query(conn, sql_handle.clone());
        let res = work(&mut tx);
        let pending = tx.take_pending_restore_points();
        (res, pending)
    };

    match result {
        Ok(value) if !dry_run => {
            if let Err(err) = conn.commit() {
                let diag = conn.diagnose(&err, None);
                let _ = conn.rollback();
                tracing::error!(
                    code = diag.code,
                    variant = diag.variant,
                    message = %diag.message,
                    "failed to commit FerrousDB transaction"
                );
                return Err(AppError::internal(
                    "tx-commit",
                    "Falha ao confirmar transação de escrita no banco.",
                ));
            }
            for rp_name in pending_restore_points {
                if let Err(err) = conn.create_restore_point(&rp_name) {
                    let diag = conn.diagnose(&err, None);
                    tracing::error!(
                        restore_point = %rp_name,
                        code = diag.code,
                        variant = diag.variant,
                        message = %diag.message,
                        "failed to materialize restore point after commit"
                    );
                    return Err(AppError::internal(
                        "restore-point-create",
                        "Falha ao gravar o ponto de restauração após confirmar a transação.",
                    ));
                }
            }
            Ok(value)
        }
        Ok(value) => {
            // dry_run == true: roll back completely so zero mutations persist.
            if let Err(err) = conn.rollback() {
                let diag = conn.diagnose(&err, None);
                tracing::error!(
                    code = diag.code,
                    message = %diag.message,
                    "failed to roll back dry-run transaction"
                );
                return Err(AppError::internal(
                    "tx-rollback-dry-run",
                    "Falha ao desfazer transação de simulação.",
                ));
            }
            Ok(value)
        }
        Err(err) => {
            let _ = conn.rollback();
            Err(err)
        }
    }
}

/// Executes an arbitrary read-only SQL query on a `Connection` configured with `sql_query_limits()`.
pub(crate) fn execute_sql_query_on_conn(
    conn: &mut Connection,
    sql: &str,
    max_rows: usize,
) -> Result<SqlQueryResult, AppError> {
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return Err(AppError::validation(
            "sql",
            "A consulta SQL não pode estar vazia.",
            "Informe uma consulta SELECT ou WITH válida.",
        ));
    }

    let effective_max = if max_rows == 0 {
        SQL_QUERY_DEFAULT_MAX_ROWS
    } else {
        max_rows.min(SQL_QUERY_MAX_ROWS)
    };

    match conn.execute(trimmed) {
        Ok(Output::Rows(rs)) => {
            let total_rows = rs.rows.len();
            let truncated = total_rows > effective_max;
            let rows: Vec<Vec<Value>> = rs
                .rows
                .into_iter()
                .take(effective_max)
                .map(|row| row.into_iter().map(cell_to_json_value).collect())
                .collect();
            let row_count = rows.len();
            Ok(SqlQueryResult {
                columns: rs.columns,
                rows,
                truncated,
                row_count,
            })
        }
        Ok(_) => Err(AppError::not_supported(
            Some("sql"),
            "A ferramenta sql_query aceita apenas consultas que retornam linhas (SELECT ou WITH).",
            "Use as ferramentas específicas da plataforma para alterar dados.",
        )),
        Err(err) => {
            let diag = conn.diagnose(&err, Some(trimmed));
            let code = map_sql_query_error_code(&diag.code);
            let hint = diag.hint.or_else(|| {
                Some(
                    "Verifique a sintaxe SQL do FerrousDB e lembre-se de que sql_query é somente leitura."
                        .to_string(),
                )
            });
            Err(AppError {
                code,
                message: diag.message,
                field: Some("sql".to_string()),
                hint,
                suggestions: diag.suggestions,
            })
        }
    }
}

fn map_sql_query_error_code(ferrous_code: &str) -> AppErrorCode {
    if ferrous_code == ErrorCode::Limit.as_str() || ferrous_code == ErrorCode::ReadOnly.as_str() {
        AppErrorCode::NotSupported
    } else if ferrous_code == ErrorCode::NotFound.as_str() {
        AppErrorCode::NotFound
    } else {
        AppErrorCode::ValidationFailed
    }
}

fn cell_to_json_value(cell: Option<DataType>) -> Value {
    match cell {
        None => Value::Null,
        Some(DataType::Integer(i)) => Value::from(i),
        Some(DataType::Real(r)) => serde_json::Number::from_f64(r.get())
            .map(Value::Number)
            .unwrap_or(Value::Null),
        Some(DataType::Text(s)) => Value::String(s),
        Some(DataType::Boolean(b)) => Value::Bool(b),
        Some(DataType::Blob(bytes)) => Value::String(format!("<BLOB: {} bytes>", bytes.len())),
    }
}
