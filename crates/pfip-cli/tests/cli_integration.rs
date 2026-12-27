use std::collections::BTreeSet;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as StdCommand, Stdio};
use std::time::{Duration, Instant};

use assert_cmd::Command;
use pfip_app::token::hash_token;
use pfip_cli::{
    CliSecrets, DEMO_PORTFOLIO_JSON, DemoPortfolio, ENV_KEY_BACKEND, ENV_PFIP_HOME, PfipConfig,
};
use pfip_store::{CURRENT_SCHEMA_VERSION, FerrousStore};
use predicates::prelude::*;
use serde_json::json;
use tempfile::TempDir;

/// Helper returning a `pfip` CLI command isolated to `pfip_home` with deterministic file key backend.
///
/// Every run of the binary goes through this helper or [`spawn_pfip_serve`]: with
/// `PFIP_KEY_BACKEND=file` the binary never opens the OS keyring (docs/arquitetura/seguranca.md,
/// "Segredos nos testes").
fn pfip_cmd(pfip_home: &Path) -> Command {
    let mut cmd = Command::cargo_bin("pfip").expect("pfip binary must exist");
    cmd.env(ENV_PFIP_HOME, pfip_home)
        .env(ENV_KEY_BACKEND, "file");
    cmd
}

/// Starts `pfip serve` in the background, isolated like [`pfip_cmd`].
fn spawn_pfip_serve(pfip_home: &Path) -> Child {
    StdCommand::new(assert_cmd::cargo::cargo_bin("pfip"))
        .arg("serve")
        .env(ENV_PFIP_HOME, pfip_home)
        .env(ENV_KEY_BACKEND, "file")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn `pfip serve`")
}

/// Extracts the first 64-character lowercase hexadecimal encryption key found in `output`.
fn extract_hex_key(output: &str) -> Option<String> {
    output
        .split(|c: char| !c.is_ascii_hexdigit())
        .find(|token| token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|s| s.to_ascii_lowercase())
}

/// Extracts the first `pfip_<64 hex>` bearer token found in `output`.
fn extract_bearer_token(output: &str) -> Option<String> {
    output
        .split_whitespace()
        .map(|part| part.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | '(')))
        .find(|token| {
            token.starts_with("pfip_")
                && token.len() == "pfip_".len() + 64
                && token["pfip_".len()..]
                    .chars()
                    .all(|c| c.is_ascii_hexdigit())
        })
        .map(ToOwned::to_owned)
}

/// Decodes a 64-hex key string into `[u8; 32]`.
fn decode_32_hex(key_hex: &str) -> [u8; 32] {
    let bytes = hex::decode(key_hex.trim()).expect("valid 64-hex key");
    assert_eq!(bytes.len(), 32, "key must be 32 bytes");
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    out
}

/// Picks an ephemeral free TCP port on `127.0.0.1`.
fn pick_ephemeral_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral loopback port");
    listener.local_addr().expect("local addr").port()
}

/// Lists all relative file paths under `root` for verifying no filesystem side effects.
fn snapshot_files(root: &Path) -> BTreeSet<PathBuf> {
    fn walk(base: &Path, dir: &Path, acc: &mut BTreeSet<PathBuf>) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(base, &path, acc);
                } else if let Ok(rel) = path.strip_prefix(base) {
                    acc.insert(rel.to_path_buf());
                }
            }
        }
    }
    let mut files = BTreeSet::new();
    walk(root, root, &mut files);
    files
}

/// Finds the first `.ferrous` backup file inside `backups_dir`.
fn find_first_backup(backups_dir: &Path) -> PathBuf {
    fs::read_dir(backups_dir)
        .expect("read backups dir")
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().and_then(|e| e.to_str()) == Some("ferrous"))
        .expect("expected at least one .ferrous backup file")
}

/// Ensures a spawned `pfip serve` child process is always terminated even on panic.
struct ChildGuard {
    child: Option<Child>,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self { child: Some(child) }
    }

    fn as_mut(&mut self) -> &mut Child {
        self.child.as_mut().expect("child still owned")
    }

    fn take(&mut self) -> Child {
        self.child.take().expect("child still owned")
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(unix)]
fn assert_mode_0600(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)
        .expect("stat file for mode 0600")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(
        mode,
        0o600,
        "expected 0600 permissions on {}, got {:o}",
        path.display(),
        mode
    );
}

#[test]
fn config_strict_parsing_rejects_unknown_keys() {
    // Direct parser checks
    let default_toml = PfipConfig::default_toml();
    let parsed = PfipConfig::parse_toml(&default_toml).expect("default config must parse");
    assert_eq!(parsed.server.port, 7341);
    assert_eq!(parsed.listen_addr().to_string(), "127.0.0.1:7341");

    let unknown_top = PfipConfig::parse_toml("unexpected_root_key = true\n");
    let err = unknown_top
        .expect_err("unknown top-level key must be rejected")
        .to_string();
    assert!(
        err.contains("unexpected_root_key"),
        "error should name unknown key, got: {err}"
    );

    let unknown_host = PfipConfig::parse_toml("[server]\nhost = \"0.0.0.0\"\nport = 7341\n");
    let err = unknown_host
        .expect_err("listen host must not be configurable")
        .to_string();
    assert!(
        err.contains("host"),
        "error should name disallowed key `host`, got: {err}"
    );

    // End-to-end CLI startup rejection with exit code 1 (not panic 101)
    let tmp = TempDir::new().expect("tempdir");
    let config_dir = tmp.path().join("config");
    fs::create_dir_all(&config_dir).expect("create config dir");
    fs::write(
        config_dir.join("config.toml"),
        "[server]\nport = 7341\nport_typo = 9999\n",
    )
    .expect("write invalid config");

    pfip_cmd(tmp.path())
        .arg("doctor")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("port_typo"));
}

#[test]
fn init_creates_config_encrypted_db_key_0600_and_key_export_confirm_saved() {
    let tmp = TempDir::new().expect("tempdir");

    let init_out = pfip_cmd(tmp.path())
        .arg("init")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let init_stdout = String::from_utf8_lossy(&init_out);

    let key_hex = extract_hex_key(&init_stdout)
        .expect("`pfip init` must print the generated 64-hex encryption key once");
    assert!(
        init_stdout.to_lowercase().contains("fora da máquina")
            || init_stdout.to_lowercase().contains("guarde")
            || init_stdout.to_lowercase().contains("backup"),
        "`pfip init` must warn the user to save the key offline; stdout: {init_stdout}"
    );

    let config_path = tmp.path().join("config/config.toml");
    let db_path = tmp.path().join("data/pfip.ferrous");
    let key_file = tmp.path().join("config/db.key");

    assert!(config_path.exists(), "config.toml must be created");
    assert!(db_path.exists(), "encrypted pfip.ferrous must be created");
    assert!(
        key_file.exists(),
        "fallback db.key must be created under PFIP_KEY_BACKEND=file"
    );

    #[cfg(unix)]
    {
        assert_mode_0600(&config_path);
        assert_mode_0600(&key_file);
    }

    // Verify DB is genuinely encrypted and opens with the printed key
    let key_bytes = decode_32_hex(&key_hex);
    let store = FerrousStore::open_encrypted(&db_path, key_bytes)
        .expect("encrypted DB must open with key printed by init");
    assert_eq!(
        store.schema_version().expect("schema version"),
        CURRENT_SCHEMA_VERSION
    );
    drop(store);

    // Doctor must warn before `--confirm-saved`
    let doctor_before = pfip_cmd(tmp.path())
        .arg("doctor")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let doctor_before_str = String::from_utf8_lossy(&doctor_before);
    assert!(
        doctor_before_str.to_lowercase().contains("confirm")
            || doctor_before_str.to_lowercase().contains("guardada"),
        "`pfip doctor` must warn until key backup is confirmed; stdout: {doctor_before_str}"
    );

    // Export key and confirm saved
    let export_out = pfip_cmd(tmp.path())
        .args(["key", "export", "--confirm-saved"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let export_stdout = String::from_utf8_lossy(&export_out);
    let exported_hex = extract_hex_key(&export_stdout)
        .expect("`pfip key export` must print the 64-hex encryption key");
    assert_eq!(exported_hex, key_hex);

    // Doctor warning for unconfirmed key backup must now be cleared
    let doctor_after = pfip_cmd(tmp.path())
        .arg("doctor")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let doctor_after_str = String::from_utf8_lossy(&doctor_after);
    assert!(
        !doctor_after_str.contains("--confirm-saved"),
        "`pfip doctor` should clear the unconfirmed key warning after `--confirm-saved`; stdout: {doctor_after_str}"
    );
}

#[test]
fn init_restore_imports_key_and_opens_existing_encrypted_db() {
    let source_home = TempDir::new().expect("source tempdir");

    let init_out = pfip_cmd(source_home.path())
        .arg("init")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let key_hex = extract_hex_key(&String::from_utf8_lossy(&init_out)).expect("key hex");

    // Record a distinctive token in source DB so we verify the restored machine reads existing data
    pfip_cmd(source_home.path())
        .args(["token", "create", "--name", "machine-a-token"])
        .assert()
        .success();

    // Fresh PFIP_HOME receiving only the copied encrypted database file
    let restored_home = TempDir::new().expect("restored tempdir");
    fs::create_dir_all(restored_home.path().join("data")).expect("create data dir");
    fs::copy(
        source_home.path().join("data/pfip.ferrous"),
        restored_home.path().join("data/pfip.ferrous"),
    )
    .expect("copy encrypted db");

    pfip_cmd(restored_home.path())
        .args(["init", "--restore", "--key", &key_hex])
        .assert()
        .success();

    #[cfg(unix)]
    assert_mode_0600(&restored_home.path().join("config/db.key"));

    // Existing encrypted DB data must now be readable on the restored environment
    pfip_cmd(restored_home.path())
        .args(["token", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("machine-a-token"));
}

/// `pfip init --restore` opens the database with the given key before storing it: a key that does
/// not open it is refused, and the stored key stays (docs/arquitetura/operacao.md, "Restauração").
#[test]
fn init_restore_with_a_wrong_key_keeps_the_stored_key() {
    let tmp = TempDir::new().expect("tempdir");
    let init_out = pfip_cmd(tmp.path())
        .arg("init")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let key_hex = extract_hex_key(&String::from_utf8_lossy(&init_out)).expect("key hex");
    let key_file = tmp.path().join("config/db.key");
    let stored_before = fs::read(&key_file).expect("read stored key");

    // Differs from the right key in every position.
    let wrong_hex: String = key_hex
        .chars()
        .map(|c| if c == 'a' { 'b' } else { 'a' })
        .collect();
    pfip_cmd(tmp.path())
        .args(["init", "--restore", "--key", &wrong_hex])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("não foi alterada"));
    let stored_after = fs::read(&key_file).expect("re-read stored key");
    assert!(
        stored_after == stored_before,
        "a key that does not open the database must not replace the stored one"
    );

    // The stored key still opens the database, and the right key is accepted.
    pfip_cmd(tmp.path())
        .args(["token", "create", "--name", "after-wrong-restore"])
        .assert()
        .success();
    pfip_cmd(tmp.path())
        .args(["init", "--restore", "--key", &key_hex])
        .assert()
        .success();
}

/// With a database and no key for it in this directory, `pfip init` refuses instead of storing a
/// new key that does not open it (docs/arquitetura/operacao.md, "Primeira execução").
#[test]
fn init_refuses_a_database_without_its_key() {
    let tmp = TempDir::new().expect("tempdir");
    pfip_cmd(tmp.path()).arg("init").assert().success();

    let key_file = tmp.path().join("config/db.key");
    let db_file = tmp.path().join("data/pfip.ferrous");
    fs::remove_file(&key_file).expect("remove stored key");
    let db_before = fs::read(&db_file).expect("read db");

    pfip_cmd(tmp.path())
        .arg("init")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("pfip init --restore"));
    assert!(!key_file.exists(), "no new key may be stored");
    let db_after = fs::read(&db_file).expect("re-read db");
    assert!(db_after == db_before, "the database must stay untouched");
}

#[test]
fn token_create_list_revoke_and_bridge_token_permissions() {
    let tmp = TempDir::new().expect("tempdir");

    let init_out = pfip_cmd(tmp.path())
        .arg("init")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let key_hex = extract_hex_key(&String::from_utf8_lossy(&init_out)).expect("key hex");

    let create_out = pfip_cmd(tmp.path())
        .args([
            "token",
            "create",
            "--name",
            "claude-code",
            "--profile",
            "full",
            "--write-bridge",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let create_stdout = String::from_utf8_lossy(&create_out);
    let raw_token = extract_bearer_token(&create_stdout)
        .expect("`pfip token create` must print raw `pfip_<64 hex>` token once");

    let bridge_file = tmp.path().join("config/bridge.token");
    assert!(bridge_file.exists(), "bridge.token must be written");
    #[cfg(unix)]
    assert_mode_0600(&bridge_file);
    assert_eq!(
        fs::read_to_string(&bridge_file)
            .expect("read bridge.token")
            .trim(),
        raw_token
    );

    pfip_cmd(tmp.path())
        .args([
            "token",
            "create",
            "--name",
            "readonly-client",
            "--profile",
            "read_only",
        ])
        .assert()
        .success();

    // Verify DB stores ONLY SHA-256 hash, never raw token
    let store = FerrousStore::open_encrypted(
        tmp.path().join("data/pfip.ferrous"),
        decode_32_hex(&key_hex),
    )
    .expect("open db");
    let rows = store
        .sql_query(
            "SELECT name, token_hash, profile FROM api_token WHERE name = 'claude-code'",
            10,
        )
        .expect("query api_token");
    assert_eq!(rows.row_count, 1);
    let stored_hash = rows.rows[0][1].as_str().expect("token_hash text");
    assert_eq!(stored_hash, hash_token(&raw_token));
    assert_ne!(stored_hash, raw_token);
    drop(store);

    // List tokens
    pfip_cmd(tmp.path())
        .args(["token", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("claude-code"))
        .stdout(predicate::str::contains("full"))
        .stdout(predicate::str::contains("readonly-client"))
        .stdout(predicate::str::contains("read_only"));

    // Revoke token
    pfip_cmd(tmp.path())
        .args(["token", "revoke", "--name", "readonly-client"])
        .assert()
        .success();

    // Verify revocation persisted in DB and shown in `token list`
    let store = FerrousStore::open_encrypted(
        tmp.path().join("data/pfip.ferrous"),
        decode_32_hex(&key_hex),
    )
    .expect("open db");
    let revoked_rows = store
        .sql_query(
            "SELECT revoked_at FROM api_token WHERE name = 'readonly-client'",
            10,
        )
        .expect("query revoked_at");
    assert_eq!(revoked_rows.row_count, 1);
    assert!(
        !revoked_rows.rows[0][0].is_null(),
        "revoked_at must be set after `token revoke`"
    );
    drop(store);

    pfip_cmd(tmp.path())
        .args(["token", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("readonly-client"))
        .stdout(predicate::str::contains("revog").or(predicate::str::contains("revoked")));
}

#[test]
fn mcp_config_prints_exact_snippets_without_modifying_files() {
    let tmp = TempDir::new().expect("tempdir");
    let config_dir = tmp.path().join("config");
    fs::create_dir_all(&config_dir).expect("create config dir");
    fs::write(config_dir.join("config.toml"), "[server]\nport = 7455\n").expect("write config");

    let before = snapshot_files(tmp.path());

    pfip_cmd(tmp.path())
        .args(["mcp-config", "claude-code"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "claude mcp add --transport http pfip http://127.0.0.1:7455/mcp",
        ))
        .stdout(predicate::str::contains("Authorization: Bearer"));

    pfip_cmd(tmp.path())
        .args(["mcp-config", "claude-desktop"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"mcpServers\""))
        .stdout(predicate::str::contains("\"pfip\""))
        .stdout(predicate::str::contains("\"command\""))
        .stdout(predicate::str::contains("\"mcp\""));

    pfip_cmd(tmp.path())
        .args(["mcp-config", "all"])
        .assert()
        .success()
        .stdout(predicate::str::contains("claude mcp add"))
        .stdout(predicate::str::contains("\"mcpServers\""));

    let after = snapshot_files(tmp.path());
    assert_eq!(
        before, after,
        "`pfip mcp-config` must never create or modify files"
    );
}

#[test]
fn dev_seed_creates_isolated_demo_db_with_valid_derived_positions() {
    let demo_dir = TempDir::new().expect("demo tempdir");
    let unused_home = TempDir::new().expect("unused home tempdir");

    pfip_cmd(unused_home.path())
        .args(["dev", "seed", "--dir"])
        .arg(demo_dir.path())
        .assert()
        .success();

    // Must NOT touch unused_home when `--dir` is provided
    assert!(
        !unused_home.path().join("data/pfip.ferrous").exists(),
        "`pfip dev seed --dir` must stay isolated from PFIP_HOME"
    );

    let key_hex =
        fs::read_to_string(demo_dir.path().join("config/db.key")).expect("demo db.key must exist");
    let store = FerrousStore::open_encrypted(
        demo_dir.path().join("data/pfip.ferrous"),
        decode_32_hex(&key_hex),
    )
    .expect("open seeded encrypted demo DB");

    let expected: DemoPortfolio =
        serde_json::from_str(DEMO_PORTFOLIO_JSON).expect("parse demo_portfolio.json");

    let count_of = |table: &str| -> usize {
        let res = store
            .sql_query(&format!("SELECT COUNT(*) FROM {table}"), 10)
            .expect("count query");
        res.rows[0][0].as_u64().expect("count int") as usize
    };

    assert_eq!(count_of("institution"), expected.institutions.len());
    assert_eq!(count_of("account"), expected.accounts.len());
    assert_eq!(count_of("asset"), expected.assets.len());
    assert_eq!(count_of("ledger_entry"), expected.entries.len());
    assert_eq!(count_of("valuation"), expected.valuations.len());
    assert!(
        count_of("position") > 0,
        "derived `position` table must be populated"
    );
    assert!(
        count_of("holding") > 0,
        "derived `holding` table must be populated"
    );
    assert!(
        count_of("lot") > 0,
        "derived `lot` table must be populated for fixed-income lots"
    );

    // Phase 1 market data & snapshots
    assert!(
        count_of("price") >= 30,
        "Phase 1 prices must be populated by `dev seed`"
    );
    assert!(
        count_of("fx_rate") >= 4,
        "Phase 1 PTAX USD/BRL rates must be populated by `dev seed`"
    );
    assert!(
        count_of("index_value") >= 700,
        "Phase 1 BCB CDI/IPCA index series must be populated by `dev seed`"
    );
    assert!(
        count_of("holiday") >= 30,
        "Phase 1 BR national holidays (2024-2026) must be populated by `dev seed`"
    );
    assert_eq!(
        count_of("portfolio_snapshot"),
        4,
        "4 historical daily portfolio_snapshot rows must be populated"
    );
    assert!(
        count_of("snapshot_position") > 0,
        "snapshot_position rows must be populated"
    );
    let snap_dates = store
        .sql_query("SELECT date FROM portfolio_snapshot ORDER BY date ASC", 10)
        .expect("query snapshot dates");
    let dates: Vec<&str> = snap_dates
        .rows
        .iter()
        .filter_map(|r| r[0].as_str())
        .collect();
    assert_eq!(
        dates,
        vec!["2025-12-31", "2026-11-30", "2026-12-06", "2026-12-07"]
    );

    let integrity = store.check_integrity().expect("integrity check");
    assert!(integrity.integrity_ok, "seeded DB integrity must pass");
    assert_eq!(integrity.foreign_key_violations, 0);
    assert!(integrity.derived_consistent, "derived tables must match");

    assert_demo_connections(store);
}

/// Phase 8 demo: the wallet routine stored a match and a small mismatch with an open
/// `wallet_mismatch` alert, and `coinbase_sync` left one batch in review, built from a
/// `connection_data` document, with an open `batch_review` alert. Phase 9 demo: `pluggy_sync`
/// left one batch of the Open Finance in review, a reading on `pluggy` that matches the
/// position after it, and the `connection_attention` alert of the consent ending.
fn assert_demo_connections(store: FerrousStore) {
    use std::sync::Arc;

    use pfip_app::{Actor, AppService, Store, TokenProfile};

    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime.block_on(async move {
        let service = AppService::with_system_clock(Arc::new(store) as Arc<dyn Store>);
        let call = |name: &'static str, input: serde_json::Value| {
            let service = &service;
            async move {
                service
                    .call_json(name, Actor::cli(), TokenProfile::Full, input)
                    .await
                    .unwrap_or_else(|err| panic!("{name}: {err}"))
            }
        };

        let batches = call("import_batch_list", json!({})).await;
        let routine_batches: Vec<&serde_json::Value> = batches["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter(|b| b["created_by"] == json!("system:coinbase_sync"))
            .collect();
        assert_eq!(routine_batches.len(), 1, "one routine batch: {batches}");
        let pluggy_batches = batches["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter(|b| b["created_by"] == json!("system:pluggy_sync"))
            .count();
        assert_eq!(pluggy_batches, 1, "one Open Finance batch: {batches}");
        let documents = call("document_list", json!({"kind": "connection_data"})).await;
        assert_eq!(
            documents["items"].as_array().map(Vec::len),
            Some(2),
            "each routine keeps what it read in a connection_data document: {documents}"
        );

        let balances = call("wallet_balance_get", json!({})).await;
        let wallet = balances["accounts"]
            .as_array()
            .expect("accounts")
            .iter()
            .find(|a| a["source"] == json!("wallet_sync"))
            .expect("wallet account");
        let asset = |symbol: &str| {
            wallet["assets"]
                .as_array()
                .expect("assets")
                .iter()
                .find(|a| a["symbol"] == json!(symbol))
                .unwrap_or_else(|| panic!("{symbol} in {wallet}"))
                .clone()
        };
        assert_eq!(asset("ETHD")["status"], json!("mismatch"), "{wallet}");
        assert_eq!(asset("ETHD")["networks"].as_array().map(Vec::len), Some(2));
        assert_eq!(asset("USDDEMO")["status"], json!("match"), "{wallet}");
        assert!(
            !balances.to_string().to_lowercase().contains("0x7e4a91c2"),
            "the address never leaves in a response"
        );
        let institution = balances["accounts"]
            .as_array()
            .expect("accounts")
            .iter()
            .find(|a| a["source"] == json!("pluggy_sync"))
            .expect("Open Finance account");
        let solr = institution["assets"]
            .as_array()
            .expect("assets")
            .iter()
            .find(|a| a["symbol"] == json!("SOLR4"))
            .expect("SOLR4");
        assert_eq!(solr["status"], json!("match"), "{institution}");
        assert_eq!(solr["networks"][0]["network"], json!("pluggy"));

        let connections = call("connection_list", json!({})).await;
        let text = connections.to_string();
        assert!(text.contains("\"kind\":\"pluggy\""), "{text}");
        assert!(
            !text.contains("7c4f0b6e-0000-4000-8000-0000000000d1"),
            "the item id never leaves in a response"
        );

        let alerts = call("alert_list", json!({})).await;
        let open_kinds: Vec<&str> = alerts["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter(|a| a["status"] == json!("open"))
            .filter_map(|a| a["kind"].as_str())
            .collect();
        assert!(open_kinds.contains(&"wallet_mismatch"), "{alerts}");
        assert!(open_kinds.contains(&"batch_review"), "{alerts}");
        assert!(open_kinds.contains(&"connection_attention"), "{alerts}");
    });
}

#[test]
fn backup_list_verify_export_and_offline_restore_flow() {
    let tmp = TempDir::new().expect("tempdir");
    let extra_dir = TempDir::new().expect("extra backup tempdir");
    let export_dir = TempDir::new().expect("export tempdir");

    // Seed demo portfolio so backup verify compares non-zero net worth
    pfip_cmd(tmp.path())
        .args(["dev", "seed", "--dir"])
        .arg(tmp.path())
        .assert()
        .success();

    // Configure extra_dir in config.toml
    let extra_toml = format!(
        "[backup]\nextra_dir = '{}'\nkeep_daily = 7\nkeep_weekly = 4\nkeep_monthly = 12\n",
        extra_dir.path().display()
    );
    fs::write(tmp.path().join("config/config.toml"), extra_toml).expect("write config.toml");

    // 1. backup now
    pfip_cmd(tmp.path())
        .args(["backup", "now"])
        .assert()
        .success();

    let backup_file = find_first_backup(&tmp.path().join("data/backups"));
    let backup_name = backup_file
        .file_name()
        .expect("backup filename")
        .to_string_lossy()
        .to_string();
    assert!(
        extra_dir.path().join(&backup_name).exists(),
        "backup must be mirrored to configured extra_dir"
    );

    // 2. backup list
    pfip_cmd(tmp.path())
        .args(["backup", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains(&backup_name));

    // 3. backup verify
    pfip_cmd(tmp.path())
        .args(["backup", "verify"])
        .assert()
        .success();

    // 4. export <dir> with explicit plaintext warning
    let export_out = pfip_cmd(tmp.path())
        .arg("export")
        .arg(export_dir.path())
        .assert()
        .success()
        .get_output()
        .clone();
    let export_combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&export_out.stdout),
        String::from_utf8_lossy(&export_out.stderr)
    )
    .to_lowercase();
    assert!(
        export_combined.contains("texto claro") || export_combined.contains("apag"),
        "`pfip export` must display an explicit plaintext warning; output: {export_combined}"
    );
    assert!(export_dir.path().join("manifest.json").exists());
    assert!(export_dir.path().join("schema.sql").exists());
    assert!(export_dir.path().join("ledger_entry.jsonl").exists());

    // 5. Mutate DB after backup, then restore offline
    pfip_cmd(tmp.path())
        .args(["token", "create", "--name", "post-backup-mutation"])
        .assert()
        .success();

    pfip_cmd(tmp.path())
        .arg("restore")
        .arg(&backup_file)
        .assert()
        .success();

    // Token created after backup must no longer exist after restore
    pfip_cmd(tmp.path())
        .args(["token", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("post-backup-mutation").not());
}

#[test]
fn restore_point_list_and_offline_restore_flow() {
    let tmp = TempDir::new().expect("tempdir");

    let init_out = pfip_cmd(tmp.path())
        .arg("init")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let key_hex = extract_hex_key(&String::from_utf8_lossy(&init_out)).expect("key hex");

    pfip_cmd(tmp.path())
        .args(["token", "create", "--name", "before-rp-token"])
        .assert()
        .success();

    // Create a named restore point via FerrousStore + AppService port
    let store = FerrousStore::open_encrypted(
        tmp.path().join("data/pfip.ferrous"),
        decode_32_hex(&key_hex),
    )
    .expect("open store");
    let rt = tokio::runtime::Runtime::new().expect("tokio rt");
    rt.block_on(async {
        use pfip_app::StoreExt;
        store
            .with_write(false, |tx| {
                tx.create_restore_point("rp-phase0-check", "2026-12-07T12:00:00Z")
            })
            .await
            .expect("create restore point");
    });
    drop(store);

    // Mutate DB after restore point
    pfip_cmd(tmp.path())
        .args(["token", "create", "--name", "after-rp-token"])
        .assert()
        .success();

    // List restore points
    pfip_cmd(tmp.path())
        .args(["restore-point", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("rp-phase0-check"));

    // Restore offline
    pfip_cmd(tmp.path())
        .args(["restore-point", "restore", "rp-phase0-check"])
        .assert()
        .success();

    // `before-rp-token` remains, `after-rp-token` is reverted
    pfip_cmd(tmp.path())
        .args(["token", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("before-rp-token"))
        .stdout(predicate::str::contains("after-rp-token").not());
}

#[test]
fn doctor_checks_rebuild_rehearse_and_leaks_zero_financial_values() {
    let tmp = TempDir::new().expect("tempdir");

    pfip_cmd(tmp.path())
        .args(["dev", "seed", "--dir"])
        .arg(tmp.path())
        .assert()
        .success();

    let doctor_out = pfip_cmd(tmp.path())
        .arg("doctor")
        .assert()
        .success()
        .get_output()
        .clone();
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&doctor_out.stdout),
        String::from_utf8_lossy(&doctor_out.stderr)
    );

    // Must never leak financial amounts or position tickers from demo_portfolio.json
    for forbidden in [
        "380000", "35300", "23840", "15303", "12504", "HRZN3", "SOLR4", "VERT11",
    ] {
        assert!(
            !combined.contains(forbidden),
            "`pfip doctor` must NEVER output financial values or holdings (`{forbidden}` found): {combined}"
        );
    }

    // Must mention key fallback / extra_dir warnings
    let lower = combined.to_lowercase();
    assert!(
        lower.contains("extra_dir") || lower.contains("fora da máquina"),
        "`pfip doctor` must warn when `extra_dir` is empty; output: {combined}"
    );
    assert!(
        lower.contains("arquivo") || lower.contains("fallback") || lower.contains("chave"),
        "`pfip doctor` must report key storage status; output: {combined}"
    );

    // `--rebuild` rebuilds derived tables without leaking financial values
    let rebuild_out = pfip_cmd(tmp.path())
        .args(["doctor", "--rebuild"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let rebuild_str = String::from_utf8_lossy(&rebuild_out);
    for forbidden in ["380000", "35300", "23840", "15303", "HRZN3"] {
        assert!(
            !rebuild_str.contains(forbidden),
            "`pfip doctor --rebuild` must NEVER output financial values"
        );
    }

    // `--rehearse-migration` rehearses on an isolated copy without failing
    pfip_cmd(tmp.path())
        .args(["doctor", "--rehearse-migration"])
        .assert()
        .success();
}

#[tokio::test]
async fn serve_responds_to_health_authenticated_mcp_and_blocks_offline_restore() {
    let tmp = TempDir::new().expect("tempdir");
    let port = pick_ephemeral_port();

    let init_out = pfip_cmd(tmp.path())
        .arg("init")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let key_hex = extract_hex_key(&String::from_utf8_lossy(&init_out)).expect("key hex");

    // Configure ephemeral port in config.toml
    fs::write(
        tmp.path().join("config/config.toml"),
        format!("[server]\nport = {port}\n"),
    )
    .expect("write config.toml with ephemeral port");

    // Create API token for authenticated /mcp calls
    let token_out = pfip_cmd(tmp.path())
        .args(["token", "create", "--name", "serve-test-client"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let raw_token =
        extract_bearer_token(&String::from_utf8_lossy(&token_out)).expect("raw bearer token");

    // Create a backup and restore point before starting `pfip serve`
    pfip_cmd(tmp.path())
        .args(["backup", "now"])
        .assert()
        .success();
    let backup_file = find_first_backup(&tmp.path().join("data/backups"));

    let store = FerrousStore::open_encrypted(
        tmp.path().join("data/pfip.ferrous"),
        decode_32_hex(&key_hex),
    )
    .expect("open store");
    {
        use pfip_app::StoreExt;
        store
            .with_write(false, |tx| {
                tx.create_restore_point("rp-serve-guard", "2026-12-07T12:00:00Z")
            })
            .await
            .expect("create restore point");
    }
    drop(store);

    // Spawn `pfip serve` in background
    let mut guard = ChildGuard::new(spawn_pfip_serve(tmp.path()));

    // Wait for /health to become ready (or fail immediately if child exited early)
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .expect("reqwest client");
    let health_url = format!("http://127.0.0.1:{port}/health");
    let deadline = Instant::now() + Duration::from_secs(10);

    loop {
        if let Some(status) = guard.as_mut().try_wait().expect("try_wait") {
            let output = guard.take().wait_with_output().expect("collect output");
            panic!(
                "`pfip serve` exited prematurely with {status}.\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }

        if let Ok(resp) = client.get(&health_url).send().await
            && resp.status().is_success()
        {
            let body: serde_json::Value = resp.json().await.expect("health JSON");
            assert_eq!(body["status"], "ok");
            break;
        }

        assert!(
            Instant::now() < deadline,
            "timed out waiting for `pfip serve` on {health_url}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Unauthenticated /mcp must return 401
    let mcp_url = format!("http://127.0.0.1:{port}/mcp");
    let init_payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "cli-test", "version": "0.1.0" }
        }
    });

    let unauth_resp = client
        .post(&mcp_url)
        .header("Accept", "application/json, text/event-stream")
        .json(&init_payload)
        .send()
        .await
        .expect("unauth request");
    assert_eq!(unauth_resp.status(), reqwest::StatusCode::UNAUTHORIZED);

    // Authenticated /mcp must succeed and identify server as `pfip`
    let auth_resp = client
        .post(&mcp_url)
        .bearer_auth(&raw_token)
        .header("Accept", "application/json, text/event-stream")
        .json(&init_payload)
        .send()
        .await
        .expect("auth request");
    assert!(
        auth_resp.status().is_success(),
        "authenticated /mcp failed with {}",
        auth_resp.status()
    );
    let body_text = auth_resp.text().await.expect("read mcp response");
    assert!(
        body_text.contains("\"pfip\""),
        "MCP initialize response must identify server `pfip`; got: {body_text}"
    );

    // Offline restore commands MUST refuse to run while `pfip serve` is active (exit code 1)
    pfip_cmd(tmp.path())
        .arg("restore")
        .arg(&backup_file)
        .assert()
        .code(1)
        .stderr(
            predicate::str::contains("em execução").or(predicate::str::contains("Pare o serviço")),
        );

    pfip_cmd(tmp.path())
        .args(["restore-point", "restore", "rp-serve-guard"])
        .assert()
        .code(1)
        .stderr(
            predicate::str::contains("em execução").or(predicate::str::contains("Pare o serviço")),
        );

    // Graceful shutdown via SIGTERM on Unix
    #[cfg(unix)]
    {
        let pid = guard.as_mut().id();
        let status = StdCommand::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .expect("send SIGTERM to pfip serve");
        assert!(status.success(), "kill -TERM should succeed");

        let shutdown_deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(exit) = guard.as_mut().try_wait().expect("wait after SIGTERM") {
                assert!(
                    exit.success(),
                    "`pfip serve` should exit cleanly on SIGTERM, got: {exit}"
                );
                let _ = guard.take().wait();
                break;
            }
            assert!(
                Instant::now() < shutdown_deadline,
                "`pfip serve` did not shut down cleanly within 5s after SIGTERM"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    // Verify daily rotating log file was created under logs/
    let log_files: Vec<_> = fs::read_dir(tmp.path().join("logs"))
        .expect("read logs dir")
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("pfip.log"))
        .collect();
    assert!(
        !log_files.is_empty(),
        "`pfip serve` must create daily rotating log files in logs/"
    );
}

#[tokio::test]
async fn mcp_stdio_bridge_enforces_0600_and_forwards_to_serve() {
    let tmp = TempDir::new().expect("tempdir");
    let port = pick_ephemeral_port();

    pfip_cmd(tmp.path()).arg("init").assert().success();
    fs::write(
        tmp.path().join("config/config.toml"),
        format!("[server]\nport = {port}\n"),
    )
    .expect("write config.toml");

    pfip_cmd(tmp.path())
        .args([
            "token",
            "create",
            "--name",
            "claude-desktop",
            "--write-bridge",
        ])
        .assert()
        .success();

    let bridge_file = tmp.path().join("config/bridge.token");

    // On Unix, overly broad permissions (0644) MUST be refused by `pfip mcp`
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&bridge_file, fs::Permissions::from_mode(0o644))
            .expect("widen perms to 0644");
        pfip_cmd(tmp.path())
            .arg("mcp")
            .assert()
            .code(1)
            .stderr(predicate::str::contains("0600").or(predicate::str::contains("chmod 600")));
        fs::set_permissions(&bridge_file, fs::Permissions::from_mode(0o600))
            .expect("restore perms to 0600");
    }

    let codex_credential = tmp.path().join("credencial codex.token");
    pfip_cmd(tmp.path())
        .args(["mcp", "--token-file"])
        .arg(&codex_credential)
        .assert()
        .failure()
        .stderr(predicate::str::contains("--token-file"));
    fs::copy(&bridge_file, &codex_credential).expect("copy test credential");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&codex_credential, fs::Permissions::from_mode(0o644))
            .expect("widen custom credential permissions");
        pfip_cmd(tmp.path())
            .args(["mcp", "--token-file"])
            .arg(&codex_credential)
            .assert()
            .failure()
            .stderr(predicate::str::contains("chmod 600"));
        fs::set_permissions(&codex_credential, fs::Permissions::from_mode(0o600))
            .expect("restore custom credential permissions");
    }

    // Start `pfip serve` and send a real JSON-RPC initialize over `pfip mcp` stdin/stdout
    let mut guard = ChildGuard::new(spawn_pfip_serve(tmp.path()));

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .no_proxy()
        .build()
        .expect("reqwest client");
    let health_url = format!("http://127.0.0.1:{port}/health");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = guard.as_mut().try_wait().expect("try_wait") {
            let output = guard.take().wait_with_output().expect("collect output");
            panic!(
                "`pfip serve` exited early ({status}): {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        if let Ok(resp) = client.get(&health_url).send().await
            && resp.status().is_success()
        {
            break;
        }
        assert!(Instant::now() < deadline, "timed out waiting for serve");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let init_line = format!(
        "{}\n",
        json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "claude-desktop-test", "version": "0.1.0" }
            }
        })
    );

    pfip_cmd(tmp.path())
        .arg("mcp")
        .write_stdin(init_line.clone())
        .assert()
        .success()
        .stdout(predicate::str::contains("\"id\":42"))
        .stdout(predicate::str::contains("\"pfip\""));

    pfip_cmd(tmp.path())
        .args(["mcp", "--token-file"])
        .arg(&codex_credential)
        .write_stdin(init_line)
        .assert()
        .success()
        .stdout(predicate::str::contains("\"id\":42"))
        .stdout(predicate::str::contains("\"pfip\""));

    #[cfg(unix)]
    {
        let pid = guard.as_mut().id();
        let _ = StdCommand::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status();
        let _ = guard.take().wait();
    }
}

#[test]
fn doctor_reports_uninitialized_failures_insecure_perms_and_invalid_key_backend() {
    let empty_home = TempDir::new().expect("empty home");

    // Uninitialized PFIP_HOME fails doctor (missing key + missing DB)
    pfip_cmd(empty_home.path())
        .arg("doctor")
        .assert()
        .code(1)
        .stdout(predicate::str::contains("[FALHA] chave"))
        .stdout(predicate::str::contains("[FALHA] banco"));

    // Invalid PFIP_KEY_BACKEND value fails cleanly
    pfip_cmd(empty_home.path())
        .env(ENV_KEY_BACKEND, "unsupported_backend")
        .arg("doctor")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("unsupported_backend"));

    // Initialized env with 0644 config.toml -> warns about permissions, extra_dir, key confirm, backup verify
    let init_home = TempDir::new().expect("init home");
    pfip_cmd(init_home.path()).arg("init").assert().success();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            init_home.path().join("config/config.toml"),
            fs::Permissions::from_mode(0o644),
        )
        .expect("chmod 0644 config.toml");
    }

    let doc = pfip_cmd(init_home.path())
        .arg("doctor")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let doc_str = String::from_utf8_lossy(&doc);
    assert!(doc_str.contains("[AVISO] chave_guardada"));
    assert!(doc_str.contains("[AVISO] copia_fora_da_maquina"));
    assert!(doc_str.contains("[AVISO] teste_restauracao"));
    #[cfg(unix)]
    assert!(doc_str.contains("[AVISO] permissoes"));
}

#[test]
fn restore_restore_point_and_init_error_paths_via_cli() {
    let tmp = TempDir::new().expect("tempdir");

    // `init --key` without `--restore` fails
    pfip_cmd(tmp.path())
        .args(["init", "--key", &"a".repeat(64)])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("--restore"));

    // `restore` on non-existent file fails
    pfip_cmd(tmp.path())
        .arg("restore")
        .arg(tmp.path().join("does-not-exist.ferrous"))
        .assert()
        .code(1)
        .stderr(predicate::str::contains("não encontrado"));

    // `restore` on existing file before `init` (no key) fails
    let dummy_backup = tmp.path().join("dummy.ferrous");
    fs::write(&dummy_backup, b"not-a-db").expect("write dummy backup");
    pfip_cmd(tmp.path())
        .arg("restore")
        .arg(&dummy_backup)
        .assert()
        .code(1)
        .stderr(predicate::str::contains("Chave"));

    // Initialize cleanly, then verify second `pfip init` refuses to overwrite
    pfip_cmd(tmp.path()).arg("init").assert().success();
    pfip_cmd(tmp.path())
        .arg("init")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("já foi inicializado"));

    // `restore-point restore` on non-existent point fails
    pfip_cmd(tmp.path())
        .args(["restore-point", "restore", "missing-restore-point"])
        .assert()
        .code(1);
}

/// Two directories, one port: only the directory of the running service sees it.
#[test]
fn a_service_of_another_directory_is_not_taken_for_this_one() {
    let port = pick_ephemeral_port();
    let config = PfipConfig::default_toml().replace("port = 7341", &format!("port = {port}"));
    let (serving, idle) = (
        TempDir::new().expect("tempdir"),
        TempDir::new().expect("tempdir"),
    );
    for home in [&serving, &idle] {
        pfip_cmd(home.path()).arg("init").assert().success();
        fs::write(home.path().join("config/config.toml"), &config).expect("write config.toml");
        pfip_cmd(home.path())
            .args(["backup", "now"])
            .assert()
            .success();
    }

    let mut guard = ChildGuard::new(spawn_pfip_serve(serving.path()));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(
            guard.as_mut().try_wait().expect("try_wait").is_none(),
            "`pfip serve` exited prematurely"
        );
        let out = pfip_cmd(serving.path())
            .arg("doctor")
            .output()
            .expect("run doctor");
        if String::from_utf8_lossy(&out.stdout).contains("Serviço respondendo") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the service"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    // The directory being served refuses offline commands.
    pfip_cmd(serving.path())
        .arg("restore")
        .arg(find_first_backup(&serving.path().join("data/backups")))
        .assert()
        .code(1)
        .stderr(predicate::str::contains("em execução"));
    pfip_cmd(serving.path())
        .arg("serve")
        .assert()
        .code(1)
        .stderr(predicate::str::contains("em execução"));

    // The other one works offline, says whose port it is, and cannot serve on it.
    pfip_cmd(idle.path())
        .arg("doctor")
        .assert()
        .stdout(predicate::str::contains("Serviço parado").and(predicate::str::contains("em uso")));
    pfip_cmd(idle.path())
        .arg("restore")
        .arg(find_first_backup(&idle.path().join("data/backups")))
        .assert()
        .success();
    pfip_cmd(idle.path()).arg("serve").assert().code(1).stderr(
        predicate::str::contains(format!("porta {port}")).and(predicate::str::contains("em uso")),
    );
}

fn extract_login_url(output: &str) -> Option<String> {
    output
        .split_whitespace()
        .find(|tok| tok.starts_with("http://127.0.0.1:") && tok.contains("/login?code="))
        .map(ToOwned::to_owned)
}

fn extract_session_cookie_pair(set_cookie_header: &str) -> Option<String> {
    set_cookie_header
        .split(';')
        .next()
        .map(str::trim)
        .filter(|pair| pair.starts_with("pfip_session="))
        .map(ToOwned::to_owned)
}

#[test]
fn secret_set_stores_0600_file_never_echoes_secret_and_loads_via_cli_secrets() {
    use pfip_cli::PfipPaths;
    use pfip_cli::secrets::SecretValue;
    use pfip_market::{
        SECRET_BRAPI_TOKEN, SECRET_COINGECKO_API_KEY, SECRET_TWELVEDATA_API_KEY, Secrets,
    };

    let tmp = TempDir::new().expect("tempdir");
    pfip_cmd(tmp.path()).arg("init").assert().success();

    let out = pfip_cmd(tmp.path())
        .args(["secret", "set", "brapi", "--value", "test-key-123"])
        .assert()
        .success()
        .get_output()
        .clone();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    // The failure message names the stream, never its content: it would hold the secret.
    assert!(
        !stdout.contains("test-key-123"),
        "`pfip secret set` must NEVER echo the secret value to stdout"
    );
    assert!(
        !stderr.contains("test-key-123"),
        "`pfip secret set` must NEVER echo the secret value to stderr"
    );

    let brapi_file = tmp.path().join("config/secrets/brapi.key");
    assert!(brapi_file.exists(), "brapi.key must be persisted");
    #[cfg(unix)]
    assert_mode_0600(&brapi_file);
    assert_eq!(
        SecretValue::new(
            fs::read_to_string(&brapi_file)
                .expect("read brapi.key")
                .trim()
        ),
        SecretValue::new("test-key-123")
    );

    // Also test stdin input for coingecko and --value for twelvedata
    let cg_out = pfip_cmd(tmp.path())
        .args(["secret", "set", "coingecko"])
        .write_stdin("cg-secret-stdin-456\n")
        .assert()
        .success()
        .get_output()
        .clone();
    assert!(!String::from_utf8_lossy(&cg_out.stdout).contains("cg-secret-stdin-456"));
    assert!(!String::from_utf8_lossy(&cg_out.stderr).contains("cg-secret-stdin-456"));

    pfip_cmd(tmp.path())
        .args(["secret", "set", "twelvedata", "--value", "td-secret-789"])
        .assert()
        .success();

    // Unknown secret name fails cleanly
    pfip_cmd(tmp.path())
        .args(["secret", "set", "unknown_provider", "--value", "abc"])
        .assert()
        .code(1);

    // CliSecrets exposes all 3 stored keys under pfip-market canonical names and redacts Debug.
    let paths = PfipPaths::from_home(tmp.path());
    let secrets = CliSecrets::new(paths);
    assert_eq!(
        secrets.get_secret(SECRET_BRAPI_TOKEN).map(SecretValue::new),
        Some(SecretValue::new("test-key-123"))
    );
    assert_eq!(
        secrets
            .get_secret(SECRET_COINGECKO_API_KEY)
            .map(SecretValue::new),
        Some(SecretValue::new("cg-secret-stdin-456"))
    );
    assert_eq!(
        secrets
            .get_secret(SECRET_TWELVEDATA_API_KEY)
            .map(SecretValue::new),
        Some(SecretValue::new("td-secret-789"))
    );
    let dbg = format!("{secrets:?}");
    assert!(!dbg.contains("test-key-123"));
    assert!(!dbg.contains("cg-secret-stdin-456"));
    assert!(!dbg.contains("td-secret-789"));
}

#[tokio::test]
async fn phase1_open_login_dashboard_api_openapi_sse_and_dashboard_revoke_e2e() {
    let tmp = TempDir::new().expect("tempdir");
    let port = pick_ephemeral_port();

    // Seed full demo portfolio (Phase 0 + Phase 1 market data & snapshots)
    pfip_cmd(tmp.path())
        .args(["dev", "seed", "--dir"])
        .arg(tmp.path())
        .assert()
        .success();

    // Configure ephemeral port
    fs::write(
        tmp.path().join("config/config.toml"),
        format!("[server]\nport = {port}\n\n[dashboard]\nsession_days = 30\n"),
    )
    .expect("write config.toml");

    // Create MCP bearer token so we can trigger a live MCP write and observe SSE `event: changed`
    let token_out = pfip_cmd(tmp.path())
        .args(["token", "create", "--name", "phase1-mcp-client"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let mcp_token =
        extract_bearer_token(&String::from_utf8_lossy(&token_out)).expect("mcp bearer token");

    // Spawn `pfip serve`
    let mut guard = ChildGuard::new(spawn_pfip_serve(tmp.path()));

    let no_redirect_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .no_proxy()
        .build()
        .expect("reqwest no-redirect client");

    let healthz_url = format!("http://127.0.0.1:{port}/healthz");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = guard.as_mut().try_wait().expect("try_wait") {
            let output = guard.take().wait_with_output().expect("collect output");
            panic!(
                "`pfip serve` exited prematurely ({status}).\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        if let Ok(resp) = no_redirect_client.get(&healthz_url).send().await
            && resp.status() == reqwest::StatusCode::OK
        {
            let body: serde_json::Value = resp.json().await.expect("healthz json");
            assert_eq!(body["status"], "ok");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for `pfip serve` on {healthz_url}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // 1. `GET /api/v1/openapi.json` returns 200 OpenAPI 3.1 specification
    let openapi_resp = no_redirect_client
        .get(format!("http://127.0.0.1:{port}/api/v1/openapi.json"))
        .send()
        .await
        .expect("GET /api/v1/openapi.json");
    assert_eq!(openapi_resp.status(), reqwest::StatusCode::OK);
    let openapi_json: serde_json::Value = openapi_resp.json().await.expect("openapi json");
    assert!(
        openapi_json["openapi"]
            .as_str()
            .is_some_and(|v| v.starts_with("3.1")),
        "expected OpenAPI 3.1.x, got: {}",
        openapi_json["openapi"]
    );

    // 2. `pfip open --no-browser` generates one-time login URL while `pfip serve` is live
    let open_out = pfip_cmd(tmp.path())
        .args(["open", "--no-browser"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let open_stdout = String::from_utf8_lossy(&open_out);
    let login_url = extract_login_url(&open_stdout)
        .unwrap_or_else(|| panic!("expected login URL from `pfip open`, got: {open_stdout}"));

    // 3. `GET /login?code=...` exchanges one-time code for HttpOnly; SameSite=Strict session cookie
    let login_resp = no_redirect_client
        .get(&login_url)
        .send()
        .await
        .expect("GET /login?code=...");
    assert_eq!(
        login_resp.status(),
        reqwest::StatusCode::SEE_OTHER,
        "expected 303 redirect from /login?code=..."
    );
    let set_cookie = login_resp
        .headers()
        .get(reqwest::header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("Set-Cookie header on /login")
        .to_string();
    assert!(
        set_cookie.contains("HttpOnly"),
        "cookie must be HttpOnly: {set_cookie}"
    );
    assert!(
        set_cookie.contains("SameSite=Strict"),
        "cookie must be SameSite=Strict: {set_cookie}"
    );
    let cookie_pair = extract_session_cookie_pair(&set_cookie).expect("pfip_session cookie pair");

    // 4. `GET /api/v1/session` returns 200 with authenticated session metadata
    let session_resp = no_redirect_client
        .get(format!("http://127.0.0.1:{port}/api/v1/session"))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .send()
        .await
        .expect("GET /api/v1/session");
    assert_eq!(session_resp.status(), reqwest::StatusCode::OK);
    let session_json: serde_json::Value = session_resp.json().await.expect("session json");
    assert_eq!(session_json["authenticated"], json!(true));
    assert_eq!(session_json["actor"], json!("dashboard"));

    // 5. `POST /api/v1/call/networth_get` with CSRF header returns valid consolidated net worth
    let nw_resp = no_redirect_client
        .post(format!("http://127.0.0.1:{port}/api/v1/call/networth_get"))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .header("X-PFIP-Requested-With", "pfip-web")
        .json(&json!({ "as_of": "2026-12-07", "group_by": "class" }))
        .send()
        .await
        .expect("POST /api/v1/call/networth_get");
    assert_eq!(nw_resp.status(), reqwest::StatusCode::OK);
    let nw_json: serde_json::Value = nw_resp.json().await.expect("networth json");
    assert!(
        nw_json
            .pointer("/net_worth/value/amount")
            .and_then(|v| v.as_str())
            .is_some(),
        "expected consolidated net_worth.value.amount, got: {nw_json}"
    );
    assert!(
        nw_json
            .pointer("/investable/value/amount")
            .and_then(|v| v.as_str())
            .is_some(),
        "expected consolidated investable.value.amount, got: {nw_json}"
    );
    assert_eq!(
        nw_json["changes"].as_array().map(|a| a.len()),
        Some(3),
        "expected day/month/year changes from seeded snapshots, got: {nw_json}"
    );
    assert!(
        nw_json["groups"].as_array().is_some_and(|g| !g.is_empty()),
        "expected non-empty networth groups"
    );

    // 6. Live SSE on `/api/v1/events`: connect, trigger an MCP write on `/mcp`, verify `event: changed`
    let sse_client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("sse reqwest client");
    let mut sse_resp = sse_client
        .get(format!("http://127.0.0.1:{port}/api/v1/events"))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .send()
        .await
        .expect("connect GET /api/v1/events");
    assert_eq!(sse_resp.status(), reqwest::StatusCode::OK);

    // Trigger an MCP write (`institution_upsert`) via `/mcp` with Bearer token
    let mcp_call_payload = json!({
        "jsonrpc": "2.0",
        "id": 99,
        "method": "tools/call",
        "params": {
            "name": "institution_upsert",
            "arguments": {
                "name": "Banco SSE Teste Demo",
                "kind": "bank",
                "country": "BR"
            }
        }
    });
    let mcp_write_resp = no_redirect_client
        .post(format!("http://127.0.0.1:{port}/mcp"))
        .bearer_auth(&mcp_token)
        .header("Accept", "application/json, text/event-stream")
        .json(&mcp_call_payload)
        .send()
        .await
        .expect("POST /mcp institution_upsert");
    assert!(
        mcp_write_resp.status().is_success(),
        "MCP write failed with status {}",
        mcp_write_resp.status()
    );

    // Read SSE stream chunks until we observe `event: changed`
    let mut sse_buffer = String::new();
    let sse_deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < sse_deadline {
        match tokio::time::timeout(Duration::from_millis(500), sse_resp.chunk()).await {
            Ok(Ok(Some(bytes))) => {
                sse_buffer.push_str(&String::from_utf8_lossy(&bytes));
                if sse_buffer.contains("event: changed") && sse_buffer.contains("positions") {
                    break;
                }
            }
            Ok(Ok(None)) => break,
            Ok(Err(err)) => panic!("SSE chunk error: {err}"),
            Err(_) => {}
        }
    }
    assert!(
        sse_buffer.contains("event: changed"),
        "expected SSE `event: changed` after MCP write; received: {sse_buffer:?}"
    );
    drop(sse_resp);

    // 7. `pfip token list` lists active dashboard session under reserved name `dashboard`,
    //    and `pfip token revoke --name dashboard` invalidates the session (`GET /api/v1/session` -> 401)
    pfip_cmd(tmp.path())
        .args(["token", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("dashboard"));

    pfip_cmd(tmp.path())
        .args(["token", "revoke", "--name", "dashboard"])
        .assert()
        .success();

    let revoked_session_resp = no_redirect_client
        .get(format!("http://127.0.0.1:{port}/api/v1/session"))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .send()
        .await
        .expect("GET /api/v1/session after revoke");
    assert_eq!(
        revoked_session_resp.status(),
        reqwest::StatusCode::UNAUTHORIZED,
        "dashboard session must return 401 after `pfip token revoke --name dashboard`"
    );

    // Clean SIGTERM shutdown
    #[cfg(unix)]
    {
        let pid = guard.as_mut().id();
        let _ = StdCommand::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status();
        let shutdown_deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(exit) = guard.as_mut().try_wait().expect("try_wait") {
                assert!(
                    exit.success(),
                    "`pfip serve` should exit cleanly on SIGTERM"
                );
                let _ = guard.take().wait();
                break;
            }
            assert!(
                Instant::now() < shutdown_deadline,
                "`pfip serve` did not stop cleanly after SIGTERM"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

#[tokio::test]
async fn phase2_import_recognized_file_creates_unconfirmed_batch_and_deduplicates() {
    let tmp = TempDir::new().expect("tempdir");

    pfip_cmd(tmp.path())
        .args(["dev", "seed", "--dir"])
        .arg(tmp.path())
        .assert()
        .success();

    let workspace_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf();
    let coinbase_csv = workspace_root.join("fixtures/import/coinbase_synthetic.csv");
    assert!(coinbase_csv.exists(), "fixture missing: {coinbase_csv:?}");

    // Count active ledger entries BEFORE `pfip import`
    use pfip_app::StoreExt;
    let paths = pfip_cli::PfipPaths::from_home(tmp.path());
    let key = pfip_cli::secrets::resolve_key_storage(&paths)
        .expect("key storage")
        .load_db_key()
        .expect("load key")
        .expect("db key present");
    let entries_before = {
        let store = FerrousStore::open_encrypted(paths.db_file(), key).expect("open store");
        store
            .with_read(|r| r.list_all_active_entries())
            .await
            .expect("list entries")
            .len()
    };

    // 1. First import via CLI (`--json` for exact structural verification)
    let first_out = pfip_cmd(tmp.path())
        .args([
            "import",
            coinbase_csv.to_str().expect("utf8 path"),
            "--account",
            "Exchange Cripto Demo Spot",
            "--kind",
            "trade_statement",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let first_json: serde_json::Value =
        serde_json::from_slice(&first_out).expect("parse import --json");
    assert_eq!(first_json["document"]["already_existed"], json!(false));
    assert_eq!(
        first_json["document"]["recognized_importer"],
        json!("coinbase_csv")
    );
    let doc_id = first_json["document"]["document"]["id"]
        .as_i64()
        .expect("doc id");
    let batch_id = first_json["import_run"]["batch"]["id"]
        .as_i64()
        .expect("batch id");
    let batch_status = first_json["import_run"]["batch"]["status"]
        .as_str()
        .expect("batch status");
    assert!(
        matches!(batch_status, "draft" | "validated"),
        "CLI import must leave batch unconfirmed, got status={batch_status}"
    );
    assert!(
        first_json["import_run"]["entries"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty()),
        "expected proposed entries from coinbase_csv"
    );
    assert!(
        first_json["dashboard_url"]
            .as_str()
            .is_some_and(|u| u.ends_with(&format!("/imports/{batch_id}"))),
        "expected dashboard link to batch: {}",
        first_json["dashboard_url"]
    );

    // Verify zero new ledger entries were committed automatically
    let entries_after = {
        let store = FerrousStore::open_encrypted(paths.db_file(), key).expect("open store");
        store
            .with_read(|r| r.list_all_active_entries())
            .await
            .expect("list entries")
            .len()
    };
    assert_eq!(
        entries_before, entries_after,
        "`pfip import` must never auto-commit entries into ledger_entry"
    );

    // 2. Re-importing the exact same file returns the existing document and reports existing_batch_ids
    let second_out = pfip_cmd(tmp.path())
        .args([
            "import",
            coinbase_csv.to_str().expect("utf8 path"),
            "--account",
            "Exchange Cripto Demo Spot",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let second_stdout = String::from_utf8_lossy(&second_out);
    assert!(
        second_stdout.contains(&format!("Documento #{doc_id} já estava registrado")),
        "expected duplicate document notice, got: {second_stdout}"
    );
    assert!(
        second_stdout.contains(&format!("#{batch_id}")),
        "expected existing batch reference, got: {second_stdout}"
    );
    assert!(
        second_stdout.contains("NÃO foi confirmado automaticamente"),
        "expected explicit unconfirmed notice, got: {second_stdout}"
    );
}

#[tokio::test]
async fn phase2_import_unrecognized_document_suggests_ai_prompt_and_validates_args() {
    let tmp = TempDir::new().expect("tempdir");

    pfip_cmd(tmp.path())
        .args(["dev", "seed", "--dir"])
        .arg(tmp.path())
        .assert()
        .success();

    let workspace_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf();
    let txt_doc = workspace_root.join("fixtures/import/statement_prompt_injection.txt");

    // Unrecognized text document: registered cleanly, no batch created, ready-to-copy Portuguese AI prompt printed
    let out = pfip_cmd(tmp.path())
        .args([
            "import",
            txt_doc.to_str().expect("utf8 path"),
            "--account",
            "Corretora Atlântico Investimentos",
            "--kind",
            "other",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let stdout = String::from_utf8_lossy(&out);
    assert!(
        stdout.contains("Nenhum importador determinístico reconheceu este formato"),
        "expected unrecognized notice, got: {stdout}"
    );
    assert!(
        stdout.contains("Leia o documento"),
        "expected Portuguese AI prompt suggestion, got: {stdout}"
    );
    assert!(
        stdout.contains("Corretora Atlântico Investimentos"),
        "expected account name inside AI prompt, got: {stdout}"
    );

    // Invalid `--kind` rejected cleanly
    pfip_cmd(tmp.path())
        .args([
            "import",
            txt_doc.to_str().expect("utf8 path"),
            "--kind",
            "invalid_kind",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("Tipo de documento inválido"));

    // Unknown `--account` rejected cleanly
    pfip_cmd(tmp.path())
        .args([
            "import",
            txt_doc.to_str().expect("utf8 path"),
            "--account",
            "Conta Inexistente",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("não encontrada"));

    // Missing file rejected cleanly
    pfip_cmd(tmp.path())
        .args(["import", "/tmp/pfip-nao-existe-12345.csv"])
        .assert()
        .code(1);
}

/// Phase 8 through the binary: `pfip secret set alchemy`, `pfip connect coinbase` against a local
/// Coinbase mock, `pfip connect status`, `pfip doctor` and a refused `[connections.rpc]` URL.
/// Nothing is printed with a secret, a URL or an address, and nothing reaches the network.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn phase8_connect_status_and_doctor_never_show_secrets_or_urls() {
    use axum::Json;
    use axum::routing::get;
    use p256::elliptic_curve::Generate;
    use p256::pkcs8::LineEnding;

    const KEY_NAME: &str = "organizations/org-exemplo/apiKeys/chave-exemplo";

    let tmp = TempDir::new().expect("tempdir");
    pfip_cmd(tmp.path()).arg("init").assert().success();
    // A free port, so a service running on the default one is never reached.
    let config_path = tmp.path().join("config/config.toml");
    let raw = fs::read_to_string(&config_path)
        .expect("config")
        .replace("port = 7341", &format!("port = {}", pick_ephemeral_port()));
    fs::write(
        &config_path,
        format!("{raw}\n[connections.rpc]\nbnb = \"https://bsc-rpc.publicnode.com\"\n"),
    )
    .expect("config");

    let combined = |out: &std::process::Output| {
        format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    };

    pfip_cmd(tmp.path())
        .args(["secret", "set", "alchemy"])
        .write_stdin("chave-alchemy-falsa\n")
        .assert()
        .success()
        .stdout(predicate::str::contains("chave-alchemy-falsa").not());
    let refused = pfip_cmd(tmp.path())
        .args([
            "secret",
            "set",
            "coinbase_private_key",
            "--value",
            "valor-falso",
        ])
        .assert()
        .code(1)
        .get_output()
        .clone();
    assert!(combined(&refused).contains("pfip connect coinbase"));

    let status = pfip_cmd(tmp.path())
        .args(["connect", "status"])
        .assert()
        .success()
        .get_output()
        .clone();
    // The Alchemy key with no wallet account shows the wallet without account (phase 8,
    // section 2.16), never the key.
    let text = combined(&status);
    assert!(
        text.contains("Carteira (sem conta `crypto_wallet` com endereço cadastrado): configurada"),
        "{text}"
    );
    assert!(!text.contains("chave-alchemy-falsa"), "{text}");

    // A local Coinbase that confirms a view-only key.
    let app = axum::Router::new().route(
        "/api/v3/brokerage/key_permissions",
        get(|| async {
            Json(json!({"can_view": true, "can_trade": false, "can_transfer": false}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let base_url = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve");
    });

    let pem = p256::SecretKey::generate()
        .to_sec1_pem(LineEnding::LF)
        .expect("pem")
        .to_string();
    let connected = pfip_cmd(tmp.path())
        .args(["connect", "coinbase", "--base-url", &base_url])
        .write_stdin(format!("{KEY_NAME}\n{pem}"))
        .assert()
        .success()
        .get_output()
        .clone();
    let text = combined(&connected);
    assert!(text.contains("só leitura"), "{text}");
    assert!(
        !text.contains(KEY_NAME) && !text.contains("PRIVATE KEY"),
        "{text}"
    );
    for name in ["coinbase_key_name", "coinbase_private_key"] {
        let file = tmp.path().join(format!("config/secrets/{name}.key"));
        assert!(file.exists(), "{name}");
        #[cfg(unix)]
        assert_mode_0600(&file);
    }

    // A remote address is refused: the signed calls only go to Coinbase.
    pfip_cmd(tmp.path())
        .args([
            "connect",
            "coinbase",
            "--base-url",
            "https://api.example.com",
        ])
        .write_stdin(format!("{KEY_NAME}\n{pem}"))
        .assert()
        .code(1);

    let status = pfip_cmd(tmp.path())
        .args(["connect", "status"])
        .assert()
        .success()
        .get_output()
        .clone();
    let text = combined(&status);
    assert!(
        text.contains("Coinbase") && text.contains("configurada"),
        "{text}"
    );
    assert!(text.contains("Permissões conferidas"), "{text}");
    assert!(!text.contains(KEY_NAME), "{text}");
    let json_status = pfip_cmd(tmp.path())
        .args(["connect", "status", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let parsed: serde_json::Value = serde_json::from_slice(&json_status).expect("json");
    assert_eq!(parsed["connections"][0]["kind"], json!("wallet"));
    assert_eq!(parsed["connections"][0]["account_id"], json!(null));
    assert_eq!(parsed["connections"][1]["kind"], json!("coinbase"));
    assert_eq!(parsed["connections"][1]["account_id"], json!(null));

    let doctor = pfip_cmd(tmp.path()).arg("doctor").output().expect("doctor");
    let text = combined(&doctor);
    assert!(text.contains("[OK] conexao_alchemy"), "{text}");
    assert!(text.contains("[OK] conexao_coinbase"), "{text}");
    assert!(
        text.contains("[OK] conexao_rpc") && text.contains("bnb"),
        "{text}"
    );
    assert!(text.contains("[OK] permissoes_coinbase"), "{text}");
    for secret in ["chave-alchemy-falsa", KEY_NAME, "PRIVATE KEY", "publicnode"] {
        assert!(
            !text.contains(secret),
            "`{secret}` in doctor output: {text}"
        );
    }

    let removed = pfip_cmd(tmp.path())
        .args(["connect", "coinbase", "--remove"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert!(combined(&removed).contains("apagada"));
    assert!(
        !tmp.path()
            .join("config/secrets/coinbase_key_name.key")
            .exists()
    );
    assert!(
        !tmp.path()
            .join("config/secrets/coinbase_private_key.key")
            .exists()
    );

    // A node URL with a key is refused at start-up, by every command, without echoing it.
    fs::write(
        &config_path,
        format!(
            "{raw}\n[connections.rpc]\nethereum = \"https://eth-mainnet.g.alchemy.com/v2/ChaveFalsa123\"\n"
        ),
    )
    .expect("config");
    for args in [
        &["serve"][..],
        &["doctor"],
        &["connect", "status"],
        &["routine", "run", "drift_check"],
    ] {
        let out = pfip_cmd(tmp.path())
            .args(args)
            .timeout(Duration::from_secs(30))
            .output()
            .expect("run");
        let text = combined(&out);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {text}");
        assert!(text.contains("'ethereum'"), "{args:?}: {text}");
        assert!(!text.contains("ChaveFalsa123"), "{args:?}: {text}");
    }
}
