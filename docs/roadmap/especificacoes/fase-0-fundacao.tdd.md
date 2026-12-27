# Relatório de Evidências TDD — Fase 0: Fundação (PFIP)

**Data:** 2026-12-08  
**Especificação:** [fase-0-fundacao.md](fase-0-fundacao.md)  
**Branch ativa:** `main`  
**Runner detectado:** Cargo / Rust (`rustc 1.100.0`, edition `2024`, MSRV `1.89`; cobertura via `cargo +nightly llvm-cov`).

---

## 1. Jornadas do Usuário Cobertas

| ID | Jornada | Status |
|---|---|---|
| **J-01** | Inicializar ambiente (`pfip init`), gerar/armazenar chave de 32 bytes (keyring ou fallback `0600`), abrir banco criptografado (`XChaCha20-Poly1305`), exportar/confirmar chave (`pfip key export`) e diagnosticar (`pfip doctor`). | **VERIFICADA** |
| **J-02** | Criar/listar/revogar tokens (`full`, `unattended`, `read_only`), proteger HTTP (`Authorization: Bearer`, `Host`, `Origin`) e conectar via Streamable HTTP e ponte `stdio` (`pfip mcp`). | **VERIFICADA** |
| **J-03** | Cadastrar instituições, contas (`ledger`/`balance`), ativos (22 `asset_kind`), lançamentos (24 `EntryType`) e valores declarados com reprocessamento determinístico de `position`, `holding` e `lot`. | **VERIFICADA** |
| **J-04** | Consultar `overview_get`, `networth_get` e `position_list` com cálculo 100% em `Decimal`, separação `net_worth`/`investable` e bloco `quality` (`oldest_data`, `stale`, `missing`). | **VERIFICADA** |
| **J-05** | Simular escritas com `dry_run`, deduplicar com `idempotency_key` (7 dias), exigir `confirm`+`reason` em `Sensitive`, auditar em `audit_log`, desfazer com `audit_undo` e criar pontos de restauração. | **VERIFICADA** |
| **J-06** | Expor recursos `pfip://guide`, `pfip://glossary`, `pfip://schema`, prompt `onboarding`, `schema_get` e `sql_query` somente leitura com `ExecutionLimits` no motor e mascaramento de `BLOB`. | **VERIFICADA** |
| **J-07** | Executar `pfip backup now/list/verify`, `pfip restore`, `pfip restore-point list/restore`, `pfip export` (com aviso de texto claro) e `pfip dev seed` com dados 100% sintéticos. | **VERIFICADA** |
| **J-08** | Garantir cobertura 1:1 capacidade ↔ ferramenta MCP (Princípio 1), sincronia com `docs/ia/ferramentas.md`, retrato `insta` do catálogo e verificação empírica do FerrousDB `0.1.0`. | **VERIFICADA** |

---

## 2. Sequência de Checkpoints TDD (RED → GREEN → REFACTOR)

Os commits abaixo pertencem à `main` original, anterior ao [início do histórico público](../../arquitetura/distribuicao.md#histórico-público).

| Estágio | Commit | Resumo | Evidência RED / GREEN |
|---|---|---|---|
| Marco 0 (Docs) | `e4cf66e` | Especificação da Fase 0 e fechamento Q-01..Q-04, Q-13 | `fase-0-fundacao.md` aprovado antes do código |
| Marco 1 + `pfip-domain` RED | `ce4c5ac` | Workspace, 11 testes FerrousDB, `demo_portfolio.json`, suíte RED de `pfip-domain` | `ferrousdb_verification`: `11 passed`; `pfip-domain`: **RED** (`0 passed; 22 failed` em `todo!()`) |
| `pfip-domain` GREEN | `1450e9a` | Implementação pura sem `f64`/`f32` (`#![deny(clippy::float_arithmetic)]`) | `cargo test -p pfip-domain`: **GREEN** (`22 passed; 0 failed`) |
| `pfip-app` RED | `e8dc85f` | Portas (`Store`), `CapabilityRegistry` (22), `AppService`, suíte RED | `cargo test -p pfip-app`: **RED** (`2 passed` metadados; `20 failed` em `todo!()`) |
| `pfip-app` GREEN | `1b1e1f7` | Todas as 22 capacidades, `dry_run`, auditoria, `audit_undo`, idempotência 7d | `cargo test -p pfip-app`: **GREEN** (`25 passed; 0 failed`) |
| `pfip-store` RED | `acd4018` | API `FerrousStore`, migrações, runtime, backup, export e suíte RED | `cargo test -p pfip-store --test store_integration`: **RED** (`0 passed; 13 failed`) |
| `pfip-mcp` RED | `3a9719e` | `PfipMcpServer`, middleware HTTP, ponte `stdio`, suíte RED de conformidade | `cargo test -p pfip-mcp`: **RED** (`0 passed; 9 failed`) |
| `pfip-mcp` GREEN | `2241057` | `rmcp 3.12.1` (revisão `2026-07-28`), segurança HTTP, recursos/prompts, snapshot `insta` | `cargo test -p pfip-mcp`: **GREEN** (`11 passed; 0 failed`) |
| `pfip-cli` RED | `5349ae8` | 12 subcomandos CLI, `config.toml` estrito, keyring/fallback, suíte RED | `cargo test -p pfip-cli --test cli_integration`: **RED** (`0 passed; 10 failed`) |
| `pfip-store` GREEN | `3ab65a8` | `FerrousStore` completo sobre `ferrous_db = 0.1.0` com contornos `FDB-13`/`FDB-14` | `cargo test -p pfip-store`: **GREEN** (`27 passed; 0 failed`) |
| `pfip-cli` GREEN | `d5822ae` | Implementação dos 12 comandos CLI, logs rotativos, `dev seed` | `cargo test -p pfip-cli`: **GREEN** (`11 passed; 0 failed`) |
| Cobertura >= 80% + Relatório | *(HEAD)* | Expansão de testes de borda e erro nos 5 crates + este relatório | `cargo test --workspace`: **GREEN** (`125 passed; 0 failed`); `llvm-cov`: **84,61% linhas** |

---

## 3. Especificação de Testes (Tabela de Garantias)

| # | O que é garantido | Arquivo / Suíte | Tipo | Resultado | Comando |
|---|---|---|---|---|---|
| 1 | Preço médio ponderado, vendas, reabertura, desdobramento, transferência, PTAX por compra, lotes FIFO de renda fixa, `amortization`, `bonus_shares`, `reward`, `symbol_change`, `come_cotas`, arredondamento metade-para-par e `networth`/`investable`/`quality` batem com cálculo à mão | `crates/pfip-domain/tests/calculations_hand_checked.rs` (16) + `domain_coverage.rs` (10) | unit | PASS (26/26) | `cargo test -p pfip-domain` |
| 2 | Invariantes de domínio (determinismo, soma de posições == holding, nunca negativo, transferência preserva custo, anular == nunca registrar, round-trip decimal canônico) valem para entradas aleatórias | `crates/pfip-domain/tests/domain_properties.rs` (6) | property (`proptest`) | PASS (6/6) | `cargo test -p pfip-domain` |
| 3 | Todas as 22 capacidades da Fase 0 funcionam com atomicidade, `dry_run` sem efeitos colaterais, `idempotency_key` (7 dias + expiração), `audit_undo` para toda escrita mutável, confirmação `Sensitive`, restrição de perfis `read_only`/`unattended` e logs `tracing` sem valores financeiros | `crates/pfip-app/tests/capabilities_tdd.rs` (29) | integration | PASS (29/29) | `cargo test -p pfip-app` |
| 4 | As 9 verificações empíricas do FerrousDB `0.1.0` + Q-11 + migração `0001_phase0_foundation.sql` passam com números medidos (rebuild 10k em `177,48 ms`) | `crates/pfip-store/tests/ferrousdb_verification.rs` (11) | integration / benchmark | PASS (11/11) | `cargo test -p pfip-store --test ferrousdb_verification` |
| 5 | `FerrousStore` aplica migrações com `PRAGMA user_version`, ensaio em cópia (`FDB-13`), criptografia `XChaCha20-Poly1305`, CRUD nas 12 tabelas, `dry_run` por rollback SQL, `sql_query` somente leitura no motor com mascaramento de `BLOB`, backup/verify/GFS/restore offline e exportação/importação lógica NDJSON | `crates/pfip-store/tests/store_integration.rs` (20) | integration | PASS (20/20) | `cargo test -p pfip-store --test store_integration` |
| 6 | Princípio 1 (22 capacidades == 22 ferramentas MCP == 22 ferramentas Fase 0 em `docs/ia/ferramentas.md`), snapshot `insta` do catálogo, `pfip://guide`/`glossary`/`schema`, prompt `onboarding`, segurança HTTP (`Host`, `Origin`, `Bearer` SHA-256), E2E Streamable HTTP e ponte `stdio` (incluindo cabeçalhos `2026-07-28` SEP-2243 e limite `< 64 KiB` Q-21) | `crates/pfip-mcp/tests/mcp_compliance.rs` (14) | compliance / E2E | PASS (14/14) | `cargo test -p pfip-mcp` |
| 7 | Todos os 12 comandos do binário `pfip` (`init`, `serve`, `mcp`, `mcp-config`, `token`, `key export`, `backup`, `restore`, `restore-point`, `export`, `doctor`, `dev seed`), `config.toml` estrito, permissões `0600`, bloqueio de restauração offline com serviço ativo e zero vazamento financeiro no `doctor` | `crates/pfip-cli/tests/cli_integration.rs` (13) + `cli_units.rs` (6) | E2E / unit | PASS (19/19) | `cargo test -p pfip-cli` |

---

## 4. Cobertura e Verificações Estáticas

### Cobertura (`cargo +nightly llvm-cov --workspace --summary-only`)

- **Total de linhas:** **84,61%** (`9.429 / 11.144`, meta `>= 80%` atingida)
- **Total de regiões:** **80,72%** (`9.471 / 11.733`, meta `>= 80%` atingida)
- **Total de funções:** **79,68%** (`949 / 1.191`)
- **Núcleo financeiro (`pfip-domain`):** `asset.rs` 100%, `error.rs` 100%, `money.rs` 100%, `ledger.rs` 97,82%, `valuation.rs` 97,22%, `quality.rs` 96,43%, `networth.rs` 95,67%, `position.rs` 91,76%.
- **Servidor MCP (`pfip-mcp`):** `prompts.rs` 100%, `server.rs` 94,16%, `resources.rs` 89,53%, `http.rs` 88,89%, `bridge.rs` 82,58%.
- **CLI (`pfip-cli`):** 82,49% agregado (`config.rs`, `export.rs`, `mcp.rs`, `mcp_config.rs`, `token.rs`, `main.rs` em 100%).

### Demais Verificações Automáticas

- `cargo fmt --all -- --check`: **PASS** (0 diferenças)
- `cargo clippy --workspace --all-targets -- -D warnings`: **PASS** (0 avisos; `#![deny(clippy::float_arithmetic)]` e `#![deny(clippy::float_cmp)]` ativos)
- `cargo audit`: **PASS** (0 vulnerabilidades em 345 dependências)
- Validação de links internos em `docs/`, `README.md`, `AGENTS.md`: **PASS** (0 links quebrados)
- Varredura de segredos e padrões de CPF no repositório: **PASS** (0 ocorrências)

### Lacunas Conhecidas / Etapas Manuais dos Critérios de Saída

- Os testes de keyring usam `FileKeyStorage` (`PFIP_KEY_BACKEND=file`) em ambiente automatizado sem daemon gráfico Secret Service; o backend `SystemKeyringStorage` é verificado manualmente na máquina do usuário ao executar `pfip init`.
- **Q-22** (exibição de prompts e recursos em cada cliente MCP real — Claude Code e Claude Desktop) e os critérios de saída com a carteira real do usuário (cadastro real fora do repositório + `networth_get` + `audit_undo` + `pfip backup verify` no ambiente real) ficam prontos para validação manual pelo usuário.

---

## 5. Issues Abertas no FerrousDB

Limitações reproduzidas durante a Fase 0 e registradas em [docs/arquitetura/ferrousdb.md](../../arquitetura/ferrousdb.md):

- **FDB-13**: https://github.com/cleissonbarbosa/ferrousDB/issues/5 — `restore_to`, `branch_diff` e `branch_switch` falham em bancos criptografados (`open_encrypted`).
- **FDB-14**: https://github.com/cleissonbarbosa/ferrousDB/issues/6 — coluna `key` sem aspas em `CREATE TABLE` rejeitada como constraint `KEY (...)`.
- **FDB-15**: https://github.com/cleissonbarbosa/ferrousDB/issues/7 — `enable_audit` grava `.audit.jsonl` em texto claro e pula transações explícitas.
- **FDB-16**: https://github.com/cleissonbarbosa/ferrousDB/issues/8 — `AsyncDatabase` sem conexões/transações persistentes, parâmetros nem `ExecutionLimits`.
