# Especificação — Fase 0: Fundação

**Estado:** Aprovada e em execução (2026-12-07).  
**Referências:** [fases.md](../fases.md), [02-principios.md](../../02-principios.md), [03-glossario.md](../../03-glossario.md), [dominio/modelo.md](../../dominio/modelo.md), [dominio/lancamentos.md](../../dominio/lancamentos.md), [dominio/calculos.md](../../dominio/calculos.md), [ia/servidor-mcp.md](../../ia/servidor-mcp.md), [ia/ferramentas.md](../../ia/ferramentas.md), [arquitetura/banco-de-dados.md](../../arquitetura/banco-de-dados.md), [arquitetura/ferrousdb.md](../../arquitetura/ferrousdb.md), [arquitetura/backend.md](../../arquitetura/backend.md), [arquitetura/seguranca.md](../../arquitetura/seguranca.md), [arquitetura/operacao.md](../../arquitetura/operacao.md), [arquitetura/qualidade.md](../../arquitetura/qualidade.md).

## 1. Objetivo e Escopo

Ao final da Fase 0, a IA consegue registrar, corrigir, desfazer e consultar todo o patrimônio do usuário (instituições, contas, ativos, posições iniciais, lançamentos e valores declarados) através do servidor MCP (HTTP e ponte `stdio`), sobre um banco FerrousDB criptografado em disco, com trilha de auditoria, simulação (`dry_run`), idempotência, pontos de restauração e backup verificado.

### Dentro do escopo

- **Workspace Rust (edição 2024, MSRV 1.89)** com os 5 crates da Fase 0:
  - `pfip-domain` (puro, sem IO, sem `f64`/`f32`)
  - `pfip-store` (único crate que conhece `ferrous_db = "=0.1.0"`)
  - `pfip-app` (registro de capacidades, portas, auditoria, `dry_run`, idempotência, 22 capacidades)
  - `pfip-mcp` (servidor `rmcp = "=3.12.1"` Streamable HTTP sobre `axum 0.8` + ponte `stdio`)
  - `pfip-cli` (binário `pfip`)
- **Migração inicial** `migrations/0001_phase0_foundation.sql` (12 tabelas + índices + 2 visões `v_entry`, `v_position`).
- **Verificações empíricas do FerrousDB** (9 perguntas de `docs/arquitetura/ferrousdb.md` + Q-11 + Q-63).
- **22 ferramentas MCP**, **3 recursos** (`pfip://guide`, `pfip://glossary`, `pfip://schema`), **1 prompt** (`onboarding`).
- **CLI**: `init`, `serve`, `mcp`, `mcp-config`, `token`, `key export`, `backup`, `restore`, `restore-point`, `export`, `doctor`, `dev seed`.
- **Dados de demonstração sintéticos** em `fixtures/demo/demo_portfolio.json`.

### Fora do escopo (fases seguintes)

Cotações externas e índices (`pfip-market`), dashboard (`pfip-http`, `web/`), importadores de arquivos (`pfip-ingest`), política de alocação, rentabilidade/retratos diários, rotinas agendadas (`pfip-scheduler`), Telegram (`pfip-notify`), risco/projeções e impostos (`pfip-tax`).

---

## 2. Esquema SQL da Fase 0 (`migrations/0001_phase0_foundation.sql`)

Regras do FerrousDB aplicadas:
- Somente tipos `INTEGER`, `REAL`, `TEXT`, `BOOLEAN`, `BLOB`.
- Valores monetários, quantidades e taxas em `TEXT` decimal canônico (`-1234.5`, sem separador de milhar, sem notação científica).
- Colunas auxiliares `_approx` declaradas como `REAL AS (CAST(<col> AS REAL)) STORED`.
- Datas civis (`AAAA-MM-DD`) e instantes UTC (`AAAA-MM-DDTHH:MM:SSZ`) em `TEXT`, preenchidos pelo relógio injetado da aplicação.
- Nomes em `snake_case` minúsculo. Chaves estrangeiras sempre declaradas.

### Tabelas de origem

1. **`institution`**: `id`, `name` (UNIQUE), `kind` (`bank`, `broker`, `crypto_exchange`, `wallet`, `government`, `insurer`, `self`), `country` (2 letras), `created_at`.
2. **`account`**: `id`, `institution_id` (FK `institution`), `name` (UNIQUE), `kind` (`brokerage`, `bank`, `crypto_exchange`, `crypto_wallet`, `trading`, `pension`, `fgts`, `personal_assets`), `tracking_mode` (`ledger`, `balance`), `jurisdiction` (`br`, `foreign`), `currency`, `status` (`active`, `closed`), `history_complete_since`, `synthetic_asset_id` (FK `asset`), `external_refs` (JSON), `notes`, `created_at`, `updated_at`.
3. **`asset`**: `id`, `kind` (os 22 tipos de `classes-de-ativos.md`), `symbol`, `name`, `currency`, `identifiers` (JSON), `terms` (JSON), `reserved` (`BOOLEAN`), `price_source`, `status` (`active`, `inactive`), `created_at`, `updated_at`. Índice único parcial em `(kind, symbol) WHERE symbol IS NOT NULL`.
4. **`ledger_entry`**: `id`, `account_id` (FK `account`), `date`, `settlement_date`, `sequence`, `type` (os 22 tipos de `lancamentos.md`), `asset_id` (FK `asset`), `quantity`, `unit_price`, `gross_amount`, `fees`, `tax_withheld`, `net_amount`, `fx_rate`, `net_amount_approx` (`STORED`), `quantity_approx` (`STORED`), `currency`, `counterpart_account_id` (FK `account`), `related_entry_id` (FK `ledger_entry`), `external_id`, `fingerprint`, `source` (`import`, `ai`, `manual`), `notes`, `created_by`, `created_at`, `voided_at`, `voided_by`, `void_reason`.
   - Índices: `UNIQUE(account_id, date, sequence)`, `(asset_id, date)`, `(fingerprint)`, `UNIQUE(account_id, external_id) WHERE external_id IS NOT NULL AND voided_at IS NULL`.
5. **`valuation`**: `id`, `account_id` (FK `account`), `asset_id` (FK `asset`), `date`, `amount`, `amount_approx` (`STORED`), `currency`, `fx_rate`, `source` (`statement`, `manual`, `appraisal`, `reference_table`), `notes`, `created_by`, `created_at`, `voided_at`.
   - Índice único parcial em `(account_id, asset_id, date) WHERE voided_at IS NULL`.
6. **`audit_log`**: `id`, `at`, `actor`, `capability`, `level` (`read`, `reversible`, `sensitive`), `input` (JSON), `effect` (JSON), `reason`, `undoes_id` (FK `audit_log`), `undone_by_id` (FK `audit_log`), `restore_point`.
7. **`idempotency_key`**: `key`, `actor`, `capability`, `result` (JSON), `created_at`. `PRIMARY KEY (key, actor, capability)`.
8. **`api_token`**: `id`, `name` (UNIQUE), `token_hash` (UNIQUE), `profile` (`full`, `unattended`, `read_only`), `created_at`, `last_used_at`, `revoked_at`.
9. **`setting`**: `key` (`TEXT PRIMARY KEY`), `value` (`TEXT NOT NULL`, JSON), `updated_at`.

### Tabelas derivadas (reconstruíveis do zero)

10. **`position`**: `account_id` (FK `account`), `asset_id` (FK `asset`), `quantity` (`TEXT NOT NULL`), `quantity_approx` (`STORED`), `PRIMARY KEY (account_id, asset_id)`.
11. **`holding`**: `asset_id` (FK `asset`), `jurisdiction` (`br`, `foreign`), `quantity`, `total_cost`, `avg_price`, `currency`, `total_cost_brl`, `avg_price_brl`, `PRIMARY KEY (asset_id, jurisdiction)`.
12. **`lot`**: `id`, `account_id` (FK `account`), `asset_id` (FK `asset`), `origin_entry_id` (FK `ledger_entry`), `date`, `initial_quantity`, `remaining_quantity`, `unit_cost`, `unit_cost_brl`, `currency`, `terms` (JSON).

### Visões de consulta estáveis (Fase 0)

- **`v_entry`**: lançamentos onde `voided_at IS NULL`, unidos a `account`, `institution` e `asset`.
- **`v_position`**: posições com `quantity != '0'`, unidas a `account`, `institution`, `asset`, `holding` e ao último `valuation` válido (quando houver).

---

## 3. Catálogo das 22 Ferramentas MCP da Fase 0

Todas pertencem ao grupo `core` (`Toolset::Core`), `PHASE = 0`, e seguem as convenções de [ia/servidor-mcp.md](../../ia/servidor-mcp.md):
- Níveis: `L` (`Read`, `readOnlyHint: true`), `E` (`Reversible`, auditoria + `dry_run` + `idempotency_key`), `S` (`Sensitive`, `destructiveHint: true`, exige `confirm: true` e `reason` não vazio).
- Listas paginadas com `limit` (padrão 50, máx 200) e `cursor` (inteiro opaco em texto).

| # | Ferramenta | Nível | Entrada principal | Saída principal |
|---|---|---|---|---|
| 1 | `overview_get` | L | *(vazia)* | `net_worth`, `investable`, `change_30d_pct` (`null` na F0), `accounts` (`active`, `stale`), `allocation`, `pending`, `last_routines`, `policy` (`null` na F0), `quality` |
| 2 | `schema_get` | L | `filter` opcional | Lista de tabelas e visões com colunas, tipos, descrições e aviso de colunas `_approx` |
| 3 | `sql_query` | L | `sql`, `max_rows` (padrão 100, máx 500) | `columns`, `rows` (`BLOB` como `"<BLOB: N bytes>"`), `truncated`, `row_count` |
| 4 | `institution_list` | L | `kind`, `country`, `limit`, `cursor` | `items`, `page` |
| 5 | `institution_upsert` | E | `id` opcional, `name`, `kind`, `country`, `dry_run`, `idempotency_key` | `institution`, `created`, `dry_run`, `audit_id` |
| 6 | `account_list` | L | `institution_id`, `status`, `tracking_mode`, `jurisdiction`, `limit`, `cursor` | `items` (com `last_updated_at`), `page` |
| 7 | `account_upsert` | E | `id` opcional, `institution_id`, `name`, `kind`, `tracking_mode`, `jurisdiction`, `currency`, `status`, `history_complete_since`, `external_refs`, `notes`, `dry_run`, `idempotency_key` | `account` (para `balance`, cria/vincula ativo sintético automaticamente se ausente), `created`, `dry_run`, `audit_id` |
| 8 | `asset_search` | L | `query`, `kind`, `status`, `limit`, `cursor` | `items`, `page` |
| 9 | `asset_get` | L | `id` ou (`kind` + `symbol`) | `asset` |
| 10 | `asset_upsert` | E | `id` opcional, `kind`, `symbol`, `name`, `currency`, `identifiers`, `terms`, `reserved`, `price_source`, `status`, `dry_run`, `idempotency_key` | `asset`, `created`, `dry_run`, `audit_id` |
| 11 | `entry_list` | L | `account_id`, `asset_id`, `type`, `from`, `to`, `include_voided`, `limit`, `cursor` | `items`, `page` |
| 12 | `entry_record` | E | `entries` (lista não vazia), `dry_run`, `idempotency_key` | `created_ids`, `position_effects` (antes/depois de quantidade e preço médio), `dry_run`, `audit_id` |
| 13 | `entry_update` | E | `id`, campos editáveis (`date`, `settlement_date`, `quantity`, `unit_price`, `gross_amount`, `fees`, `tax_withheld`, `net_amount`, `fx_rate`, `notes`), `dry_run`, `idempotency_key` | `entry`, `position_effects`, `dry_run`, `audit_id` |
| 14 | `entry_void` | S | `id`, `confirm`, `reason`, `dry_run`, `idempotency_key` | `entry`, `position_effects`, `dry_run`, `audit_id` |
| 15 | `valuation_record` | E | `account_id`, `asset_id`, `date`, `amount`, `currency`, `fx_rate` opcional, `source`, `notes`, `dry_run`, `idempotency_key` | `valuation`, `dry_run`, `audit_id` |
| 16 | `valuation_list` | L | `account_id`, `asset_id`, `from`, `to`, `include_voided`, `limit`, `cursor` | `items`, `page` |
| 17 | `networth_get` | L | `as_of`, `group_by` (`class`, `account`, `institution`, `currency`, `kind`; padrão `account`), `scope` (`total`, `investable`; padrão `total`) | `net_worth` + `quality`, `investable` + `quality`, `changes` (`day`/`month`/`year` nulos na F0), `groups` (cada um com `amount`, `pct`, `quality`) |
| 18 | `position_list` | L | `account_id`, `asset_id`, `kind`, `as_of`, `include_zero`, `limit`, `cursor` | `items` (quantidade, custo, preço médio, valor declarado, ganho não realizado, data do dado, status de frescor), `quality`, `page` |
| 19 | `audit_list` | L | `actor`, `capability`, `from`, `to`, `limit`, `cursor` | `items`, `page` |
| 20 | `audit_undo` | S | `audit_id`, `confirm`, `reason`, `dry_run`, `idempotency_key` | `undone_audit_id`, `restored_summary`, `dry_run`, `audit_id` |
| 21 | `restore_point_create` | E | `name`, `dry_run`, `idempotency_key` | `restore_point`, `dry_run`, `audit_id` |
| 22 | `restore_point_list` | L | *(vazia)* | `items` (`name`, `created_at`, `size_bytes`) |

### Recursos MCP e Prompts da Fase 0

- **Recursos**:
  - `pfip://guide` — Guia de operação para agentes em português.
  - `pfip://glossary` — Glossário canônico (`docs/03-glossario.md`).
  - `pfip://schema` — Descrição das tabelas, visões e colunas `_approx`.
- **Prompt**:
  - `onboarding` — Roteiro guiado para cadastro inicial de instituições, contas, ativos, posições iniciais, valores declarados e conferência final com `networth_get` e `position_list`.

---

## 4. Casos de Teste Conferidos à Mão (Domínio)

1. **Preço médio ponderado e vendas**:
   - Compra 100 @ 10.00 + taxa 2.00 → qtd `100`, custo `1002.00`, PM `10.02`.
   - Compra 100 @ 14.00 + taxa 2.00 → qtd `200`, custo `2404.00`, PM `12.02`.
   - Venda 50 @ 15.00 + taxa 1.00 → qtd `150`, custo reduzido em `50 * 12.02 = 601.00` → custo restante `1803.00`, PM mantém `12.02`, ganho realizado = `750.00 - 1.00 - 601.00 = 148.00`.
   - Venda total 150 → qtd `0`, custo `0`, recompra 20 @ 20.00 → novo PM `20.00`.
2. **Desdobramento (`split` 2:1) e grupamento (`reverse_split` 10:1)**:
   - 100 ações, custo `1200.00` (PM `12.00`) + `split` fator `2` → 200 ações, custo `1200.00` (PM `6.00`).
3. **Transferência entre corretoras da mesma jurisdição**:
   - `transfer_out` 50 de Conta A + `transfer_in` 50 em Conta B (ambas `br`) → posição A reduz 50, posição B aumenta 50, `holding` (`br`) inalterado.
4. **Moeda estrangeira (USD) com PTAX diferente por compra**:
   - Compra 10 @ USD 100.00 (PTAX `5.00`) → custo USD `1000.00`, custo BRL `5000.00`.
   - Compra 10 @ USD 120.00 (PTAX `5.50`) → custo USD `2200.00` (PM USD `110.00`), custo BRL `11600.00` (PM BRL `580.00`).
5. **Renda fixa em lotes**:
   - Dois aportes de CDB em datas diferentes criam 2 `lot` distintos com `origin_entry_id` e `unit_cost` próprios; resgate parcial consome FIFO.
6. **Invariantes e rejeições**:
   - Venda excedendo posição na data retorna `insufficient_position`.
   - `buy` em conta `balance` retorna `not_supported`.
   - `come_cotas` em `stock_br` retorna `not_supported`.
   - `adjustment` sem `notes` retorna `validation_failed`.
7. **Patrimônio total vs carteira investível e qualidade**:
   - Imóvel (`real_estate`), veículo (`vehicle`), `fgts` e ativo com `reserved = true` somam em `net_worth` e ficam fora de `investable`.
   - Posição sem `valuation` fica fora dos totais e entra em `quality.missing`.

---

## 5. Resultados das Verificações do FerrousDB (medidos em 2026-12-07, build debug)

| # | Pergunta (`docs/arquitetura/ferrousdb.md`) | Resultado Medido | Decisão / Observação |
|---|---|---|---|
| 1 | Coluna gerada `CAST(texto AS REAL) STORED` | PASS (`INSERT`/`UPDATE`/`ORDER BY`/faixa/`NULL`→`NULL`; recusa não numérico) | Adotado para `_approx` |
| 2 | Custo de `SAVEPOINT` / `ROLLBACK` (`dry_run`) | `BEGIN+ROLLBACK` 0,745 ms/iter; `SAVEPOINT` 0,644 ms/iter; +880 KiB RSS | $O(\text{dirty pages})$; seguro para `dry_run` |
| 3 | Maturidade da `AsyncDatabase` | Conexão efêmera por chamada; sem transações multi-instrução (`FDB-16`) | Usar threads dedicadas em `pfip-store` |
| 4 | Semântica da captura de alterações (`CDC`) | Ordem exata `[Insert, Update, Delete, Commit]`, 0 eventos em rollback, backpressure não bloqueante | Pronto para Fase 1 |
| 5 | `save_copy` com banco aberto/criptografado em uso | 20,06 ms, preserva `FeENC001`, integridade OK, falha com chave errada | Seguro para `pfip backup` ao vivo |
| 6 | Comportamento com `BLOB` de até 20 MB | Write 8,26 s (debug), read 1,20 s, overhead disco +1,55% (20,31 MiB) | Suporta documentos até 20 MB |
| 7 | Custo de ponto de restauração e ramificação | Plano: `rp_create` 11,7 ms, `branch_create` 0,97 ms. **Criptografado: `restore_to`/`branch_diff`/`branch_switch` falham (`FDB-13`)** | Contorno `FERROUSDB(FDB-13)` em `pfip-store` |
| 8 | Reconstrução total com 10 anos de dados fictícios (Q-63) | **177,48 ms** para 10k lançamentos em banco criptografado (4,11 MiB) | 338× abaixo do limite de 60 s |
| 9 | Bloqueio de arquivo com segundo processo só leitura | Leitura concorrente OK; WAL não trunca enquanto leitor aberto | Manter ponte `stdio` na Fase 0 |
| 10 | Custo de `enable_audit` na conexão de escrita (Q-11) | 3,19× mais lento, pula `BEGIN..COMMIT`, grava `.audit.jsonl` em texto claro (`FDB-15`) | Desabilitado; usar só `audit_log` |
| 11 | Migração `0001_phase0_foundation.sql` | 25/25 instruções OK com `"key"` citado (`FDB-14`); `integrity_check` e `foreign_key_check` OK | Contorno `FERROUSDB(FDB-14)` |
