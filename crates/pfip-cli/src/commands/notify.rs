use clap::{Args, Subcommand};
use pfip_app::Notifier;

use crate::commands::{load_config_or_default, telegram_notifier};
use crate::error::CliError;
use crate::paths::PfipPaths;
use crate::secrets::{SECRET_TELEGRAM_BOT_TOKEN, SECRET_TELEGRAM_CHAT_ID};

/// Text of the test message. Plain text, starting with "PFIP:".
pub const TEST_MESSAGE: &str =
    "PFIP: mensagem de teste. Se ela chegou, os avisos vão chegar por esta conversa.";

/// Arguments for `pfip notify`.
#[derive(Debug, Clone, Args)]
pub struct NotifyArgs {
    #[command(subcommand)]
    pub command: NotifyCommand,
}

/// Subcommands under `pfip notify`.
#[derive(Debug, Clone, Subcommand)]
pub enum NotifyCommand {
    /// Confere o token do bot e envia uma mensagem de teste pelo Telegram.
    Test,
}

/// Executes `pfip notify`. Never prints the token or the chat id.
pub async fn execute(paths: &PfipPaths, args: NotifyArgs) -> Result<(), CliError> {
    match args.command {
        NotifyCommand::Test => {
            let config = load_config_or_default(paths)?;
            let settings = config.to_notify_settings()?;
            let notifier = telegram_notifier(paths).ok_or_else(|| {
                CliError::Config(format!(
                    "Telegram não configurado. Grave o token do bot com `pfip secret set {SECRET_TELEGRAM_BOT_TOKEN}` e a conversa com `pfip secret set {SECRET_TELEGRAM_CHAT_ID}`."
                ))
            })?;
            for line in notify_test(notifier.as_ref(), settings.enabled).await? {
                println!("{line}");
            }
            Ok(())
        }
    }
}

/// Checks the credentials (`getMe`), then sends [`TEST_MESSAGE`]. Returns the lines to print.
///
/// The error text comes from `pfip-notify`, which hides the token and the chat id.
pub async fn notify_test(notifier: &dyn Notifier, enabled: bool) -> Result<Vec<String>, CliError> {
    notifier.check().await.map_err(|err| {
        CliError::VerificationFailed(format!(
            "o Telegram não aceitou o token do bot ({err}). Confira com `pfip secret set {SECRET_TELEGRAM_BOT_TOKEN}`."
        ))
    })?;
    let mut lines = vec!["Token do bot aceito pelo Telegram.".to_string()];

    notifier.send(TEST_MESSAGE).await.map_err(|err| {
        CliError::VerificationFailed(format!(
            "a mensagem de teste não foi enviada ({err}). Confira a conversa com `pfip secret set {SECRET_TELEGRAM_CHAT_ID}` e se você já escreveu ao bot."
        ))
    })?;
    lines.push(
        "Mensagem de teste enviada. Confira se ela chegou na conversa do Telegram.".to_string(),
    );
    if !enabled {
        lines.push(
            "Aviso: o envio está desabilitado em `config.toml` ([notify.telegram] enabled = false). As rotinas só enviam avisos depois de habilitar e reiniciar o serviço."
                .to_string(),
        );
    }
    Ok(lines)
}
