# Especificação — Fase 3: Alocação e aportes

**Estado:** Em avaliação (2026-12-08): implementação concluída, 401 testes passando e 82,29% de cobertura de linhas (ver [fase-3-alocacao-e-aportes.tdd.md](fase-3-alocacao-e-aportes.tdd.md)). Os critérios de saída de [fases.md](../fases.md) ainda precisam ser demonstrados com o banco real.  
**Pré-requisito:** Fase 0 (125 testes), Fase 1 (285 testes) e Fase 2 (346 testes, 81,78% cobertura) concluídas.  
**Referências:** [fases.md](../fases.md), [dominio/alocacao.md](../../dominio/alocacao.md), [dominio/projecoes-e-fluxo-de-caixa.md](../../dominio/projecoes-e-fluxo-de-caixa.md), [ia/ferramentas.md](../../ia/ferramentas.md), [ia/fluxos-de-trabalho.md](../../ia/fluxos-de-trabalho.md), [arquitetura/banco-de-dados.md](../../arquitetura/banco-de-dados.md), [arquitetura/api-http.md](../../arquitetura/api-http.md), [interface/dashboard.md](../../interface/dashboard.md), [interface/design/telas-e-fluxos.md](../../interface/design/telas-e-fluxos.md).

---

## 1. Objetivo e Escopo

Ao final da Fase 3, a política de investimentos está registrada com versões, o patrimônio investível é comparado com os alvos e bandas por classe de alocação, aportes e rebalanceamentos são simulados deterministicamente no domínio (sem nunca alterar dados nem calcular números via IA ou frontend), o fluxo de caixa mensal mede poupança e cobertura de despesa, e o diário de decisões e relatórios formam a memória persistente da plataforma.

### Novos componentes da Fase 3

1. **Domínio puro (`pfip-domain`, zero `f64`/`f32`, testes conferidos à mão antes do código):**
   - `allocation.rs`: validação de política (alvos somando exatamente `100`, sem duplicatas), cálculo de alocação atual/desvio/banda (`absolute` e `relative`, `within_band` / `underweight` / `overweight`), simulação de aporte (`simulate_contribution` com `exclude_classes`, `lock`, mínimo por classe, redistribuição e ajuste de resíduo de centavo) e simulação de rebalanceamento (`simulate_rebalance` nos modos `to_target` e `to_band`, respeitando liquidez, com `tax_estimate_available = false` / `estimated_tax_brl = None` até a Fase 7, e `months_of_contribution_equivalent`).
   - `cashflow.rs`: cálculo mensal de `savings`, `savings_rate_pct`, `net_contribution`, `difference`, `passive_income`, médias recorrentes de 12 meses (`recurring_expenses_12m_avg`, `passive_income_12m_avg`), `expense_coverage_pct` e sinalizador `low_confidence_averages` quando há menos de 3 meses registrados.
2. **Migração `migrations/0004_phase3_allocation_cashflow_memory.sql`** (`CURRENT_SCHEMA_VERSION = 4`):
   - Tabelas `allocation_policy`, `policy_target`, `cashflow_month`, `report`, `decision`.
   - Índice único parcial em `allocation_policy(status) WHERE status = 'active'`.
   - Índices `FULLTEXT` em `report(title)`, `report(body)`, `decision(title)`, `decision(body)` integrados ao `search_text` com normalização de acentos em português (`FERROUSDB(FDB-11)`).
   - Exportação/importação lógica ampliada para **34 tabelas** e verificação de política ativa / soma 100% em `integrity_check`.
3. **12 novas ferramentas MCP (total: 53 ferramentas):**
   - `policy_get` (L, Allocation, HTTP=`true`)
   - `policy_set` (S, Allocation, HTTP=`false`; exige `confirm` + `reason`, arquiva versão anterior, cria nova versão, suporta `audit_undo`)
   - `allocation_get` (L, Allocation, HTTP=`true`)
   - `contribution_simulate` (L, Allocation, HTTP=`true`)
   - `rebalance_simulate` (L, Allocation, HTTP=`true`)
   - `cashflow_record` (E, Allocation, HTTP=`true`; upsert por `month` `AAAA-MM`, suporta `audit_undo`)
   - `cashflow_get` (L, Allocation, HTTP=`true`)
   - `decision_record` (E, Allocation, HTTP=`false`; suporta `audit_undo`)
   - `decision_list` (L, Allocation, HTTP=`true`)
   - `report_create` (E, Allocation, HTTP=`false`; suporta `audit_undo`)
   - `report_list` (L, Allocation, HTTP=`true`)
   - `report_get` (L, Allocation, HTTP=`true`)
   - Extensões: `overview_get` passa a devolver `allocation.classes_out_of_band` e `policy` reais; `search_text` inclui `report` e `decision`.
4. **Recursos e Prompts MCP (`pfip-mcp`):**
   - Recursos: `pfip://policy/current` e `pfip://reports/{id}`.
   - Prompts: `plan_contribution` (`amount`, `as_of`), `policy_review`, `monthly_close` (`month`).
5. **API HTTP & SSE (`pfip-http`):**
   - 9 novas capacidades de leitura/escrita HTTP em `POST /api/v1/call/{nome}`; recusas `403` para `policy_set`, `decision_record`, `report_create`.
   - Áreas SSE CDC: `allocation_policy`/`policy_target`/`cashflow_month` → `"policy"`, `report`/`decision` → `"reports"`.
   - OpenAPI 3.1 atualizado e 8 novos fixtures JSON em `fixtures/api/` (total: 25 fixtures).
6. **Dashboard (`web/` Gleam + Lustre):**
   - Menu lateral atualizado para 10 itens (Fases 1–3): Visão geral, Posições, Contas, Lançamentos, Importações, **Alocação**, **Fluxo de caixa**, **Relatórios**, Auditoria, Sistema.
   - **Visão geral (`/`)**: novo bloco **Alocação e alvo** (`allocation_get`) com destaque para classes fora da banda.
   - **Alocação (`/allocation`)**: política ativa + histórico de versões, tabela/gráfico **Atual e alvo**, **Simulação de aporte** e **Simulação de rebalanceamento** (marcadas como `Simulação`, imposto indisponível até Fase 7) e atalho para a IA.
   - **Fluxo de caixa (`/cashflow`)**: mês selecionado, receita, despesa, poupança, taxa de poupança, aporte líquido, diferença, renda passiva, cobertura de despesa, histórico e formulário `cashflow_record` preservando o mês após salvar.
   - **Relatórios (`/reports`)**: abas **Relatórios** (leitor opaco em Markdown seguro, sem HTML bruto) e **Diário de decisões** (contexto, decisão, revisão).

---

## 2. Contratos JSON Compartilhados (Backend ↔ Frontend)

Todos os campos decimais (`*_pct`, `amount`, `income`, `expenses`, `savings`, `deviation_amount`, etc.) são serializados como `String` canônica (nunca `f64`).

- **`policy_get`**: `{ policy: AllocationPolicyRecord | null, history: AllocationPolicySummary[] }`
  - `AllocationPolicyRecord`: `{ id, version, status, effective_from, rules: PolicyRules, text, reason?, created_by, created_at, targets: PolicyTargetItem[] }`
  - `PolicyTargetItem`: `{ allocation_class_id, class_code, class_name, target_pct, band_pct }`
- **`allocation_get`**: `{ as_of, policy_version?, effective_from?, band_type?, investable_total: Money, classes_out_of_band, total_abs_deviation_pct, classes: ClassAllocationItem[], by_kind: BreakdownItem[], by_currency: BreakdownItem[], by_institution: BreakdownItem[], quality: QualityBlock }`
  - `ClassAllocationItem`: `{ allocation_class_id, class_code, class_name, value_brl, actual_pct, target_pct, band_pct, lower_bound_pct, upper_bound_pct, deviation_pct, deviation_amount_brl, status ("within_band"|"underweight"|"overweight") }`
- **`contribution_simulate`**: `{ as_of, policy_version, amount, investable_before_brl, investable_after_brl, total_abs_deviation_before_pct, total_abs_deviation_after_pct, classes: ContributionClassItem[], quality: QualityBlock }`
  - `ContributionClassItem`: `{ allocation_class_id, class_code, class_name, current_value_brl, allocated_amount_brl, pct_before, pct_after, target_pct, deviation_before_pct, deviation_after_pct, locked, excluded, positions: ClassPositionItem[] }`
- **`rebalance_simulate`**: `{ as_of, policy_version, mode ("to_target"|"to_band"), investable_total_brl, total_sell_brl, total_buy_brl, estimated_tax_brl: null, tax_estimate_available: false, tax_note, months_of_contribution_equivalent?, total_abs_deviation_before_pct, total_abs_deviation_after_pct, classes: RebalanceClassItem[], quality: QualityBlock }`
  - `RebalanceClassItem`: `{ allocation_class_id, class_code, class_name, current_value_brl, sellable_value_brl, sell_amount_brl, buy_amount_brl, non_adjustable_by_sale, pct_before, pct_after, target_pct, deviation_before_pct, deviation_after_pct, status_before }`
- **`cashflow_get`**: `{ months: CashflowMonthView[], summary: CashflowSummary }`
  - `CashflowMonthView`: `{ month, income, expenses, extraordinary_income, extraordinary_expenses, savings, savings_rate_pct?, net_contribution, difference, passive_income, notes?, updated_at? }`
  - `CashflowSummary`: `{ months_recorded, low_confidence_averages, recurring_expenses_12m_avg?, passive_income_12m_avg?, expense_coverage_pct?, avg_monthly_net_contribution_12m? }`
- **`decision_list`**: `{ items: DecisionRecord[], page: PageInfo }`
  - `DecisionRecord`: `{ id, date, title, body, context: JsonValue, report_id?, review_on?, created_by, created_at }`
- **`report_list`**: `{ items: ReportSummary[], page: PageInfo }`
  - `ReportSummary`: `{ id, kind, title, period?, created_by, created_at }`
- **`report_get`**: `{ report: ReportRecord, decisions: DecisionRecord[] }`
  - `ReportRecord`: `{ id, kind, title, period?, body, data: JsonValue, created_by, created_at }`

---

## 3. Decisões fechadas para a Fase 3

- **Q-24 (53 ferramentas MCP):** Todas as 53 ferramentas seguem registradas no catálogo único com metadado `Toolset::Allocation` (além de `Core`, `Market`, `Import`), permitindo filtragem futura se algum cliente exigir limite menor.
- **Q-80 (Menu lateral — 10 itens na Fase 3):** Mantida lista plana na ordem canônica de `docs/interface/dashboard.md` com 10 itens; agrupamento visual por seções será reavaliado quando o menu passar de 12 itens (Fases 5–7).
- **Imposto no rebalanceamento:** Conforme `docs/roadmap/fases.md`, até a Fase 7 `tax_estimate_available` é `false` e `estimated_tax_brl` vem `null`, com `tax_note` explícita em português.
