# Relatório de Evidências TDD — Fase 2: Importação (PFIP)

**Data:** 2026-12-08  
**Especificação:** [fase-2-importacao.md](fase-2-importacao.md)  
**Branch ativa:** `main`  
**Runners:** Cargo / Rust (`rustc 1.100.0`, edition `2024`, MSRV `1.89`; cobertura `cargo +nightly llvm-cov`) + Gleam `1.19.2` (alvo JavaScript sobre Node `v20.19.6`, bundle `bun 1.2.21`).

---

## 1. Checkpoints Git da Fase 2 (`main`)

| Estágio | Commit | Resumo | Evidência |
|---|---|---|---|
| Marco 2.0 (Spec & Scaffold) | `f7e21fa` | Especificação Fase 2, migração `0003`, scaffold de `pfip-ingest` | Q-12, Q-55, Q-56 fechadas |
| `pfip-ingest` | `e8985b9` | 4 importadores determinísticos (`b3_position`, `b3_trades`, `b3_movement`, `coinbase_csv`), extrator de texto e 8 fixtures sintéticos em `fixtures/import/` | `cargo test -p pfip-ingest`: **21/21** |
| `pfip-app` Fase 2 | `9117920` | 10 novas capacidades (total 41), motor `validate_import_batch` (6 bloqueios, 6 avisos, substituição de `opening_position`) e `audit_undo` para `reverted` | `cargo test -p pfip-app`: **52/52** |
| `pfip-ingest` Adapter + `pfip-mcp` | `17ec648` | `IngestImporterAdapter`, catálogo MCP sincronizado com 41 ferramentas, recurso `pfip://documents/{id}/text` (dado não confiável) e prompt `import_statement` | `pfip-ingest`: **24/24**; `pfip-mcp`: **18/18** |
| `pfip-http` + `fixtures/api/` | `125e510` | `POST /api/v1/documents` (multipart + binário, limite 20 MB), `GET /api/v1/documents/{id}/content`, área SSE `"imports"`, OpenAPI 3.1 (`insta`), 17 fixtures JSON | `cargo test -p pfip-http`: **23/23** |
| `pfip-store` Fase 2 | `2a5724a` | Migração `0003` (0→3 e v2→v3, `FDB-18`), repositórios de `document`/`import_*`, exportação/importação de 29 tabelas com BLOBs e busca PT-BR (`FDB-11`) | `cargo test -p pfip-store`: **48/48** |
| Documentação FerrousDB | `57525a3` | Registro da issue #11 (`FDB-11`) e nota da migração `0003` (`FDB-18`) em `docs/arquitetura/ferrousdb.md` | `make check-docs`: **0 erros** |
| `pfip-cli` + `web/` Fase 2 + Relatório | *(commit de conclusão da Fase 2)* | `pfip import` (nunca confirma automaticamente), telas **Importações (`/imports`)** e **Conferência do lote (`/imports/{id}`)**, leitor opaco de documento, modo discreto, busca `search_text`, links de origem em Contas/Lançamentos/Sistema, bundle `pfip_web.mjs` | `pfip-cli`: **24/24**; `web/`: **78/78**; **346/346 total**; `llvm-cov`: **81,78% linhas** |

---

## 2. Tabela de Garantias Verificadas (346 Testes)

| # | O que é garantido | Suíte | Tipo | Resultado | Comando |
|---|---|---|---|---|---|
| 1 | Domínio puro sem `f64`/`f32`: regras de lançamento, posição, custo, calendário BR, curva, PTAX, snapshots e `DataQualityReport` | `pfip-domain` (`calculations_hand_checked`, `domain_coverage`, `domain_properties`, `phase1_calculations`) | unit + property | **PASS (46/46)** | `cargo test -p pfip-domain` |
| 2 | 4 importadores determinísticos (`b3_position`, `b3_trades`, `b3_movement`, `coinbase_csv`), cabeçalho desconhecido recusado, zero descarte silencioso de linhas não parseáveis, extração de texto e `IngestImporterAdapter` E2E | `pfip-ingest` (`lib`, `importers_tdd`, `adapter_e2e`) | unit + integration | **PASS (24/24)** | `cargo test -p pfip-ingest` |
| 3 | Todas as 41 capacidades (22 Fase 0 + 9 Fase 1 + 10 Fase 2), deduplicação SHA-256 e por `fingerprint`/`external_id`, 6 bloqueios + 6 avisos, `allow_mismatch` em `data_quality_get`, substituição de `opening_position` (Q-55), ponto `pre-import-<id>`, `audit_undo` → `reverted`, `search_text` sem acentos e perfis de token | `pfip-app` (`capabilities_tdd`, `phase1_capabilities_tdd`, `phase2_import_tdd`) | integration | **PASS (52/52)** | `cargo test -p pfip-app` |
| 4 | Migração `0003` do zero (0→3) e upgrade criptografado v2→v3 preservando índices únicos (`FDB-18`), CRUD de `document` com BLOB binário, `import_batch`/`import_entry`/`import_declared_position`, exportação/importação lógica de 29 tabelas com BLOBs e `search_text` normalizado (`FDB-11`) | `pfip-store` (`ferrousdb_verification`, `store_integration`, `phase1_store_integration`, `phase2_store_integration`) | integration | **PASS (48/48)** | `cargo test -p pfip-store` |
| 5 | 7 provedores de mercado, orçamento mensal, isolamento de falhas e `MarketRefreshAdapter` | `pfip-market` (`tests/market_clients.rs`) | unit + mock HTTP | **PASS (24/24)** | `cargo test -p pfip-market` |
| 6 | Agendamento `America/Sao_Paulo`, catch-up, backfill, exclusão mútua e retry | `pfip-scheduler` (`tests/scheduler_tdd.rs`) | integration | **PASS (9/9)** | `cargo test -p pfip-scheduler` |
| 7 | Princípio 1 (41 capacidades == 41 ferramentas MCP == Fase 0+1+2 em `docs/ia/ferramentas.md`), recurso `pfip://documents/{id}/text` com marcação explícita de dado não confiável (prompt injection), prompt `import_statement`, snapshots `insta` e ponte `stdio` | `pfip-mcp` (`tests/mcp_compliance.rs`) | compliance + E2E | **PASS (18/18)** | `cargo test -p pfip-mcp` |
| 8 | API HTTP `/api/v1/call/*`, `POST /api/v1/documents` (multipart + binário, limite 20 MB, 413), `GET /api/v1/documents/{id}/content` (`attachment`, `nosniff`, `no-store`), SSE área `"imports"`, OpenAPI 3.1 (`insta`), sessão cookie, CSRF e 17 fixtures `fixtures/api/*.json` | `pfip-http` (`tests/http_api.rs`) | integration + E2E | **PASS (23/23)** | `cargo test -p pfip-http` |
| 9 | CLI completa incluindo `pfip import <arquivo>` (reconhecimento determinístico, criação de lote sem auto-confirmação, deduplicação SHA-256, pedido para IA em formato não reconhecido, validação de `--account`/`--kind`) + `pfip serve` com `IngestImporterAdapter` | `pfip-cli` (`cli_integration`, `cli_units`) | E2E + unit | **PASS (24/24)** | `cargo test -p pfip-cli` |
| 10 | Rotas `/imports` e `/imports/{id}`, navegação de 7 itens com badge de lotes pendentes, decodificação de todos os 17 `fixtures/api/*.json`, simulações Lustre de `/imports` e `/imports/{id}` (ordem canônica de leitura, bloqueio de confirmação, `allow_mismatch`, diálogo sensível de descarte, modo discreto ocultando documento original e snippets, SSE `"imports"`) | `web/` (`gleam test`: `remote`, `format`, `route`, `contrast`, `ui_components`, `api_decoding`, `pages_simulation`) | unit + contract + UI sim | **PASS (78/78)** | `cd web && gleam test` |

---

## 3. Cobertura e Verificações Estáticas

- **`cargo +nightly llvm-cov --workspace --summary-only -- --test-threads=1`:** **81,78% linhas** (`22.405 / 27.397`, meta `>= 80%` atingida) e **78,76% regiões** (`22.313 / 28.330`).
- **`cargo fmt --all -- --check` & `cd web && gleam format --check`:** **PASS** (0 diffs).
- **`cargo clippy --workspace --all-targets -- -D warnings`:** **PASS** (0 avisos em todos os 9 crates).
- **`gleam test`:** **PASS** (`78/78`, 0 avisos).
- **Bundle estático (`web/priv/static/`):** `index.html` (346 B), `pfip.css` (50 KiB), `pfip_web.mjs` (351 KiB, `node --check` OK) embutidos no binário `pfip` via `rust-embed`.
- **`cargo audit --no-fetch`:** **PASS** (0 vulnerabilidades em 379 dependências).
- **`make check-docs` (links internos + varredura de segredos/CPF):** **PASS** (`Links quebrados: 0 | Segredos/CPF: 0`).

---

## 4. Issues FerrousDB da Fase 2

- **FDB-11**: https://github.com/cleissonbarbosa/FerrousDB/issues/11 — `FTS_MATCH` não realiza dobra de diacríticos em português (`bonificação` vs `bonificacao`); contornado em `pfip-store` (`FERROUSDB(FDB-11)`) com normalização de acentos em Rust.
- **FDB-18**: https://github.com/cleissonbarbosa/FerrousDB/issues/9 — `ALTER TABLE ... ADD COLUMN` limpa a flag `unique` de índices únicos existentes; migração `0003` recria explicitamente os índices únicos logo após cada `ALTER TABLE`.
