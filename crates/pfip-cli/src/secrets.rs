use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use pfip_market::{
    SECRET_BRAPI_TOKEN, SECRET_COINGECKO_API_KEY, SECRET_TWELVEDATA_API_KEY, Secrets,
};
use rand::RngCore;

use crate::error::CliError;
use crate::paths::PfipPaths;

/// Environment variable selecting the key storage backend (`file` or `keyring`).
pub const ENV_KEY_BACKEND: &str = "PFIP_KEY_BACKEND";

/// Keyring service of the default directory. A `PFIP_HOME` root adds its path to it; see
/// [`keyring_service_name`].
pub const KEYRING_SERVICE: &str = "pfip";

/// Keyring entry username for the database encryption key.
pub const KEYRING_DB_KEY_USER: &str = "db-encryption-key";

/// Whether this process may open the OS keyring. Off by default: only the `pfip` binary turns it
/// on, at startup ([`enable_system_keyring_from_env`]). The library alone, as the tests call it
/// in-process, never reads the real keyring (docs/arquitetura/seguranca.md, "Segredos nos testes").
static SYSTEM_KEYRING_ENABLED: AtomicBool = AtomicBool::new(false);

/// Lets this process open the OS keyring, unless `PFIP_KEY_BACKEND` rules it out.
///
/// Called once by the `pfip` binary's `main`, never by the library or by tests.
pub fn enable_system_keyring_from_env() {
    let backend = std::env::var(ENV_KEY_BACKEND).ok();
    if system_keyring_allowed(backend.as_deref()) {
        SYSTEM_KEYRING_ENABLED.store(true, Ordering::SeqCst);
    }
}

/// Whether a `PFIP_KEY_BACKEND` value lets the binary open the OS keyring: unset, empty or
/// `keyring`. With `file`, or an invalid value, the keyring stays closed.
pub fn system_keyring_allowed(backend_env: Option<&str>) -> bool {
    backend_env.is_none_or(|raw| {
        let value = raw.trim();
        value.is_empty() || value.eq_ignore_ascii_case("keyring")
    })
}

/// Whether this process may open the OS keyring.
pub fn system_keyring_enabled() -> bool {
    SYSTEM_KEYRING_ENABLED.load(Ordering::SeqCst)
}

/// Whether the OS secret store of this platform keeps a secret until it is deleted.
///
/// The `keyring` crate falls back to an in-memory mock on a platform without a native store
/// compiled in: it accepts the database key and forgets it when the process ends.
pub fn system_keyring_persists() -> bool {
    matches!(
        keyring::default::default_credential_builder().persistence(),
        keyring::credential::CredentialPersistence::UntilDelete
    )
}

/// Opens an OS keyring entry. The only place that does, refused while the keyring is closed or
/// when it would not keep the secret.
fn system_keyring_entry(service: &str, user: &str) -> Result<keyring::Entry, CliError> {
    if !system_keyring_enabled() {
        return Err(CliError::Secret(
            "O armazenamento de segredos do sistema está fechado neste processo.".to_string(),
        ));
    }
    if !system_keyring_persists() {
        return Err(CliError::Secret(
            "Este sistema não tem um armazenamento de segredos que guarde a chave depois que o processo termina."
                .to_string(),
        ));
    }
    keyring::Entry::new(service, user).map_err(|err| CliError::Secret(err.to_string()))
}

/// Keyring service of an environment: [`KEYRING_SERVICE`] for the default directory, and
/// `pfip:<path>` for a `PFIP_HOME` root, so a development directory never reaches the real
/// environment's key or secrets (docs/arquitetura/seguranca.md, "Um ambiente por diretório").
///
/// `home` is the root as [`keyring_service_for`] resolves it. A path that is not valid UTF-8 would
/// not name its entries unambiguously, and is refused.
pub fn keyring_service_name(home: Option<&Path>) -> Result<String, CliError> {
    let Some(root) = home else {
        return Ok(KEYRING_SERVICE.to_string());
    };
    let root = root.to_str().ok_or_else(|| {
        CliError::Secret(format!(
            "O caminho de PFIP_HOME não é texto UTF-8 válido e não pode nomear entradas no armazenamento de segredos do sistema. Use {ENV_KEY_BACKEND}=file."
        ))
    })?;
    Ok(format!("{KEYRING_SERVICE}:{root}"))
}

/// Keyring service of the environment at `paths` (see [`keyring_service_name`]).
///
/// The `PFIP_HOME` root is resolved on disk, so `..` and symbolic links reach the same entries.
/// While the directory does not exist yet, its absolute path as written names them.
pub fn keyring_service_for(paths: &PfipPaths) -> Result<String, CliError> {
    let Some(home) = paths.home.as_deref() else {
        return keyring_service_name(None);
    };
    let resolved = match fs::canonicalize(home) {
        Ok(path) => path,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => std::path::absolute(home)?,
        Err(err) => return Err(err.into()),
    };
    keyring_service_name(Some(&resolved))
}

/// The backend forced by `PFIP_KEY_BACKEND`, or `None` when it is unset or empty.
fn forced_backend() -> Result<Option<KeyBackend>, CliError> {
    let Ok(raw) = std::env::var(ENV_KEY_BACKEND) else {
        return Ok(None);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "" => Ok(None),
        "file" => Ok(Some(KeyBackend::FileFallback)),
        "keyring" => Ok(Some(KeyBackend::SystemKeyring)),
        other => Err(CliError::Config(format!(
            "Valor inválido para {ENV_KEY_BACKEND}: '{other}'. Use 'keyring' ou 'file'."
        ))),
    }
}

/// A secret read from the secret store.
///
/// `Debug` shows `[REDACTED]` and there is no `Display`, so an assertion, an error or a log line
/// cannot print the value. [`SecretValue::expose`] is the way to read it.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(String);

impl SecretValue {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The value, for the code that hands it to its service.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// The value, by move, for the code that hands it to its service.
    pub fn into_exposed(self) -> String {
        self.0
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue([REDACTED])")
    }
}

/// Indicates which secret storage backend holds the database encryption key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyBackend {
    /// OS secret store (Secret Service / Keychain / Credential Manager).
    SystemKeyring,
    /// Fallback owner-only file (`0600`) for headless environments or deterministic tests.
    FileFallback,
}

impl KeyBackend {
    pub fn is_fallback(self) -> bool {
        matches!(self, Self::FileFallback)
    }
}

/// Abstract storage for the 32-byte FerrousDB encryption key.
pub trait KeyStorage: Send + Sync {
    /// Returns which storage backend is active (used by `pfip doctor` to warn on fallback).
    fn backend(&self) -> KeyBackend;

    /// Persists the 32-byte database encryption key.
    fn store_db_key(&self, key: [u8; 32]) -> Result<(), CliError>;

    /// Loads the 32-byte database encryption key if present.
    fn load_db_key(&self) -> Result<Option<[u8; 32]>, CliError>;

    /// Deletes the stored database encryption key if present.
    fn delete_db_key(&self) -> Result<(), CliError>;
}

/// OS keyring implementation backed by the `keyring` crate.
#[derive(Debug, Clone)]
pub struct SystemKeyringStorage {
    service: String,
    user: String,
}

impl Default for SystemKeyringStorage {
    /// The database key entry of the default directory. Commands use [`Self::for_paths`].
    fn default() -> Self {
        Self::new(KEYRING_SERVICE, KEYRING_DB_KEY_USER)
    }
}

impl SystemKeyringStorage {
    pub fn new(service: impl Into<String>, user: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            user: user.into(),
        }
    }

    /// The database key entry of the environment at `paths` (see [`keyring_service_for`]).
    pub fn for_paths(paths: &PfipPaths) -> Result<Self, CliError> {
        Ok(Self::new(keyring_service_for(paths)?, KEYRING_DB_KEY_USER))
    }

    pub fn service(&self) -> &str {
        &self.service
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    /// Creates a `keyring::Entry` handle for this service/user pair, unless the keyring is
    /// closed in this process.
    pub fn entry(&self) -> Result<keyring::Entry, CliError> {
        system_keyring_entry(&self.service, &self.user)
    }
}

impl KeyStorage for SystemKeyringStorage {
    fn backend(&self) -> KeyBackend {
        KeyBackend::SystemKeyring
    }

    fn store_db_key(&self, key: [u8; 32]) -> Result<(), CliError> {
        let entry = self.entry()?;
        entry
            .set_password(&encode_key_hex(&key))
            .map_err(|err| CliError::Secret(format!("Falha ao gravar chave no cofre: {err}")))
    }

    fn load_db_key(&self) -> Result<Option<[u8; 32]>, CliError> {
        let entry = self.entry()?;
        match entry.get_password() {
            Ok(raw) => decode_key_hex(&raw).map(Some),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(CliError::Secret(format!(
                "Falha ao ler chave no cofre do sistema: {err}"
            ))),
        }
    }

    fn delete_db_key(&self) -> Result<(), CliError> {
        let entry = self.entry()?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(CliError::Secret(format!(
                "Falha ao remover chave do cofre do sistema: {err}"
            ))),
        }
    }
}

/// Fallback key storage using an owner-only (`0600`) file inside the PFIP config directory.
#[derive(Debug, Clone)]
pub struct FileKeyStorage {
    path: PathBuf,
}

impl FileKeyStorage {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl KeyStorage for FileKeyStorage {
    fn backend(&self) -> KeyBackend {
        KeyBackend::FileFallback
    }

    fn store_db_key(&self, key: [u8; 32]) -> Result<(), CliError> {
        let payload = format!("{}\n", encode_key_hex(&key));
        write_owner_only_file(&self.path, payload.as_bytes())
    }

    fn load_db_key(&self) -> Result<Option<[u8; 32]>, CliError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&self.path)?;
        decode_key_hex(&raw).map(Some)
    }

    fn delete_db_key(&self) -> Result<(), CliError> {
        if self.path.exists() {
            fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

/// Resolves the active key storage backend respecting `PFIP_KEY_BACKEND` and headless fallback.
///
/// The keyring entry is the one of this directory ([`SystemKeyringStorage::for_paths`]).
pub fn resolve_key_storage(paths: &PfipPaths) -> Result<Box<dyn KeyStorage>, CliError> {
    let file =
        || -> Box<dyn KeyStorage> { Box::new(FileKeyStorage::new(paths.key_fallback_file())) };
    match forced_backend()? {
        Some(KeyBackend::FileFallback) => return Ok(file()),
        Some(KeyBackend::SystemKeyring) => {
            return Ok(Box::new(SystemKeyringStorage::for_paths(paths)?));
        }
        None => {}
    }

    // If a fallback file already exists in this PFIP_HOME, honor it consistently.
    if paths.key_fallback_file().exists() {
        return Ok(file());
    }

    // No usable keyring, or a directory whose path cannot name its entries: owner-only file.
    match SystemKeyringStorage::for_paths(paths) {
        Ok(keyring) if keyring.load_db_key().is_ok() => Ok(Box::new(keyring)),
        _ => Ok(file()),
    }
}

/// Generates a cryptographically random 32-byte encryption key.
pub fn generate_db_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    rand::rng().fill_bytes(&mut key);
    key
}

/// Encodes a 32-byte encryption key as 64 lowercase hexadecimal characters.
pub fn encode_key_hex(key: &[u8; 32]) -> String {
    hex::encode(key)
}

/// Decodes a 64-character hexadecimal string into a 32-byte encryption key.
pub fn decode_key_hex(raw: &str) -> Result<[u8; 32], CliError> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 {
        return Err(CliError::InvalidArgument(format!(
            "A chave do banco deve ter exatamente 64 caracteres hexadecimais (recebido {}).",
            trimmed.len()
        )));
    }
    // Never quote the offending character: it is part of the key.
    let bytes = hex::decode(trimmed).map_err(|_| {
        CliError::InvalidArgument(
            "A chave do banco contém caracteres que não são hexadecimais (0-9, a-f).".to_string(),
        )
    })?;
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    Ok(key)
}

/// How [`write_owner_only_file`] protects a file on this system, for the messages that say so.
pub const OWNER_ONLY_NOTE: &str = if cfg!(unix) {
    "permissão 0600"
} else {
    "com as permissões da pasta"
};

/// Writes a file with owner-only (`0600`) permissions on Unix. On the other systems the file
/// inherits those of its directory.
pub fn write_owner_only_file(path: &Path, content: &[u8]) -> Result<(), CliError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(content)?;
        file.sync_all()?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }

    #[cfg(not(unix))]
    {
        let mut file = fs::File::create(path)?;
        file.write_all(content)?;
        file.sync_all()?;
    }

    Ok(())
}

/// Returns `true` if `path` has owner-only permissions (`mode & 0o077 == 0`) on Unix. The other
/// systems have no such mode: always `true` there, and `pfip doctor` says it did not check.
pub fn is_owner_only_permissions(path: &Path) -> Result<bool, CliError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path)?.permissions().mode();
        Ok(mode & 0o077 == 0)
    }

    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(true)
    }
}

/// Telegram bot token (`pfip notify`), only in the secret store.
pub const SECRET_TELEGRAM_BOT_TOKEN: &str = "telegram_bot_token";
/// Telegram chat id (`pfip notify`), only in the secret store.
pub const SECRET_TELEGRAM_CHAT_ID: &str = "telegram_chat_id";

/// Alchemy key (Phase 8): the chain provider of the EVM networks and Solana. The provider URL
/// is built from it at call time, never written to the configuration.
pub const SECRET_ALCHEMY: &str = "alchemy";
/// Coinbase API key name (Phase 8), stored only by `pfip connect coinbase`.
pub const SECRET_COINBASE_KEY_NAME: &str = "coinbase_key_name";
/// Coinbase API private key, a P-256 PEM (Phase 8), stored only by `pfip connect coinbase`.
pub const SECRET_COINBASE_PRIVATE_KEY: &str = "coinbase_private_key";
/// Client id of the Meu Pluggy application (Phase 9), stored only by `pfip connect pluggy`.
pub const SECRET_PLUGGY_CLIENT_ID: &str = pfip_app::pluggy::PLUGGY_CLIENT_ID_SECRET;
/// Client secret of the Meu Pluggy application (Phase 9), stored only by `pfip connect pluggy`.
pub const SECRET_PLUGGY_CLIENT_SECRET: &str = pfip_app::pluggy::PLUGGY_CLIENT_SECRET_SECRET;

/// Canonical external secret names supported by `pfip secret set`.
pub const KNOWN_EXTERNAL_SECRETS: [&str; 6] = [
    "brapi",
    "coingecko",
    "twelvedata",
    SECRET_TELEGRAM_BOT_TOKEN,
    SECRET_TELEGRAM_CHAT_ID,
    SECRET_ALCHEMY,
];

/// Secrets that only `pfip connect coinbase` and `pfip connect pluggy` write, after checking
/// the credential. `pfip secret set` refuses them: a key that can trade or transfer, or a
/// credential that can start a payment, must never get in.
pub const CONNECTION_SECRETS: [&str; 4] = [
    SECRET_COINBASE_KEY_NAME,
    SECRET_COINBASE_PRIVATE_KEY,
    SECRET_PLUGGY_CLIENT_ID,
    SECRET_PLUGGY_CLIENT_SECRET,
];

/// Normalizes a user-facing or `pfip-market` secret identifier into its canonical CLI name
/// (`"brapi"`, `"coingecko"`, `"twelvedata"`, `"telegram_bot_token"`, `"telegram_chat_id"`,
/// `"alchemy"`).
pub fn normalize_external_secret_name(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "brapi" | SECRET_BRAPI_TOKEN => Some("brapi"),
        "coingecko" | SECRET_COINGECKO_API_KEY => Some("coingecko"),
        "twelvedata" | SECRET_TWELVEDATA_API_KEY => Some("twelvedata"),
        SECRET_TELEGRAM_BOT_TOKEN => Some(SECRET_TELEGRAM_BOT_TOKEN),
        SECRET_TELEGRAM_CHAT_ID => Some(SECRET_TELEGRAM_CHAT_ID),
        SECRET_ALCHEMY => Some(SECRET_ALCHEMY),
        _ => None,
    }
}

/// Canonical name of any secret the CLI reads or deletes: the external ones of `pfip secret
/// set` and the connection secrets of `pfip connect`.
fn canonical_secret_name(raw: &str) -> Option<&'static str> {
    normalize_external_secret_name(raw).or_else(|| {
        let lowered = raw.trim().to_ascii_lowercase();
        CONNECTION_SECRETS
            .into_iter()
            .find(|name| *name == lowered.as_str())
    })
}

fn external_secret_keyring_user(canonical_name: &str) -> String {
    format!("secret-{canonical_name}")
}

/// Persists a named external secret (see [`KNOWN_EXTERNAL_SECRETS`]) into the OS keyring
/// or into an owner-only (`0600`) fallback file under `config/secrets/<name>.key`.
///
/// The Coinbase key and the Meu Pluggy credential are refused here: they go in only through
/// `pfip connect coinbase` and `pfip connect pluggy`, which check them first.
pub fn store_named_secret(
    paths: &PfipPaths,
    raw_name: &str,
    value: &str,
) -> Result<(&'static str, KeyBackend), CliError> {
    let lowered = raw_name.trim().to_ascii_lowercase();
    if [SECRET_PLUGGY_CLIENT_ID, SECRET_PLUGGY_CLIENT_SECRET].contains(&lowered.as_str()) {
        return Err(CliError::InvalidArgument(format!(
            "O segredo '{}' só é gravado por `pfip connect pluggy`, que confere antes a credencial do Meu Pluggy.",
            raw_name.trim()
        )));
    }
    if CONNECTION_SECRETS.contains(&lowered.as_str()) {
        return Err(CliError::InvalidArgument(format!(
            "O segredo '{}' só é gravado por `pfip connect coinbase`, que confere antes se a chave é só de leitura.",
            raw_name.trim()
        )));
    }
    let canonical = normalize_external_secret_name(raw_name).ok_or_else(|| {
        CliError::InvalidArgument(format!(
            "Segredo desconhecido: '{raw_name}'. Nomes válidos: {}.",
            KNOWN_EXTERNAL_SECRETS.join(", ")
        ))
    })?;
    store_secret(paths, canonical, value)
}

/// Persists one connection secret (see [`CONNECTION_SECRETS`]). Only `pfip connect coinbase`
/// and `pfip connect pluggy` call it, after the credential was checked.
pub(crate) fn store_connection_secret(
    paths: &PfipPaths,
    canonical: &'static str,
    value: &str,
) -> Result<(&'static str, KeyBackend), CliError> {
    debug_assert!(CONNECTION_SECRETS.contains(&canonical));
    store_secret(paths, canonical, value)
}

/// Writes a secret under its canonical name: the OS keyring when this process may open it,
/// otherwise an owner-only (`0600`) file. Surrounding whitespace is trimmed; line breaks
/// inside the value (a PEM) are kept.
fn store_secret(
    paths: &PfipPaths,
    canonical: &'static str,
    value: &str,
) -> Result<(&'static str, KeyBackend), CliError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(CliError::InvalidArgument(
            "O valor do segredo não pode ser vazio.".to_string(),
        ));
    }

    let forced = forced_backend()?;
    let use_file_backend = match forced {
        Some(KeyBackend::FileFallback) => true,
        Some(KeyBackend::SystemKeyring) => false,
        None => paths.key_fallback_file().exists() || paths.secret_file(canonical).exists(),
    };
    let write_file = || -> Result<(&'static str, KeyBackend), CliError> {
        write_owner_only_file(
            &paths.secret_file(canonical),
            format!("{trimmed}\n").as_bytes(),
        )?;
        Ok((canonical, KeyBackend::FileFallback))
    };

    if use_file_backend {
        return write_file();
    }

    let stored = keyring_service_for(paths)
        .and_then(|service| {
            system_keyring_entry(&service, &external_secret_keyring_user(canonical))
        })
        .and_then(|entry| {
            entry.set_password(trimmed).map_err(|err| {
                CliError::Secret(format!(
                    "Falha ao gravar segredo '{canonical}' no cofre do sistema: {err}"
                ))
            })
        });
    match stored {
        Ok(()) => Ok((canonical, KeyBackend::SystemKeyring)),
        // A forced `keyring` backend reports the failure instead of falling back.
        Err(err) if forced == Some(KeyBackend::SystemKeyring) => Err(err),
        // Headless machine, or keyring closed in this process: owner-only (0600) file.
        Err(_) => write_file(),
    }
}

/// Loads a named secret (see [`KNOWN_EXTERNAL_SECRETS`] and [`CONNECTION_SECRETS`]) if
/// configured.
///
/// The OS keyring is read only where this process may open it; see
/// [`enable_system_keyring_from_env`].
pub fn load_named_secret(paths: &PfipPaths, raw_name: &str) -> Option<SecretValue> {
    let canonical = canonical_secret_name(raw_name)?;
    let secret_path = paths.secret_file(canonical);

    let read_file = || non_empty_secret(&fs::read_to_string(&secret_path).ok()?);
    let read_keyring = || {
        let service = keyring_service_for(paths).ok()?;
        let user = external_secret_keyring_user(canonical);
        let entry = system_keyring_entry(&service, &user).ok()?;
        non_empty_secret(&entry.get_password().ok()?)
    };

    // An invalid PFIP_KEY_BACKEND counts as unset here; the commands that write report it.
    match forced_backend().ok().flatten() {
        Some(KeyBackend::FileFallback) => read_file(),
        Some(KeyBackend::SystemKeyring) => read_keyring(),
        None if secret_path.exists() => read_file(),
        None => read_keyring().or_else(read_file),
    }
}

/// Whether a named secret is stored. Only its presence: the value is dropped at once.
pub fn has_named_secret(paths: &PfipPaths, raw_name: &str) -> bool {
    load_named_secret(paths, raw_name).is_some()
}

/// Deletes a named secret (see [`KNOWN_EXTERNAL_SECRETS`] and [`CONNECTION_SECRETS`]) from
/// the fallback file and, where this process may open it, from the OS keyring. Returns
/// whether anything was deleted.
///
/// With `PFIP_KEY_BACKEND=keyring`, a keyring failure is reported; otherwise a closed or
/// missing keyring counts as holding nothing.
pub fn delete_named_secret(paths: &PfipPaths, raw_name: &str) -> Result<bool, CliError> {
    let canonical = canonical_secret_name(raw_name).ok_or_else(|| {
        CliError::InvalidArgument(format!("Segredo desconhecido: '{}'.", raw_name.trim()))
    })?;
    let forced = forced_backend()?;
    let mut deleted = false;

    let secret_path = paths.secret_file(canonical);
    if forced != Some(KeyBackend::SystemKeyring) && secret_path.exists() {
        fs::remove_file(&secret_path)?;
        deleted = true;
    }

    if forced == Some(KeyBackend::FileFallback) {
        return Ok(deleted);
    }
    let entry = keyring_service_for(paths).and_then(|service| {
        system_keyring_entry(&service, &external_secret_keyring_user(canonical))
    });
    let removed = entry.and_then(|entry| match entry.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(err) => Err(CliError::Secret(format!(
            "Falha ao apagar o segredo '{canonical}' do cofre do sistema: {err}"
        ))),
    });
    match removed {
        Ok(true) => Ok(true),
        Ok(false) => Ok(deleted),
        Err(err) if forced == Some(KeyBackend::SystemKeyring) => Err(err),
        Err(_) => Ok(deleted),
    }
}

fn non_empty_secret(raw: &str) -> Option<SecretValue> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| SecretValue::new(trimmed))
}

/// [`pfip_market::Secrets`] implementation backed by the PFIP CLI secret storage
/// (OS keyring or `0600` files in `config/secrets/<name>.key`).
///
/// Redacts all secret material in [`fmt::Debug`].
#[derive(Clone)]
pub struct CliSecrets {
    paths: PfipPaths,
}

impl CliSecrets {
    /// Creates a [`CliSecrets`] reader bound to `paths`.
    pub fn new(paths: PfipPaths) -> Self {
        Self { paths }
    }
}

impl Secrets for CliSecrets {
    fn get_secret(&self, name: &str) -> Option<String> {
        load_named_secret(&self.paths, name).map(SecretValue::into_exposed)
    }
}

impl fmt::Debug for CliSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliSecrets")
            .field("secrets_dir", &self.paths.secrets_dir())
            .field("values", &"[REDACTED]")
            .finish()
    }
}
