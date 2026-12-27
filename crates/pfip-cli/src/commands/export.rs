use std::path::PathBuf;

use clap::Args;

use crate::commands::{load_config_or_default, now_utc_iso, open_encrypted_store};
use crate::error::CliError;
use crate::paths::PfipPaths;

/// Arguments for `pfip export <dir>`.
#[derive(Debug, Clone, Args)]
pub struct ExportArgs {
    /// Diretório de destino para exportação lógica em JSONL (texto claro temporário).
    pub dir: PathBuf,
}

/// Executes `pfip export`.
pub async fn execute(paths: &PfipPaths, args: ExportArgs) -> Result<(), CliError> {
    let _ = load_config_or_default(paths)?;
    let (store, _, _) = open_encrypted_store(paths)?;

    let manifest = store.export_logical(&args.dir, &now_utc_iso())?;

    println!(
        "Exportação lógica concluída em {} ({} tabelas, esquema v{}).",
        args.dir.display(),
        manifest.tables.len(),
        manifest.schema_version
    );
    println!(
        "AVISO DE SEGURANÇA: esta exportação está em TEXTO CLARO (sem criptografia) e destina-se apenas a migração ou portabilidade temporária. Apague o diretório {} assim que concluir o uso.",
        args.dir.display()
    );

    Ok(())
}
