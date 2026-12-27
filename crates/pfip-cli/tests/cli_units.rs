use std::fs;
use std::time::{Duration, SystemTime};

use clap::Parser;
use pfip_app::{StoreExt, TokenProfile};
use pfip_cli::commands::backup::{BackupArgs, BackupCommand, SETTING_LAST_BACKUP_VERIFY_AT};
use pfip_cli::commands::dev::{DevArgs, DevCommand};
use pfip_cli::commands::doctor::{DoctorArgs, execute as doctor_execute};
use pfip_cli::commands::export::{ExportArgs, execute as export_execute};
use pfip_cli::commands::key::{KeyArgs, KeyCommand};
use pfip_cli::commands::mcp::{McpArgs, execute as mcp_execute};
use pfip_cli::commands::mcp_config::{McpClientArg, render_snippet};
use pfip_cli::commands::restore::{RestoreArgs, execute as restore_execute};
use pfip_cli::commands::restore_point::{
    RestorePointArgs, RestorePointCommand, execute as restore_point_execute,
};
use pfip_cli::commands::token::{TokenArgs, TokenCommand, TokenProfileArg};
use pfip_cli::logging::{LogGuard, init_logging, prune_old_logs};
use pfip_cli::secrets::{
    FileKeyStorage, KeyBackend, KeyStorage, SystemKeyringStorage, decode_key_hex, encode_key_hex,
    generate_db_key, is_owner_only_permissions, resolve_key_storage, write_owner_only_file,
};
use pfip_cli::{Cli, CliError, PfipConfig, PfipPaths, run_with_paths};
use pfip_store::FerrousStore;
use serde_json::json;
use tempfile::TempDir;

/// Helper that creates an isolated, migrated encrypted PFIP home backed by `FileKeyStorage`
/// so tests never touch the host OS keyring.
fn setup_isolated_home() -> (TempDir, PfipPaths, [u8; 32]) {
    let tmp = TempDir::new().expect("tempdir");
    let paths = PfipPaths::from_home(tmp.path());
    paths.ensure_dirs().expect("ensure_dirs");
    // A free port: the default one may be serving the real PFIP of this machine.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("free port")
        .port();
    let config = PfipConfig::default_toml().replace("port = 7341", &format!("port = {port}"));
    write_owner_only_file(&paths.config_file(), config.as_bytes()).expect("write config");

    let key = generate_db_key();
    FileKeyStorage::new(paths.key_fallback_file())
        .store_db_key(key)
        .expect("store fallback key");

    let store = FerrousStore::open_encrypted(paths.db_file(), key).expect("open encrypted db");
    store.migrate().expect("migrate");
    drop(store);

    (tmp, paths, key)
}

#[test]
fn secrets_file_storage_hex_codec_and_permissions() {
    let tmp = TempDir::new().expect("tempdir");
    let key_path = tmp.path().join("nested/db.key");
    let storage = FileKeyStorage::new(&key_path);

    assert_eq!(storage.path(), key_path.as_path());
    assert_eq!(storage.backend(), KeyBackend::FileFallback);
    assert!(storage.backend().is_fallback());
    assert_eq!(storage.load_db_key().expect("missing key -> None"), None);

    // Delete on non-existent file is a clean no-op
    storage.delete_db_key().expect("delete missing key is ok");

    // Generate, encode, decode round-trip
    let key = generate_db_key();
    let hex_key = encode_key_hex(&key);
    assert_eq!(hex_key.len(), 64);
    assert_eq!(
        decode_key_hex(&format!("  {hex_key}\n")).expect("decode valid hex"),
        key
    );

    // Invalid hex decoding cases
    let wrong_len = decode_key_hex("abcd").expect_err("wrong length must fail");
    assert!(matches!(wrong_len, CliError::InvalidArgument(_)));

    let non_hex = decode_key_hex(&"z".repeat(64)).expect_err("non-hex must fail");
    assert!(matches!(non_hex, CliError::InvalidArgument(_)));
    // The error never quotes a character of the key.
    let typo = decode_key_hex(&format!("{}#", "0".repeat(63))).expect_err("typo must fail");
    assert!(
        !typo.to_string().contains('#'),
        "error must not quote the key"
    );

    // Store & reload via FileKeyStorage
    storage.store_db_key(key).expect("store key");
    assert_eq!(storage.load_db_key().expect("load stored key"), Some(key));
    assert!(
        is_owner_only_permissions(&key_path).expect("check perms"),
        "stored key must be owner-only (0600)"
    );

    // Detect overly broad permissions (0644) vs 0600 on Unix
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&key_path, fs::Permissions::from_mode(0o644)).expect("chmod 0644");
        assert!(
            !is_owner_only_permissions(&key_path).expect("check 0644"),
            "0644 must be flagged as non-owner-only"
        );

        // write_owner_only_file restores 0600 even on an existing 0644 file
        write_owner_only_file(&key_path, format!("{hex_key}\n").as_bytes())
            .expect("rewrite with 0600");
        assert!(
            is_owner_only_permissions(&key_path).expect("check restored 0600"),
            "write_owner_only_file must enforce 0600"
        );
    }

    // Delete removes the key file
    storage.delete_db_key().expect("delete key");
    assert_eq!(storage.load_db_key().expect("re-read after delete"), None);

    // SystemKeyringStorage metadata & entry handle
    let kr = SystemKeyringStorage::default();
    assert_eq!(kr.backend(), KeyBackend::SystemKeyring);
    assert!(!kr.backend().is_fallback());
    assert_eq!(kr.service(), "pfip");
    assert_eq!(kr.user(), "db-encryption-key");
    let custom_kr = SystemKeyringStorage::new("pfip-test", "custom-user");
    assert_eq!(custom_kr.service(), "pfip-test");
    assert_eq!(custom_kr.user(), "custom-user");

    // resolve_key_storage honors existing fallback key file without needing env vars
    let (_home_tmp, paths, existing_key) = setup_isolated_home();
    let resolved = resolve_key_storage(&paths).expect("resolve storage");
    assert_eq!(resolved.backend(), KeyBackend::FileFallback);
    assert_eq!(
        resolved.load_db_key().expect("load via resolved"),
        Some(existing_key)
    );
}

/// Only the `pfip` binary opens the OS keyring, at startup. The library, which these tests
/// call in-process, behaves like a machine without one (docs/arquitetura/seguranca.md,
/// "Segredos nos testes"). Nothing here writes to the keyring or prints a value read from it,
/// so even a regression of the guard cannot damage or leak a real secret.
#[test]
fn library_never_opens_the_system_keyring() {
    use pfip_cli::secrets::{
        KNOWN_EXTERNAL_SECRETS, load_named_secret, system_keyring_allowed, system_keyring_enabled,
    };

    assert!(
        !system_keyring_enabled(),
        "tests must run with the OS keyring closed"
    );

    // The binary opens it only when PFIP_KEY_BACKEND is unset, empty or `keyring`.
    assert!(system_keyring_allowed(None));
    assert!(system_keyring_allowed(Some("")));
    assert!(system_keyring_allowed(Some(" Keyring ")));
    assert!(!system_keyring_allowed(Some("file")));
    assert!(!system_keyring_allowed(Some(" FILE ")));
    assert!(!system_keyring_allowed(Some("unsupported_backend")));

    // Every keyring read fails before reaching the OS keyring.
    let keyring = SystemKeyringStorage::default();
    assert!(keyring.entry().is_err(), "no keyring entry may be opened");
    assert!(matches!(keyring.load_db_key(), Err(CliError::Secret(_))));

    // A home without a fallback key file is resolved like a headless machine, and no named
    // secret comes from the keyring, even where the real one holds a value.
    let tmp = TempDir::new().expect("tempdir");
    let paths = PfipPaths::from_home(tmp.path());
    assert_eq!(
        resolve_key_storage(&paths).expect("resolve").backend(),
        KeyBackend::FileFallback
    );
    for name in KNOWN_EXTERNAL_SECRETS {
        assert_eq!(
            load_named_secret(&paths, name),
            None,
            "`{name}` must not come from the OS keyring"
        );
    }
}

/// Every OS keyring access goes through the one guarded function in `src/secrets.rs`.
#[test]
fn only_the_guarded_function_opens_keyring_entries() {
    fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in fs::read_dir(dir).expect("read src dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    assert!(files.len() > 10, "src tree not found");

    let mut entry_constructors = 0;
    for file in &files {
        let text = fs::read_to_string(file).expect("read source");
        let relative = file.strip_prefix(&src).expect("under src");
        if relative == std::path::Path::new("secrets.rs") {
            entry_constructors += text.matches("Entry::new").count();
        } else {
            assert!(
                !text.contains("keyring::"),
                "{} uses the keyring crate directly; go through `secrets.rs`",
                relative.display()
            );
        }
    }
    assert_eq!(
        entry_constructors, 1,
        "`secrets.rs` must open keyring entries in exactly one guarded place"
    );
}

#[test]
fn secret_values_never_show_in_debug_output() {
    use pfip_cli::secrets::SecretValue;

    let secret = SecretValue::new("fake-bot-token-123");
    assert!(secret.expose() == "fake-bot-token-123");
    assert_eq!(secret, SecretValue::new("fake-bot-token-123"));
    assert_ne!(secret, SecretValue::new("another-fake"));

    let shown = format!("{secret:?} {:?}", Some(secret.clone()));
    assert!(!shown.contains("fake-bot-token-123"), "Debug must hide it");
    assert!(shown.contains("[REDACTED]"));

    assert!(secret.into_exposed() == "fake-bot-token-123");
}

/// Each directory has its own OS keyring entries: the default one keeps the `pfip` service, and a
/// `PFIP_HOME` root gets `pfip:<path>`, so a development directory never reaches the real
/// environment's key or secrets (docs/arquitetura/seguranca.md, "Um ambiente por diretório").
/// Only names are checked here: nothing opens the keyring.
#[test]
fn keyring_entries_are_scoped_by_directory() {
    use pfip_cli::secrets::{
        KEYRING_DB_KEY_USER, KEYRING_SERVICE, keyring_service_for, keyring_service_name,
    };
    use std::path::Path;

    // The naming rule alone.
    assert_eq!(keyring_service_name(None).expect("default"), "pfip");
    let dev = keyring_service_name(Some(Path::new("/srv/pfip-dev"))).expect("dev");
    let demo = keyring_service_name(Some(Path::new("/srv/pfip-demo"))).expect("demo");
    assert_eq!(dev, "pfip:/srv/pfip-dev");
    assert_ne!(dev, demo);
    assert_ne!(dev, KEYRING_SERVICE);
    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let not_utf8 = Path::new(OsStr::from_bytes(b"/srv/pfip-\xff"));
        assert!(matches!(
            keyring_service_name(Some(not_utf8)),
            Err(CliError::Secret(_))
        ));
    }

    // The default (XDG) layout keeps the names the real environment already uses.
    let xdg = PfipPaths::from_xdg().expect("xdg paths");
    assert_eq!(xdg.home, None);
    assert_eq!(
        keyring_service_for(&xdg).expect("xdg service"),
        KEYRING_SERVICE
    );
    let real = SystemKeyringStorage::for_paths(&xdg).expect("xdg storage");
    assert_eq!(real.service(), KEYRING_SERVICE);
    assert_eq!(real.user(), KEYRING_DB_KEY_USER);

    // A PFIP_HOME root is named by its path resolved on disk.
    let tmp = TempDir::new().expect("tempdir");
    let resolved = fs::canonicalize(tmp.path()).expect("canonical tempdir");
    let paths = PfipPaths::from_home(tmp.path());
    assert_eq!(paths.home.as_deref(), Some(tmp.path()));
    let expected = format!("pfip:{}", resolved.display());
    assert_eq!(keyring_service_for(&paths).expect("home service"), expected);
    let scoped = SystemKeyringStorage::for_paths(&paths).expect("home storage");
    assert_eq!(scoped.service(), expected);
    assert_eq!(scoped.user(), KEYRING_DB_KEY_USER);

    // Another name for the same directory reaches the same entries.
    paths.ensure_dirs().expect("ensure_dirs");
    let dotted = tmp.path().join("config").join("..");
    assert_eq!(
        keyring_service_for(&PfipPaths::from_home(&dotted)).expect("dotted"),
        expected
    );
    #[cfg(unix)]
    {
        let link_parent = TempDir::new().expect("link tempdir");
        let link = link_parent.path().join("same-home");
        std::os::unix::fs::symlink(tmp.path(), &link).expect("symlink");
        assert_eq!(
            keyring_service_for(&PfipPaths::from_home(&link)).expect("via link"),
            expected
        );
    }

    // A directory not created yet is named by its absolute path, as written.
    let missing = tmp.path().join("not-created-yet");
    assert_eq!(
        keyring_service_for(&PfipPaths::from_home(&missing)).expect("missing"),
        format!("pfip:{}", missing.display())
    );
    let relative = Path::new("pfip-home-relative-not-created");
    let cwd = std::env::current_dir().expect("cwd");
    assert_eq!(
        keyring_service_for(&PfipPaths::from_home(relative)).expect("relative"),
        format!("pfip:{}", cwd.join(relative).display())
    );

    // Two directories never share entries.
    let other = TempDir::new().expect("other tempdir");
    assert_ne!(
        keyring_service_for(&PfipPaths::from_home(other.path())).expect("other"),
        expected
    );
}

/// `pfip init` refuses wherever a database exists, so a new key never replaces the one that opens
/// it (docs/arquitetura/operacao.md, "Primeira execução").
#[test]
fn init_never_replaces_the_key_of_an_existing_database() {
    use pfip_cli::commands::init::new_init_allowed;

    // No database yet: init creates the key and the database.
    assert!(new_init_allowed(false, false).is_ok());
    assert!(new_init_allowed(true, false).is_ok());

    // A database with its key: the environment already exists.
    let err = new_init_allowed(true, true).expect_err("already initialized");
    assert!(err.to_string().contains("já foi inicializado"));

    // A database with no key in this directory: the key comes from `--restore`.
    let err = new_init_allowed(false, true).expect_err("database without key");
    assert!(err.to_string().contains("pfip init --restore"));
}

#[test]
fn paths_from_home_xdg_and_all_accessors() {
    let tmp = TempDir::new().expect("tempdir");
    let paths = PfipPaths::from_home(tmp.path());

    assert_eq!(paths.config_dir, tmp.path().join("config"));
    assert_eq!(paths.data_dir, tmp.path().join("data"));
    assert_eq!(paths.logs_dir, tmp.path().join("logs"));
    assert_eq!(paths.config_file(), tmp.path().join("config/config.toml"));
    assert_eq!(
        paths.bridge_token_file(),
        tmp.path().join("config/bridge.token")
    );
    assert_eq!(paths.key_fallback_file(), tmp.path().join("config/db.key"));
    assert_eq!(paths.db_file(), tmp.path().join("data/pfip.ferrous"));
    assert_eq!(
        paths.db_wal_file(),
        tmp.path().join("data/pfip.ferrous.wal")
    );
    assert_eq!(
        paths.restore_points_dir(),
        tmp.path().join("data/pfip.ferrous.restore")
    );
    assert_eq!(
        paths.branches_dir(),
        tmp.path().join("data/pfip.ferrous.branches")
    );
    assert_eq!(paths.backups_dir(), tmp.path().join("data/backups"));
    assert_eq!(paths.pid_file(), tmp.path().join("data/pfip.pid"));

    paths.ensure_dirs().expect("ensure_dirs");
    assert!(paths.config_dir.is_dir());
    assert!(paths.data_dir.is_dir());
    assert!(paths.backups_dir().is_dir());
    assert!(paths.logs_dir.is_dir());

    // XDG resolution without mutating PFIP_HOME
    let xdg = PfipPaths::from_xdg().expect("from_xdg must resolve");
    assert!(xdg.config_dir.ends_with("pfip"));
    assert!(xdg.data_dir.ends_with("pfip"));
    assert!(xdg.logs_dir.ends_with("logs"));

    let resolved = PfipPaths::resolve().expect("resolve must succeed");
    assert!(resolved.config_file().ends_with("config.toml"));
}

#[test]
fn logging_prune_old_logs_and_init_modes() {
    let tmp = TempDir::new().expect("tempdir");
    let missing = tmp.path().join("nonexistent-logs");
    assert_eq!(
        prune_old_logs(&missing, 30).expect("missing dir returns 0"),
        0
    );

    let logs_dir = tmp.path().join("logs");
    fs::create_dir_all(&logs_dir).expect("create logs dir");

    // Old log file (45 days old) -> should be pruned
    let old_log = logs_dir.join("pfip.log.2025-01-01");
    let old_file = fs::File::create(&old_log).expect("create old log");
    let old_mtime = SystemTime::now() - Duration::from_secs(45 * 86_400);
    old_file
        .set_modified(old_mtime)
        .expect("backdate old log mtime");
    drop(old_file);

    // Recent log file -> must be kept
    let recent_log = logs_dir.join("pfip.log.2026-12-07");
    fs::write(&recent_log, "recent\n").expect("create recent log");

    // Non-pfip file (even if old) & subdirectory -> must be ignored
    let unrelated = logs_dir.join("other.txt");
    let unrelated_file = fs::File::create(&unrelated).expect("create unrelated");
    unrelated_file
        .set_modified(old_mtime)
        .expect("backdate unrelated");
    let subdir = logs_dir.join("pfip.log.dir");
    fs::create_dir_all(&subdir).expect("create subdir");

    let removed = prune_old_logs(&logs_dir, 30).expect("prune old logs");
    assert_eq!(removed, 1);
    assert!(!old_log.exists(), "old pfip.log file must be removed");
    assert!(recent_log.exists(), "recent pfip.log file must be kept");
    assert!(unrelated.exists(), "unrelated file must not be touched");
    assert!(subdir.is_dir(), "subdirectories must not be touched");

    // Empty guard & init_logging in normal + verbose modes
    let _empty = LogGuard::empty();
    let _guard_normal = init_logging(&logs_dir, false).expect("init normal logging");
    let _guard_verbose = init_logging(&logs_dir, true).expect("init verbose logging");
}

#[test]
fn config_helpers_snippets_and_profile_conversions() {
    let tmp = TempDir::new().expect("tempdir");
    let paths = PfipPaths::from_home(tmp.path());

    let missing_err =
        PfipConfig::load_from_file(&paths.config_file()).expect_err("missing config must error");
    assert!(matches!(missing_err, CliError::MissingFile { .. }));

    PfipConfig::write_default_file(&paths.config_file()).expect("write default config");
    let cfg = PfipConfig::load_from_file(&paths.config_file()).expect("load config");
    assert_eq!(cfg.base_url(), "http://127.0.0.1:7341");
    assert_eq!(cfg.listen_addr().to_string(), "127.0.0.1:7341");
    assert_eq!(cfg.to_backup_config(&paths).extra_dir, None);

    let mut with_extra = cfg;
    with_extra.backup.extra_dir = "/tmp/off-machine".to_string();
    assert_eq!(
        with_extra
            .to_backup_config(&paths)
            .extra_dir
            .as_deref()
            .and_then(|p| p.to_str()),
        Some("/tmp/off-machine")
    );

    assert!(render_snippet(McpClientArg::ClaudeCode, 8000).contains("127.0.0.1:8000/mcp"));
    assert!(render_snippet(McpClientArg::ClaudeDesktop, 8000).contains("\"mcpServers\""));
    let all = render_snippet(McpClientArg::All, 8000);
    assert!(all.contains("claude mcp add") && all.contains("\"mcpServers\""));

    assert_eq!(
        TokenProfile::from(TokenProfileArg::Full),
        TokenProfile::Full
    );
    assert_eq!(
        TokenProfile::from(TokenProfileArg::Unattended),
        TokenProfile::Unattended
    );
    assert_eq!(
        TokenProfile::from(TokenProfileArg::ReadOnly),
        TokenProfile::ReadOnly
    );
}

#[tokio::test]
async fn doctor_in_process_covers_healthy_warning_and_error_branches() {
    let (_tmp, paths, key) = setup_isolated_home();
    let extra_dir = TempDir::new().expect("extra_dir");

    // 1. Fresh DB: warnings for key not saved, empty extra_dir, no backup, never verified
    doctor_execute(
        &paths,
        DoctorArgs {
            rebuild: true,
            rehearse_migration: true,
        },
    )
    .await
    .expect("warnings only must succeed");

    // 2. Configure valid extra_dir, create backup, verify backup, confirm key saved -> OK branches
    let cfg_toml = format!(
        "[server]\nport = 7341\n\n[backup]\nextra_dir = '{}'\n",
        extra_dir.path().display()
    );
    write_owner_only_file(&paths.config_file(), cfg_toml.as_bytes()).expect("write config");

    let cli_backup_now = Cli::parse_from(["pfip", "backup", "now"]);
    run_with_paths(cli_backup_now, &paths)
        .await
        .expect("backup now");

    let cli_backup_verify = Cli::parse_from(["pfip", "backup", "verify"]);
    run_with_paths(cli_backup_verify, &paths)
        .await
        .expect("backup verify");

    let cli_key_confirm = Cli::parse_from(["pfip", "key", "export", "--confirm-saved"]);
    run_with_paths(cli_key_confirm, &paths)
        .await
        .expect("key export --confirm-saved");

    doctor_execute(
        &paths,
        DoctorArgs {
            rebuild: false,
            rehearse_migration: false,
        },
    )
    .await
    .expect("healthy doctor with confirmed key and verified backup must succeed");

    // 3. Stale `backup.last_verified_at` (> 90 days) + nonexistent extra_dir + insecure 0644 config
    {
        let store = FerrousStore::open_encrypted(paths.db_file(), key).expect("open store");
        store
            .with_write(false, |tx| {
                tx.upsert_setting(
                    SETTING_LAST_BACKUP_VERIFY_AT,
                    &json!("2020-01-01T00:00:00Z"),
                    "2020-01-01T00:00:00Z",
                )
            })
            .await
            .expect("write stale verify ts");
    }
    let bad_extra_toml = "[backup]\nextra_dir = \"/nonexistent/pfip-extra-dir-test\"\n";
    fs::write(paths.config_file(), bad_extra_toml).expect("write bad extra_dir config");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(paths.config_file(), fs::Permissions::from_mode(0o644))
            .expect("set 0644 on config.toml");
    }

    doctor_execute(
        &paths,
        DoctorArgs {
            rebuild: false,
            rehearse_migration: false,
        },
    )
    .await
    .expect("stale verify + missing extra_dir + 0644 perms produce warnings, still Ok");

    // 4. Malformed `backup.last_verified_at` triggers invalid-date warning branch
    {
        let store = FerrousStore::open_encrypted(paths.db_file(), key).expect("open store");
        store
            .with_write(false, |tx| {
                tx.upsert_setting(
                    SETTING_LAST_BACKUP_VERIFY_AT,
                    &json!("not-an-iso-timestamp"),
                    "not-an-iso-timestamp",
                )
            })
            .await
            .expect("write malformed verify ts");
    }
    doctor_execute(
        &paths,
        DoctorArgs {
            rebuild: false,
            rehearse_migration: false,
        },
    )
    .await
    .expect("malformed verify timestamp produces warning, still Ok");

    // 5. Missing database file produces CheckStatus::Fail -> Err(VerificationFailed)
    fs::remove_file(paths.db_file()).expect("remove db file");
    let err = doctor_execute(
        &paths,
        DoctorArgs {
            rebuild: false,
            rehearse_migration: false,
        },
    )
    .await
    .expect_err("missing DB must fail doctor");
    assert!(matches!(err, CliError::VerificationFailed(_)));
}

#[tokio::test]
async fn restore_restore_point_backup_token_and_mcp_error_paths() {
    let (tmp, paths, _key) = setup_isolated_home();

    // 1. `restore` with non-existent backup file
    let err = restore_execute(
        &paths,
        RestoreArgs {
            file: tmp.path().join("missing-backup.ferrous"),
        },
    )
    .await
    .expect_err("non-existent backup file must fail");
    assert!(matches!(err, CliError::InvalidArgument(_)));

    // 2. `restore-point list` when no restore points exist yet
    restore_point_execute(
        &paths,
        RestorePointArgs {
            command: RestorePointCommand::List,
        },
    )
    .await
    .expect("empty restore-point list succeeds");

    // 3. `restore-point restore` with empty name
    let err = restore_point_execute(
        &paths,
        RestorePointArgs {
            command: RestorePointCommand::Restore {
                name: "   ".to_string(),
            },
        },
    )
    .await
    .expect_err("empty restore-point name must fail");
    assert!(matches!(err, CliError::InvalidArgument(_)));

    // 4. `restore-point restore` with non-existent restore point name
    let err = restore_point_execute(
        &paths,
        RestorePointArgs {
            command: RestorePointCommand::Restore {
                name: "nonexistent-rp".to_string(),
            },
        },
    )
    .await
    .expect_err("non-existent restore point must fail");
    assert!(matches!(err, CliError::App(_)));

    // 5. `backup list` when empty & `backup verify` when no backups exist
    pfip_cli::commands::backup::execute(
        &paths,
        BackupArgs {
            command: BackupCommand::List,
        },
    )
    .await
    .expect("empty backup list succeeds");

    let err = pfip_cli::commands::backup::execute(
        &paths,
        BackupArgs {
            command: BackupCommand::Verify,
        },
    )
    .await
    .expect_err("backup verify without backups must fail");
    assert!(matches!(err, CliError::VerificationFailed(_)));

    // 6. `token list` when empty, empty `--name` validations on create & revoke
    pfip_cli::commands::token::execute(
        &paths,
        TokenArgs {
            command: TokenCommand::List,
        },
    )
    .await
    .expect("empty token list succeeds");

    let err = pfip_cli::commands::token::execute(
        &paths,
        TokenArgs {
            command: TokenCommand::Create {
                name: "   ".to_string(),
                profile: TokenProfileArg::Full,
                write_bridge: false,
            },
        },
    )
    .await
    .expect_err("empty token name must fail");
    assert!(matches!(err, CliError::InvalidArgument(_)));

    let err = pfip_cli::commands::token::execute(
        &paths,
        TokenArgs {
            command: TokenCommand::Revoke {
                name: " ".to_string(),
            },
        },
    )
    .await
    .expect_err("empty revoke name must fail");
    assert!(matches!(err, CliError::InvalidArgument(_)));

    // 7. `export` in-process smoke test
    let export_dir = tmp.path().join("logical-export");
    export_execute(
        &paths,
        ExportArgs {
            dir: export_dir.clone(),
        },
    )
    .await
    .expect("export logical");
    assert!(export_dir.join("manifest.json").exists());

    // 8. `mcp` missing bridge.token and empty bridge.token
    let err = mcp_execute(&paths, McpArgs::default())
        .await
        .expect_err("missing bridge.token must fail");
    assert!(matches!(err, CliError::Config(_)));

    write_owner_only_file(&paths.bridge_token_file(), b"   \n").expect("write empty bridge.token");
    let err = mcp_execute(&paths, McpArgs::default())
        .await
        .expect_err("empty bridge.token must fail");
    assert!(matches!(err, CliError::Config(_)));

    // 9. `dev seed` refuses to overwrite existing DB
    let err = pfip_cli::commands::dev::execute(
        &paths,
        DevArgs {
            command: DevCommand::Seed {
                dir: Some(tmp.path().to_path_buf()),
            },
        },
    )
    .await
    .expect_err("dev seed on existing db must fail");
    assert!(matches!(err, CliError::Config(_)));

    // 10. `key export` and `run` argument parsing error
    pfip_cli::commands::key::execute(
        &paths,
        KeyArgs {
            command: KeyCommand::Export {
                confirm_saved: false,
            },
        },
    )
    .await
    .expect("key export succeeds");

    let parse_err = pfip_cli::run(["pfip", "unknown-command"])
        .await
        .expect_err("invalid CLI subcommand must fail");
    assert!(matches!(parse_err, CliError::InvalidArgument(_)));
}

#[tokio::test]
async fn phase1_secret_open_dashboard_token_and_budget_policy_units() {
    use pfip_cli::CliSecrets;
    use pfip_cli::secrets::{
        SecretValue, load_named_secret, normalize_external_secret_name, store_named_secret,
    };
    use pfip_market::{
        MarketSource, SECRET_BRAPI_TOKEN, SECRET_COINGECKO_API_KEY, SECRET_TWELVEDATA_API_KEY,
        Secrets,
    };

    assert_eq!(normalize_external_secret_name("brapi"), Some("brapi"));
    assert_eq!(
        normalize_external_secret_name(SECRET_BRAPI_TOKEN),
        Some("brapi")
    );
    assert_eq!(
        normalize_external_secret_name(SECRET_COINGECKO_API_KEY),
        Some("coingecko")
    );
    assert_eq!(
        normalize_external_secret_name(SECRET_TWELVEDATA_API_KEY),
        Some("twelvedata")
    );
    assert_eq!(normalize_external_secret_name("other"), None);

    let (_tmp, paths, _key) = setup_isolated_home();

    // Budget policy mapping respects `enabled` and `monthly_budget`
    let mut cfg = PfipConfig::default();
    cfg.market.brapi.monthly_budget = 450;
    cfg.market.coingecko.enabled = false;
    cfg.market.twelvedata.monthly_budget = 12_000;
    let policy = cfg.to_budget_policy();
    assert_eq!(policy.limit_for(MarketSource::Brapi), Some(450));
    assert_eq!(policy.limit_for(MarketSource::CoinGecko), Some(0));
    assert_eq!(policy.limit_for(MarketSource::TwelveData), Some(12_000));

    // Store & load named secrets via fallback file (setup_isolated_home creates db.key)
    let (canonical, backend) =
        store_named_secret(&paths, "brapi", "demo-secret-abc").expect("store brapi secret");
    assert_eq!(canonical, "brapi");
    assert!(backend.is_fallback());
    assert_eq!(
        load_named_secret(&paths, SECRET_BRAPI_TOKEN),
        Some(SecretValue::new("demo-secret-abc"))
    );
    assert!(
        is_owner_only_permissions(&paths.secret_file("brapi")).expect("check secret perms"),
        "stored secret must have 0600 permissions"
    );

    let cli_secrets = CliSecrets::new(paths.clone());
    assert_eq!(
        cli_secrets
            .get_secret(SECRET_BRAPI_TOKEN)
            .map(SecretValue::new),
        Some(SecretValue::new("demo-secret-abc"))
    );
    assert!(!format!("{cli_secrets:?}").contains("demo-secret-abc"));

    // Empty secret value and unknown secret name are rejected
    assert!(matches!(
        store_named_secret(&paths, "brapi", "   "),
        Err(CliError::InvalidArgument(_))
    ));
    assert!(matches!(
        store_named_secret(&paths, "nope", "abc"),
        Err(CliError::InvalidArgument(_))
    ));

    // `pfip secret set` and `pfip open --no-browser` via run_with_paths
    let cli_secret = Cli::parse_from(["pfip", "secret", "set", "coingecko", "--value", "cg-123"]);
    run_with_paths(cli_secret, &paths)
        .await
        .expect("secret set via run_with_paths");
    assert_eq!(
        cli_secrets
            .get_secret(SECRET_COINGECKO_API_KEY)
            .map(SecretValue::new),
        Some(SecretValue::new("cg-123"))
    );

    let cli_open = Cli::parse_from(["pfip", "open", "--no-browser"]);
    run_with_paths(cli_open, &paths)
        .await
        .expect("open --no-browser via run_with_paths");

    // Reserved name `dashboard` cannot be created as an API token, and revoking dashboard succeeds
    let err = pfip_cli::commands::token::execute(
        &paths,
        TokenArgs {
            command: TokenCommand::Create {
                name: "dashboard".to_string(),
                profile: TokenProfileArg::Full,
                write_bridge: false,
            },
        },
    )
    .await
    .expect_err("reserved name `dashboard` must be rejected on create");
    assert!(matches!(err, CliError::InvalidArgument(_)));

    pfip_cli::commands::token::execute(
        &paths,
        TokenArgs {
            command: TokenCommand::Revoke {
                name: "dashboard".to_string(),
            },
        },
    )
    .await
    .expect("revoking dashboard sessions succeeds even when 0 active");
}

// ============================================================================
// Phase 5: notify settings, Telegram secrets, `pfip notify test`, `pfip routine`
// ============================================================================

mod phase5 {
    use std::net::TcpListener;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use jiff::civil::Time;
    use pfip_app::{Notifier, NotifyError};
    use pfip_cli::commands::notify::{TEST_MESSAGE, notify_test};
    use pfip_cli::commands::routine::{
        render_routine_list, render_routine_run, routine_list, routine_run,
    };
    use pfip_cli::secrets::{
        KNOWN_EXTERNAL_SECRETS, SecretValue, load_named_secret, normalize_external_secret_name,
        store_named_secret,
    };
    use pfip_cli::{CliError, PfipConfig, PfipPaths};
    use pfip_domain::{AlertSeverity, NotifyDetail, QuietHours};
    use tempfile::TempDir;

    #[test]
    fn notify_settings_come_from_config_and_reject_bad_values() {
        let defaults = PfipConfig::default()
            .to_notify_settings()
            .expect("defaults");
        assert!(!defaults.enabled);
        assert_eq!(defaults.detail, NotifyDetail::PercentOnly);
        assert_eq!(defaults.min_severity, AlertSeverity::Attention);
        assert_eq!(
            defaults.quiet_hours,
            Some(QuietHours {
                from: Time::constant(22, 0, 0, 0),
                to: Time::constant(7, 0, 0, 0),
            })
        );
        // The file written by `pfip init` says the same.
        let from_file = PfipConfig::parse_toml(&PfipConfig::default_toml())
            .expect("parse")
            .to_notify_settings()
            .expect("settings");
        assert_eq!(from_file, defaults);

        let raw = PfipConfig::default_toml()
            .replace("enabled = false\ndetail", "enabled = true\ndetail")
            .replace("\"percent_only\"", "\"full\"")
            .replace("min_severity = \"attention\"", "min_severity = \"urgent\"")
            .replace(
                "{ from = \"22:00\", to = \"07:00\" }",
                "{ from = \"00:00\", to = \"00:00\" }",
            );
        let custom = PfipConfig::parse_toml(&raw)
            .expect("parse")
            .to_notify_settings()
            .expect("settings");
        assert!(custom.enabled);
        assert_eq!(custom.detail, NotifyDetail::Full);
        assert_eq!(custom.min_severity, AlertSeverity::Urgent);
        assert_eq!(custom.quiet_hours, None, "same from and to: no quiet hours");

        for (from, to) in [
            ("\"percent_only\"", "\"tudo\""),
            ("min_severity = \"attention\"", "min_severity = \"info\""),
            ("from = \"22:00\"", "from = \"22h\""),
            ("to = \"07:00\"", "to = \"24:00\""),
        ] {
            let raw = PfipConfig::default_toml().replace(from, to);
            let err = PfipConfig::parse_toml(&raw)
                .expect("parse")
                .to_notify_settings()
                .expect_err(to);
            assert!(matches!(err, CliError::Config(_)), "{to}: {err}");
            assert!(err.to_string().contains("[notify.telegram]"), "{err}");
        }
    }

    #[test]
    fn config_written_before_the_radar_removal_still_loads() {
        // The sections `pfip init` wrote while the crypto strategy existed (ADR 0032).
        let raw = format!(
            "{}\n[crypto_scan]\nenabled = false\nquote_enabled = false\nx_monthly_calls = 0\n\n\
             [crypto_signer]\nsocket = \"/caminho/ficticio.sock\"\nuid = 2000\n",
            PfipConfig::default_toml()
        );
        let config = PfipConfig::parse_toml(&raw).expect("legacy sections are ignored");
        assert!(config.removed_crypto_scan.is_some());
        assert!(config.removed_crypto_signer.is_some());
        let rest = PfipConfig::parse_toml(&PfipConfig::default_toml()).expect("default");
        assert_eq!(config.server, rest.server);
        assert_eq!(config.routines, rest.routines);
        // Never written back, and any other unknown section is still refused.
        let written = toml::to_string(&config).expect("serialize");
        assert!(!written.contains("crypto_scan") && !written.contains("crypto_signer"));
        let unknown = format!("{}\n[radar]\nenabled = true\n", PfipConfig::default_toml());
        assert!(PfipConfig::parse_toml(&unknown).is_err());
    }

    #[test]
    fn telegram_secrets_are_known_names_and_round_trip_in_the_fallback_store() {
        assert!(KNOWN_EXTERNAL_SECRETS.contains(&"telegram_bot_token"));
        assert!(KNOWN_EXTERNAL_SECRETS.contains(&"telegram_chat_id"));
        assert_eq!(
            normalize_external_secret_name(" TELEGRAM_BOT_TOKEN "),
            Some("telegram_bot_token")
        );
        assert_eq!(normalize_external_secret_name("telegram"), None);

        let (_tmp, paths, _key) = super::setup_isolated_home();
        let (name, _) =
            store_named_secret(&paths, "telegram_chat_id", " 123456789 \n").expect("store");
        assert_eq!(name, "telegram_chat_id");
        // `SecretValue` hides the value in `Debug`: a failure shows only presence or absence.
        assert_eq!(
            load_named_secret(&paths, "telegram_chat_id"),
            Some(SecretValue::new("123456789"))
        );
        assert_eq!(load_named_secret(&paths, "telegram_bot_token"), None);
    }

    #[derive(Default)]
    struct FakeTelegram {
        refuse_token: bool,
        refuse_send: bool,
        sent: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl Notifier for FakeTelegram {
        fn channel(&self) -> &'static str {
            "telegram"
        }

        async fn send(&self, text: &str) -> Result<(), NotifyError> {
            if self.refuse_send {
                return Err(NotifyError::Rejected {
                    status: Some(400),
                    description: "Bad Request: chat not found".into(),
                });
            }
            self.sent.lock().expect("lock").push(text.to_string());
            Ok(())
        }

        async fn check(&self) -> Result<(), NotifyError> {
            if self.refuse_token {
                Err(NotifyError::Rejected {
                    status: Some(401),
                    description: "Unauthorized".into(),
                })
            } else {
                Ok(())
            }
        }
    }

    #[tokio::test]
    async fn notify_test_checks_the_token_then_sends_one_message() {
        let ok = FakeTelegram::default();
        let lines = notify_test(&ok, true).await.expect("ok");
        assert_eq!(lines.len(), 2);
        assert_eq!(*ok.sent.lock().unwrap(), vec![TEST_MESSAGE.to_string()]);
        assert!(TEST_MESSAGE.starts_with("PFIP:"));

        let disabled = notify_test(&FakeTelegram::default(), false)
            .await
            .expect("ok");
        assert!(disabled[2].contains("enabled = false"));

        let bad_token = FakeTelegram {
            refuse_token: true,
            ..FakeTelegram::default()
        };
        let err = notify_test(&bad_token, true).await.expect_err("token");
        assert!(err.to_string().contains("token do bot"), "{err}");
        assert!(bad_token.sent.lock().unwrap().is_empty(), "nothing sent");

        let bad_chat = FakeTelegram {
            refuse_send: true,
            ..FakeTelegram::default()
        };
        let err = notify_test(&bad_chat, true).await.expect_err("chat");
        assert!(err.to_string().contains("telegram_chat_id"), "{err}");
    }

    /// An isolated home whose config points at a free port, so a service running on the
    /// default port never interferes.
    fn home_on_free_port() -> (TempDir, PfipPaths) {
        let (tmp, paths, _key) = super::setup_isolated_home();
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .expect("free port")
            .port();
        let raw = PfipConfig::default_toml().replace("port = 7341", &format!("port = {port}"));
        std::fs::write(paths.config_file(), raw).expect("config");
        (tmp, paths)
    }

    #[tokio::test]
    async fn routine_list_and_run_go_through_the_capabilities() {
        let (_tmp, paths) = home_on_free_port();

        let list = routine_list(&paths).await.expect("list");
        assert_eq!(list.items.len(), 15);
        let lines = render_routine_list(&list.items);
        assert!(lines[0].starts_with("Rotina"));
        assert!(lines.iter().any(|l| l.contains("month_close_ready")
            && l.contains("monthly 1 08:00")
            && l.contains("nunca")));

        let out = routine_run(&paths, "drift_check").await.expect("run");
        assert_eq!(out.routine, "drift_check");
        assert_eq!(out.status, "ok");
        assert!(out.audit_id.is_some());
        let text = render_routine_run(&out);
        assert!(text[0].starts_with("Rotina drift_check: ok"), "{text:?}");

        let after = routine_list(&paths).await.expect("list");
        let drift = after
            .items
            .iter()
            .find(|r| r.name == "drift_check")
            .expect("drift_check");
        assert_eq!(drift.last_status.as_deref(), Some("ok"));
        assert!(drift.last_run_at.is_some());

        let err = routine_run(&paths, "nao_existe")
            .await
            .expect_err("unknown");
        assert!(matches!(err, CliError::App(_)), "{err}");
    }
}

/// Phase 8: `pfip connect`, the Alchemy secret, `[connections.rpc]` and the doctor lines.
/// Coinbase is a local mock server; nothing reaches the network.
mod phase8 {
    use std::io::Cursor;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::routing::get;
    use axum::{Json, Router};
    use p256::elliptic_curve::Generate;
    use p256::pkcs8::LineEnding;
    use pfip_app::StoreExt;
    use pfip_app::connections::COINBASE_PERMISSIONS_SETTING;
    use pfip_cli::commands::connect::{
        connect_coinbase, connection_status, disconnect_coinbase, read_coinbase_key,
        render_coinbase_connected, render_coinbase_removed, render_connection_list,
    };
    use pfip_cli::commands::doctor::{DoctorArgs, execute as doctor_execute};
    use pfip_cli::secrets::{
        CONNECTION_SECRETS, KNOWN_EXTERNAL_SECRETS, SecretValue, delete_named_secret,
        has_named_secret, load_named_secret, normalize_external_secret_name, store_named_secret,
    };
    use pfip_cli::{CliError, KeyBackend, PfipConfig, PfipPaths};
    use pfip_domain::chain::network::Network;
    use pfip_store::FerrousStore;
    use serde_json::{Value, json};
    use tempfile::TempDir;

    const KEY_NAME: &str = "organizations/org-exemplo/apiKeys/chave-exemplo";
    const PERMISSIONS_PATH: &str = "/api/v3/brokerage/key_permissions";

    /// An isolated home whose config points at a free port, so a service running on the
    /// default port is never reached.
    fn home_on_free_port() -> (TempDir, PfipPaths, [u8; 32]) {
        let (tmp, paths, key) = super::setup_isolated_home();
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .expect("free port")
            .port();
        let raw = PfipConfig::default_toml().replace("port = 7341", &format!("port = {port}"));
        std::fs::write(paths.config_file(), raw).expect("config");
        (tmp, paths, key)
    }

    /// A P-256 key in the SEC 1 PEM Coinbase hands out, generated here so no key sits in the tree.
    fn sec1_pem() -> String {
        p256::SecretKey::generate()
            .to_sec1_pem(LineEnding::LF)
            .expect("pem")
            .to_string()
    }

    /// A PEM block with `label`, assembled here so no key header sits in the tree.
    fn pem_block(label: &str, body: &str) -> String {
        let dashes = "-----";
        format!(
            "{dashes}BEGIN {label} PRIVATE KEY{dashes}\n{body}\n{dashes}END {label} PRIVATE KEY{dashes}\n"
        )
    }

    #[derive(Clone)]
    struct Mock {
        status: StatusCode,
        body: Value,
        hits: Arc<AtomicUsize>,
    }

    async fn permissions(State(mock): State<Mock>) -> (StatusCode, Json<Value>) {
        mock.hits.fetch_add(1, Ordering::SeqCst);
        (mock.status, Json(mock.body.clone()))
    }

    /// Local Coinbase answering only `key_permissions`; returns its base URL and hit counter.
    async fn spawn_coinbase(status: StatusCode, body: Value) -> (String, Arc<AtomicUsize>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let app = Router::new()
            .route(PERMISSIONS_PATH, get(permissions))
            .with_state(Mock {
                status,
                body,
                hits: Arc::clone(&hits),
            });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });
        (format!("http://{addr}"), hits)
    }

    fn permissions_body(can_view: bool, can_trade: bool, can_transfer: bool) -> Value {
        json!({
            "can_view": can_view,
            "can_trade": can_trade,
            "can_transfer": can_transfer,
            "portfolio_uuid": "00000000-0000-4000-8000-0000000000f1",
            "portfolio_type": "DEFAULT"
        })
    }

    async fn stored_permissions(paths: &PfipPaths, key: [u8; 32]) -> Option<Value> {
        let store = FerrousStore::open_encrypted(paths.db_file(), key).expect("open");
        store
            .with_read(|r| r.get_setting(COINBASE_PERMISSIONS_SETTING))
            .await
            .expect("read")
            .map(|record| record.value)
    }

    fn assert_nothing_stored(paths: &PfipPaths) {
        for name in CONNECTION_SECRETS {
            assert!(!has_named_secret(paths, name), "{name} must not be stored");
            assert!(
                !paths.secret_file(name).exists(),
                "{name} file must not exist"
            );
        }
    }

    #[test]
    fn rpc_overrides_are_validated_and_refusals_never_echo_the_url() {
        let config = |rpc: &str| {
            PfipConfig::parse_toml(&format!(
                "{}\n[connections.rpc]\n{rpc}\n",
                PfipConfig::default_toml()
            ))
        };

        // The default file has no node; its commented example parses to nothing.
        let defaults = PfipConfig::parse_toml(&PfipConfig::default_toml()).expect("defaults");
        assert!(
            defaults
                .connections
                .rpc_overrides()
                .expect("rpc")
                .is_empty()
        );
        assert_eq!(defaults, PfipConfig::default());

        let accepted = config(
            "bnb = \"https://bsc-rpc.publicnode.com\"\n\
             ethereum = \"http://127.0.0.1:8545/\"\n\
             polygon = \"https://polygon.node.example/rpc/mainnet\"\n\
             bitcoin = \"https://esplora.node.example/api\"",
        )
        .expect("keyless nodes are accepted");
        let overrides = accepted.connections.rpc_overrides().expect("rpc");
        let networks: std::collections::BTreeSet<Network> = overrides.keys().copied().collect();
        assert_eq!(
            networks,
            [
                Network::Bitcoin,
                Network::Ethereum,
                Network::Polygon,
                Network::Bnb
            ]
            .into_iter()
            .collect()
        );
        assert_eq!(overrides[&Network::Bnb], "https://bsc-rpc.publicnode.com");

        let unknown = config("dogecoin = \"https://doge.node.example\"").expect_err("network");
        assert!(matches!(unknown, CliError::Config(_)));
        assert!(unknown.to_string().contains("dogecoin"), "{unknown}");
        assert!(
            unknown.to_string().contains("ethereum"),
            "lists the accepted networks"
        );

        // Every URL that may carry a credential is refused; the message names the network
        // and never repeats the URL or the key.
        for (url, secret) in [
            ("https://usuario:senha-falsa@node.example", "senha-falsa"),
            ("https://token-falso@node.example", "token-falso"),
            ("https://node.example/?apikey=valor-falso", "valor-falso"),
            ("https://node.example/rpc?", "node.example"),
            ("https://node.example/#chave-falsa", "chave-falsa"),
            (
                "https://eth-mainnet.g.alchemy.com/v2/ChaveFalsa",
                "ChaveFalsa",
            ),
            (
                "https://mainnet.infura.io/v3/0123456789abcdef0123456789abcdef",
                "0123456789abcdef",
            ),
            (
                "https://rpc.node.example/eth/0f1e2d3c4b5a69788796a5b4c3d2e1f0a1b2c3d4",
                "0f1e2d3c4b5a",
            ),
            (
                "https://solana.node.example/3xKpQ9mN7vR2tW5yZ8aB4cD6eF",
                "3xKpQ9mN7vR2",
            ),
            (
                "https://node.example/Ab_12-cdEF34-ghIJ56_klMN78-opQR90st",
                "Ab_12-cdEF34",
            ),
            ("ftp://node.example/rpc", "ftp://"),
            ("nao-e-url", "nao-e-url"),
        ] {
            let err = config(&format!("ethereum = \"{url}\"")).expect_err(url);
            let text = err.to_string();
            assert!(matches!(err, CliError::Config(_)), "{url}: {text}");
            assert!(text.contains("'ethereum'"), "{url}: {text}");
            assert!(!text.contains(secret), "{url} leaked into: {text}");
            assert!(!text.contains(url), "{url} leaked into: {text}");
        }

        // A malformed line or a value of the wrong type is reported by line, without the value.
        let unquoted = PfipConfig::parse_toml(
            "[connections.rpc]\nethereum = https://node.example/v2/ChaveSemAspas\n",
        )
        .expect_err("syntax");
        assert!(unquoted.to_string().contains("linha 2"), "{unquoted}");
        assert!(
            !unquoted.to_string().contains("ChaveSemAspas"),
            "{unquoted}"
        );
        let wrong_type =
            PfipConfig::parse_toml("[connections]\nrpc = \"https://node.example/v2/ChaveTipo\"\n")
                .expect_err("type");
        assert!(
            !wrong_type.to_string().contains("ChaveTipo"),
            "{wrong_type}"
        );
        let unknown_key = PfipConfig::parse_toml("[connections]\nwallet = 1\n").expect_err("key");
        assert!(unknown_key.to_string().contains("wallet"), "{unknown_key}");
    }

    #[test]
    fn alchemy_is_a_secret_and_the_coinbase_key_only_goes_in_through_connect() {
        assert!(KNOWN_EXTERNAL_SECRETS.contains(&"alchemy"));
        assert_eq!(normalize_external_secret_name(" Alchemy "), Some("alchemy"));
        for name in CONNECTION_SECRETS {
            assert!(!KNOWN_EXTERNAL_SECRETS.contains(&name));
            assert_eq!(normalize_external_secret_name(name), None);
        }

        let (_tmp, paths, _key) = home_on_free_port();
        let (name, backend) =
            store_named_secret(&paths, "alchemy", " chave-alchemy-falsa \n").expect("store");
        assert_eq!((name, backend), ("alchemy", KeyBackend::FileFallback));
        assert_eq!(
            load_named_secret(&paths, "alchemy"),
            Some(SecretValue::new("chave-alchemy-falsa"))
        );

        for name in CONNECTION_SECRETS {
            let err = store_named_secret(&paths, name, "valor-falso").expect_err(name);
            assert!(matches!(err, CliError::InvalidArgument(_)), "{err}");
            let command = if name.starts_with("pluggy") {
                "pfip connect pluggy"
            } else {
                "pfip connect coinbase"
            };
            assert!(err.to_string().contains(command), "{err}");
            assert!(!err.to_string().contains("valor-falso"));
        }
        assert_nothing_stored(&paths);

        assert!(delete_named_secret(&paths, "alchemy").expect("delete"));
        assert!(!has_named_secret(&paths, "alchemy"));
        assert!(!delete_named_secret(&paths, "alchemy").expect("delete again"));
        assert!(matches!(
            delete_named_secret(&paths, "desconhecido"),
            Err(CliError::InvalidArgument(_))
        ));
    }

    #[test]
    fn the_key_is_read_from_stdin_in_both_pem_layouts() {
        let pem = sec1_pem();
        let input = format!("\n  {KEY_NAME}  \n\n{pem}depois do fim\n");
        let (name, key) = read_coinbase_key(&mut Cursor::new(input), false).expect("read");
        assert_eq!(name, KEY_NAME);
        assert_eq!(key, pem.trim_end(), "stops at the END line");

        // Copied out of the JSON file: one line with literal `\n`.
        let escaped = pem.trim().replace('\n', "\\n");
        let (_, key) =
            read_coinbase_key(&mut Cursor::new(format!("{KEY_NAME}\n{escaped}\n")), false)
                .expect("read escaped");
        assert_eq!(key, escaped);

        // A one-line key that is not PEM, like the base64 Ed25519 secret the Coinbase portal
        // offers by default: the reading ends on that line instead of waiting for an END line
        // that never comes. The key is refused later, with the message that asks for ECDSA.
        let one_line = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVphYmNkZWZnaGlqa2xtbm9wcXJzdHV2d3h5eg==";
        let (_, key) = read_coinbase_key(
            &mut Cursor::new(format!("{KEY_NAME}\n\n{one_line}\nlinha que não é lida\n")),
            false,
        )
        .expect("read one line");
        assert_eq!(key, one_line, "stops at the end of the only line");

        for (input, what) in [
            ("", "nome"),
            ("\n\n", "nome"),
            (&*format!("{KEY_NAME}\n"), "chave privada"),
            (&*format!("{KEY_NAME}\n\n  \n"), "chave privada"),
        ] {
            let err =
                read_coinbase_key(&mut Cursor::new(input.to_string()), false).expect_err(what);
            assert!(matches!(err, CliError::InvalidArgument(_)), "{err}");
            assert!(err.to_string().contains(what), "{err}");
        }
    }

    #[tokio::test]
    async fn a_view_only_key_is_stored_after_the_check_and_removed_with_remove() {
        let (_tmp, paths, db_key) = home_on_free_port();
        let (base_url, hits) =
            spawn_coinbase(StatusCode::OK, permissions_body(true, false, false)).await;
        let pem = sec1_pem();

        let connected = connect_coinbase(
            &paths,
            &mut Cursor::new(format!("{KEY_NAME}\n{pem}")),
            false,
            Some(&base_url),
        )
        .await
        .expect("view-only key");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(connected.permissions.is_read_only());
        assert_eq!(connected.backend, KeyBackend::FileFallback);
        assert!(!connected.service_running);
        assert_eq!(
            load_named_secret(&paths, "coinbase_key_name"),
            Some(SecretValue::new(KEY_NAME))
        );
        assert_eq!(
            load_named_secret(&paths, "coinbase_private_key"),
            Some(SecretValue::new(pem.trim()))
        );

        let setting = stored_permissions(&paths, db_key).await.expect("setting");
        assert_eq!(setting["can_view"], json!(true));
        assert_eq!(setting["can_trade"], json!(false));
        assert_eq!(setting["can_transfer"], json!(false));
        assert_eq!(setting["checked_at"], json!(connected.checked_at));

        let lines = render_coinbase_connected(&paths, &connected).join("\n");
        assert!(lines.contains("só leitura"), "{lines}");
        assert!(lines.contains("negociar: não"), "{lines}");
        assert!(
            !lines.contains(KEY_NAME) && !lines.contains("PRIVATE KEY"),
            "{lines}"
        );

        // `connect status` sees the stored key; with no account marked, it says so.
        let status = connection_status(&paths).await.expect("status");
        assert_eq!(status.connections.len(), 1);
        assert!(status.connections[0].configured);
        assert_eq!(status.connections[0].account_id, None);
        let text = render_connection_list(&status).join("\n");
        assert!(text.contains("Coinbase"), "{text}");
        assert!(text.contains("configurada"), "{text}");
        assert!(text.contains("Permissões conferidas"), "{text}");
        assert!(text.contains("sem conta marcada"), "{text}");
        assert!(!text.contains(KEY_NAME), "{text}");

        // The doctor sees it too (output checked by the binary test).
        doctor_execute(
            &paths,
            DoctorArgs {
                rebuild: false,
                rehearse_migration: false,
            },
        )
        .await
        .ok();

        let removed = disconnect_coinbase(&paths).await.expect("remove");
        assert!(removed.removed);
        assert_nothing_stored(&paths);
        assert!(render_coinbase_removed(&removed)[0].contains("apagada"));
        let again = disconnect_coinbase(&paths).await.expect("remove again");
        assert!(!again.removed);
        assert!(render_coinbase_removed(&again)[0].contains("Nenhuma"));
        let status = connection_status(&paths).await.expect("status");
        assert!(status.connections.is_empty());
        assert!(render_connection_list(&status)[0].contains("Nenhuma conexão"));
    }

    /// Phase 8, section 2.16: the Alchemy key with no wallet account shows the wallet, without
    /// account, as the Coinbase key does; mempool.space alone is no configuration.
    #[tokio::test]
    async fn status_shows_the_wallet_configured_without_an_account() {
        let (_tmp, paths, _db_key) = home_on_free_port();
        let status = connection_status(&paths).await.expect("status");
        assert!(status.connections.is_empty(), "{:?}", status.connections);

        store_named_secret(&paths, "alchemy", "alchemy-test-key-0001").expect("alchemy key");
        let status = connection_status(&paths).await.expect("status");
        assert_eq!(status.connections.len(), 1);
        let wallet = &status.connections[0];
        assert_eq!(wallet.account_id, None);
        assert!(wallet.configured, "{:?}", wallet.networks);
        assert_eq!(wallet.networks.len(), 8);
        let text = render_connection_list(&status).join("\n");
        assert!(
            text.contains(
                "Carteira (sem conta `crypto_wallet` com endereço cadastrado): configurada"
            ),
            "{text}"
        );
        assert!(!text.contains("alchemy-test-key-0001"), "{text}");
    }

    #[tokio::test]
    async fn the_pem_copied_from_the_json_file_is_accepted() {
        let (_tmp, paths, _db_key) = home_on_free_port();
        let (base_url, _hits) =
            spawn_coinbase(StatusCode::OK, permissions_body(true, false, false)).await;
        let escaped = sec1_pem().trim().replace('\n', "\\n");
        connect_coinbase(
            &paths,
            &mut Cursor::new(format!("{KEY_NAME}\n{escaped}\n")),
            false,
            Some(&base_url),
        )
        .await
        .expect("escaped PEM");
        assert!(has_named_secret(&paths, "coinbase_private_key"));
        // The service builds its client from the stored value.
        let status = connection_status(&paths).await.expect("status");
        assert!(status.connections[0].configured);
    }

    #[tokio::test]
    async fn a_key_that_can_trade_or_transfer_is_refused_and_nothing_is_stored() {
        let (_tmp, paths, db_key) = home_on_free_port();
        for (can_view, can_trade, can_transfer) in [
            (true, true, false),
            (true, false, true),
            (true, true, true),
            (false, false, false),
        ] {
            let (base_url, hits) = spawn_coinbase(
                StatusCode::OK,
                permissions_body(can_view, can_trade, can_transfer),
            )
            .await;
            let err = connect_coinbase(
                &paths,
                &mut Cursor::new(format!("{KEY_NAME}\n{}", sec1_pem())),
                false,
                Some(&base_url),
            )
            .await
            .expect_err("refused");
            assert_eq!(hits.load(Ordering::SeqCst), 1);
            let text = err.to_string();
            assert!(matches!(err, CliError::Connection(_)), "{text}");
            assert!(
                text.contains("View"),
                "explains how to create a view-only key: {text}"
            );
            assert!(!text.contains(KEY_NAME), "{text}");
            assert_nothing_stored(&paths);
            assert_eq!(stored_permissions(&paths, db_key).await, None);
        }
    }

    #[tokio::test]
    async fn bad_keys_failed_checks_and_remote_overrides_store_nothing() {
        let (_tmp, paths, db_key) = home_on_free_port();

        // Not a P-256 key: refused before any call.
        let (base_url, hits) =
            spawn_coinbase(StatusCode::OK, permissions_body(true, false, false)).await;
        // Built at run time: the repository scan refuses a PEM header written out.
        let garbage = pem_block("EC", "bmFvLWUtdW1hLWNoYXZl");
        let err = connect_coinbase(
            &paths,
            &mut Cursor::new(format!("{KEY_NAME}\n{garbage}")),
            false,
            Some(&base_url),
        )
        .await
        .expect_err("not P-256");
        assert!(matches!(err, CliError::Connection(_)), "{err}");
        assert!(!err.to_string().contains("bmFvLWUtdW1hLWNoYXZl"), "{err}");
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // The check fails: refused.
        for status in [StatusCode::UNAUTHORIZED, StatusCode::INTERNAL_SERVER_ERROR] {
            let (base_url, hits) = spawn_coinbase(status, json!({"error": "falha"})).await;
            let err = connect_coinbase(
                &paths,
                &mut Cursor::new(format!("{KEY_NAME}\n{}", sec1_pem())),
                false,
                Some(&base_url),
            )
            .await
            .expect_err("check failed");
            assert!(matches!(err, CliError::Connection(_)), "{err}");
            assert!(hits.load(Ordering::SeqCst) >= 1);
        }

        // The signed calls never leave for an address other than the loopback.
        for remote in [
            "https://api.example.com",
            "http://192.0.2.10:8080",
            "nao-e-url",
        ] {
            let err = connect_coinbase(
                &paths,
                &mut Cursor::new(format!("{KEY_NAME}\n{}", sec1_pem())),
                false,
                Some(remote),
            )
            .await
            .expect_err(remote);
            assert!(matches!(err, CliError::Config(_)), "{remote}: {err}");
            assert!(err.to_string().contains("PFIP_COINBASE_BASE_URL"), "{err}");
        }

        // Without the database there is nothing to record the check in: refused first.
        let empty = TempDir::new().expect("tempdir");
        let empty_paths = PfipPaths::from_home(empty.path());
        let err = connect_coinbase(
            &empty_paths,
            &mut Cursor::new(format!("{KEY_NAME}\n{}", sec1_pem())),
            false,
            Some(&base_url),
        )
        .await
        .expect_err("no database");
        assert!(matches!(err, CliError::MissingFile { .. }), "{err}");

        assert_nothing_stored(&paths);
        assert_eq!(stored_permissions(&paths, db_key).await, None);
    }

    #[tokio::test]
    async fn the_doctor_accepts_connections_and_refuses_a_credential_url() {
        let (_tmp, paths, _db_key) = home_on_free_port();
        store_named_secret(&paths, "alchemy", "chave-alchemy-falsa").expect("alchemy");
        let raw = std::fs::read_to_string(paths.config_file()).expect("config");
        std::fs::write(
            paths.config_file(),
            format!("{raw}\n[connections.rpc]\nbnb = \"https://bsc-rpc.publicnode.com\"\n"),
        )
        .expect("write");
        // Warnings only (no backup yet): the doctor succeeds.
        doctor_execute(
            &paths,
            DoctorArgs {
                rebuild: false,
                rehearse_migration: false,
            },
        )
        .await
        .expect("doctor");
        // Configured without a wallet account: the wallet shows with `account_id: null`
        // (phase 8, section 2.16), and the node configured for BNB is its provider there.
        let status = connection_status(&paths).await.expect("status");
        assert_eq!(status.connections.len(), 1);
        assert_eq!(status.connections[0].account_id, None);
        let bnb = status.connections[0]
            .networks
            .iter()
            .find(|n| n.network == "bnb")
            .expect("bnb");
        assert_eq!(bnb.provider.as_deref(), Some("rpc"));

        std::fs::write(
            paths.config_file(),
            format!("{raw}\n[connections.rpc]\nethereum = \"https://eth-mainnet.g.alchemy.com/v2/ChaveFalsa\"\n"),
        )
        .expect("write");
        let err = doctor_execute(
            &paths,
            DoctorArgs {
                rebuild: false,
                rehearse_migration: false,
            },
        )
        .await
        .expect_err("refused at start-up");
        assert!(matches!(err, CliError::Config(_)), "{err}");
        assert!(!err.to_string().contains("ChaveFalsa"), "{err}");
        assert!(connection_status(&paths).await.is_err());
    }
}

/// Phase 9 (`fase-9-open-finance.md`, section 3.3): `pfip connect pluggy` against a local Meu
/// Pluggy. Fictitious client id and secret; no test reaches the network.
mod phase9 {
    use std::io::Cursor;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::routing::post;
    use axum::{Json, Router};
    use pfip_app::StoreExt;
    use pfip_app::pluggy::{PLUGGY_PAYMENT_CHECK_SETTING, PLUGGY_SECRET_REGISTERED_SETTING};
    use pfip_cli::commands::connect::{
        connect_pluggy, connection_status, disconnect_pluggy, read_pluggy_credential,
        render_connection_list, render_pluggy_connected, render_pluggy_removed,
    };
    use pfip_cli::commands::doctor::{DoctorArgs, execute as doctor_execute};
    use pfip_cli::secrets::{SecretValue, has_named_secret, load_named_secret, store_named_secret};
    use pfip_cli::{CliError, KeyBackend, PfipConfig, PfipPaths};
    use pfip_store::FerrousStore;
    use serde_json::{Value, json};
    use tempfile::TempDir;

    const CLIENT_ID: &str = "00000000-0000-4000-8000-0000000000c1";
    const CLIENT_SECRET: &str = "segredo-ficticio-do-cliente";
    const API_KEY: &str = "chave-de-api-ficticia";

    fn home_on_free_port() -> (TempDir, PfipPaths, [u8; 32]) {
        let (tmp, paths, key) = super::setup_isolated_home();
        let port = TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .expect("free port")
            .port();
        let raw = PfipConfig::default_toml().replace("port = 7341", &format!("port = {port}"));
        std::fs::write(paths.config_file(), raw).expect("config");
        (tmp, paths, key)
    }

    #[derive(Clone)]
    struct Mock {
        status: StatusCode,
        body: Value,
        hits: Arc<AtomicUsize>,
        bodies: Arc<std::sync::Mutex<Vec<Value>>>,
    }

    async fn auth(State(mock): State<Mock>, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
        mock.hits.fetch_add(1, Ordering::SeqCst);
        mock.bodies.lock().unwrap().push(body);
        (mock.status, Json(mock.body.clone()))
    }

    /// Local Meu Pluggy answering only `POST /auth`: any other path is a 404 the test sees.
    async fn spawn_pluggy(
        status: StatusCode,
        body: Value,
    ) -> (String, Arc<AtomicUsize>, Arc<std::sync::Mutex<Vec<Value>>>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let bodies = Arc::new(std::sync::Mutex::new(Vec::new()));
        let app = Router::new().route("/auth", post(auth)).with_state(Mock {
            status,
            body,
            hits: Arc::clone(&hits),
            bodies: Arc::clone(&bodies),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve");
        });
        (format!("http://{addr}"), hits, bodies)
    }

    async fn setting(paths: &PfipPaths, key: [u8; 32], name: &'static str) -> Option<Value> {
        let store = FerrousStore::open_encrypted(paths.db_file(), key).expect("open");
        store
            .with_read(move |r| r.get_setting(name))
            .await
            .expect("read")
            .map(|record| record.value)
    }

    fn assert_no_credential(paths: &PfipPaths) {
        for name in ["pluggy_client_id", "pluggy_client_secret"] {
            assert!(!has_named_secret(paths, name), "{name} must not be stored");
            assert!(!paths.secret_file(name).exists(), "{name} file");
        }
    }

    fn input() -> Cursor<String> {
        Cursor::new(format!("\n{CLIENT_ID}\n{CLIENT_SECRET}\n"))
    }

    #[test]
    fn the_credential_is_read_from_two_lines_and_never_waits_for_more() {
        let (id, secret) = read_pluggy_credential(
            &mut Cursor::new(format!("\n  {CLIENT_ID} \n\n {CLIENT_SECRET}\nresto\n")),
            false,
        )
        .expect("read");
        assert_eq!((id.as_str(), secret.as_str()), (CLIENT_ID, CLIENT_SECRET));

        for (input, what) in [
            ("", "no id"),
            ("\n\n", "blank"),
            ("id-sem-segredo\n", "no secret"),
        ] {
            let err =
                read_pluggy_credential(&mut Cursor::new(input.to_string()), false).expect_err(what);
            assert!(matches!(err, CliError::InvalidArgument(_)), "{what}: {err}");
            assert!(err.to_string().contains("Meu Pluggy"), "{err}");
            assert!(!err.to_string().contains("id-sem-segredo"), "{err}");
        }
    }

    #[test]
    fn secret_set_refuses_the_pluggy_names() {
        let (_tmp, paths, _key) = home_on_free_port();
        for name in ["pluggy_client_id", "PLUGGY_CLIENT_SECRET"] {
            let err = store_named_secret(&paths, name, CLIENT_SECRET).expect_err(name);
            assert!(matches!(err, CliError::InvalidArgument(_)), "{err}");
            assert!(err.to_string().contains("pfip connect pluggy"), "{err}");
            assert!(!err.to_string().contains(CLIENT_SECRET), "{err}");
        }
        assert_no_credential(&paths);
    }

    #[tokio::test]
    async fn the_credential_is_stored_after_auth_and_the_check_and_removed_with_remove() {
        let (_tmp, paths, db_key) = home_on_free_port();
        let (base_url, hits, bodies) =
            spawn_pluggy(StatusCode::OK, json!({ "apiKey": API_KEY })).await;

        let connected = connect_pluggy(&paths, &mut input(), false, Some(&base_url))
            .await
            .expect("stored");
        // Only the authentication: no payment endpoint is ever called (section 2.1).
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(
            bodies.lock().unwrap()[0],
            json!({ "clientId": CLIENT_ID, "clientSecret": CLIENT_SECRET })
        );
        assert_eq!(connected.check.as_str(), "no_check");
        assert_eq!(connected.backend, KeyBackend::FileFallback);
        assert!(!connected.service_running);
        assert_eq!(
            load_named_secret(&paths, "pluggy_client_id"),
            Some(SecretValue::new(CLIENT_ID))
        );
        assert_eq!(
            load_named_secret(&paths, "pluggy_client_secret"),
            Some(SecretValue::new(CLIENT_SECRET))
        );

        let check = setting(&paths, db_key, PLUGGY_PAYMENT_CHECK_SETTING)
            .await
            .expect("check recorded");
        assert_eq!(check["result"], json!("no_check"));
        assert_eq!(check["checked_at"], json!(connected.checked_at));
        assert_eq!(
            setting(&paths, db_key, PLUGGY_SECRET_REGISTERED_SETTING).await,
            Some(json!(connected.registered_on.to_string()))
        );

        let lines = render_pluggy_connected(&paths, &connected).join("\n");
        assert!(lines.contains("180 dias"), "{lines}");
        assert!(lines.contains("external_refs.pluggy"), "{lines}");
        assert!(lines.contains("confirmação por escrito"), "{lines}");
        for secret in [CLIENT_ID, CLIENT_SECRET, API_KEY] {
            assert!(!lines.contains(secret), "{lines}");
        }

        // `connect status`: one Open Finance line, without account, with the dates.
        let status = connection_status(&paths).await.expect("status");
        assert_eq!(status.connections.len(), 1);
        let pluggy = &status.connections[0];
        assert!(pluggy.configured);
        assert_eq!(pluggy.account_id, None);
        let view = pluggy.pluggy.as_ref().expect("pluggy view");
        assert_eq!(view.secret_age_days, Some(0));
        assert_eq!(view.payment_check.as_deref(), Some("no_check"));
        assert_eq!(view.item, None);
        let text = render_connection_list(&status).join("\n");
        assert!(text.contains("Open Finance (Meu Pluggy)"), "{text}");
        assert!(text.contains("sem conta ligada"), "{text}");
        assert!(text.contains("há 0 dia(s)"), "{text}");
        for secret in [CLIENT_ID, CLIENT_SECRET, API_KEY] {
            assert!(!text.contains(secret), "{text}");
        }
        doctor_execute(
            &paths,
            DoctorArgs {
                rebuild: false,
                rehearse_migration: false,
            },
        )
        .await
        .ok();

        let removed = disconnect_pluggy(&paths).await.expect("remove");
        assert!(removed.removed);
        assert_no_credential(&paths);
        assert!(render_pluggy_removed(&removed)[0].contains("apagada"));
        let again = disconnect_pluggy(&paths).await.expect("again");
        assert!(!again.removed);
        assert!(render_pluggy_removed(&again)[0].contains("Nenhuma"));
        // The registration date stays: the line still shows, not configured.
        let status = connection_status(&paths).await.expect("status");
        assert_eq!(status.connections.len(), 1);
        assert!(!status.connections[0].configured);
        let text = render_connection_list(&status).join("\n");
        assert!(text.contains("pfip connect pluggy"), "{text}");
    }

    #[tokio::test]
    async fn refused_auth_remote_overrides_and_a_missing_database_store_nothing() {
        let (_tmp, paths, db_key) = home_on_free_port();

        for (status, body, expected) in [
            (
                StatusCode::UNAUTHORIZED,
                json!({ "code": 401, "message": "mensagem do provedor", "codeDescription": "CLIENT_KEYS_UNAUTHORIZED" }),
                "painel da Pluggy",
            ),
            (
                StatusCode::UNAUTHORIZED,
                json!({ "code": 401, "message": "mensagem do provedor", "codeDescription": "CLIENT_SECRET_EXPIRED" }),
                "Gere outro segredo",
            ),
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "code": 500, "message": "mensagem do provedor" }),
                "Pluggy",
            ),
        ] {
            let (base_url, hits, _) = spawn_pluggy(status, body).await;
            let err = connect_pluggy(&paths, &mut input(), false, Some(&base_url))
                .await
                .expect_err("refused");
            assert!(hits.load(Ordering::SeqCst) >= 1);
            let text = err.to_string();
            assert!(matches!(err, CliError::Connection(_)), "{text}");
            assert!(text.contains(expected), "{text}");
            assert!(!text.contains("mensagem do provedor"), "{text}");
            assert!(
                !text.contains(CLIENT_SECRET) && !text.contains(CLIENT_ID),
                "{text}"
            );
            assert_no_credential(&paths);
            assert_eq!(
                setting(&paths, db_key, PLUGGY_PAYMENT_CHECK_SETTING).await,
                None
            );
            assert_eq!(
                setting(&paths, db_key, PLUGGY_SECRET_REGISTERED_SETTING).await,
                None
            );
        }

        for remote in [
            "https://api.example.com",
            "http://192.0.2.10:8080",
            "nao-e-url",
        ] {
            let err = connect_pluggy(&paths, &mut input(), false, Some(remote))
                .await
                .expect_err(remote);
            assert!(matches!(err, CliError::Config(_)), "{remote}: {err}");
            assert!(err.to_string().contains("PFIP_PLUGGY_BASE_URL"), "{err}");
        }

        let empty = TempDir::new().expect("tempdir");
        let empty_paths = PfipPaths::from_home(empty.path());
        let (base_url, hits, _) = spawn_pluggy(StatusCode::OK, json!({ "apiKey": API_KEY })).await;
        let err = connect_pluggy(&empty_paths, &mut input(), false, Some(&base_url))
            .await
            .expect_err("no database");
        assert!(matches!(err, CliError::MissingFile { .. }), "{err}");
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        assert_no_credential(&paths);
    }
}

/// The service of a directory is told by the lock it holds there, never by whoever answers on
/// the port (docs/arquitetura/operacao.md, "Um serviço por diretório").
mod service_detection {
    use super::*;
    use pfip_cli::service::{
        ServiceLock, ServiceState, ensure_service_stopped, is_service_running, service_state,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Answers every request like the `/health` of some PFIP, on a free loopback port.
    async fn another_pfip() -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let port = listener.local_addr().expect("local addr").port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = [0u8; 1024];
                let _ = stream.read(&mut request).await;
                let body = r#"{"status":"ok","version":"0.0.0"}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        port
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .expect("free port")
            .port()
    }

    fn initialized_dirs() -> (TempDir, PfipPaths) {
        let tmp = TempDir::new().expect("tempdir");
        let paths = PfipPaths::from_home(tmp.path());
        paths.ensure_dirs().expect("ensure_dirs");
        (tmp, paths)
    }

    #[tokio::test]
    async fn another_pfip_on_the_port_is_not_this_directory_service() {
        let (_tmp, paths) = initialized_dirs();
        let port = another_pfip().await;

        assert!(!is_service_running(&paths, port).await.expect("probe"));
        assert_eq!(
            service_state(&paths, port).await.expect("state"),
            ServiceState::PortTaken
        );
        // Looking never creates the lock file.
        assert!(!paths.service_lock_file().exists());

        let guard = ensure_service_stopped(&paths, port)
            .await
            .expect("an offline command may run");
        drop(guard);
    }

    /// `pfip open` never hands a login code to whoever holds the port.
    #[tokio::test]
    async fn open_refuses_a_port_of_another_program() {
        let (_tmp, paths, _key) = setup_isolated_home();
        let port = another_pfip().await;
        let config = PfipConfig::default_toml().replace("port = 7341", &format!("port = {port}"));
        fs::write(paths.config_file(), config).expect("write config");

        let open = Cli::parse_from(["pfip", "open", "--no-browser"]);
        assert!(matches!(
            run_with_paths(open, &paths).await,
            Err(CliError::PortInUse { port: reported }) if reported == port
        ));
    }

    #[tokio::test]
    async fn the_lock_tells_the_service_whatever_the_port() {
        let (_tmp, paths) = initialized_dirs();
        let (_other_tmp, other) = initialized_dirs();
        let port = free_port();
        assert_eq!(
            service_state(&paths, port).await.expect("state"),
            ServiceState::Stopped
        );

        let lock = ServiceLock::try_acquire(&paths)
            .expect("lock file")
            .expect("free lock");
        assert!(ServiceLock::try_acquire(&paths).expect("probe").is_none());
        assert_eq!(
            service_state(&paths, port).await.expect("state"),
            ServiceState::Unresponsive
        );
        assert_eq!(
            service_state(&paths, another_pfip().await)
                .await
                .expect("state"),
            ServiceState::Running
        );
        assert!(matches!(
            ensure_service_stopped(&paths, port).await,
            Err(CliError::ServiceRunning { port: reported }) if reported == port
        ));
        assert!(!is_service_running(&other, port).await.expect("other"));

        // The file stays, and a free lock means a stopped service.
        drop(lock);
        assert!(paths.service_lock_file().exists());
        assert!(!is_service_running(&paths, port).await.expect("released"));
    }

    /// A service started by a version without the lock leaves `pfip.pid` and answers on the port.
    #[tokio::test]
    async fn a_service_from_before_the_lock_is_still_recognized() {
        let (_tmp, paths) = initialized_dirs();
        fs::write(paths.pid_file(), "4242\n").expect("pid file");

        // A crash leaves the file behind: without an answer, there is no service.
        assert!(
            !is_service_running(&paths, free_port())
                .await
                .expect("stale")
        );

        let port = another_pfip().await;
        assert!(is_service_running(&paths, port).await.expect("older"));
        assert!(matches!(
            ensure_service_stopped(&paths, port).await,
            Err(CliError::ServiceRunning { .. })
        ));

        // Once this version has run here, only the lock counts.
        drop(ServiceLock::try_acquire(&paths).expect("lock file"));
        assert!(!is_service_running(&paths, port).await.expect("lock only"));
    }
}

/// The OS secret store of this platform must keep a secret until it is deleted. The `keyring`
/// crate falls back to an in-memory mock where no native store is compiled in, and the database
/// key would be lost with the process (docs/arquitetura/seguranca.md, "Segredos").
#[test]
fn the_system_keyring_of_this_platform_is_persistent() {
    assert!(pfip_cli::secrets::system_keyring_persists());
}
