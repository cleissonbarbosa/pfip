# Especificação — Fase 1: Patrimônio consolidado

**Estado:** Em execução (2026-12-08).  
**Pré-requisito:** Fase 0 concluída (125/125 testes, 84,61% cobertura de linhas).  
**Referências:** [fases.md](../fases.md), [dominio/classes-de-ativos.md](../../dominio/classes-de-ativos.md), [dominio/calculos.md](../../dominio/calculos.md), [integracoes/dados-de-mercado.md](../../integracoes/dados-de-mercado.md), [ia/ferramentas.md](../../ia/ferramentas.md), [ia/rotinas.md](../../ia/rotinas.md), [arquitetura/banco-de-dados.md](../../arquitetura/banco-de-dados.md), [arquitetura/api-http.md](../../arquitetura/api-http.md), [arquitetura/frontend.md](../../arquitetura/frontend.md), [interface/dashboard.md](../../interface/dashboard.md), [interface/design/README.md](../../interface/design/README.md).

## 1. Objetivo e Escopo

Ao final da Fase 1, o patrimônio se atualiza sozinho por fontes de mercado gratuitas (com controle de orçamento mensal), mantém retratos diários históricos e é visualizado num dashboard em **Gleam 1.19.2 + Lustre 5.8.0** embutido no binário `pfip`, com atualização ao vivo via SSE alimentado pelo CDC do FerrousDB.

### Novos crates e módulos da Fase 1

- **Rust workspace** (3 novos crates, total 8 crates):
  - `pfip-market`: clientes atrás da porta `MarketData` (Banco Central SGS + PTAX, Tesouro Transparente CSV, CVM `INF_DIARIO` ZIP/CSV v4.0, brapi, CoinGecko, Twelve Data, calendário BrasilAPI) + orçamento mensal + detecção de cotação suspeita + fixtures offline em `fixtures/market/`.
  - `pfip-scheduler`: agendador sobre `tokio` para as 5 rotinas determinísticas da Fase 1 (`price_refresh`, `crypto_price_refresh`, `daily_snapshot`, `integrity_check`, `backup`), com recuperação de execuções perdidas na partida, ordem por dependência, exclusão mútua e registro em `routine_run`.
  - `pfip-http`: API HTTP (`/api/v1/call/{cap}`, `/api/v1/events` SSE via CDC do FerrousDB, `/api/v1/session`, `/api/v1/openapi.json` via `utoipa`, `/login`, `/logout`, `/healthz`), autenticação por código de uso único + cookie `HttpOnly; SameSite=Strict`, cabeçalho `X-PFIP-Requested-With`, CSP restritiva e arquivos estáticos do dashboard embutidos no binário.
- **Extensões nos crates existentes:**
  - `pfip-domain`: `calendar.rs` (dias úteis BR), `allocation_class.rs`, avaliação completa pelos 4 métodos (`market_price`, `curve` com `rust_decimal::MathematicalOps::powd`, `fund_quota`, `declared`) + câmbio PTAX com fallback para dia útil anterior, `snapshot.rs` (retrato diário, `changes` reais de `networth_get`, `networth_history`), `quality.rs` (`DataQualityReport`).
  - `pfip-store`: migração `migrations/0002_phase1_market_snapshots_dashboard.sql`, novos repositórios e exposição do `subscribe_cdc_bounded` para SSE.
  - `pfip-app`: 9 novas capacidades da Fase 1 (total **31 capacidades**), `MarketData` port, rotina executora, flags `HTTP = true` por capacidade.
  - `pfip-mcp`: projeção automática das 31 ferramentas (total Fase 0 + Fase 1), atualização do teste de sincronia com `docs/ia/ferramentas.md` e retrato `insta`.
  - `pfip-cli`: `pfip open`, `pfip secret set <nome>`, integração de `pfip-http` + `pfip-scheduler` + `pfip-market` no `pfip serve`, `dev seed` enriquecido com cotações, PTAX, índices e retratos diários.
- **Frontend (`web/`)**: Gleam `1.19.2`, Lustre `5.8.0`, `lustre_dev_tools 2.4.0`, `modem 2.1.3`, `rsvp 2.0.0`, `formal 3.0.2`, `gleam_json`, `gleeunit`, `birdie`.
  - 6 telas da Fase 1: Visão geral (`/`), Posições (`/positions` + detalhe `/assets/{id}`), Contas (`/accounts` + detalhe `/accounts/{id}`), Lançamentos (`/entries`), Auditoria (`/audit`), Sistema (`/system`).
  - Direção visual aprovada (`docs/interface/design/`): tokens claro/escuro, Liquid Glass na navegação e nos controles, fonte do sistema, resumo junto à evolução, modo discreto, destaque de situação + dado mais antigo (Q-79), `<pfip-chart>` com tabela equivalente, teste automatizado de contraste WCAG 2.2 AA e testes de decodificação sobre `fixtures/api/`.

- **Conferência do dashboard:** o seletor de evolução envia `period` para `networth_history` (`3m`, `6m`, `12m`, `ytd`, `all`). A API resolve as datas na data de referência. As três janelas móveis incluem a data correspondente ao subtrair meses, ajustada para o último dia quando necessário. `ytd` começa em 1º de janeiro. Os recortes predefinidos não se combinam com datas explícitas.
- **Posições:** `position_list` aplica `scope` antes da qualidade e da paginação. `sort_by_value` põe valores conhecidos em ordem decrescente, com os ausentes ao final, e inclui a participação no escopo patrimonial quando calculável. O detalhe aberto pela lista conserva o endereço de retorno e a posição selecionada.
- **Sistema (2026-12-13).** Ao carregar ou atualizar a tela, o cartão **Sessão e versões** consulta `schema_get` com `database_file_only: true`. A resposta traz `objects` vazio e `database_file` com `path` absoluto (somente perfil `full`) e `size_mb` em texto decimal. Cada campo indisponível vem como `null`. A consulta padrão omite `database_file`. O tamanho considera o arquivo principal aberto, sem WAL, cópias nem pontos de restauração. O botão **Copiar caminho** copia o texto integral e indica sucesso ou falha. O modo discreto oculta o caminho e a ação.
- **Apresentação:** o dashboard segue os recortes responsivos do guia visual, oculta observações de avaliações no modo discreto e identifica a hora local da Auditoria de acordo com o fuso de referência.

### Fora do escopo (fases 2+)

Importadores B3/Coinbase e envio de documentos (Fase 2), política de alocação e simulações de aporte/rebalanceamento (Fase 3), TWR/MWR e proventos (Fase 4), alertas/Telegram/rotinas com IA (Fase 5), risco/metas/projeções/cenários (Fase 6), impostos (Fase 7) e conexões blockchain/Open Finance (Fase 8).

---

## 2. Migração `migrations/0002_phase1_market_snapshots_dashboard.sql`

Regras FerrousDB aplicadas (incluindo `FDB-14` para identificadores reservados e `STORED` em colunas geradas):

1. **`allocation_class`**: `id`, `code` (`UNIQUE`), `name`, `sort_order`, `archived` (`BOOLEAN DEFAULT false`). Semeada com classes padrão (`caixa`, `renda_fixa`, `acoes_br`, `fiis`, `exterior`, `cripto`, `caixa_dolar`, `previdencia`, `outros`).
2. **`asset_kind_class`**: `asset_kind` (`PRIMARY KEY`), `allocation_class_id` (FK `allocation_class`). Semeada para todos os tipos investíveis de `classes-de-ativos.md`.
3. **`ALTER TABLE asset ADD COLUMN allocation_class_id INTEGER REFERENCES allocation_class(id)`** (nulo usa padrão de `asset_kind_class`).
4. **`price`**: `id`, `asset_id` (FK `asset`), `date`, `close` (`TEXT`), `close_approx` (`REAL AS (CAST(close AS REAL)) STORED`), `currency`, `source`, `collected_at`, `suspect` (`BOOLEAN DEFAULT false`). `UNIQUE (asset_id, date)`.
5. **`fx_rate`**: `currency`, `date`, `buy`, `sell`, `source`, `collected_at`. `PRIMARY KEY (currency, date)`.
6. **`index_value`**: `index_code`, `date`, `value`, `source`, `collected_at`. `PRIMARY KEY (index_code, date)`.
7. **`holiday`**: `calendar`, `date`, `name`. `PRIMARY KEY (calendar, date)`.
8. **`market_usage`**: `source`, `month`, `calls` (`INTEGER NOT NULL DEFAULT 0`). `PRIMARY KEY (source, month)`.
9. **`portfolio_snapshot`**: `date` (`PRIMARY KEY`), `net_worth_brl`, `net_worth_brl_approx` (`STORED`), `investable_brl`, `investable_brl_approx` (`STORED`), `daily_flow_brl`, `oldest_data`, `missing_count`, `stale_count`, `computed_at`.
10. **`snapshot_position`**: `date` (FK `portfolio_snapshot`), `account_id` (FK `account`), `asset_id` (FK `asset`), `quantity`, `price_used`, `price_date`, `valuation_method`, `value_original`, `currency`, `value_brl`, `value_brl_approx` (`STORED`), `allocation_class_id` (FK `allocation_class`), `freshness` (`fresh`, `stale`, `missing`). `PRIMARY KEY (date, account_id, asset_id)`.
11. **`routine`**: `name` (`PRIMARY KEY`), `schedule`, `enabled` (`BOOLEAN DEFAULT true`), `config` (`TEXT DEFAULT '{}'`), `last_run_at`, `next_run_at`. Semeada com as 5 rotinas da Fase 1.
12. **`routine_run`**: `id`, `routine` (FK `routine`), `started_at`, `finished_at`, `status` (`running`, `ok`, `error`), `summary` (`TEXT DEFAULT '{}'`), `error`.
13. **`dashboard_session`**: `id`, `token_hash` (`UNIQUE`), `created_at`, `last_seen_at`, `expires_at`, `revoked_at`.
14. **`dashboard_login_code`**: `code_hash` (`PRIMARY KEY`), `created_at`, `expires_at`, `used_at`.
15. **Visões estáveis**: `v_price_latest`, `v_networth_daily`, `v_allocation_daily`.

---

## 3. Novas 9 Ferramentas MCP da Fase 1 (Total: 31 ferramentas)

| # | Ferramenta | Nível | Grupo | HTTP | Descrição resumida |
|---|---|---|---|---|---|
| 23 | `data_quality_get` | L | `core` | Sim | Lista posições sem preço/valor, valores declarados vencidos, contas com histórico incompleto, cotações suspeitas e lançamentos `adjustment` |
| 24 | `allocation_class_list` | L | `core` | Sim | Lista classes de alocação (ativas/arquivadas) e os `asset_kind` padrão vinculados a cada uma |
| 25 | `allocation_class_upsert` | E | `core` | Não | Cria ou atualiza uma classe de alocação e opcionalmente seus tipos de ativo padrão (`asset_kind_class`) |
| 26 | `networth_history` | L | `core` | Sim | Série histórica do patrimônio a partir de `portfolio_snapshot` com agregação `day`, `month` ou `year` e aviso de lacunas |
| 27 | `price_get` | L | `market` | Sim | Cotação de um ativo numa data ou série num período (`from`..`to`) |
| 28 | `price_record` | E | `market` | Não | Registra uma cotação manualmente (prevalece sobre coletada; auditada) |
| 29 | `price_refresh` | E (`openWorldHint: true`) | `market` | Não | Coleta cotações, PTAX e índices das fontes externas para ativos com posição, respeitando orçamento mensal |
| 30 | `index_get` | L | `market` | Sim | Série e acumulado exato de um índice (`CDI`, `SELIC`, `SELIC_META`, `IPCA`, `IGPM`, `IBOV`) num período |
| 31 | `fx_get` | L | `market` | Sim | Taxa PTAX (compra/venda) de uma moeda numa data (com fallback dia útil anterior) ou série num período |

---

## 4. Casos de Teste Conferidos à Mão (Domínio Fase 1)

1. **Calendário de dias úteis BR:**
   - 2026-01-01 (Confraternização Universal) não é dia útil; 2026-02-17 (Carnaval) não é dia útil; 2026-04-03 (Sexta-feira Santa) não é dia útil; 2026-11-20 (Consciência Negra) não é dia útil.
   - `previous_business_day(2026-12-06)` (domingo) == `2026-12-04` (sexta).
2. **Avaliação na curva (`curve`):**
   - **Prefixado 12% a.a.**, principal `1000.00`, exatamente `252` dias úteis → `1000.00 * (1.12)^(252/252) = 1120.00`. Com `126` dias úteis → `1000.00 * (1.12)^0.5 = 1058.30`.
   - **% do CDI (110% CDI)**, principal `1000.00`, 2 dias úteis com CDI diário `0.0004` (0,04% ao dia) → `1000.00 * (1 + 0.00044)^2 = 1000.8801936` → exibido `1000.88`.
   - **CDI + 2% a.a.** e **IPCA + 6% a.a.** conferidos à mão.
3. **Ordem de preferência de avaliação:**
   - Valor declarado exatamente em `as_of` vence cotação de mercado; cotação de mercado vence valor declarado anterior; valor declarado anterior fora do prazo aparece marcado como `stale`; nenhum dado aparece como `missing`.
4. **Câmbio PTAX:**
   - Ativo USD em domingo usa PTAX de venda da sexta útil anterior; valor em BRL = `qtd * price_usd * ptax_sell`.
5. **Retrato diário e variações (`changes`):**
   - Com retratos em `2025-12-31`, `2026-11-30`, `2026-12-06` e `2026-12-07`, `networth_get(as_of=2026-12-07)` devolve `day`, `month` e `year` exatos (diferença e `%`).
6. **Contraste WCAG 2.2 AA (frontend `gleeunit`):**
   - Todos os pares texto/fundo dos tokens claros e escuros ≥ `4.5:1` sobre `background`, `surface`, `navigation`, `selected` e sobre o vidro (`glass_tint` 84% sobre preto e branco); `control_border` ≥ `3.0:1`.
