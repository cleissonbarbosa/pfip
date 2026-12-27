use std::io::{self, Write};

use clap::Args;
use pfip_store::FerrousStore;

use crate::config::PfipConfig;
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::{
    OWNER_ONLY_NOTE, decode_key_hex, encode_key_hex, generate_db_key, resolve_key_storage,
};

/// Arguments for `pfip init`.
#[derive(Debug, Clone, Args)]
pub struct InitArgs {
    /// Importa uma chave de criptografia existente (64 caracteres hexadecimais) para restaurar em máquina nova.
    #[arg(long)]
    pub restore: bool,

    /// Chave hexadecimal de 64 caracteres para uso não interativo junto com `--restore`.
    #[arg(long, value_name = "HEX")]
    pub key: Option<String>,
}

/// Executes `pfip init`.
pub async fn execute(paths: &PfipPaths, args: InitArgs) -> Result<(), CliError> {
    paths.ensure_dirs()?;

    let config_path = paths.config_file();
    if config_path.exists() {
        let _ = PfipConfig::load_from_file(&config_path)?;
    } else {
        PfipConfig::write_default_file(&config_path)?;
    }

    let key_storage = resolve_key_storage(paths)?;

    if args.restore {
        let raw_key = match args.key {
            Some(hex_key) => hex_key,
            None => prompt_for_key()?,
        };
        let key = decode_key_hex(&raw_key)?;

        // Open first: a key that does not open the existing database is never stored, so it
        // cannot replace the key that does (docs/arquitetura/operacao.md, "Restauração").
        let db_existed = paths.db_file().exists();
        let store = FerrousStore::open_encrypted(paths.db_file(), key).map_err(|err| {
            if db_existed {
                CliError::VerificationFailed(format!(
                    "a chave informada não abre o banco em {}, e a chave guardada não foi alterada. Confira a chave. Detalhe: {err}",
                    paths.db_file().display()
                ))
            } else {
                err.into()
            }
        })?;
        key_storage.store_db_key(key)?;
        let migration = store.migrate()?;

        println!("Chave restaurada e gravada com sucesso.");
        println!("Configuração: {}", config_path.display());
        println!(
            "Banco criptografado aberto em {} (esquema v{}).",
            paths.db_file().display(),
            migration.to_version
        );
        return Ok(());
    }

    if args.key.is_some() {
        return Err(CliError::InvalidArgument(
            "A opção `--key` só pode ser usada junto com `--restore`.".to_string(),
        ));
    }

    new_init_allowed(
        key_storage.load_db_key()?.is_some(),
        paths.db_file().exists(),
    )?;

    let key = generate_db_key();
    key_storage.store_db_key(key)?;

    let store = FerrousStore::open_encrypted(paths.db_file(), key)?;
    let migration = store.migrate()?;
    let key_hex = encode_key_hex(&key);

    println!("PFIP inicializado com sucesso.");
    println!("Configuração: {}", config_path.display());
    println!(
        "Banco criptografado: {} (esquema v{})",
        paths.db_file().display(),
        migration.to_version
    );
    println!();
    println!("CHAVE DE CRIPTOGRAFIA DO BANCO (exibida uma única vez):");
    println!("{key_hex}");
    println!();
    println!(
        "AVISO IMPORTANTE: guarde esta chave fora da máquina (em papel ou gerenciador de senhas). Sem ela, o banco e os backups são irrecuperáveis."
    );
    println!(
        "Depois de guardar a chave em local seguro, confirme com: pfip key export --confirm-saved"
    );

    if key_storage.backend().is_fallback() {
        println!(
            "Aviso: armazenamento de segredos do sistema indisponível ou modo arquivo selecionado; a chave foi gravada em {} ({OWNER_ONLY_NOTE}).",
            paths.key_fallback_file().display()
        );
    }

    Ok(())
}

/// Whether `pfip init`, without `--restore`, may create a key and a database in this directory.
///
/// Refuses wherever a database already exists, so a new key never replaces the one that opens it
/// (docs/arquitetura/operacao.md, "Primeira execução").
pub fn new_init_allowed(key_stored: bool, db_exists: bool) -> Result<(), CliError> {
    match (key_stored, db_exists) {
        (_, false) => Ok(()),
        (true, true) => Err(CliError::Config(
            "Este ambiente já foi inicializado. Use `pfip key export` para consultar a chave existente ou `pfip init --restore` para importar outra chave."
                .to_string(),
        )),
        (false, true) => Err(CliError::Config(
            "Este diretório já tem um banco, mas nenhuma chave guardada para ele. Informe a chave do banco com `pfip init --restore`; uma chave nova não abriria o banco."
                .to_string(),
        )),
    }
}

fn prompt_for_key() -> Result<String, CliError> {
    eprint!("Informe a chave de criptografia do banco (64 caracteres hexadecimais): ");
    io::stderr().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    Ok(input)
}
