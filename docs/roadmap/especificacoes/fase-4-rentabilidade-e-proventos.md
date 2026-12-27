# Especificação — Fase 4: Rentabilidade e proventos

**Estado:** Aprovada pelo usuário em 2026-12-08, com Q-42 decidida (Ibovespa `^BVSP` na brapi, EUA pelo ETF `IVV` na Twelve Data) e Q-48 incluída na fase (importação do arquivo anual de cotações da B3).  
**Pré-requisito:** Fase 3 implementada (401 testes, 82,29% de cobertura). Os critérios de saída da Fase 3 ainda não foram demonstrados com o banco real; o usuário decidiu seguir com a Fase 4 e informou que a política real segue a ideia da ARCA (ver seção 4).  
**Referências:** [fases.md](../fases.md), [dominio/calculos.md](../../dominio/calculos.md), [dominio/lancamentos.md](../../dominio/lancamentos.md), [dominio/classes-de-ativos.md](../../dominio/classes-de-ativos.md), [integracoes/dados-de-mercado.md](../../integracoes/dados-de-mercado.md), [ia/ferramentas.md](../../ia/ferramentas.md), [ia/fluxos-de-trabalho.md](../../ia/fluxos-de-trabalho.md), [arquitetura/banco-de-dados.md](../../arquitetura/banco-de-dados.md), [interface/dashboard.md](../../interface/dashboard.md), [interface/design/telas-e-fluxos.md](../../interface/design/telas-e-fluxos.md).

---

## 1. Objetivo e escopo

Ao final da Fase 4, o usuário sabe quanto a carteira rendeu, comparado com referências: rentabilidade ponderada pelo tempo e pelo dinheiro por período e recorte, rentabilidade real, proventos por período, ativo e classe, e a decomposição da variação do patrimônio entre aportes, resultado, câmbio, reavaliação e caixa. Todo número é calculado no domínio, com casos conferidos à mão antes do código.

### Componentes novos

1. **Domínio (`pfip-domain`, sem `f64`/`f32`):**
   - `performance.rs`: fronteira da rentabilidade, fluxo do dia por recorte, TWR encadeado, MWR por bisseção em decimal, períodos padrão, referências e rentabilidade real.
   - `income.rs`: renda por mês e tipo, por ativo, classe e conta; bruto, líquido e retido; rendimento sobre custo e sobre valor; média mensal de 12 meses.
   - `networth.rs` (ampliado): decomposição da variação do patrimônio entre duas datas, com identidade exata (a soma das parcelas é a variação).
2. **Migração `migrations/0005_phase4_performance_income.sql`** (`CURRENT_SCHEMA_VERSION = 5`):
   - Visão `v_income` (prevista em [banco-de-dados.md](../../arquitetura/banco-de-dados.md) e ainda inexistente): lançamentos válidos de `dividend`, `jcp`, `fund_distribution` e `interest`, com conta, instituição, ativo e classe.
   - Índice `idx_ledger_entry_type_date` em `ledger_entry (type, date)`.
   - Nenhuma tabela nova: a exportação lógica continua com 34 tabelas.
3. **Mercado (`pfip-market`, `pfip-app`):**
   - Carga retroativa das séries do Banco Central: `price_refresh` passa a pedir CDI, Selic e IPCA desde o primeiro retrato quando a série gravada começa depois dele (até 10 anos por consulta, limite da fonte).
   - Ibovespa (`IBOV`): nível de fechamento do índice `^BVSP` na brapi, com a chave do usuário. Índice dos EUA (`US_EQUITY`): fechamento do ETF `IVV` na Twelve Data, em dólar. Os dois são gravados em `index_value` pela rotina de cotações.
   - **Arquivo anual de cotações da B3 (Q-48):** leitor do `COTAHIST.AAAA.TXT` (ou do `.ZIP` que o contém), baixado à mão pelo usuário, que grava cotações antigas dos ativos do catálogo e refaz os retratos do período coberto. Ver seção 2.9.
4. **4 ferramentas MCP novas (total: 57):**
   - Grupo `core`, de leitura e liberadas na API HTTP: `performance_get`, `income_get`, `networth_change_get`.
   - Grupo `market`, de escrita (E), só pelo MCP: `price_history_import`.
   - O prompt `monthly_close` passa a citar as três no passo 5, como já descreve [fluxos-de-trabalho.md](../../ia/fluxos-de-trabalho.md).
5. **API HTTP (`pfip-http`):** 3 capacidades novas (39 no total), OpenAPI atualizado, 3 fixtures novos (28 no total). Nenhuma área SSE nova: as telas recarregam nos eventos `entries`, `prices` e `networth`, que já existem.
6. **Dashboard (`web/`):**
   - **Visão geral** também mostra o gráfico mensal de proventos, o total líquido e a média dos últimos 12 meses.
   - Menu com 12 itens, lista plana, na ordem de [dashboard.md](../../interface/dashboard.md): Visão geral, Posições, Contas, Lançamentos, Importações, Alocação, **Rentabilidade**, **Proventos**, Fluxo de caixa, Relatórios, Auditoria, Sistema.
   - **Rentabilidade (`/performance`):** cobertura do histórico, gráfico de linhas da carteira e das referências no mesmo período, tabela por período (mês, ano, 12, 24 e 36 meses, desde o início), recortes por classe e por conta, rentabilidade real, cascata da decomposição da variação (`networth_change_get`) e aviso de histórico incompleto.
   - **Proventos (`/income`):** barras empilhadas por mês e tipo, tabela por ativo e por classe com rendimento sobre custo e sobre valor, média mensal dos últimos 12 meses.
   - Todo gráfico tem a tabela equivalente, por um botão. O frontend só formata.

### Fora do escopo

- Imposto sobre proventos e ganhos (Fase 7). A renda mostra o imposto retido que está nos lançamentos, sem apurar nada.
- Cotações antigas de ativos fora da B3 (Tesouro, fundos, cripto, exterior). Nos retratos refeitos, essas posições ficam sem valor e saem do passo da rentabilidade, com aviso (seção 2.3).
- Refazer retratos automaticamente quando um lançamento com data passada é criado, editado ou anulado. A função de refazer retratos de um intervalo nasce nesta fase, mas só `price_history_import` a usa.
- Rotinas e alertas sobre rentabilidade (Fase 5).
- Gravar um índice de rentabilidade acumulada em `portfolio_snapshot`. A série é calculada na leitura a partir dos retratos, que já são tabela derivada; [banco-de-dados.md](../../arquitetura/banco-de-dados.md) é ajustado para dizer isso.

---

## 2. Regras de cálculo

Estas regras completam [calculos.md](../../dominio/calculos.md), que é atualizado na mesma alteração.

### 2.1 Fronteira

- **Dentro:** as linhas de `snapshot_position` cujo ativo não é `cash`, `real_estate` nem `vehicle`. Contas de saldo (`pension`, `fgts`, `trading_balance`) entram pelo valor declarado.
- **Fora:** saldo em conta (`cash`), imóveis e veículos. A variação deles aparece só em `networth_change_get`.
- **V do dia** = soma de `value_brl` das linhas dentro da fronteira e do recorte. Linhas sem valor (`missing`) ficam fora do total e entram no bloco de qualidade.

### 2.2 Fluxo do dia por recorte

F, em reais, somado por data, só de lançamentos não anulados:

| Lançamento | Conta `ledger` | Conta `balance` |
|---|---|---|
| `buy`, `subscription` | + valor líquido | — |
| `sell`, `redemption`, `amortization` | − valor líquido | — |
| `dividend`, `jcp`, `fund_distribution`, `interest` de ativo dentro da fronteira | − valor líquido | — (fica no saldo: é resultado) |
| `deposit` | — | + valor |
| `withdrawal` | — | − valor |
| `opening_position`, `transfer_in`, `bonus_shares`, `reward` | + valor de mercado da quantidade na data | + valor de mercado (só `opening_position`) |
| `transfer_out` | − valor de mercado da quantidade na data | — |

- Valor em moeda estrangeira: a taxa gravada no lançamento; sem ela, a PTAX de venda da data.
- **Valor de mercado na data:** quantidade × (valor em reais ÷ quantidade) do mesmo ativo no retrato daquele dia. Sem retrato do ativo no dia, o dia entra com a marca `flow_unvalued` e o fluxo fica fora.
- `bonus_shares` e `reward` são tratados como entrada porque aumentam a quantidade sem dinheiro saindo da fronteira; sem isso, a bonificação apareceria como rendimento.
- Uma transferência entre contas próprias se anula no recorte da carteira inteira (entrada e saída no mesmo dia e pelo mesmo valor). No recorte por conta, é saída de uma e entrada na outra.

### 2.3 TWR

- Para cada par de retratos consecutivos disponíveis (d₀ < d₁): `r = (V₁ − F) / V₀ − 1`, com F somado em (d₀, d₁]. Retrato ausente num dia não quebra a série: o passo cobre o intervalo.
- **Posições comparáveis:** o passo considera só as posições (conta, ativo) do recorte que têm valor nos dois retratos, ou quantidade zero num deles (abertas ou encerradas no passo). Uma posição com quantidade mas sem valor em d₀ ou d₁ sai de V₀, V₁ e F daquele passo, e a resposta traz o aviso `partial_valuation` com o número de passos afetados. Assim uma cotação ausente não vira ganho ou perda.
- **Resultado (`result`):** Σ por passo de (V₁ − V₀ − F) só com as posições comparáveis. Sem posição sem valor no período, é igual a `end_value − start_value − net_flows`.
- V₀ = 0 inicia a série. O período começa no fim do dia `from` e termina no fim do dia `to`.
- Retorno do período = Π(1 + r) − 1. Anualizado só para períodos de 365 dias ou mais: (1 + TWR)^(365/dias) − 1.

**Caso conferido à mão:** V₀ = 1.000,00; no dia 1, V = 1.050,00 e F = 0, logo r₁ = 5%; no dia 2, compra de 500,00 e V = 1.560,00, logo r₂ = 1.060 / 1.050 − 1. TWR = 1,05 × 1.060 / 1.050 − 1 = 6,00%.

### 2.4 MWR

- Fluxos do ponto de vista do investidor: −V(from) na data inicial, −F em cada data, +V(to) na data final.
- Taxa anual r tal que Σ cfᵢ / (1 + r)^(tᵢ/365) = 0, com tᵢ em dias corridos desde `from`.
- Busca: grade de taxas entre −99% e +1.000% ao ano; exatamente uma troca de sinal do valor presente → bisseção em decimal até |Δr| < 10⁻¹⁰; nenhuma troca → `no_solution`; mais de uma → `no_unique_solution`. Nos dois últimos casos a ferramenta diz isso e não devolve número.
- Devolve a taxa anual e a do período: (1 + r)^(dias/365) − 1.

**Caso conferido à mão:** V(from) = 1.000,00, nenhum fluxo, V(to) = 1.100,00 365 dias depois → 10,00% ao ano.

### 2.5 Períodos

| Período | `from` |
|---|---|
| `month` | Último dia do mês anterior a `as_of` |
| `ytd` | Último dia do ano anterior |
| `12m`, `24m`, `36m` | `as_of` menos 12, 24 ou 36 meses |
| `inception` | Primeiro retrato com V > 0 no recorte |
| `custom` | Informado |

Se `from` é anterior ao primeiro retrato, o período começa no primeiro retrato e a resposta traz o aviso `period_truncated` com a data efetiva.

### 2.6 Referências

| Código | Cálculo | Fonte |
|---|---|---|
| `CDI` | Π(1 + taxa diária) dos dias úteis em (from, to] | SGS 12 |
| `IPCA` | Π(1 + variação mensal) dos meses inteiros contidos em (from, to]. Mês ainda não publicado fica fora, e a resposta diz até que mês a série cobre | SGS 433 |
| `IPCA_PLUS` | (1 + IPCA acumulado) × (1 + taxa real)^(meses/12) − 1, com a taxa lida de `benchmark` da política ativa | SGS 433 + política |
| `USD` | PTAX de venda em `to` ÷ PTAX de venda em `from` − 1 | PTAX |
| `IBOV` | Nível em `to` ÷ nível em `from` − 1 | brapi, `^BVSP` |
| `US_EQUITY_BRL` | (1 + variação do `IVV` em dólar) × (1 + variação do dólar) − 1 | Twelve Data, `IVV`, e PTAX |

- Diferença = rentabilidade da carteira − rentabilidade da referência, em pontos percentuais.
- Referência sem dados que cubram o período vem com `available = false` e o motivo, nunca com número parcial apresentado como completo.
- **Formato de `benchmark` na política:** `CDI`, `IPCA`, `IBOV`, `US_EQUITY_BRL`, `USD` ou `IPCA+<taxa>%` (ex.: `IPCA+6%`, `IPCA+5,5%`). Um valor fora desse formato não impede a política; `performance_get` devolve o aviso `policy_benchmark_unrecognized`.
- **Rentabilidade real** = (1 + TWR) ÷ (1 + IPCA do período) − 1, só quando o IPCA cobre o período inteiro.

### 2.7 Proventos

- Renda = lançamentos `dividend`, `jcp`, `fund_distribution` e `interest` não anulados, em reais pela taxa gravada ou pela PTAX da data do recebimento.
- Bruto = `gross_amount`; líquido = `net_amount`; retido = bruto − líquido.
- **Renda de 12 meses** = soma líquida em (as_of − 12 meses, as_of].
- **Rendimento sobre o custo** = renda de 12 meses ÷ custo total atual em reais (`holding`). Custo zero → sem número.
- **Rendimento sobre o valor** = renda de 12 meses ÷ valor de mercado atual. Valor ausente → sem número.
- **Média mensal** = renda de 12 meses ÷ 12. Com menos de 12 meses de histórico completo, a resposta marca `low_confidence_average`.

**Caso conferido à mão:** um FII com 3 rendimentos líquidos de 8,40 nos últimos 12 meses, custo total 1.000,00 e valor atual 1.050,00 → renda 25,20; rendimento sobre o custo 2,52%; sobre o valor 2,40%; média mensal 2,10.

### 2.8 Decomposição da variação do patrimônio

Entre dois retratos d₀ e d₁ (os dois precisam existir; sem retrato de partida, nada é calculado, como diz [calculos.md](../../dominio/calculos.md)):

| Parcela | Cálculo |
|---|---|
| Aportes líquidos | Σ F em (d₀, d₁] da fronteira + compras − vendas de imóveis e veículos |
| Resultado dos ativos (sem câmbio) | ΔV da fronteira − F da fronteira − variação cambial |
| Variação cambial | Σ por dia e por posição em moeda estrangeira: valor original na véspera × (PTAX do dia − PTAX da véspera) |
| Reavaliação de bens | ΔV de imóveis e veículos − (compras − vendas deles) |
| Variação do caixa | ΔV de `cash` |

**Identidade:** aportes + resultado + câmbio + reavaliação + caixa = patrimônio(d₁) − patrimônio(d₀), exatamente. Há teste de propriedade para isso.

**Posição sem valor numa das pontas:** conta como zero naquele retrato, e o valor que ganha ou perde no período entra no resultado dos ativos, para a identidade valer. A resposta traz o aviso `partial_valuation` com o número de posições assim.

**Caso conferido à mão:** compra de 1.000,00 em ações paga com saldo em conta, sem mudança de preço → aportes +1.000,00, resultado 0, caixa −1.000,00, variação do patrimônio 0.

### 2.9 Arquivo anual de cotações da B3 (`price_history_import`)

Leiaute conferido no documento oficial da B3, *Layout do arquivo — Cotações históricas, COTAHIST.AAAA.TXT*, revisão 02 de 05/10/2020, em 2026-12-08. Detalhes em [integracoes/dados-de-mercado.md](../../integracoes/dados-de-mercado.md).

- **Entrada:** caminho local de um `COTAHIST.AAAA.TXT` ou de um `.ZIP` com um único arquivo desse tipo. O arquivo é dado público de mercado: não vai para a tabela `document`. A trilha de auditoria guarda o nome, o SHA-256 e as contagens.
- **Leitura:** registros de 245 posições; `00` (cabeçalho) e `99` (trailer) conferem o nome `COTAHIST.AAAA` e o total de registros; cada `01` dá data do pregão, código de negociação, tipo de mercado, preço do último negócio (`PREULT`, 2 casas implícitas) e fator de cotação (`FATCOT`).
- **Filtro:** só mercado à vista (`TPMERC = 010`) e só códigos de negociação iguais ao `symbol` de um ativo do catálogo dos tipos negociados na B3 (`stock_br`, `fii`, `fiagro`, `etf_br`, `etf_fixed_income_br`, `bdr`). Nada mais é gravado.
- **Preço:** `PREULT ÷ FATCOT`, em reais, com fonte `b3_cotahist`. O dado não é ajustado por proventos e desdobramentos, como os lançamentos: quantidade e preço de cada data são coerentes entre si.
- **Conflito:** uma cotação já gravada para o mesmo ativo e data, de outra fonte, é mantida, e a resposta conta `skipped_existing`.
- **Retratos:** depois de gravar, refaz os retratos de cada dia entre a primeira data importada (não antes do primeiro lançamento) e o último retrato existente.
- **Desfazer:** `audit_undo` apaga as cotações gravadas pela importação e refaz os retratos do mesmo intervalo.
- `dry_run` lê e conta sem gravar.

**Caso conferido à mão:** um registro `01` com `PREULT = 0000000002345` e `FATCOT = 0000001` dá 23,45; com `FATCOT = 0001000`, dá 0,02345.

### 2.10 Avisos

| Código | Quando |
|---|---|
| `incomplete_history` | Conta do recorte com `history_complete_since` nulo ou posterior a `from` (critério de saída 3) |
| `period_truncated` | `from` anterior ao primeiro retrato |
| `snapshot_gaps` | Dias sem retrato dentro do período |
| `flow_unvalued` | Fluxo sem valor de mercado na data |
| `benchmark_unavailable` | Referência sem série que cubra o período |
| `policy_benchmark_unrecognized` | `benchmark` da política fora do formato |
| `balance_accounts_declared` | Recorte com conta de saldo: resultado declarado, sem decomposição por ativo |
| `partial_valuation` | Passos em que posições sem valor ficaram fora da conta (`performance_get`); posições sem valor no retrato de partida ou de chegada (`networth_change_get`) |
| `income_unconverted` | Provento em moeda estrangeira sem taxa no lançamento nem PTAX da data, fora da soma (`income_get`) |

Todos voltam com mensagem em português, e o bloco de qualidade de [calculos.md](../../dominio/calculos.md) acompanha cada resposta.

---

## 3. Contratos (backend ↔ frontend)

Todo decimal é texto. Percentuais com 2 casas, arredondamento metade para o par, só na saída.

- **`performance_get`**
  - Entrada: `{ as_of?, period?: "month"|"ytd"|"12m"|"24m"|"36m"|"inception"|"custom" (padrão "12m"), from?, to?, scope?: { kind: "portfolio"|"class"|"account"|"asset", id? }, benchmarks?: string[] }`
  - Saída: `{ as_of, from, to, effective_from, scope, start_value, end_value, net_flows, result, twr_pct?, twr_annualized_pct?, mwr: { status: "ok"|"no_solution"|"no_unique_solution"|"not_enough_data", annual_pct?, period_pct? }, real_return_pct?, benchmarks: BenchmarkItem[], periods: PeriodRow[], breakdown: { by_class: SliceRow[], by_account: SliceRow[] }, series: SeriesPoint[], warnings: Warning[], quality }`
  - `BenchmarkItem`: `{ code, label, available, return_pct?, difference_pp?, coverage_to?, note? }`
  - `PeriodRow`: `{ period, from, to, twr_pct?, cdi_pct?, ipca_pct?, real_return_pct? }`
  - `SliceRow`: `{ id, name, start_value, end_value, twr_pct?, warnings: string[] }`
  - `SeriesPoint`: `{ date, portfolio_pct, benchmarks: { [code]: pct } }` (acumulado desde `effective_from`)
  - `Warning`: `{ code, message }`, com `code` da tabela da seção 2.10 e `message` em português
- **`income_get`**
  - Entrada: `{ as_of?, from?, to?, account_id?, asset_id?, allocation_class_id? }` (padrão: 12 meses até `as_of`)
  - Saída: `{ as_of, from, to, total_gross, total_net, total_withheld, income_12m, monthly_avg_12m, low_confidence_average, by_month: MonthRow[], by_asset: AssetIncomeRow[], by_class: ClassIncomeRow[], warnings, quality }`
  - `MonthRow`: `{ month, gross, net, by_type: [{ type, gross, net }] }`. Todos os meses de `from` a `to`, em ordem, inclusive os sem provento (zero e `by_type` vazio), para a série mensal não esconder lacunas.
  - `AssetIncomeRow`: `{ asset_id, symbol?, name, class_code?, gross, net, income_12m, cost_brl?, value_brl?, yield_on_cost_pct?, yield_on_value_pct? }`
  - `ClassIncomeRow`: `{ allocation_class_id?, class_code?, name, gross, net, income_12m, yield_on_cost_pct?, yield_on_value_pct? }`
- **`networth_change_get`**
  - Entrada: `{ as_of?, period?: "day"|"month"|"year"|"custom" (padrão "month"), from?, to? }`
  - Saída: `{ from, to, start_net_worth, end_net_worth, change, change_pct?, components: { net_contributions, asset_result, fx_effect, revaluation, cash_change }, available, reason?, warnings, quality }`
- **`price_history_import`**
  - Entrada: `{ path, dry_run?, reason?, idempotency_key? }`
  - Saída: `{ file_name, sha256, year, records_read, quotes_matched, prices_saved, skipped_existing, assets: [{ asset_id, symbol, first_date, last_date, prices }], snapshots_rebuilt: { from?, to?, days }, dry_run, audit_id? }`

---

## 4. Decisões pedidas ao usuário

| Item | Proposta | Situação |
|---|---|---|
| Q-42: fonte do Ibovespa e do índice dos EUA | Ibovespa pelo código `^BVSP` na brapi (exige a chave gratuita; histórico de 3 meses) e índice dos EUA pelo ETF `IVV` na Twelve Data, em dólar, convertido pela PTAX. Verificado em 2026-12-08: a brapi oferece `^BVSP` no plano gratuito com chave; o plano gratuito da Twelve Data não parece incluir índices, mas cobre ações e ETFs dos EUA | **Decidida** (2026-12-08), movida para [dados-de-mercado.md](../../integracoes/dados-de-mercado.md) |
| Q-48: arquivos históricos anuais da B3 | Incluída na Fase 4, com o leiaute oficial conferido (seção 2.9) | **Decidida** (2026-12-08), movida para [dados-de-mercado.md](../../integracoes/dados-de-mercado.md) |
| Política real | O usuário informou que a política segue a ideia da ARCA: ações brasileiras, real estate (FIIs), caixa (renda fixa) e ativos internacionais, em geral 25% cada. A Fase 3 já cobre isso com as classes `acoes_br`, `fiis`, `caixa`/`renda_fixa` e `exterior`; o recorte por classe de `performance_get` mostra a rentabilidade de cada letra. Os alvos reais são do usuário e não entram no repositório | Registrado |
| Q-80: menu | Lista plana com 12 itens, como decidido na Fase 3 (reavaliar acima de 12) | Mantida |
| Grupo das ferramentas | `core` (patrimônio), como em [servidor-mcp.md](../../ia/servidor-mcp.md) | Proposta |

---

## 5. Critérios de pronto

- Cada regra da seção 2 tem caso conferido à mão escrito antes do código, mais as propriedades de [qualidade.md](../../arquitetura/qualidade.md): rentabilidade do período é o encadeamento das diárias; a decomposição soma a variação; reprocessar duas vezes dá o mesmo resultado.
- Ferramentas no retrato do catálogo MCP (57), OpenAPI e fixtures atualizados, fixtures decodificados no frontend.
- `cargo fmt`, `clippy -D warnings`, testes do workspace e do frontend, `cargo audit` e `check-docs` limpos; cobertura de linhas acima de 80%.
- Critérios de saída de [fases.md](../fases.md), demonstrados pelo usuário com o banco real: rentabilidade de uma conta num período conferida à mão; proventos de um mês iguais ao extrato; período anterior ao histórico completo com o aviso.
