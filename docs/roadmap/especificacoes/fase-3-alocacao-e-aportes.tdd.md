# Relatório de Evidências TDD — Fase 3: Alocação e aportes (PFIP)

**Data:** 2026-12-08  
**Especificação:** [fase-3-alocacao-e-aportes.md](fase-3-alocacao-e-aportes.md)  
**Branch ativa:** `main`  
**Runners:** Cargo / Rust (`rustc 1.100.0`, edition `2024`, MSRV `1.89`; cobertura `cargo +nightly llvm-cov`) + Gleam `1.19.2` (alvo JavaScript sobre Node `v20.19.6`, bundle `bun 1.2.21`).

---

## 1. Entregas da Fase 3

As entregas foram registradas num commit próprio, logo depois do commit de conclusão da Fase 2.

| Estágio | Resumo | Evidência |
|---|---|---|
| `pfip-domain` | `allocation.rs` (validação de política, desvio e banda `absolute`/`relative`, `simulate_contribution`, `simulate_rebalance` `to_target`/`to_band`) e `cashflow.rs` (poupança, taxa, aporte líquido, diferença, médias de 12 meses, cobertura, `low_confidence_averages`) | `cargo test -p pfip-domain`: **63/63** (17 novos, conferidos à mão) |
| Migração `0004` | `allocation_policy`, `policy_target`, `cashflow_month`, `report`, `decision`; índice único parcial de política ativa; 4 índices `FULLTEXT`; exportação lógica de 34 tabelas; `integrity_check` da política ativa e da soma 100% | `cargo test -p pfip-store`: **55/55** |
| `pfip-app` | 12 capacidades novas (53 no total) com `Toolset::Allocation`, `audit_undo` em `policy_set`, `cashflow_record`, `decision_record` e `report_create`; `overview_get` com política real; `search_text` cobrindo relatório e decisão | `cargo test -p pfip-app`: **62/62** |
| `pfip-mcp` | Catálogo de 53 ferramentas, recursos `pfip://policy/current` e `pfip://reports/{id}`, prompts `plan_contribution`, `policy_review` e `monthly_close` | `cargo test -p pfip-mcp`: **21/21** |
| `pfip-http` | 9 capacidades novas em `POST /api/v1/call/*`, recusa `403` de `policy_set`, `decision_record` e `report_create`, áreas SSE `policy` e `reports` sobre o CDC do FerrousDB, OpenAPI 3.1 com 36 capacidades HTTP, 8 fixtures novos (25 no total) | `cargo test -p pfip-http`: **25/25** |
| `web/` | Menu com 10 itens, bloco **Alocação e alvo** na Visão geral, telas **Alocação**, **Fluxo de caixa** e **Relatórios**, decodificação dos 25 fixtures, bundle `pfip_web.mjs` | `gleam test`: **94/94** |

---

## 2. Tabela de Garantias Verificadas (401 Testes)

| # | O que é garantido | Suíte | Tipo | Resultado | Comando |
|---|---|---|---|---|---|
| 1 | Domínio sem `f64`/`f32`. Fase 3: política somando exatamente 100, bandas `absolute` e `relative`, aporte na proporção das faltas com exclusão, trava, mínimo por classe e ajuste de centavo, rebalanceamento respeitando liquidez, fluxo de caixa com médias de 12 meses e sinal de pouca confiança | `pfip-domain` (`calculations_hand_checked`, `domain_coverage`, `domain_properties`, `phase1_calculations`, `phase3_calculations`) | unit + property | **PASS (63/63)** | `cargo test -p pfip-domain` |
| 2 | 4 importadores determinísticos, extração de texto e `IngestImporterAdapter` | `pfip-ingest` | unit + integration | **PASS (24/24)** | `cargo test -p pfip-ingest` |
| 3 | 53 capacidades com nível, toolset e exposição HTTP exatos; `policy_set` exige `confirm` + `reason`, arquiva a versão anterior e é desfeita por `audit_undo`; simulações nunca gravam; `cashflow_record` faz upsert por `AAAA-MM` e ignora lançamentos anulados; vínculo decisão ↔ relatório; perfis de token `ReadOnly` e `Unattended` | `pfip-app` (`capabilities_tdd`, `phase1_capabilities_tdd`, `phase2_import_tdd`, `phase3_capabilities_tdd`) | integration | **PASS (62/62)** | `cargo test -p pfip-app` |
| 4 | Migração `0004` do zero (0→4) e upgrade criptografado v3→v4 preservando índices únicos; índice único parcial recusando duas políticas ativas; CRUD de fluxo de caixa, relatório e decisão; busca sem acentos em relatório e decisão (`FDB-11`); exportação e importação lógica das 34 tabelas | `pfip-store` (`ferrousdb_verification`, `store_integration`, `phase1_store_integration`, `phase2_store_integration`, `phase3_store_integration`) | integration | **PASS (55/55)** | `cargo test -p pfip-store` |
| 5 | 7 provedores de mercado, orçamento mensal e isolamento de falhas | `pfip-market` | unit + mock HTTP | **PASS (24/24)** | `cargo test -p pfip-market` |
| 6 | Agendamento `America/Sao_Paulo`, catch-up, backfill, exclusão mútua e retry | `pfip-scheduler` | integration | **PASS (9/9)** | `cargo test -p pfip-scheduler` |
| 7 | Princípio 1 (53 capacidades == 53 ferramentas MCP == Fases 0–3 de `docs/ia/ferramentas.md`), recursos de política e relatório, 3 prompts novos, snapshot `insta` do catálogo | `pfip-mcp` | compliance + E2E | **PASS (21/21)** | `cargo test -p pfip-mcp` |
| 8 | API HTTP com as 9 capacidades da fase 3, `409 conflict` em simulação sem política, `422` em mês fora de `AAAA-MM` e em modo de rebalanceamento inválido, `403` nas 3 escritas exclusivas da IA, áreas SSE `policy` (política, alvos, fluxo de caixa) e `reports` (relatório, decisão) sobre o CDC real, OpenAPI 3.1 com 36 capacidades, 25 fixtures de contrato | `pfip-http` | integration + E2E | **PASS (25/25)** | `cargo test -p pfip-http` |
| 9 | CLI completa, incluindo migração até a versão 4 | `pfip-cli` | E2E + unit | **PASS (24/24)** | `cargo test -p pfip-cli` |
| 10 | Rotas `/allocation`, `/cashflow` e `/reports`, menu de 10 itens, decodificação dos 25 fixtures reais, simulações Lustre das 3 telas novas (simulação marcada, imposto indisponível até a fase 7, Markdown seguro sem HTML bruto, modo discreto, SSE `policy` e `reports`) | `web/` (`gleam test`) | unit + contract + UI sim | **PASS (94/94)** | `cd web && gleam test` |

Total: **307** testes Rust + **94** testes Gleam = **401**.

---

## 3. Conferência à mão dos fixtures da Fase 3

Cenário sintético de `contract_fixtures_match_live_http_api`, em 2026-12-07, política v2: renda fixa 45%, ações Brasil 25%, FIIs 15%, exterior 15%, banda absoluta de 5 pontos.

| Valor | Cálculo | Resultado |
|---|---|---|
| Carteira investível | 102 × 37,25 + 50 × 108,40 + 10 × 215,00 × 5,80 (o CDB sem curva entra como dado faltante, sem valor) | 3.799,50 + 5.420,00 + 12.470,00 = **21.689,50** |
| Percentual atual | 3.799,50 ÷ 21.689,50; 5.420,00 ÷ 21.689,50; 12.470,00 ÷ 21.689,50 | **17,52 / 24,99 / 57,49** (soma 100,00) |
| Desvio absoluto total | 45 + 7,48 + 9,99 + 42,49 | **104,96** |
| Desvio em reais do exterior | 12.470,00 − 0,15 × 21.689,50 = 9.216,575, metade para o par | **9.216,58** |
| Aporte de 2.000,00 | Faltas depois do aporte: renda fixa 10.660,275, ações 2.122,875. Parcela = 2.000 × falta ÷ 12.783,15 | **1.667,86 + 332,14 = 2.000,00** |
| Rebalanceamento ao alvo | Vendas 2.166,58 + 9.216,58; compras 9.760,28 + 1.622,88 | **11.383,16 = 11.383,16** |
| Fluxo de caixa 2026-11 | Poupança 15.000 − 9.000; taxa 6.000 ÷ 15.000 | **6.000,00; 40%** |
| Despesa recorrente média | ((9.500 − 0) + (9.000 − 300)) ÷ 2 | **9.100,00** |

Também conferido no app real, num ambiente de demonstração isolado: o formulário de fluxo de caixa salvou 2026-11 (auditoria registrada) e mostrou aporte líquido −116,40 (só proventos no mês), diferença +6.116,40 e cobertura 116,40 ÷ 9.000 = 1,29%.

---

## 4. Defeito encontrado na conferência de contrato

O decodificador Gleam de `cashflow_record` esperava a chave `cashflow` (com `month_view` e `record` de alternativa), mas a resposta do Rust (`CashflowRecordOutput`) traz o mês salvo em `month`. O formulário de Fluxo de caixa falharia ao salvar. O decodificador agora lê `month`, e o teste de decodificação usa o formato exato do Rust.

---

## 5. Cobertura e Verificações Estáticas

- **`cargo +nightly llvm-cov --workspace --summary-only -- --test-threads=1`:** **82,29% linhas** (`25.650 / 31.171`, meta `>= 80%` atingida) e **79,12% regiões** (`25.410 / 32.116`).
- **`cargo fmt --all -- --check` & `cd web && gleam format --check`:** **PASS**.
- **`cargo clippy --workspace --all-targets -- -D warnings`:** **PASS**.
- **Bundle estático (`web/priv/static/`):** `index.html` (346 B), `pfip.css` (55 KiB), `pfip_web.mjs` (442 KiB, `node --check` OK).
- **`cargo audit --no-fetch`:** **PASS** (0 vulnerabilidades em 379 dependências).
- **`make check-docs`:** **PASS** (`Links quebrados: 0 | Segredos/CPF: 0`).

---

## 6. FerrousDB na Fase 3

Nenhuma limitação nova. O índice único parcial `WHERE status = 'active'` funciona no `ferrous_db` 0.1.0, inclusive no upgrade criptografado v3→v4. A busca em relatórios e decisões reaproveita o contorno de `FDB-11` ([#11](https://github.com/cleissonbarbosa/FerrousDB/issues/11)).

---

## 7. Pendências para concluir a fase

- **Critérios de saída de [fases.md](../fases.md):** política real gravada e ativa, aporte de um mês decidido com `contribution_simulate` e registrado no diário, primeiro fechamento de mês com relatório gravado. Precisam ser demonstrados com o banco real, por um cliente de IA.
- **Q-24 e Q-80:** a especificação registra uma decisão para cada uma, mas as duas continuam em [questoes-em-aberto.md](../questoes-em-aberto.md) até o usuário confirmar.
