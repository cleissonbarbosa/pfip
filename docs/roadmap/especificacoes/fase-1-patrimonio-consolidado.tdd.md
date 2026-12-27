# Relatório de Evidências TDD — Fase 1: Patrimônio consolidado (PFIP)

**Data:** 2026-12-08  
**Especificação:** [fase-1-patrimonio-consolidado.md](fase-1-patrimonio-consolidado.md)  
**Branch ativa:** `main`  
**Runners:** Cargo / Rust (`rustc 1.100.0`, edition `2024`, MSRV `1.89`; cobertura `cargo +nightly llvm-cov`) + Gleam `1.19.2` (alvo JavaScript sobre Node `v20.19.6`, bundle `bun 1.2.21`).

---

## 1. Checkpoints Git da Fase 1 (`main`)

| Estágio | Commit | Resumo | Evidência |
|---|---|---|---|
| Marco 1.0 (Spec & Scaffold) | `74fea9b` | Especificação Fase 1, migração `0002`, scaffold de `pfip-market`, `pfip-scheduler`, `pfip-http`, `web/` | Q-41, Q-43..Q-47, Q-79 fechadas; `gleam 1.19.2` instalado |
| `web/` Núcleo Gleam | `5ed3463` | `format.gleam`, `route.gleam`, `remote.gleam`, `design_tokens.gleam` + contraste WCAG 2.2 AA | `gleam test`: **35/35** (0 avisos) |
| `pfip-market` + Fixtures | `3c7b1c0` | 7 clientes de mercado, orçamento mensal, detecção suspeita, 10 fixtures offline | `cargo test -p pfip-market`: **22/22** |
| `pfip-domain` Fase 1 | `fab5dde` | Calendário BR, curva via `rust_decimal::checked_powd` (zero `f64`), 4 métodos, PTAX, snapshots, `DataQualityReport` | `cargo test -p pfip-domain`: **46/46** |
| `web/` UI + CSS + FFI | `6a216d4` | `pfip.css` (todos os tokens claro/escuro/vidro/movimento), `events.ffi.mjs`, `<pfip-chart>`, `ui/*` | `gleam test`: **49/49** |
| `pfip-app` Fase 1 | `2d9e17c` | 9 novas capacidades (total 31), `MarketRefreshPort`, flags `HTTP`, `audit_undo` expandido | `cargo test -p pfip-app`: **40/40** |
| `pfip-scheduler` + `pfip-mcp` | `cf80e09` | 5 rotinas determinísticas com catch-up e backfill + catálogo MCP de 31 ferramentas sincronizado | `pfip-scheduler`: **9/9**; `pfip-mcp`: **15/15** |
| `pfip-http` + `fixtures/api/` | `ce05ee0` | API `/api/v1/call/*`, SSE sobre CDC, OpenAPI 3.1 (`insta`), sessão cookie, 13 fixtures JSON | `cargo test -p pfip-http`: **18/18** |
| `pfip-store` Fase 1 | `9f4c1a7` | Migração `0002` (0→2 e v1→v2), 25 tabelas, CDC, contornos `FDB-17` e `FDB-18` | `cargo test -p pfip-store`: **40/40** |
| `web/` 6 Telas + Bundle | `ae25247` | Todas as 6 telas da Fase 1, 13 decodificadores testados em `fixtures/api/`, simulações e `pfip_web.mjs` | `gleam test`: **71/71**; bundle `282 KiB` minificado |
| `pfip-cli` + Adapter Fase 1 | `5e68fd6` | `pfip open`, `pfip secret set`, `pfip serve` unificado (HTTP+MCP+SSE+scheduler), `dev seed` enriquecido | `pfip-market`: **24/24**; `pfip-cli`: **22/22** |
| Segurança (`zip 9`) + Relatório | *(HEAD)* | Atualização `zip 2.6.1 → 9.9.0` zerando 6 avisos RustSec + este relatório | `cargo audit`: **0 vulnerabilidades**; `llvm-cov`: **83,44% linhas** |

---

## 2. Tabela de Garantias Verificadas (285 Testes)

| # | O que é garantido | Suíte | Tipo | Resultado | Comando |
|---|---|---|---|---|---|
| 1 | Domínio puro sem `f64`/`f32`: calendário de dias úteis BR, curva de renda fixa (`checked_powd`), 4 métodos de avaliação, PTAX com fallback, snapshots diários, variações `day`/`month`/`year`, histórico e `DataQualityReport` | `pfip-domain` (`calculations_hand_checked`, `domain_coverage`, `domain_properties`, `phase1_calculations`) | unit + property | **PASS (46/46)** | `cargo test -p pfip-domain` |
| 2 | 7 provedores de mercado (BCB SGS/PTAX, Tesouro Transparente CSV, CVM ZIP/CSV v4.0 + legado, brapi, CoinGecko, Twelve Data, BrasilAPI), orçamento mensal, isolamento de falhas, detecção suspeita e `MarketRefreshAdapter` | `pfip-market` (`tests/market_clients.rs`) | unit + mock HTTP | **PASS (24/24)** | `cargo test -p pfip-market` |
| 3 | Todas as 31 capacidades (22 Fase 0 + 9 Fase 1), `price_refresh` fora da transação de escrita, `dry_run`, idempotência 7d, `audit_undo`, perfis de token, flags `HTTP` e logs sem valores financeiros | `pfip-app` (`capabilities_tdd`, `phase1_capabilities_tdd`) | integration | **PASS (40/40)** | `cargo test -p pfip-app` |
| 4 | Migração `0002` do zero e upgrade v1→v2 preservando índices únicos (`FDB-18`) e visões (`FDB-17`), CRUD nas 25 tabelas, precedência de cotação manual, CDC ao vivo e exportação/importação lógica de 25 tabelas | `pfip-store` (`ferrousdb_verification`, `store_integration`, `phase1_store_integration`) | integration | **PASS (40/40)** | `cargo test -p pfip-store` |
| 5 | Agendamento `America/Sao_Paulo`, catch-up na partida em ordem de dependência, backfill multi-dia de `daily_snapshot`, exclusão mútua por rotina, retry com backoff e registro em `routine_run` | `pfip-scheduler` (`tests/scheduler_tdd.rs`) | integration | **PASS (9/9)** | `cargo test -p pfip-scheduler` |
| 6 | Princípio 1 (31 capacidades == 31 ferramentas MCP == Fase 0+1 em `docs/ia/ferramentas.md`), `openWorldHint = true` só em `price_refresh`, snapshot `insta`, segurança HTTP, Streamable HTTP e ponte `stdio` | `pfip-mcp` (`tests/mcp_compliance.rs`) | compliance + E2E | **PASS (15/15)** | `cargo test -p pfip-mcp` |
| 7 | API HTTP `/api/v1/call/*`, recusa `403` para capacidades não-HTTP (`sql_query`, `entry_record`), mapeamento exato de status de erro, SSE ao vivo sobre FerrousDB CDC, OpenAPI 3.1 (`insta`), `/login?code=` com cookie `HttpOnly; SameSite=Strict`, `X-PFIP-Requested-With`, CSP e 13 fixtures `fixtures/api/*.json` | `pfip-http` (`tests/http_api.rs`) | integration + E2E | **PASS (18/18)** | `cargo test -p pfip-http` |
| 8 | CLI completa (`pfip open`, `pfip secret set`, `pfip serve` unificado HTTP+MCP+SSE+scheduler, `pfip token revoke --name dashboard`, `pfip dev seed` com dados de mercado e snapshots, permissões `0600`) | `pfip-cli` (`cli_integration`, `cli_units`) | E2E + unit | **PASS (22/22)** | `cargo test -p pfip-cli` |
| 9 | Formatação pt-BR 100% em texto (zero float), rotas com filtros na URL, contraste WCAG 2.2 AA nos temas claro/escuro e sobre o vidro (`75%`), decodificação de todos os 13 `fixtures/api/*.json`, modo discreto sem vazamento, `<pfip-chart>` + `Ver tabela` e simulações Lustre das 6 telas da Fase 1 | `web/` (`gleam test`: `remote`, `format`, `route`, `contrast`, `ui_components`, `api_decoding`, `pages_simulation`) | unit + contract + UI sim | **PASS (71/71)** | `cd web && gleam test` |

---

## 3. Cobertura e Verificações Estáticas

- **`cargo +nightly llvm-cov --workspace --summary-only`:** **83,44% linhas** (`16.758 / 20.083`, meta `>= 80%` atingida) e **79,62% regiões** (`16.752 / 21.039`).
- **`cargo fmt --all -- --check`:** **PASS** (0 diffs)
- **`cargo clippy --workspace --all-targets -- -D warnings`:** **PASS** (0 avisos; `float_arithmetic` e `float_cmp` bloqueados em `pfip-domain`, `pfip-market`, `pfip-store`, `pfip-scheduler`, `pfip-cli`)
- **`gleam format --check` & `gleam test`:** **PASS** (`71/71`, 0 avisos)
- **Bundle estático (`web/priv/static/`):** `index.html` (346 B), `pfip.css` (45 KiB), `pfip_web.mjs` (282 KiB, `node --check` OK) embutidos no binário `pfip` via `rust-embed`.
- **`cargo audit`:** **PASS** (0 vulnerabilidades em 366 dependências após upgrade `zip = 9.9.0`).
- **Links internos em `docs/` + varredura de segredos/CPF:** **PASS** (0 links quebrados, 0 vazamentos).

---

## 4. Novas Issues Abertas no FerrousDB na Fase 1

- **FDB-17**: https://github.com/cleissonbarbosa/ferrousDB/issues/10 — `CREATE VIEW` recusa subqueries e CTEs (`WITH`).
- **FDB-18**: https://github.com/cleissonbarbosa/ferrousDB/issues/9 — `ALTER TABLE ... ADD COLUMN` limpa a flag `unique` de índices únicos existentes na tabela.
