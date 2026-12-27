//! Empirical verification suite for `ferrous_db = "=0.1.0"` (PFIP Phase 0, Section 5).
//!
//! Covers all 10 verification items from `docs/roadmap/especificacoes/fase-0-fundacao.md`
//! section 5 plus full validation of `migrations/0001_phase0_foundation.sql`.

use std::{
    collections::BTreeMap, fs, path::Path, str::FromStr, sync::mpsc::TryRecvError, time::Instant,
};

use ferrous_db::{
    AsyncDatabase, CdcEvent, CheckpointMode, Connection, DataType, Database, OpenOptions, Output,
    Param, ResultSet, params,
};
use rust_decimal::Decimal;
use sha2::{Digest, Sha256};
use tempfile::tempdir;

const TEST_KEY: [u8; 32] = [0xA5; 32];
const WRONG_KEY: [u8; 32] = [0x5A; 32];
const MIGRATION_0001: &str = include_str!("../../../migrations/0001_phase0_foundation.sql");

/// Splits a SQL script into individual statements, stripping `--` line comments
/// and respecting single-quoted string literals.
fn split_sql_statements(script: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut chars = script.chars().peekable();
    let mut in_single_quote = false;

    while let Some(c) = chars.next() {
        if in_single_quote {
            current.push(c);
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    current.push(chars.next().unwrap());
                } else {
                    in_single_quote = false;
                }
            }
            continue;
        }

        if c == '-' && chars.peek() == Some(&'-') {
            chars.next();
            for nc in chars.by_ref() {
                if nc == '\n' {
                    current.push('\n');
                    break;
                }
            }
            continue;
        }

        if c == '\'' {
            in_single_quote = true;
            current.push(c);
            continue;
        }

        if c == ';' {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                statements.push(trimmed.to_string());
            }
            current.clear();
        } else {
            current.push(c);
        }
    }

    let trimmed = current.trim();
    if !trimmed.is_empty() {
        statements.push(trimmed.to_string());
    }
    statements
}

fn dir_size_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    if path.is_file() {
        return fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                total += dir_size_bytes(&p);
            } else if let Ok(meta) = entry.metadata() {
                total += meta.len();
            }
        }
    }
    total
}

fn read_vm_rss_kib() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let num = rest.split_whitespace().next()?;
            return num.parse::<u64>().ok();
        }
    }
    None
}

fn exec_pragma(conn: &mut Connection, sql: &str) -> ResultSet {
    match conn
        .execute(sql)
        .unwrap_or_else(|e| panic!("{sql} failed: {e}"))
    {
        Output::Rows(rs) => rs,
        other => panic!("{sql} returned non-rows: {other:?}"),
    }
}

fn as_real(cell: &Option<DataType>) -> Option<f64> {
    match cell {
        Some(DataType::Real(r)) => Some(r.get()),
        _ => None,
    }
}

fn as_text(cell: &Option<DataType>) -> Option<&str> {
    match cell {
        Some(DataType::Text(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn as_int(cell: &Option<DataType>) -> Option<i64> {
    match cell {
        Some(DataType::Integer(i)) => Some(*i),
        _ => None,
    }
}

// ============================================================================
// 1. Generated column `REAL AS (CAST(text_col AS REAL)) STORED`
// ============================================================================

#[test]
fn verify_01_generated_column_cast_text_to_real_stored() {
    let db = Database::in_memory();
    let mut conn = db.connect();

    conn.execute(
        "CREATE TABLE test_approx (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            amount TEXT NOT NULL,
            quantity TEXT,
            amount_approx REAL AS (CAST(amount AS REAL)) STORED,
            quantity_approx REAL AS (CAST(quantity AS REAL)) STORED
        )",
    )
    .expect("create table with STORED generated columns");

    // Insert positive, negative, zero, small fractional, and NULL quantity.
    let rows = [
        ("10.00", Some("100.5")),
        ("2.50", Some("0.0001")),
        ("-100.75", None),
        ("0", Some("0")),
        ("999999.123456", Some("-50.25")),
    ];
    for (amt, qty) in rows {
        let qty_param: Param = match qty {
            Some(q) => q.into(),
            None => Param::NULL,
        };
        conn.execute_with(
            "INSERT INTO test_approx (amount, quantity) VALUES (?1, ?2)",
            [Param::from(amt), qty_param],
        )
        .expect("insert row");
    }

    // Verify NULL in quantity produces NULL in quantity_approx.
    let null_res = conn
        .query("SELECT id, quantity, quantity_approx, amount_approx FROM test_approx WHERE quantity IS NULL")
        .expect("select null quantity");
    assert_eq!(null_res.rows.len(), 1);
    assert_eq!(null_res.rows[0][1], None);
    assert_eq!(null_res.rows[0][2], None);
    assert_eq!(as_real(&null_res.rows[0][3]), Some(-100.75));

    // Verify numeric ORDER BY (differs from lexicographical TEXT order where "10.00" < "2.50").
    let ordered = conn
        .query("SELECT amount, amount_approx FROM test_approx ORDER BY amount_approx ASC")
        .expect("order by amount_approx");
    let ordered_amounts: Vec<&str> = ordered
        .rows
        .iter()
        .map(|r| as_text(&r[0]).unwrap())
        .collect();
    assert_eq!(
        ordered_amounts,
        vec!["-100.75", "0", "2.50", "10.00", "999999.123456"]
    );

    // Verify range filter on generated column.
    let ranged = conn
        .query(
            "SELECT amount FROM test_approx \
             WHERE amount_approx >= 1.0 AND amount_approx <= 100.0 \
             ORDER BY amount_approx ASC",
        )
        .expect("range filter on amount_approx");
    let ranged_amounts: Vec<&str> = ranged
        .rows
        .iter()
        .map(|r| as_text(&r[0]).unwrap())
        .collect();
    assert_eq!(ranged_amounts, vec!["2.50", "10.00"]);

    // Verify UPDATE recomputes STORED generated columns (value -> value, value -> NULL, NULL -> value).
    conn.execute("UPDATE test_approx SET amount = '50.25', quantity = NULL WHERE amount = '2.50'")
        .expect("update value to new value and quantity to NULL");
    let updated1 = conn
        .query("SELECT amount_approx, quantity_approx FROM test_approx WHERE amount = '50.25'")
        .expect("select updated1");
    assert_eq!(as_real(&updated1.rows[0][0]), Some(50.25));
    assert_eq!(updated1.rows[0][1], None);

    conn.execute("UPDATE test_approx SET quantity = '42.5' WHERE amount = '-100.75'")
        .expect("update NULL quantity to value");
    let updated2 = conn
        .query("SELECT quantity_approx FROM test_approx WHERE amount = '-100.75'")
        .expect("select updated2");
    assert_eq!(as_real(&updated2.rows[0][0]), Some(42.5));

    // Check behavior when inserting invalid non-numeric text into CAST(text AS REAL).
    let invalid_res =
        conn.execute("INSERT INTO test_approx (amount, quantity) VALUES ('not_a_number', NULL)");
    println!(
        "[VERIFY-01] Generated STORED CAST(TEXT AS REAL): OK (NULL -> NULL, UPDATE recomputes, ORDER BY & range filter numeric). Invalid text insert result: {:?}",
        invalid_res
    );
    assert!(
        invalid_res.is_err(),
        "FerrousDB strict typing should reject non-numeric TEXT in CAST(text AS REAL)"
    );
}

// ============================================================================
// 2. SAVEPOINT / ROLLBACK TO / BEGIN+ROLLBACK timing & memory (dry_run)
// ============================================================================

#[test]
fn verify_02_savepoint_and_rollback_dry_run_cost() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("dry_run.ferrous");
    let db = Database::open_encrypted(&db_path, TEST_KEY).expect("open encrypted db");
    let mut conn = db.connect();

    conn.execute(
        "CREATE TABLE items (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            code TEXT NOT NULL,
            amount TEXT NOT NULL,
            notes TEXT NOT NULL
        )",
    )
    .expect("create items");

    // Seed 1,000 rows so the DB has non-trivial pages on disk.
    conn.begin().expect("begin seed");
    let ins = conn
        .prepare("INSERT INTO items (code, amount, notes) VALUES (?1, ?2, ?3)")
        .expect("prepare");
    for i in 0..1000 {
        ins.execute_on(
            &mut conn,
            params![
                format!("ITEM-{i:04}"),
                format!("{}.50", i + 1),
                "synthetic payload for savepoint memory verification"
            ],
        )
        .expect("seed insert");
    }
    conn.commit().expect("commit seed");

    let rss_before = read_vm_rss_kib();
    let pages_before = db.cached_pages();

    // Benchmark 100 BEGIN + multi-write + read + ROLLBACK cycles.
    let iters = 100;
    let t0 = Instant::now();
    for i in 0..iters {
        conn.begin().expect("begin dry_run");
        for j in 0..5 {
            ins.execute_on(
                &mut conn,
                params![format!("DRY-{i}-{j}"), "123.45", "dry run row"],
            )
            .expect("dry insert");
        }
        conn.execute("UPDATE items SET amount = '999.99' WHERE id <= 2")
            .expect("dry update");
        let rs = conn
            .query("SELECT COUNT(*) FROM items")
            .expect("read inside dry_run");
        assert_eq!(as_int(&rs.rows[0][0]), Some(1005));
        conn.rollback().expect("rollback dry_run");
    }
    let begin_rollback_elapsed = t0.elapsed();

    // Benchmark 100 SAVEPOINT + multi-write + read + ROLLBACK TO + RELEASE cycles inside a tx.
    let t1 = Instant::now();
    conn.begin().expect("outer begin");
    for i in 0..iters {
        conn.savepoint("dry_sp").expect("savepoint");
        for j in 0..5 {
            ins.execute_on(
                &mut conn,
                params![format!("SP-{i}-{j}"), "456.78", "savepoint row"],
            )
            .expect("sp insert");
        }
        conn.execute("UPDATE items SET amount = '888.88' WHERE id <= 2")
            .expect("sp update");
        let rs = conn
            .query("SELECT COUNT(*) FROM items")
            .expect("read inside sp");
        assert_eq!(as_int(&rs.rows[0][0]), Some(1005));
        conn.rollback_to("dry_sp").expect("rollback_to");
        conn.release("dry_sp").expect("release");
    }
    conn.rollback().expect("outer rollback");
    let savepoint_elapsed = t1.elapsed();

    let rss_after = read_vm_rss_kib();
    let pages_after = db.cached_pages();

    // Verify 0 dry-run rows leaked.
    let count_res = conn.query("SELECT COUNT(*) FROM items").expect("count");
    assert_eq!(as_int(&count_res.rows[0][0]), Some(1000));
    let amt_res = conn
        .query("SELECT amount FROM items WHERE id = 1")
        .expect("row 1");
    assert_eq!(as_text(&amt_res.rows[0][0]), Some("1.50"));

    println!(
        "[VERIFY-02] dry_run (100 iters on 1k-row encrypted DB): \
         BEGIN+ROLLBACK total={:.2}ms ({:.3}ms/iter), \
         SAVEPOINT+ROLLBACK_TO total={:.2}ms ({:.3}ms/iter), \
         cached_pages {}->{}, VmRSS {:?}->{:?} KiB",
        begin_rollback_elapsed.as_secs_f64() * 1000.0,
        begin_rollback_elapsed.as_secs_f64() * 1000.0 / iters as f64,
        savepoint_elapsed.as_secs_f64() * 1000.0,
        savepoint_elapsed.as_secs_f64() * 1000.0 / iters as f64,
        pages_before,
        pages_after,
        rss_before,
        rss_after,
    );
}

// ============================================================================
// 3. AsyncDatabase evaluation
// ============================================================================

#[tokio::test]
async fn verify_03_async_database_evaluation() {
    let async_db = AsyncDatabase::in_memory();

    async_db
        .execute("CREATE TABLE t (id INTEGER PRIMARY KEY, val TEXT NOT NULL)")
        .await
        .expect("async create table");
    async_db
        .execute("INSERT INTO t VALUES (1, 'initial')")
        .await
        .expect("async insert");

    let rs = async_db
        .query("SELECT id, val FROM t")
        .await
        .expect("async query");
    assert_eq!(rs.rows.len(), 1);

    // Attempt a multi-statement transaction via AsyncDatabase::execute.
    let begin_res = async_db.execute("BEGIN").await;
    let insert_res = async_db
        .execute("INSERT INTO t VALUES (2, 'should_be_uncommitted_if_tx_persisted')")
        .await;
    let rollback_res = async_db.execute("ROLLBACK").await;

    let after = async_db
        .query("SELECT id, val FROM t ORDER BY id")
        .await
        .expect("query after async tx attempt");

    println!(
        "[VERIFY-03] AsyncDatabase multi-statement tx test: \
         BEGIN={:?}, INSERT={:?}, ROLLBACK={:?}, rows_after={}",
        begin_res.as_ref().map(|_| "Ok"),
        insert_res.as_ref().map(|_| "Ok"),
        rollback_res,
        after.rows.len(),
    );

    // Documented/verified fact: AsyncDatabase creates a fresh `db.connect()` per call,
    // so BEGIN is immediately dropped & rolled back, INSERT auto-commits, and ROLLBACK errors.
    assert!(begin_res.is_ok());
    assert!(insert_res.is_ok());
    assert!(
        rollback_res.is_err(),
        "ROLLBACK fails because AsyncDatabase opens a new ephemeral Connection per call"
    );
    assert_eq!(
        after.rows.len(),
        2,
        "INSERT auto-committed on a separate connection despite earlier BEGIN"
    );
}

// ============================================================================
// 4. CdcSubscription (subscribe_cdc_bounded)
// ============================================================================

#[test]
fn verify_04_cdc_subscription_order_grouping_and_backpressure() {
    let db = Database::in_memory();
    let mut conn = db.connect();

    conn.execute("CREATE TABLE events_test (id INTEGER PRIMARY KEY, val TEXT NOT NULL)")
        .expect("create table");

    let sub_large = db.subscribe_cdc_bounded(64);
    let sub_small = db.subscribe_cdc_bounded(4);
    assert_eq!(sub_small.capacity(), 4);
    assert_eq!(sub_small.dropped_count(), 0);

    // 1. Multi-statement transaction: verify NO events emitted before COMMIT.
    conn.begin().expect("begin");
    conn.execute("INSERT INTO events_test VALUES (1, 'alpha')")
        .expect("insert 1");
    conn.execute("UPDATE events_test SET val = 'alpha_v2' WHERE id = 1")
        .expect("update 1");
    conn.execute("DELETE FROM events_test WHERE id = 1")
        .expect("delete 1");

    assert!(
        matches!(sub_large.try_recv(), Err(TryRecvError::Empty)),
        "CDC must not emit uncommitted events"
    );

    conn.commit().expect("commit");

    let batch = sub_large.drain();
    assert_eq!(batch.len(), 4, "expected Insert, Update, Delete, Commit");
    let mut prev_lsn = 0u64;
    for (idx, ev) in batch.iter().enumerate() {
        let lsn = match ev {
            CdcEvent::Insert {
                lsn, table, row_id, ..
            } => {
                assert_eq!(idx, 0);
                assert_eq!(table, "events_test");
                assert_eq!(*row_id, 1);
                *lsn
            }
            CdcEvent::Update {
                lsn, table, row_id, ..
            } => {
                assert_eq!(idx, 1);
                assert_eq!(table, "events_test");
                assert_eq!(*row_id, 1);
                *lsn
            }
            CdcEvent::Delete {
                lsn, table, row_id, ..
            } => {
                assert_eq!(idx, 2);
                assert_eq!(table, "events_test");
                assert_eq!(*row_id, 1);
                *lsn
            }
            CdcEvent::Commit { lsn } => {
                assert_eq!(idx, 3);
                *lsn
            }
            other => panic!("unexpected CDC event: {other:?}"),
        };
        assert!(lsn > prev_lsn, "LSNs must strictly increase");
        prev_lsn = lsn;
    }

    // 2. Rolled-back transaction must emit ZERO CDC events.
    conn.begin().expect("begin rollback tx");
    conn.execute("INSERT INTO events_test VALUES (2, 'rolled_back')")
        .expect("insert 2");
    conn.rollback().expect("rollback tx");
    assert!(
        sub_large.drain().is_empty(),
        "rollback must emit no CDC events"
    );

    // 3. Backpressure / overflow test on sub_small (capacity = 4, already full with the 4 events above).
    // Commit 10 more single-row transactions (each emits Insert + Commit = 2 events = 20 events).
    for i in 10..20 {
        conn.execute_with(
            "INSERT INTO events_test VALUES (?1, ?2)",
            params![i, format!("row_{i}")],
        )
        .expect("insert overflow row");
    }

    let dropped_small = sub_small.dropped_count();
    let drained_small = sub_small.drain();
    let drained_large = sub_large.drain();

    assert_eq!(
        drained_small.len(),
        4,
        "bounded queue retains first 4 events"
    );
    assert_eq!(
        dropped_small, 20,
        "20 events should be dropped when queue of 4 is full"
    );
    assert_eq!(sub_large.dropped_count(), 0);
    assert_eq!(drained_large.len(), 20);

    println!(
        "[VERIFY-04] CDC bounded: OK. Commit grouping=[Insert, Update, Delete, Commit] with monotonic LSNs; \
         uncommitted=0, rolled_back=0; small_cap=4 retained={} dropped={}",
        drained_small.len(),
        dropped_small,
    );
}

// ============================================================================
// 5. Database::save_copy on open, encrypted DB while in use
// ============================================================================

#[test]
fn verify_05_save_copy_open_encrypted_in_use() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("live.ferrous");
    let copy_path = dir.path().join("backup.ferrous");

    let db = Database::open_encrypted(&db_path, TEST_KEY).expect("open encrypted");
    let mut writer = db.connect();
    let reader = db.connect();

    writer
        .execute("CREATE TABLE secrets (id INTEGER PRIMARY KEY, note TEXT NOT NULL)")
        .expect("create table");
    let marker = "PFIP_SYNTHETIC_PLAINTEXT_MARKER_987654321";
    writer
        .execute_with("INSERT INTO secrets VALUES (?1, ?2)", params![1, marker])
        .expect("insert 1");
    writer
        .execute_with(
            "INSERT INTO secrets VALUES (?1, ?2)",
            params![2, "second_row"],
        )
        .expect("insert 2");

    // Verify reader sees data while writer is open (uncheckpointed WAL frames present).
    let pre = reader
        .query("SELECT COUNT(*) FROM secrets")
        .expect("reader count");
    assert_eq!(as_int(&pre.rows[0][0]), Some(2));

    // Call save_copy while DB and both connections are open.
    let t0 = Instant::now();
    db.save_copy(&copy_path)
        .expect("save_copy on open encrypted db");
    let copy_elapsed = t0.elapsed();

    // Check raw bytes of copy on disk for encryption (must NOT contain plaintext marker).
    let raw_bytes = fs::read(&copy_path).expect("read copy bytes");
    let contains_plaintext = raw_bytes
        .windows(marker.len())
        .any(|w| w == marker.as_bytes());
    let copy_magic = String::from_utf8_lossy(&raw_bytes[..raw_bytes.len().min(8)]).to_string();

    // Open copy with SAME key.
    let copy_same_key = Database::open_encrypted(&copy_path, TEST_KEY);
    // Open copy with WRONG key.
    let copy_wrong_key = Database::open_encrypted(&copy_path, WRONG_KEY);
    // Open copy WITHOUT encryption key.
    let copy_unencrypted = Database::open(&copy_path);

    println!(
        "[VERIFY-05] save_copy on open encrypted DB: elapsed={:.2}ms, size={}B, header_magic={:?}, \
         contains_plaintext={}, open_same_key={:?}, open_wrong_key={:?}, open_unencrypted={:?}",
        copy_elapsed.as_secs_f64() * 1000.0,
        raw_bytes.len(),
        copy_magic,
        contains_plaintext,
        copy_same_key.as_ref().map(|_| "Ok"),
        copy_wrong_key.as_ref().map(|_| "Ok"),
        copy_unencrypted.as_ref().map(|_| "Ok"),
    );

    // Check integrity on whichever handle opens cleanly.
    if let Ok(copy_db) = copy_same_key {
        let mut copy_conn = copy_db.connect();
        let integrity = exec_pragma(&mut copy_conn, "PRAGMA integrity_check");
        println!(
            "[VERIFY-05] copy PRAGMA integrity_check (same key): {:?}",
            integrity.rows
        );
        assert_eq!(as_text(&integrity.rows[0][0]), Some("ok"));
        let phys = copy_conn
            .check_physical_integrity()
            .expect("physical integrity on copy");
        assert!(
            phys.total_pages > 0,
            "physical integrity report empty: {phys:?}"
        );
        let rows = copy_conn
            .query("SELECT id, note FROM secrets ORDER BY id")
            .expect("select from copy");
        assert_eq!(rows.rows.len(), 2);
        assert_eq!(as_text(&rows.rows[0][1]), Some(marker));
    } else if let Ok(copy_db) = &copy_unencrypted {
        // If save_copy produced an unencrypted file, report that loudly and fail assertion
        // so it cannot go unnoticed!
        let copy_conn = copy_db.connect();
        let rows = copy_conn
            .query("SELECT COUNT(*) FROM secrets")
            .expect("select from unencrypted copy");
        panic!(
            "SECURITY LIMITATION: Database::save_copy on encrypted DB wrote PLAINTEXT file! \
             header_magic={copy_magic:?}, contains_plaintext={contains_plaintext}, rows={:?}, \
             open_same_key_err={:?}",
            rows.rows,
            Database::open_encrypted(&copy_path, TEST_KEY).err(),
        );
    }

    assert!(!contains_plaintext, "copy must remain encrypted on disk");
    assert!(
        copy_wrong_key.is_err(),
        "opening encrypted copy with wrong key must fail"
    );
    assert!(
        copy_unencrypted.is_err(),
        "opening encrypted copy without key must fail"
    );
}

// ============================================================================
// 6. 20 MB BLOB insert / read / integrity timing & disk size
// ============================================================================

#[test]
fn verify_06_blob_20mb_insert_read_integrity_disk_size() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("blob20mb.ferrous");

    let payload_len = 20 * 1024 * 1024; // 20 MiB
    let mut payload = vec![0u8; payload_len];
    let mut state: u64 = 0x1234_5678_9ABC_DEF0;
    for chunk in payload.chunks_mut(8) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let bytes = state.to_le_bytes();
        let n = chunk.len();
        chunk.copy_from_slice(&bytes[..n]);
    }
    let expected_hash = hex::encode(Sha256::digest(&payload));

    let db = Database::open_encrypted(&db_path, TEST_KEY).expect("open encrypted db");
    let mut conn = db.connect();
    conn.execute(
        "CREATE TABLE document (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            filename TEXT NOT NULL,
            sha256 TEXT NOT NULL,
            content BLOB NOT NULL
        )",
    )
    .expect("create document table");

    let t_ins = Instant::now();
    conn.execute_with(
        "INSERT INTO document (filename, sha256, content) VALUES (?1, ?2, ?3)",
        params!["synthetic_20mb.pdf", expected_hash.as_str(), payload],
    )
    .expect("insert 20 MiB BLOB");
    let ins_elapsed = t_ins.elapsed();

    let t_cp = Instant::now();
    let cp_stats = db
        .checkpoint(CheckpointMode::Truncate)
        .expect("checkpoint truncate");
    let cp_elapsed = t_cp.elapsed();

    let db_file_size = fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
    let total_dir_size = dir_size_bytes(dir.path());

    let t_read = Instant::now();
    let rs = conn
        .query("SELECT sha256, content FROM document WHERE id = 1")
        .expect("read 20 MiB BLOB");
    let read_elapsed = t_read.elapsed();

    assert_eq!(rs.rows.len(), 1);
    let got_bytes = match &rs.rows[0][1] {
        Some(DataType::Blob(b)) => b.as_ref(),
        other => panic!("expected BLOB, got {other:?}"),
    };
    assert_eq!(got_bytes.len(), payload_len);
    let got_hash = hex::encode(Sha256::digest(got_bytes));
    assert_eq!(
        got_hash, expected_hash,
        "SHA-256 mismatch on 20 MiB BLOB round-trip"
    );

    let t_int = Instant::now();
    let pragma_res = exec_pragma(&mut conn, "PRAGMA integrity_check");
    let phys_res = conn
        .check_physical_integrity()
        .expect("check_physical_integrity");
    let int_elapsed = t_int.elapsed();

    assert_eq!(as_text(&pragma_res.rows[0][0]), Some("ok"));
    assert!(
        phys_res.total_pages > 0,
        "physical integrity report empty: {phys_res:?}"
    );

    println!(
        "[VERIFY-06] 20 MiB BLOB (encrypted DB): insert={:.2}ms, checkpoint={:.2}ms ({:?}), \
         read={:.2}ms, integrity={:.2}ms (pragma={:?}), db_file={:.2} MiB ({} B), \
         dir_total={:.2} MiB, overhead={:.2}%",
        ins_elapsed.as_secs_f64() * 1000.0,
        cp_elapsed.as_secs_f64() * 1000.0,
        cp_stats,
        read_elapsed.as_secs_f64() * 1000.0,
        int_elapsed.as_secs_f64() * 1000.0,
        pragma_res.rows,
        db_file_size as f64 / (1024.0 * 1024.0),
        db_file_size,
        total_dir_size as f64 / (1024.0 * 1024.0),
        ((db_file_size as f64 / payload_len as f64) - 1.0) * 100.0,
    );
}

// ============================================================================
// 7. Restore points & Branches (timing, disk usage, and encrypted behavior)
// ============================================================================

#[test]
fn verify_07_restore_points_and_branches_plain_and_encrypted() {
    // Part A: Unencrypted file-backed DB (1,000 rows).
    let dir_plain = tempdir().expect("tempdir plain");
    let db_path = dir_plain.path().join("plain.ferrous");
    let db = Database::open(&db_path).expect("open plain");
    let mut conn = db.connect();

    conn.execute(
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL, amount TEXT NOT NULL)",
    )
    .expect("create table");
    conn.begin().expect("begin");
    let ins = conn
        .prepare("INSERT INTO items VALUES (?1, ?2, ?3)")
        .expect("prepare");
    for i in 1..=1000i64 {
        ins.execute_on(
            &mut conn,
            params![i, format!("Item {i}"), format!("{i}.00")],
        )
        .expect("insert");
    }
    conn.commit().expect("commit");
    db.checkpoint(CheckpointMode::Truncate).expect("checkpoint");
    let base_db_bytes = fs::metadata(&db_path).unwrap().len();

    // Restore points: create, list, mutate, restore_to.
    let t_rp_create = Instant::now();
    let rp_info = conn
        .create_restore_point("pre-migration-1")
        .expect("create_restore_point");
    let rp_create_ms = t_rp_create.elapsed().as_secs_f64() * 1000.0;

    let rps = conn.list_restore_points().expect("list_restore_points");
    assert_eq!(rps.len(), 1);
    assert_eq!(rps[0].name, "pre-migration-1");

    conn.execute("INSERT INTO items VALUES (1001, 'After RP', '999.00')")
        .expect("mutate after rp");
    assert_eq!(conn.table_row_count("items").unwrap(), 1001);

    let t_rp_restore = Instant::now();
    conn.restore_to("pre-migration-1").expect("restore_to");
    let rp_restore_ms = t_rp_restore.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(conn.table_row_count("items").unwrap(), 1000);

    // Branches: create, switch, mutate, diff, switch back, delete.
    let t_br_create = Instant::now();
    let br_info = conn.branch_create("scenario-1").expect("branch_create");
    let br_create_ms = t_br_create.elapsed().as_secs_f64() * 1000.0;

    let t_br_sw1 = Instant::now();
    conn.branch_switch("scenario-1")
        .expect("branch_switch to scenario-1");
    let br_sw1_ms = t_br_sw1.elapsed().as_secs_f64() * 1000.0;

    conn.execute("INSERT INTO items VALUES (2001, 'Scenario Only', '500.00')")
        .expect("insert on branch");
    conn.execute("UPDATE items SET amount = '777.00' WHERE id = 1")
        .expect("update on branch");

    let t_br_diff = Instant::now();
    let diff = conn
        .branch_diff("main", "scenario-1")
        .expect("branch_diff main -> scenario-1");
    let br_diff_ms = t_br_diff.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(
        diff.row_changes.len(),
        2,
        "expected 1 insert + 1 update in branch diff"
    );

    let branches_dir = dir_plain.path().join("plain.ferrous.branches");
    let branches_disk_bytes = dir_size_bytes(&branches_dir);

    let t_br_sw2 = Instant::now();
    conn.branch_switch("main")
        .expect("branch_switch back to main");
    let br_sw2_ms = t_br_sw2.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(conn.table_row_count("items").unwrap(), 1000);

    let t_br_del = Instant::now();
    conn.branch_delete("scenario-1").expect("branch_delete");
    let br_del_ms = t_br_del.elapsed().as_secs_f64() * 1000.0;

    println!(
        "[VERIFY-07A] Plain DB (1k rows, base={}B): \
         restore_point create={:.2}ms ({}B), restore_to={:.2}ms | \
         branch create={:.2}ms ({}B), switch_to={:.2}ms, diff={:.2}ms (changes={}), \
         switch_back={:.2}ms, delete={:.2}ms, branches_dir_total={}B",
        base_db_bytes,
        rp_create_ms,
        rp_info.bytes,
        rp_restore_ms,
        br_create_ms,
        br_info.bytes,
        br_sw1_ms,
        br_diff_ms,
        diff.row_changes.len(),
        br_sw2_ms,
        br_del_ms,
        branches_disk_bytes,
    );

    // Part B: Encrypted file-backed DB (verify compatibility with Database::open_encrypted!).
    let dir_enc = tempdir().expect("tempdir enc");
    let enc_path = dir_enc.path().join("enc.ferrous");
    let db_enc = Database::open_encrypted(&enc_path, TEST_KEY).expect("open encrypted");
    let mut conn_enc = db_enc.connect();
    conn_enc
        .execute("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
        .expect("create table enc");
    conn_enc
        .execute("INSERT INTO items VALUES (1, 'orig')")
        .expect("insert enc");

    let enc_rp_create = conn_enc.create_restore_point("rp-enc");
    conn_enc
        .execute("INSERT INTO items VALUES (2, 'mutated')")
        .expect("mutate enc");
    let enc_rp_restore = conn_enc.restore_to("rp-enc");
    let enc_after_restore = conn_enc.query("SELECT id, name FROM items ORDER BY id");

    let enc_br_create = conn_enc.branch_create("exp-enc");
    let enc_br_switch1 = conn_enc.branch_switch("exp-enc");
    let enc_br_mut = conn_enc.execute("INSERT INTO items VALUES (3, 'branch_only')");
    let enc_br_diff = conn_enc.branch_diff("main", "exp-enc");
    let enc_br_switch2 = conn_enc.branch_switch("main");
    let enc_br_del = conn_enc.branch_delete("exp-enc");

    println!(
        "[VERIFY-07B] Encrypted DB compatibility: \
         rp_create={:?}, rp_restore={:?}, after_restore_rows={:?} | \
         br_create={:?}, br_switch_to={:?}, br_mut={:?}, br_diff={:?}, br_switch_back={:?}, br_del={:?}",
        enc_rp_create.as_ref().map(|r| r.bytes),
        enc_rp_restore,
        enc_after_restore.as_ref().map(|rs| rs.rows.len()),
        enc_br_create.as_ref().map(|b| b.bytes),
        enc_br_switch1.as_ref().map(|b| b.name.as_str()),
        enc_br_mut.as_ref().map(|_| "Ok"),
        enc_br_diff.as_ref().map(|d| d.row_changes.len()),
        enc_br_switch2.as_ref().map(|b| b.name.as_str()),
        enc_br_del,
    );
}

// ============================================================================
// 8. 10-year synthetic rebuild benchmark (10,000 ledger_entry -> position, < 60s)
// ============================================================================

#[test]
fn verify_08_ten_year_synthetic_rebuild_benchmark() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("rebuild_10y.ferrous");
    let db = Database::open_encrypted(&db_path, TEST_KEY).expect("open encrypted db");
    let mut conn = db.connect();

    // Apply Phase 0 tables needed for the ledger_entry -> position rebuild benchmark.
    // (Skip tables unrelated to the benchmark, such as idempotency_key/setting, which are tested in verify_11.)
    for stmt in split_sql_statements(MIGRATION_0001) {
        if stmt.starts_with("CREATE TABLE idempotency_key")
            || stmt.starts_with("CREATE TABLE setting")
        {
            continue;
        }
        conn.execute(&stmt)
            .unwrap_or_else(|e| panic!("migration stmt failed:\n{stmt}\nerr: {e}"));
    }

    // Seed 1 institution, 3 accounts, 20 assets.
    conn.begin().expect("begin setup");
    conn.execute(
        "INSERT INTO institution (name, kind, country, created_at) \
         VALUES ('Broker Synthetic', 'broker', 'BR', '2016-01-01T00:00:00Z')",
    )
    .expect("insert institution");

    for a in 1..=3 {
        conn.execute_with(
            "INSERT INTO account (institution_id, name, kind, tracking_mode, jurisdiction, currency, created_at, updated_at) \
             VALUES (1, ?1, 'brokerage', 'ledger', 'br', 'BRL', '2016-01-01T00:00:00Z', '2016-01-01T00:00:00Z')",
            params![format!("Account {a}")],
        )
        .expect("insert account");
    }

    for k in 1..=20 {
        conn.execute_with(
            "INSERT INTO asset (kind, symbol, name, currency, created_at, updated_at) \
             VALUES ('stock_br', ?1, ?2, 'BRL', '2016-01-01T00:00:00Z', '2016-01-01T00:00:00Z')",
            params![format!("SYN{k:02}"), format!("Synthetic Asset {k}")],
        )
        .expect("insert asset");
    }
    conn.commit().expect("commit setup");

    // Insert 10,000 synthetic ledger_entry rows in a single transaction.
    let total_entries = 10_000usize;
    let t_insert = Instant::now();
    conn.begin().expect("begin 10k inserts");
    let ins_entry = conn
        .prepare(
            "INSERT INTO ledger_entry (
                account_id, date, sequence, type, asset_id,
                quantity, unit_price, gross_amount, fees, net_amount,
                currency, fingerprint, source, created_by, created_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9, ?10,
                'BRL', ?11, 'import', 'bench', '2026-01-01T00:00:00Z'
            )",
        )
        .expect("prepare ledger_entry insert");

    for i in 0..total_entries {
        let account_id = (i % 3) as i64 + 1;
        let asset_id = (i % 20) as i64 + 1;
        let year = 2016 + (i / 1000);
        let month = ((i / 84) % 12) + 1;
        let day = (i % 28) + 1;
        let date = format!("{year:04}-{month:02}-{day:02}");
        let seq = (i as i64) + 1;
        // 80% buys of 10, 20% sells of 5 -> always positive position.
        let is_sell = i % 5 == 4;
        let (entry_type, qty, net) = if is_sell {
            ("sell", "5", "55.00")
        } else {
            ("buy", "10", "-100.50")
        };
        ins_entry
            .execute_on(
                &mut conn,
                params![
                    account_id,
                    date,
                    seq,
                    entry_type,
                    asset_id,
                    qty,
                    "10.00",
                    if is_sell { "55.00" } else { "100.00" },
                    "0.50",
                    net,
                    format!("fp-{i:06}"),
                ],
            )
            .expect("insert ledger_entry");
    }
    conn.commit().expect("commit 10k inserts");
    let insert_elapsed = t_insert.elapsed();

    // Benchmark full derived rebuild: read 10k entries -> compute exact Decimal positions -> rewrite position table.
    let t_rebuild = Instant::now();

    let t_read = Instant::now();
    let rs = conn
        .query(
            "SELECT account_id, asset_id, type, quantity \
             FROM ledger_entry \
             WHERE voided_at IS NULL \
             ORDER BY account_id ASC, date ASC, sequence ASC",
        )
        .expect("read all 10k ledger entries");
    let read_elapsed = t_read.elapsed();
    assert_eq!(rs.rows.len(), total_entries);

    let t_compute = Instant::now();
    let mut positions: BTreeMap<(i64, i64), Decimal> = BTreeMap::new();
    for row in &rs.rows {
        let account_id = as_int(&row[0]).unwrap();
        let asset_id = as_int(&row[1]).unwrap();
        let entry_type = as_text(&row[2]).unwrap();
        let qty = Decimal::from_str(as_text(&row[3]).unwrap()).unwrap();
        let acc = positions
            .entry((account_id, asset_id))
            .or_insert(Decimal::ZERO);
        match entry_type {
            "buy" => *acc += qty,
            "sell" => *acc -= qty,
            _ => {}
        }
    }
    let compute_elapsed = t_compute.elapsed();

    let t_write = Instant::now();
    conn.begin().expect("begin rebuild write");
    conn.execute("DELETE FROM position")
        .expect("clear position");
    let ins_pos = conn
        .prepare("INSERT INTO position (account_id, asset_id, quantity) VALUES (?1, ?2, ?3)")
        .expect("prepare position insert");
    for ((account_id, asset_id), qty) in &positions {
        ins_pos
            .execute_on(
                &mut conn,
                params![*account_id, *asset_id, qty.normalize().to_string()],
            )
            .expect("insert position");
    }
    conn.commit().expect("commit rebuild write");
    let write_elapsed = t_write.elapsed();
    let rebuild_total = t_rebuild.elapsed();

    // Verify exact total quantity across all positions:
    // 8000 buys * 10 - 2000 sells * 5 = 80,000 - 10,000 = 70,000.
    let sum_qty: Decimal = positions.values().copied().sum();
    assert_eq!(sum_qty, Decimal::from(70_000));
    assert_eq!(
        conn.table_row_count("position").unwrap(),
        positions.len() as u64
    );

    let db_size_bytes = dir_size_bytes(dir.path());
    println!(
        "[VERIFY-08] 10-year synthetic rebuild (10,000 ledger_entry -> {} positions, encrypted DB, dir={} B): \
         insert_10k={:.2}ms | rebuild_total={:.2}ms (read={:.2}ms, compute={:.2}ms, write={:.2}ms) | budget=60000ms",
        positions.len(),
        db_size_bytes,
        insert_elapsed.as_secs_f64() * 1000.0,
        rebuild_total.as_secs_f64() * 1000.0,
        read_elapsed.as_secs_f64() * 1000.0,
        compute_elapsed.as_secs_f64() * 1000.0,
        write_elapsed.as_secs_f64() * 1000.0,
    );

    assert!(
        rebuild_total.as_secs() < 60,
        "rebuild exceeded 60s budget (Q-63): {:?}",
        rebuild_total
    );
}

// ============================================================================
// 9. Second read-only Database::open_with handle on same encrypted file while writer is open
// ============================================================================

#[test]
fn verify_09_second_readonly_handle_while_writer_open() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("shared_enc.ferrous");

    let db_writer = Database::open_encrypted(&db_path, TEST_KEY).expect("open writer encrypted");
    let mut writer_conn = db_writer.connect();
    writer_conn
        .execute("CREATE TABLE items (id INTEGER PRIMARY KEY, label TEXT NOT NULL)")
        .expect("create table");
    writer_conn
        .execute("INSERT INTO items VALUES (1, 'committed_v1')")
        .expect("insert v1");

    // Case A: open second Database handle (read_only: true) while writer handle is open & idle.
    let ro_opts = OpenOptions {
        read_only: true,
        encryption_key: Some(TEST_KEY),
        ..OpenOptions::default()
    };
    let ro_open_res = Database::open_with(&db_path, ro_opts.clone());

    match ro_open_res {
        Ok(db_ro) => {
            let ro_conn = db_ro.connect();
            let q1 = ro_conn.query("SELECT id, label FROM items ORDER BY id");

            // Case B: writer opens an uncommitted transaction.
            writer_conn.begin().expect("writer begin");
            writer_conn
                .execute("INSERT INTO items VALUES (2, 'uncommitted_v2')")
                .expect("writer uncommitted insert");
            let q_during_tx = ro_conn.query("SELECT id, label FROM items ORDER BY id");

            // Case C: writer commits (still open, WAL uncheckpointed). Does ro handle see row 2?
            writer_conn.commit().expect("writer commit");
            let q_after_commit_same_ro = ro_conn.query("SELECT id, label FROM items ORDER BY id");

            // Case D: freshly opened read-only handle after writer commit (writer still open).
            let fresh_ro = Database::open_with(&db_path, ro_opts);
            let q_after_commit_fresh_ro = fresh_ro
                .as_ref()
                .ok()
                .map(|d| d.connect().query("SELECT id, label FROM items ORDER BY id"));

            // Case E: verify read-only handle rejects writes.
            let mut ro_mut = db_ro.connect();
            let ro_write_attempt = ro_mut.execute("INSERT INTO items VALUES (99, 'illegal')");

            // Case F: checkpoint while read-only handle is still open.
            let cp_while_ro_open = db_writer.checkpoint(CheckpointMode::Truncate);

            println!(
                "[VERIFY-09] Second read-only handle on encrypted DB while writer open: \
                 open=Ok, q1={:?}, q_during_uncommitted_tx={:?}, \
                 q_after_commit_existing_ro={:?}, q_after_commit_fresh_ro={:?}, \
                 ro_write_attempt={:?}, checkpoint_while_ro_open={:?}",
                q1.as_ref().map(|r| r.rows.len()),
                q_during_tx.as_ref().map(|r| r.rows.len()),
                q_after_commit_same_ro.as_ref().map(|r| r.rows.len()),
                q_after_commit_fresh_ro
                    .as_ref()
                    .map(|res| res.as_ref().map(|r| r.rows.len())),
                ro_write_attempt,
                cp_while_ro_open,
            );

            assert_eq!(q1.expect("q1").rows.len(), 1);
            assert_eq!(q_during_tx.expect("q_during_tx").rows.len(), 1);
            assert!(
                ro_write_attempt.is_err(),
                "read-only handle must reject writes"
            );
        }
        Err(err) => {
            println!("[VERIFY-09] Second read-only handle BLOCKED/FAILED while writer open: {err}");
        }
    }
}

// ============================================================================
// 10. enable_audit("pfip", 50) timing overhead on 50 writes vs without (Q-11)
// ============================================================================

#[test]
fn verify_10_enable_audit_overhead_50_writes() {
    let dir_base = tempdir().expect("tempdir base");
    let dir_audit = tempdir().expect("tempdir audit");
    let path_base = dir_base.path().join("no_audit.ferrous");
    let path_audit = dir_audit.path().join("with_audit.ferrous");

    let setup_db = |path: &Path| {
        let db = Database::open_encrypted(path, TEST_KEY).expect("open encrypted");
        let mut conn = db.connect();
        conn.execute(
            "CREATE TABLE entries (id INTEGER PRIMARY KEY AUTOINCREMENT, note TEXT NOT NULL)",
        )
        .expect("create table");
        conn.begin().expect("begin seed");
        let ins = conn
            .prepare("INSERT INTO entries (note) VALUES (?1)")
            .expect("prepare");
        for i in 0..500 {
            ins.execute_on(&mut conn, params![format!("seed_entry_{i:04}")])
                .expect("seed");
        }
        conn.commit().expect("commit seed");
        db.checkpoint(CheckpointMode::Truncate).expect("cp");
        (db, conn)
    };

    let (_db_base, mut conn_base) = setup_db(&path_base);
    let (_db_audit, mut conn_audit) = setup_db(&path_audit);

    // 50 autocommit writes WITHOUT enable_audit.
    let t_no = Instant::now();
    for i in 0..50 {
        conn_base
            .execute_with(
                "INSERT INTO entries (note) VALUES (?1)",
                params![format!("plain_write_{i}")],
            )
            .expect("write without audit");
    }
    let no_audit_elapsed = t_no.elapsed();

    // 50 autocommit writes WITH enable_audit("pfip", 50).
    conn_audit.enable_audit("pfip", 50);
    let t_yes = Instant::now();
    for i in 0..50 {
        conn_audit
            .execute_with(
                "INSERT INTO entries (note) VALUES (?1)",
                params![format!("audited_write_SECRET_{i}")],
            )
            .expect("write with audit");
    }
    let with_audit_elapsed = t_yes.elapsed();

    let history_autocommit = conn_audit.audit_history(None).expect("audit_history");

    // Also test an unparameterized SQL statement to check plaintext logging in .audit.jsonl.
    conn_audit
        .execute("INSERT INTO entries (note) VALUES ('LITERAL_SECRET_VALUE')")
        .expect("write literal sql");

    // Also test writes INSIDE an explicit transaction with enable_audit active.
    conn_audit.begin().expect("begin audited tx");
    conn_audit
        .execute("INSERT INTO entries (note) VALUES ('inside_tx_write')")
        .expect("write inside tx");
    conn_audit.commit().expect("commit audited tx");
    let history_after_tx = conn_audit
        .audit_history(None)
        .expect("audit_history after tx");

    let audit_jsonl_path = dir_audit.path().join("with_audit.ferrous.audit.jsonl");
    let restore_dir_path = dir_audit.path().join("with_audit.ferrous.restore");
    let audit_jsonl_contents = fs::read_to_string(&audit_jsonl_path).unwrap_or_default();
    let audit_jsonl_param_leak = audit_jsonl_contents.contains("audited_write_SECRET_0");
    let audit_jsonl_literal_leak = audit_jsonl_contents.contains("LITERAL_SECRET_VALUE");
    let restore_dir_bytes = dir_size_bytes(&restore_dir_path);
    let audit_jsonl_bytes = fs::metadata(&audit_jsonl_path)
        .map(|m| m.len())
        .unwrap_or(0);
    let db_bytes = fs::metadata(&path_audit).map(|m| m.len()).unwrap_or(0);

    let ratio = with_audit_elapsed.as_secs_f64() / no_audit_elapsed.as_secs_f64().max(1e-9);
    println!(
        "[VERIFY-10] enable_audit(\"pfip\", 50) on 50 writes (500-row encrypted DB, db={}B): \
         without={:.2}ms ({:.3}ms/write), with={:.2}ms ({:.3}ms/write), overhead={:.2}x | \
         autocommit_entries={}, after_literal+tx_entries={} (in_tx_recorded={}) | \
         audit_jsonl={}B (param_leak={}, literal_sql_leak={}), restore_dir={}B",
        db_bytes,
        no_audit_elapsed.as_secs_f64() * 1000.0,
        no_audit_elapsed.as_secs_f64() * 1000.0 / 50.0,
        with_audit_elapsed.as_secs_f64() * 1000.0,
        with_audit_elapsed.as_secs_f64() * 1000.0 / 50.0,
        ratio,
        history_autocommit.len(),
        history_after_tx.len(),
        history_after_tx.len() > history_autocommit.len() + 1,
        audit_jsonl_bytes,
        audit_jsonl_param_leak,
        audit_jsonl_literal_leak,
        restore_dir_bytes,
    );

    assert_eq!(history_autocommit.len(), 50);
}

// ============================================================================
// 11. Full execution of migrations/0001_phase0_foundation.sql
// ============================================================================

#[test]
fn verify_11_migration_0001_phase0_foundation_full_check() {
    let db = Database::in_memory();
    let mut conn = db.connect();

    let statements = split_sql_statements(MIGRATION_0001);
    assert!(
        statements.len() >= 20,
        "expected >= 20 DDL statements in 0001_phase0_foundation.sql, got {}",
        statements.len()
    );

    let mut failures = Vec::new();
    for (idx, stmt) in statements.iter().enumerate() {
        if let Err(err) = conn.execute(stmt) {
            let diag = conn.diagnose(&err, Some(stmt));
            failures.push((idx + 1, stmt.clone(), err.to_string(), format!("{diag:?}")));
        }
    }

    if !failures.is_empty() {
        for (num, stmt, err, diag) in &failures {
            println!(
                "[VERIFY-11] FAILED Statement #{num} in 0001_phase0_foundation.sql:\n{stmt}\nError: {err}\nDiagnostic: {diag}\n"
            );
        }
    }

    // Set and verify PRAGMA user_version = 1.
    conn.execute("PRAGMA user_version = 1")
        .expect("set PRAGMA user_version = 1");
    let uv = exec_pragma(&mut conn, "PRAGMA user_version");
    assert_eq!(as_int(&uv.rows[0][0]), Some(1));

    // Verify PRAGMA integrity_check and PRAGMA foreign_key_check.
    let ic = exec_pragma(&mut conn, "PRAGMA integrity_check");
    assert_eq!(as_text(&ic.rows[0][0]), Some("ok"));
    let fkc = exec_pragma(&mut conn, "PRAGMA foreign_key_check");
    assert!(
        fkc.rows.is_empty(),
        "unexpected FK violations: {:?}",
        fkc.rows
    );

    // Seed every table in the Phase 0 schema with synthetic data.
    conn.execute(
        "INSERT INTO institution (name, kind, country, created_at) \
         VALUES ('Corretora Exemplo', 'broker', 'BR', '2026-01-01T12:00:00Z')",
    )
    .expect("insert institution");

    conn.execute(
        "INSERT INTO asset (kind, symbol, name, currency, identifiers, terms, reserved, price_source, status, created_at, updated_at) \
         VALUES ('stock_br', 'EXMP3', 'Exemplo SA', 'BRL', '{}', '{}', false, 'brapi', 'active', '2026-01-01T12:00:00Z', '2026-01-01T12:00:00Z')",
    )
    .expect("insert asset stock_br");

    // Partial unique index idx_asset_kind_symbol: two assets with NULL symbol and same kind MUST succeed.
    conn.execute(
        "INSERT INTO asset (kind, symbol, name, currency, created_at, updated_at) \
         VALUES ('real_estate', NULL, 'Imovel A', 'BRL', '2026-01-01T12:00:00Z', '2026-01-01T12:00:00Z')",
    )
    .expect("insert real_estate 1 with NULL symbol");
    conn.execute(
        "INSERT INTO asset (kind, symbol, name, currency, created_at, updated_at) \
         VALUES ('real_estate', NULL, 'Imovel B', 'BRL', '2026-01-01T12:00:00Z', '2026-01-01T12:00:00Z')",
    )
    .expect("insert real_estate 2 with NULL symbol");
    // Duplicate non-NULL (kind, symbol) MUST fail.
    let dup_asset = conn.execute(
        "INSERT INTO asset (kind, symbol, name, currency, created_at, updated_at) \
         VALUES ('stock_br', 'EXMP3', 'Dup', 'BRL', '2026-01-01T12:00:00Z', '2026-01-01T12:00:00Z')",
    );
    assert!(
        dup_asset.is_err(),
        "partial unique idx_asset_kind_symbol must reject duplicate"
    );

    conn.execute(
        "INSERT INTO account (institution_id, name, kind, tracking_mode, jurisdiction, currency, status, created_at, updated_at) \
         VALUES (1, 'Conta Principal', 'brokerage', 'ledger', 'br', 'BRL', 'active', '2026-01-01T12:00:00Z', '2026-01-01T12:00:00Z')",
    )
    .expect("insert account");

    // FK enforcement check.
    let bad_fk = conn.execute(
        "INSERT INTO account (institution_id, name, kind, tracking_mode, jurisdiction, currency, status, created_at, updated_at) \
         VALUES (9999, 'Conta Invalida', 'brokerage', 'ledger', 'br', 'BRL', 'active', '2026-01-01T12:00:00Z', '2026-01-01T12:00:00Z')",
    );
    assert!(
        bad_fk.is_err(),
        "FK constraint must reject unknown institution_id"
    );

    // Insert ledger_entry #1: buy with quantity & net_amount.
    conn.execute(
        "INSERT INTO ledger_entry (
            account_id, date, sequence, type, asset_id,
            quantity, unit_price, gross_amount, fees, net_amount,
            currency, external_id, fingerprint, source, created_by, created_at
        ) VALUES (
            1, '2026-01-10', 1, 'buy', 1,
            '100', '10.00', '1000.00', '2.00', '-1002.00',
            'BRL', 'ext-1', 'fp-1', 'manual', 'user', '2026-01-10T15:00:00Z'
        )",
    )
    .expect("insert buy entry");

    // Insert ledger_entry #2: deposit with NULL quantity and NULL asset_id!
    conn.execute(
        "INSERT INTO ledger_entry (
            account_id, date, sequence, type, asset_id,
            quantity, net_amount, currency, fingerprint, source, created_by, created_at
        ) VALUES (
            1, '2026-01-09', 1, 'deposit', NULL,
            NULL, '5000.00', 'BRL', 'fp-2', 'manual', 'user', '2026-01-09T10:00:00Z'
        )",
    )
    .expect("insert deposit entry with NULL quantity and NULL asset_id");

    // Insert ledger_entry #3: voided entry (must be filtered out of v_entry).
    conn.execute(
        "INSERT INTO ledger_entry (
            account_id, date, sequence, type, asset_id,
            quantity, net_amount, currency, external_id, fingerprint, source,
            created_by, created_at, voided_at, voided_by, void_reason
        ) VALUES (
            1, '2026-01-11', 1, 'buy', 1,
            '50', '-500.00', 'BRL', 'ext-1', 'fp-3', 'manual',
            'user', '2026-01-11T10:00:00Z', '2026-01-11T11:00:00Z', 'user', 'erro de digitacao'
        )",
    )
    .expect("insert voided entry reusing external_id (partial unique index allows voided)");

    // Valuation, position, holding, lot, audit_log, idempotency_key, api_token, setting.
    conn.execute(
        "INSERT INTO valuation (account_id, asset_id, date, amount, currency, source, created_by, created_at) \
         VALUES (1, 1, '2026-01-31', '1250.50', 'BRL', 'manual', 'user', '2026-01-31T18:00:00Z')",
    )
    .expect("insert valuation");
    conn.execute("INSERT INTO position (account_id, asset_id, quantity) VALUES (1, 1, '100')")
        .expect("insert position");
    conn.execute(
        "INSERT INTO holding (asset_id, jurisdiction, quantity, total_cost, avg_price, currency, total_cost_brl, avg_price_brl) \
         VALUES (1, 'br', '100', '1002.00', '10.02', 'BRL', '1002.00', '10.02')",
    )
    .expect("insert holding");
    conn.execute(
        "INSERT INTO lot (account_id, asset_id, origin_entry_id, date, initial_quantity, remaining_quantity, unit_cost, unit_cost_brl, currency) \
         VALUES (1, 1, 1, '2026-01-10', '100', '100', '10.02', '10.02', 'BRL')",
    )
    .expect("insert lot");
    conn.execute(
        "INSERT INTO audit_log (at, actor, capability, level, input, effect, reason) \
         VALUES ('2026-01-10T15:00:00Z', 'user', 'entry_record', 'reversible', '{}', '{}', NULL)",
    )
    .expect("insert audit_log");
    // Only insert into idempotency_key / setting if their DDL succeeded.
    if conn.table_schema("idempotency_key").unwrap().is_some() {
        conn.execute(
            "INSERT INTO idempotency_key (key, actor, capability, result, created_at) \
             VALUES ('idem-1', 'user', 'entry_record', '{}', '2026-01-10T15:00:00Z')",
        )
        .expect("insert idempotency_key");
    }
    conn.execute(
        "INSERT INTO api_token (name, token_hash, profile, created_at) \
         VALUES ('cli', 'deadbeef', 'full', '2026-01-01T00:00:00Z')",
    )
    .expect("insert api_token");
    if conn.table_schema("setting").unwrap().is_some() {
        conn.execute(
            "INSERT INTO setting (key, value, updated_at) \
             VALUES ('base_currency', '\"BRL\"', '2026-01-01T00:00:00Z')",
        )
        .expect("insert setting");
    }

    // Verify v_entry view: 2 non-voided rows (buy + deposit with NULL asset/quantity).
    let ve = conn
        .query("SELECT id, type, account_name, institution_name, asset_symbol, quantity, quantity_approx, net_amount, net_amount_approx FROM v_entry ORDER BY date ASC")
        .expect("query v_entry");
    assert_eq!(ve.rows.len(), 2, "v_entry must exclude voided entries");
    // Row 0: deposit (2026-01-09)
    assert_eq!(as_text(&ve.rows[0][1]), Some("deposit"));
    assert_eq!(ve.rows[0][4], None);
    assert_eq!(ve.rows[0][5], None);
    assert_eq!(ve.rows[0][6], None);
    assert_eq!(as_real(&ve.rows[0][8]), Some(5000.0));
    // Row 1: buy (2026-01-10)
    assert_eq!(as_text(&ve.rows[1][1]), Some("buy"));
    assert_eq!(as_text(&ve.rows[1][2]), Some("Conta Principal"));
    assert_eq!(as_text(&ve.rows[1][3]), Some("Corretora Exemplo"));
    assert_eq!(as_text(&ve.rows[1][4]), Some("EXMP3"));
    assert_eq!(as_real(&ve.rows[1][6]), Some(100.0));
    assert_eq!(as_real(&ve.rows[1][8]), Some(-1002.0));

    // Verify v_position view.
    let vp = conn
        .query("SELECT account_name, institution_name, asset_symbol, quantity, quantity_approx, total_cost, avg_price FROM v_position")
        .expect("query v_position");
    assert_eq!(vp.rows.len(), 1);
    assert_eq!(as_text(&vp.rows[0][0]), Some("Conta Principal"));
    assert_eq!(as_text(&vp.rows[0][1]), Some("Corretora Exemplo"));
    assert_eq!(as_text(&vp.rows[0][2]), Some("EXMP3"));
    assert_eq!(as_text(&vp.rows[0][3]), Some("100"));
    assert_eq!(as_real(&vp.rows[0][4]), Some(100.0));
    assert_eq!(as_text(&vp.rows[0][5]), Some("1002.00"));
    assert_eq!(as_text(&vp.rows[0][6]), Some("10.02"));

    // Final integrity & FK checks after populating tables.
    let ic2 = exec_pragma(&mut conn, "PRAGMA integrity_check");
    assert_eq!(as_text(&ic2.rows[0][0]), Some("ok"));
    let fkc2 = exec_pragma(&mut conn, "PRAGMA foreign_key_check");
    assert!(fkc2.rows.is_empty());
    let phys = conn.check_physical_integrity().expect("physical integrity");
    assert!(
        phys.total_pages > 0,
        "physical integrity report empty: {phys:?}"
    );

    // Also test whether double-quoting `"key"` makes the failing statements parse cleanly.
    if !failures.is_empty() {
        let db_quoted = Database::in_memory();
        let mut conn_quoted = db_quoted.connect();
        let quoted_sql = MIGRATION_0001
            .replace("    key TEXT", "    \"key\" TEXT")
            .replace("PRIMARY KEY (key,", "PRIMARY KEY (\"key\",");
        let mut quoted_failures = Vec::new();
        for (idx, stmt) in split_sql_statements(&quoted_sql).iter().enumerate() {
            if let Err(err) = conn_quoted.execute(stmt) {
                quoted_failures.push((idx + 1, err.to_string()));
            }
        }
        println!(
            "[VERIFY-11] Workaround check (quoting \"key\"): failures={:?}",
            quoted_failures
        );
    }

    println!(
        "[VERIFY-11] 0001_phase0_foundation.sql: {}/{} DDL statements succeeded; \
         PRAGMA user_version=1, integrity_check=ok, foreign_key_check=0 violations, \
         v_entry + v_position + partial unique indexes verified.",
        statements.len() - failures.len(),
        statements.len()
    );

    assert!(
        failures.is_empty(),
        "0001_phase0_foundation.sql had {} failing statement(s) in FerrousDB 0.1.0: {:?}",
        failures.len(),
        failures
            .iter()
            .map(|(n, _, e, _)| format!("#{n}: {e}"))
            .collect::<Vec<_>>()
    );
}
