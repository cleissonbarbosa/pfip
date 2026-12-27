use std::fmt;
use std::sync::Arc;

use jiff::civil::Date;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::capability::Level;
use crate::ports::{
    Clock, ConnectionPort, ImporterPort, NoScenarioPort, NoopConnectionPort, NoopImporterPort,
    RoutineRunnerPort, ScenarioPort,
};

/// Caller identity recorded in `audit_log.actor` and `idempotency_key.actor`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Actor(String);

impl Actor {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn token(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn dashboard() -> Self {
        Self("dashboard".to_string())
    }

    pub fn cli() -> Self {
        Self("cli".to_string())
    }

    pub fn system(routine: impl AsRef<str>) -> Self {
        Self(format!("system:{}", routine.as_ref()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Actor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for Actor {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Authorization profile attached to an API token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TokenProfile {
    /// Acesso completo: leituras, escritas reversíveis e escritas sensíveis (com confirmação).
    #[default]
    Full,
    /// Agente agendado: leituras e apenas `report_create`, `alert_ack` e `routine_run`.
    Unattended,
    /// Somente leitura: qualquer escrita é recusada antes de executar.
    ReadOnly,
}

impl TokenProfile {
    /// Canonical snake_case profile string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Unattended => "unattended",
            Self::ReadOnly => "read_only",
        }
    }

    /// Returns `true` if this profile is permitted to invoke the given capability and level.
    pub fn allows(self, capability: &str, level: Level) -> bool {
        match self {
            Self::Full => true,
            Self::ReadOnly => level == Level::Read,
            Self::Unattended => match level {
                Level::Read => true,
                Level::Reversible => {
                    matches!(capability, "report_create" | "alert_ack" | "routine_run")
                }
                Level::Sensitive => false,
            },
        }
    }
}

/// Common per-call execution options extracted from capability inputs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CallOptions {
    /// Quando verdadeiro, valida e simula o efeito sem persistir no banco.
    #[serde(default)]
    pub dry_run: bool,
    /// Chave de idempotência válida por 7 dias para evitar duplicação em retentativas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// Confirmação explícita obrigatória para escritas sensíveis.
    #[serde(default)]
    pub confirm: bool,
    /// Motivo obrigatório para escritas sensíveis, gravado na trilha de auditoria.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Data civil de referência (`AAAA-MM-DD`); quando omitida, usa a data de hoje em `America/Sao_Paulo`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub as_of: Option<Date>,
}

/// Execution context passed to every capability invocation.
#[derive(Clone)]
pub struct Ctx {
    pub actor: Actor,
    pub profile: TokenProfile,
    pub clock: Arc<dyn Clock>,
    pub options: CallOptions,
    pub importer: Arc<dyn ImporterPort>,
    /// Executor of the deterministic routines, when this process runs the scheduler.
    pub routines: Option<Arc<dyn RoutineRunnerPort>>,
    /// Scenario copies (`scenario_*`, and `audit_undo` of them).
    pub scenarios: Arc<dyn ScenarioPort>,
    /// Read-only connections of Phase 8 (chain balances and the Coinbase account).
    pub connections: Arc<dyn ConnectionPort>,
}

impl Ctx {
    pub fn new(
        actor: Actor,
        profile: TokenProfile,
        clock: Arc<dyn Clock>,
        options: CallOptions,
    ) -> Self {
        Self {
            actor,
            profile,
            clock,
            options,
            importer: Arc::new(NoopImporterPort),
            routines: None,
            scenarios: Arc::new(NoScenarioPort),
            connections: Arc::new(NoopConnectionPort),
        }
    }

    pub fn with_connections(mut self, connections: Arc<dyn ConnectionPort>) -> Self {
        self.connections = connections;
        self
    }

    pub fn with_scenarios(mut self, scenarios: Arc<dyn ScenarioPort>) -> Self {
        self.scenarios = scenarios;
        self
    }

    pub fn with_importer(mut self, importer: Arc<dyn ImporterPort>) -> Self {
        self.importer = importer;
        self
    }

    pub fn with_routines(mut self, routines: Option<Arc<dyn RoutineRunnerPort>>) -> Self {
        self.routines = routines;
        self
    }

    /// Effective reference civil date (`options.as_of` or today in `America/Sao_Paulo`).
    pub fn effective_as_of(&self) -> Date {
        self.options
            .as_of
            .unwrap_or_else(|| self.clock.today_sao_paulo())
    }
}

impl fmt::Debug for Ctx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ctx")
            .field("actor", &self.actor)
            .field("profile", &self.profile)
            .field("options", &self.options)
            .finish()
    }
}
