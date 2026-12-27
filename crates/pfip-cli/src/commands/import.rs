use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

use clap::Args;
use jiff::civil::Date;
use pfip_app::capabilities::import::{
    DocumentRegister, DocumentRegisterInput, DocumentRegisterOutput, ImportRun, ImportRunInput,
    ImportRunOutput,
};
use pfip_app::{Actor, AppService, DocumentKind, Store, StoreExt, TokenProfile};
use pfip_ingest::IngestImporterAdapter;
use serde::Serialize;

use crate::commands::{load_config_or_default, open_encrypted_store};
use crate::config::LISTEN_HOST;
use crate::error::CliError;
use crate::paths::PfipPaths;

/// Arguments for `pfip import <arquivo>`.
#[derive(Debug, Clone, Args)]
pub struct ImportArgs {
    /// Caminho do arquivo de origem (planilha B3 `.xlsx`, CSV Coinbase, PDF, imagem ou texto).
    pub file: PathBuf,

    /// Nome ou identificador numérico da conta associada (opcional).
    #[arg(long)]
    pub account: Option<String>,

    /// Tipo do documento (`position_statement`, `trade_statement`, `movement_statement`, `income_report`, `tax_report`, `balance_statement`, `other`).
    #[arg(long)]
    pub kind: Option<String>,

    /// Nome explícito do importador determinístico (`b3_position`, `b3_trades`, `b3_movement`, `coinbase_csv`).
    #[arg(long)]
    pub importer: Option<String>,

    /// Data inicial do período coberto pelo documento (`AAAA-MM-DD`).
    #[arg(long)]
    pub period_start: Option<String>,

    /// Data final do período coberto pelo documento (`AAAA-MM-DD`).
    #[arg(long)]
    pub period_end: Option<String>,

    /// Imprime a saída em JSON estruturado (sem valores sensíveis de segredos).
    #[arg(long)]
    pub json: bool,
}

/// Structured outcome of `pfip import` (always leaves batches unconfirmed in staging).
#[derive(Debug, Clone, Serialize)]
pub struct ImportCliResult {
    pub document: DocumentRegisterOutput,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_run: Option<ImportRunOutput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai_prompt: Option<String>,
    pub dashboard_url: String,
}

/// Executes `pfip import <arquivo>`, prints the Portuguese operational summary (or JSON),
/// and never confirms any batch automatically.
pub async fn execute(paths: &PfipPaths, args: ImportArgs) -> Result<(), CliError> {
    let json_mode = args.json;
    let result = import_file(paths, args).await?;

    if json_mode {
        let rendered = serde_json::to_string_pretty(&result)
            .map_err(|err| CliError::Config(format!("Falha ao serializar saída JSON: {err}")))?;
        println!("{rendered}");
        return Ok(());
    }

    let doc = &result.document.document;
    if result.document.already_existed {
        println!(
            "Documento #{} já estava registrado ({}, {} bytes, SHA-256 {}…).",
            doc.id,
            doc.filename,
            doc.size_bytes,
            &doc.sha256[..doc.sha256.len().min(12)]
        );
        if !result.document.existing_batch_ids.is_empty() {
            let ids: Vec<String> = result
                .document
                .existing_batch_ids
                .iter()
                .map(|id| format!("#{id}"))
                .collect();
            println!(
                "Aviso: já existem lote(s) criados a partir deste documento: {}.",
                ids.join(", ")
            );
        }
    } else {
        println!(
            "Documento #{} registrado ({}, {} bytes, SHA-256 {}…).",
            doc.id,
            doc.filename,
            doc.size_bytes,
            &doc.sha256[..doc.sha256.len().min(12)]
        );
    }

    if let Some(run) = &result.import_run {
        let batch = &run.batch;
        let importer_name = batch
            .importer
            .as_deref()
            .unwrap_or("importador determinístico");
        println!(
            "Lote #{} criado em conferência pelo importador '{}' (situação: {}).",
            batch.id,
            importer_name,
            batch.status.as_str()
        );
        println!(
            "Resumo da validação: {} lançamento(s) proposto(s), {} posição(ões) declarada(s), {} bloqueio(s), {} aviso(s).",
            run.entries.len(),
            run.declared_positions.len(),
            batch.validation.blockers.len(),
            batch.validation.warnings.len(),
        );
        if !batch.validation.blockers.is_empty() {
            println!("Bloqueios que impedem a confirmação:");
            for blocker in &batch.validation.blockers {
                println!("  - [{}] {}", blocker.code, blocker.message);
            }
        }
        if !batch.validation.warnings.is_empty() {
            println!("Avisos para conferência:");
            for warning in &batch.validation.warnings {
                println!("  - [{}] {}", warning.code, warning.message);
            }
        }
        println!(
            "O lote NÃO foi confirmado automaticamente. Confira e confirme no dashboard ({}) ou pela IA (`import_batch_get` / `import_batch_commit`).",
            result.dashboard_url
        );
    } else if let Some(prompt) = &result.ai_prompt {
        println!("Nenhum importador determinístico reconheceu este formato.");
        println!("Pedido pronto para copiar na conversa com a IA:");
        println!("  \"{prompt}\"");
        println!("Acompanhe no dashboard: {}", result.dashboard_url);
    }

    Ok(())
}

/// Registers the document and, when recognized by a deterministic importer (or requested via
/// `--importer`), creates a staging batch without ever committing it.
pub async fn import_file(paths: &PfipPaths, args: ImportArgs) -> Result<ImportCliResult, CliError> {
    let config = load_config_or_default(paths)?;

    let kind = match args.kind.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(DocumentKind::parse_str(raw).ok_or_else(|| {
            CliError::InvalidArgument(format!(
                "Tipo de documento inválido em `--kind`: '{raw}'. Use um de: position_statement, trade_statement, movement_statement, income_report, tax_report, balance_statement, other."
            ))
        })?),
        None => None,
    };

    let period_start = parse_optional_date("--period-start", args.period_start.as_deref())?;
    let period_end = parse_optional_date("--period-end", args.period_end.as_deref())?;

    let canonical_path = args.file.canonicalize().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            CliError::MissingFile {
                path: args.file.clone(),
            }
        } else {
            CliError::InvalidArgument(format!(
                "Não foi possível acessar o arquivo '{}': {err}",
                args.file.display()
            ))
        }
    })?;
    let path_str = canonical_path
        .to_str()
        .ok_or_else(|| {
            CliError::InvalidArgument(format!(
                "Caminho de arquivo não é UTF-8 válido: {}",
                canonical_path.display()
            ))
        })?
        .to_string();

    let (store, _, _) = open_encrypted_store(paths)?;
    let store = Arc::new(store);
    let _ = store.migrate()?;

    let (account_id, account_label) = match args
        .account
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw_account) => {
            let accounts = store.with_read(|r| r.list_all_accounts()).await?;
            let resolved = resolve_account(&accounts, raw_account)?;
            (Some(resolved.id), Some(resolved.name))
        }
        None => (None, None),
    };

    let importer = Arc::new(IngestImporterAdapter::new());
    let service = AppService::with_system_clock(store as Arc<dyn Store>).with_importer(importer);

    let max_size_mb = Some(u64::from(config.documents.max_size_mb.max(1)));
    let doc_out = service
        .execute::<DocumentRegister>(
            Actor::cli(),
            TokenProfile::Full,
            DocumentRegisterInput {
                path: Some(path_str),
                content_base64: None,
                filename: None,
                mime: None,
                kind,
                account_id,
                period_start,
                period_end,
                max_size_mb,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .await?;

    let selected_importer = args
        .importer
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| doc_out.recognized_importer.clone());

    let (import_run, ai_prompt, dashboard_url) = if let Some(importer_name) = selected_importer {
        let run_out = service
            .execute::<ImportRun>(
                Actor::cli(),
                TokenProfile::Full,
                ImportRunInput {
                    document_id: doc_out.document.id,
                    importer: Some(importer_name),
                    institution_map: None,
                    dry_run: false,
                    idempotency_key: None,
                },
            )
            .await?;
        let url = format!(
            "http://{LISTEN_HOST}:{}/imports/{}",
            config.server.port, run_out.batch.id
        );
        (Some(run_out), None, url)
    } else {
        let prompt = match account_label {
            Some(acc_name) => format!(
                "Leia o documento {} para a conta {} e crie o lote de importação.",
                doc_out.document.id, acc_name
            ),
            None => format!(
                "Leia o documento {} e crie o lote de importação.",
                doc_out.document.id
            ),
        };
        let url = format!("http://{LISTEN_HOST}:{}/imports", config.server.port);
        (None, Some(prompt), url)
    };

    Ok(ImportCliResult {
        document: doc_out,
        import_run,
        ai_prompt,
        dashboard_url,
    })
}

fn parse_optional_date(flag: &str, raw: Option<&str>) -> Result<Option<Date>, CliError> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    Date::from_str(trimmed).map(Some).map_err(|_| {
        CliError::InvalidArgument(format!(
            "Data inválida em `{flag}`: '{trimmed}'. Use o formato `AAAA-MM-DD`."
        ))
    })
}

fn resolve_account(
    accounts: &[pfip_domain::Account],
    raw: &str,
) -> Result<pfip_domain::Account, CliError> {
    if let Ok(id) = raw.parse::<i64>()
        && let Some(acc) = accounts.iter().find(|a| a.id == id)
    {
        return Ok(acc.clone());
    }

    let exact_matches: Vec<&pfip_domain::Account> = accounts
        .iter()
        .filter(|a| a.name.eq_ignore_ascii_case(raw))
        .collect();
    if exact_matches.len() == 1 {
        return Ok(exact_matches[0].clone());
    }
    if exact_matches.len() > 1 {
        let names: Vec<String> = exact_matches
            .iter()
            .map(|a| format!("#{} {}", a.id, a.name))
            .collect();
        return Err(CliError::InvalidArgument(format!(
            "Mais de uma conta corresponde a '{raw}': {}. Informe o identificador numérico em `--account`.",
            names.join(", ")
        )));
    }

    let available: Vec<String> = accounts
        .iter()
        .map(|a| format!("{} (#{})", a.name, a.id))
        .collect();
    let hint = if available.is_empty() {
        "Nenhuma conta cadastrada no banco.".to_string()
    } else {
        format!("Contas disponíveis: {}.", available.join(", "))
    };
    Err(CliError::InvalidArgument(format!(
        "Conta '{raw}' não encontrada. {hint}"
    )))
}
