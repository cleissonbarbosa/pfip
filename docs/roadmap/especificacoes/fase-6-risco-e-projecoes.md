# Especificação — Fase 6: Risco e projeções

**Situação:** aprovada pelo usuário em 2026-12-08.  
**Roteiro:** [fases.md](../fases.md#fase-6-risco-e-projeções)  
**Leia antes:** [dominio/risco.md](../../dominio/risco.md), [dominio/projecoes-e-fluxo-de-caixa.md](../../dominio/projecoes-e-fluxo-de-caixa.md), [dominio/alocacao.md](../../dominio/alocacao.md), [arquitetura/ferrousdb.md](../../arquitetura/ferrousdb.md#ramificações), [interface/dashboard.md](../../interface/dashboard.md)

> As fases 0 a 5 estão construídas, com a avaliação pendente. A regra de [fases.md](../fases.md) pede os critérios de saída da fase anterior antes de começar a seguinte. A fase 6 começa assim por pedido do usuário, e a avaliação das anteriores continua pendente.

---

## 1. Objetivo e escopo

Ao final da Fase 6, o usuário vê onde o patrimônio está exposto e quanto falta para cada meta. A plataforma mede exposição, concentração, cobertura do FGC e liquidez, aplica cenários de estresse, calcula medidas do histórico, projeta o patrimônio com as premissas do usuário e permite testar um "e se" num cenário isolado, sem tocar nos dados reais.

### Componentes novos

1. **Domínio (`pfip-domain`, sem `f64`/`f32`):**
   - `risk.rs`: atributos de risco de cada posição (moeda de exposição, país, emissor, grupo do emissor, indexador, faixa de liquidez, cobertura do FGC, fator de estresse), derivados pelo tipo e ajustáveis por ativo (seção 2.1).
   - Exposição, concentração (maiores posições, cinco maiores, índice de concentração, maior emissor e instituição), cobertura do FGC e liquidez com calendário de vencimentos.
   - `stress.rs`: choques compostos por posição e a saída por classe, por posição e a alocação depois do choque.
   - `risk_history.rs`: volatilidade, maior queda, pior mês e meses negativos, a partir da série da TWR da fase 4.
   - `projection.rs` e `goal.rs`: projeção determinística mês a mês, marcos das metas, aporte necessário e independência financeira.
   - `simulation.rs`: simulação por sorteio, com gerador de números próprio e semente, sobre a mesma projeção (seção 2.10).
   - `rules/fgc.rs`: conjunto de regras do FGC com vigência, como dados no código com a fonte citada, no mesmo padrão do `TaxRuleSet` ([backend.md](../../arquitetura/backend.md)).
   - Condições dos alertas de risco: `concentration_limit`, `fgc_limit`, `reserve_shortfall` e `sharp_drop`.
2. **Migração `migrations/0007_phase6_risk_goals_scenarios.sql`** (`CURRENT_SCHEMA_VERSION = 7`):
   - Tabelas `goal`, `stress_scenario` e `scenario` (seção 3.1).
   - Coluna `asset.risk` (JSON) com os ajustes por ativo.
   - Tipos e assuntos novos de alerta no `CHECK` de `alert` (`MODIFY COLUMN`), com o índice único parcial recriado logo depois (FDB-18).
   - Rotina `risk_check`.
   - Os cinco cenários de estresse de exemplo (Q-62, seção 4).
   - Exportação lógica com 39 tabelas.
3. **Política (`policy_set`):** `assumptions` deixa de ser um objeto livre e ganha esquema (seção 2.9). Entra `risk_limits`, com tetos de concentração, reserva e queda acentuada, todos opcionais (seção 2.7).
4. **Cenários (`pfip-store`, `pfip-app`):** cópia isolada do banco, aberta como conexão própria; o parâmetro `scenario` nas capacidades (seção 2.11).
5. **13 ferramentas MCP novas (total: 74), todas no grupo `risk` de [servidor-mcp.md](../../ia/servidor-mcp.md#grupos-de-ferramentas):**
   - Risco: `exposure_get`, `concentration_get`, `liquidity_get`, `stress_test_run`, `risk_history_get` (L), `stress_scenario_upsert` (E).
   - Metas e projeções: `goal_list`, `projection_run` (L), `goal_upsert` (E).
   - Cenários: `scenario_list`, `scenario_diff` (L), `scenario_create` (E), `scenario_discard` (S).
6. **Prompt `risk_review`**, com os passos de [fluxos-de-trabalho.md](../../ia/fluxos-de-trabalho.md#revisão-de-risco).
7. **Rotina `risk_check`** (`pfip-scheduler`), diária, depois de `price_refresh`, que reconcilia os alertas de risco.
8. **API HTTP (`pfip-http`):** as 7 leituras do dashboard em `POST /api/v1/call/*` (50 no total), com 7 fixtures novos (39 no total). Áreas SSE `goals` e `risk`.
9. **Dashboard (`web/`):** telas **Risco** (`/risk`) e **Metas** (`/goals`); bloco **Próximos vencimentos** na Visão geral; menu com 15 itens (Q-80, seção 4).

### Fora do escopo

- Imposto estimado em `scenario_diff`: depende da apuração, que é da fase 7.
- Incorporar um cenário ao principal. Nunca acontece ([ferrousdb.md](../../arquitetura/ferrousdb.md#cenários-fase-6)).
- Operar cenários pelo dashboard. Na fase 6, eles existem só pelo MCP.
- Formulários de meta e de cenário de estresse no dashboard. As telas mostram e sugerem o pedido para a IA.
- Olhar dentro de fundos e ETFs (a carteira de cada fundo). O fundo é o emissor de si mesmo.
- Editar a agenda ou os limites de `risk_check` por ferramenta, como na fase 5.

---

## 2. Regras

### 2.1 Atributos de risco do ativo

Cada atributo vem do ajuste do ativo (`asset.risk`), quando existe, e senão da regra do tipo. `asset_upsert` aceita o campo `risk` com qualquer subconjunto destes atributos, e a resposta das ferramentas de risco diz quando um valor veio de ajuste.

| Atributo | Regra do tipo | Ajuste |
|---|---|---|
| Moeda de exposição | `bdr` → `USD`; `crypto` → `crypto`; demais → moeda do ativo | `exposure_currency` |
| País | `crypto`, `stablecoin` → sem país; `stock_foreign`, `etf_foreign`, `reit`, `bdr` → exterior sem país informado; `cash` → país da instituição da conta; demais → `BR` | `country` (duas letras) |
| Emissor | Renda fixa bancária e de crédito → `terms.issuer`; `treasury` → Tesouro Nacional; `stock_br` → raiz do código (`PETR4` → `PETR`); `cash`, `pension`, `fgts`, `trading_balance` → instituição da conta; fundos, ETFs, FIIs, Fiagros, BDRs, ativos no exterior, `stablecoin` → o próprio ativo; `crypto`, `real_estate`, `vehicle` → sem emissor | `issuer` |
| Grupo do emissor | O emissor. Serve ao FGC, que soma o conglomerado | `issuer_group` |
| Indexador | Renda fixa: `terms.indexer` (`CDI`, `CDI_PLUS`, `SELIC` → pós-fixado; `IPCA_PLUS` → inflação; `PRE` → prefixado); `treasury` pelo nome do título (Selic → pós; Prefixado → prefixado; IPCA+, Renda+, Educa+ → inflação); `cash` em real → pós-fixado; `cash` em outra moeda e `stablecoin` → câmbio; ações, ETFs de ações, FIIs, Fiagros, BDRs e exterior → renda variável; `crypto` → cripto; `real_estate`, `vehicle` → bens; `fund`, `etf_fixed_income_br`, `pension`, `fgts`, `trading_balance` → outros | `indexer` |
| Liquidez | `cash` → `immediate`; `bank_bond` → `immediate` com `terms.daily_liquidity = true`, senão `at_maturity`; `exempt_bond`, `corporate_bond` → `at_maturity`; `fund` → `month`; `pension`, `fgts` → `restricted`; `real_estate`, `vehicle` → `illiquid`; demais → `days` | `liquidity` |
| Coberto pelo FGC | `bank_bond` → sim; `exempt_bond` → sim quando `terms.product` é `lci`, `lca`, `lcd`, `lh` ou `li`, e não para `cri`, `cra`, `lig`, debêntures ou produto não informado; `cash` → sim quando a instituição da conta é `bank`; demais → não | `fgc_covered` |
| Fator de estresse | `stock_br`, `etf_br` → `equity_br`; `fii`, `fiagro` → `real_estate_funds`; `stock_foreign`, `etf_foreign`, `reit`, `bdr` → `equity_foreign`; `crypto` → `crypto`; `real_estate` → `property`; `treasury` prefixado e de inflação → `interest_rate`; demais → nenhum | `stress_factor` |

- Nomes de emissor e de grupo são comparados sem diferenciar maiúsculas e acentos, sem espaços nas pontas.
- `exempt_bond` sem `terms.product` e renda fixa sem `terms.issuer` entram numa lista `incomplete` da resposta, para a IA completar o cadastro.

### 2.2 Exposição

- `exposure_get` recebe a dimensão (`class`, `asset_kind`, `currency`, `country`, `institution`, `issuer`, `indexer`, `liquidity`) e o recorte (`total`, padrão, ou `investable`).
- Devolve valor e participação de cada categoria, em ordem decrescente de valor. Posição sem valor fica fora dos totais e aparece em `quality`, como nas demais leituras.
- As participações usam o mesmo arredondamento de `networth_get`: o valor é exato e só a exibição arredonda.

### 2.3 Concentração e FGC

- **Base:** a carteira investível, somando o mesmo ativo em todas as contas.
- **Medidas:**
  - as N maiores posições (padrão 10, máximo 50) com participação;
  - a soma das cinco maiores;
  - o índice de concentração: soma dos quadrados das participações, como fração (0 a 1);
  - o maior emissor e a maior instituição.
- **Limites da política:** cada teto de `risk_limits` (seção 2.7) vira uma lista de excessos, com a participação, o teto e o valor acima.
- **FGC:** usa o patrimônio total, porque a reserva também conta. Para cada grupo de emissor, a plataforma soma o valor das posições cobertas (principal e rendimento, pela avaliação do dia). Depois mostra quanto fica dentro do limite por grupo e quanto passa dele. A soma do que fica dentro é comparada com o teto global, só como informação: o teto vale para garantias pagas num período de quatro anos.
- **Regras do FGC** (`FgcRuleSet`, vigente desde 2017-12-22), verificadas em 2026-12-08 nas páginas [Sobre a garantia](https://www.fgc.org.br/en/sobre-garantia-fgc) e [Perguntas frequentes](https://www.fgc.org.br/en/faq) do FGC:
  - R$ 250.000,00 por CPF, por instituição ou conglomerado; os créditos no mesmo conglomerado são somados;
  - o valor coberto inclui o principal e os rendimentos até a decretação do regime especial;
  - teto de R$ 1.000.000,00 por CPF para garantias pagas em cada período de quatro anos; aplicações feitas até 2017-12-21 não entram nesse teto;
  - cobertos: depósitos à vista, poupança, CDB, RDB, LC, LI, LH, LCI e LCA, e a LCD, citada no material do FGC para corretoras de dezembro de 2025;
  - não cobertos: LIG, títulos públicos, CRI, fundos de investimento e instrumentos com cláusula de subordinação; CRA e debêntures não constam da lista de cobertos;
  - conta conjunta: o limite é dividido igualmente entre os titulares. A plataforma atende uma pessoa e não modela conta conjunta na fase 6.

### 2.4 Liquidez

- Patrimônio total por faixa (`immediate`, `days`, `month`, `at_maturity`, `restricted`, `illiquid`), com valor e participação.
- `available_immediate` e `available_5_business_days`, que é a soma de `immediate` e `days`.
- **Calendário de vencimentos:** as posições `at_maturity` com `terms.maturity_date`, somadas por mês, do mês corrente até o horizonte pedido (padrão 24 meses, máximo 120). Vencimento já passado entra no mês corrente, marcado como vencido. Título sem data vai para `incomplete`.
- **Reserva:** com `risk_limits.reserve` na política, a resposta compara a reserva pedida com `available_immediate` e mostra a falta. Sem reserva definida, o bloco diz que não há reserva na política.

### 2.5 Estresse

- Um cenário tem nome, choques, notas, a marca `builtin` e a marca `active`. `stress_scenario_upsert` cria ou altera; desativar tira o cenário da lista, sem apagar.
- **Choques:** `equity_br`, `real_estate_funds`, `equity_foreign`, `usd_brl`, `crypto` e `property`, em percentual (`"-30"` é −30%, nunca abaixo de −100); `interest_rate_pp`, em pontos percentuais da taxa.
- **Por posição**, com o valor em reais do dia:
  - fator de mercado: `depois = valor × (1 + choque do fator)`;
  - exposição ao dólar: multiplica também por `(1 + usd_brl)`. Um ativo no exterior sofre os dois choques;
  - juros, só em título marcado a mercado: `depois = valor × (1 − D × Δ)`, com `D` = dias úteis até o vencimento ÷ 252 e `Δ` = choque em fração. É uma aproximação de primeira ordem, sem convexidade, que trata o título como sem cupom. A resposta diz isso;
  - o valor depois do choque nunca fica abaixo de zero.
- **Títulos pela curva** não mudam de valor. A resposta informa `curve_rate_sensitive`, quanto do patrimônio é prefixado ou de inflação avaliado pela curva e sofreria o efeito numa venda antecipada.
- Exposição a outras moedas que não o dólar não recebe choque de câmbio e aparece em `not_shocked`.
- **Saída:**
  - patrimônio total e carteira investível antes e depois, com perda em reais e em percentual;
  - perda por classe;
  - as cinco posições que mais contribuem para a perda;
  - a alocação depois do choque, com a situação de cada classe diante da banda.
- `stress_test_run` roda um cenário cadastrado, choques avulsos ou, sem nenhum dos dois, todos os ativos.

### 2.6 Medidas históricas

- Vêm da série diária da TWR da carteira investível da fase 4, no período pedido (padrão `12m`, períodos de `performance_get`).
- **Medidas:**
  - **Volatilidade:** desvio padrão amostral dos retornos diários × √252, com a raiz calculada em decimal;
  - **Maior queda:** a maior perda do pico ao vale no índice da TWR, com as datas do pico e do vale;
  - **Pior mês:** o menor retorno de um mês civil completo;
  - **Meses negativos:** a proporção de meses completos com retorno negativo.
- Com menos de 60 retornos diários, volatilidade e maior queda saem como `insufficient_history`. Com menos de 6 meses completos, pior mês e meses negativos também.

### 2.7 Limites da política e alertas de risco

`policy_set` passa a aceitar `risk_limits`. Todos os campos são opcionais. A plataforma não traz valores: sem limite definido, não há alerta.

| Campo | Significado | Alerta (`attention`) | Chave de agrupamento |
|---|---|---|---|
| `max_asset_pct` | Teto da participação de um ativo na carteira investível | `concentration_limit` | `concentration_limit:asset:<id>` |
| `max_issuer_pct` | Teto por emissor | `concentration_limit` | `concentration_limit:issuer:<nome normalizado>` |
| `max_institution_pct` | Teto por instituição | `concentration_limit` | `concentration_limit:institution:<id>` |
| `reserve.amount` ou `reserve.months_of_expenses` | Reserva pedida, em reais ou em meses da despesa média recorrente de 12 meses | `reserve_shortfall` | `reserve_shortfall` |
| `sharp_drop.pct`, `sharp_drop.days` | Queda da TWR da carteira investível nos últimos `days` dias | `sharp_drop` | `sharp_drop` |
| — (regra do FGC) | Grupo de emissor com cobertos acima do limite | `fgc_limit` | `fgc_limit:issuer:<nome normalizado>` |

- `risk_check` roda todo dia às 20:25, depois de `price_refresh`, e reconcilia esses quatro tipos com a mesma função `reconcile` da fase 5.
- Título e texto sem valor em moeda; os valores ficam em `data`.
- Como nos demais tipos da fase 5 que não são desvio de alocação, um alerta de risco dispensado só reabre se a severidade subir. Os quatro tipos nascem `attention`, então um alerta dispensado fica dispensado até a condição cessar.
- Excesso exatamente igual ao teto não alerta.
- A reserva em meses sem fluxo de caixa registrado não é avaliada, e o resumo da execução diz por quê.

### 2.8 Metas

- `goal_upsert` cria ou altera uma meta:
  - `name`, `kind` (`amount` ou `financial_independence`), `target_amount` em reais de hoje (só em `amount`), `target_date` opcional, `priority`, `notes` e `status` (`active`, `achieved` ou `archived`);
  - `scope`: `net_worth`, `investable` ou `class:<código>`.
- **Acompanhamento:**
  - **Progresso:** valor atual do escopo ÷ valor da meta. O valor de uma classe é o valor dela na carteira investível;
  - **Data projetada:** o primeiro mês em que a projeção do escopo alcança a meta, em cada cenário de premissas;
  - **Aporte necessário:** o aporte mensal que alcança a meta na data desejada, no cenário base. O patrimônio projetado é linear no aporte, e por isso a resposta sai de duas projeções (aporte zero e aporte unitário), com o mesmo crescimento do aporte;
  - **Folga ou atraso:** meses entre a data projetada no cenário base e a desejada.
- **Independência financeira:** valor = despesa anual recorrente ÷ taxa de retirada. A despesa anual é 12 × a média mensal recorrente de até 12 meses de fluxo de caixa. Sem fluxo registrado, ou sem `withdrawal_rate`, o valor sai indisponível, com o motivo. Com menos de três meses, sai marcado como pouco confiável.
- Meta de escopo `net_worth` só tem data projetada quando a projeção inclui os bens (`include_goods`). Caso contrário, a data sai indisponível, com o motivo.

### 2.9 Projeção

Premissas em `assumptions`, todas em percentual ao ano, em termos reais:

| Campo | Obrigatório | Significado |
|---|---|---|
| `expected_real_return` | Sim | Retorno real esperado por classe (`{ "<código>": "6.0" }`), para toda classe com alvo maior que zero |
| `inflation` | Para a série nominal | Inflação anual esperada |
| `monthly_contribution` | Não | Aporte mensal, em reais. Sem ele, a média do aporte líquido dos últimos 12 meses |
| `contribution_growth` | Não | Crescimento real anual do aporte. Sem ele, zero |
| `withdrawal_rate` | Para independência financeira | Taxa de retirada anual |
| `goods_real_growth` | Para incluir bens | Valorização real anual de imóveis, veículos e FGTS |
| `scenarios` | Não | Cenários além do `base`, como `pessimistic` e `optimistic`. Cada um substitui só os campos que informa |

- A plataforma não traz valor de premissa. Sem `expected_real_return`, `projection_run` recusa com `assumptions_missing` e lista as classes que faltam.
- **Retorno da carteira:** a média dos retornos das classes ponderada pelos alvos da política vigente.
- **Mês a mês:**
  - taxa mensal `m = (1 + R)^(1/12) − 1`, em decimal;
  - patrimônio: `V_t = V_{t−1} × (1 + m) + C_t`, com o aporte no fim do mês;
  - aporte: `C_t = C × (1 + g)^⌊(t−1)/12⌋`.
- **Série nominal:** `V_t × (1 + π)^(t/12)`.
- **Ponto de partida:** a carteira investível de `as_of`. Com `include_goods`, os bens entram com a valorização de `goods_real_growth`.
- **Entrada:** `{ months?: 1..1200 (padrão 360), granularity?: "month"|"year" (padrão "year"), include_goods?, assumptions? }`. `assumptions` substitui a política só nesta chamada, para comparar propostas sem gravar.
- **Saída:**
  - por cenário: patrimônio real e nominal, total aportado e total rendido em cada ponto, e o marco de cada meta ativa;
  - as premissas usadas, de onde veio cada uma (política, entrada ou padrão calculado) e os avisos.
- Arredondamento para centavos só na saída, meio para o par, como nos demais cálculos.

### 2.10 Simulação por sorteio

Incluída na fase 6 por decisão do usuário (2026-12-08). Em vez de um retorno fixo, sorteia o retorno de cada classe a cada ano e devolve a faixa de resultados.

- **Premissa nova:** `expected_volatility`, o desvio padrão anual do retorno real por classe (`{ "<código>": "15.0" }`), para toda classe com alvo maior que zero. Sem ela, a simulação recusa com `assumptions_missing`. A plataforma não traz valor.
- **Sorteio:**
  - a cada ano de cada simulação, o retorno real de cada classe sai de uma normal com a média de `expected_real_return` e o desvio de `expected_volatility`, limitado a −100%;
  - as classes são sorteadas de forma independente, sem correlação, e a resposta diz isso;
  - o retorno da carteira no ano é a média ponderada pelos alvos, com a carteira reequilibrada uma vez por ano;
  - dentro do ano, o patrimônio segue a regra da seção 2.9, com a taxa mensal do ano sorteado.
- **Números aleatórios:** gerador SplitMix64 escrito no código e transformação de Box-Muller em decimal. Com a mesma semente e as mesmas premissas, o resultado é o mesmo. A semente padrão é 1, e a resposta a informa.
- **Entrada:** `simulation: { runs?: 100..10000 (padrão 1000), seed? }` em `projection_run`. Sem `simulation`, só a projeção determinística.
- **Saída:**
  - os percentis 10, 50 e 90 do patrimônio real em cada ponto da série;
  - para cada meta ativa com data desejada, a proporção de simulações que a alcançam até a data;
  - para cada meta, a data mediana em que ela é alcançada, ou nenhuma quando menos da metade a alcança no horizonte.
- Os percentis usam a posição `⌈p × n⌉` na lista ordenada, sem interpolação.
- A simulação usa só o cenário `base` das premissas.

### 2.11 Cenários ("e se")

- `scenario_create` grava a linha em `scenario` e cria a cópia isolada do banco, criptografada com a mesma chave. Ficam no máximo 5 cenários abertos.
- **Parâmetro `scenario` (id):** leituras e escritas operam na cópia, com validação, reprocessamento e auditoria dentro da própria cópia. Toda resposta feita num cenário traz `scenario: { id, name }`.
- **Não aceitam `scenario`:**
  - as ferramentas `scenario_*`;
  - `routine_*` e `alert_*`, porque alertas e rotinas vivem só no principal;
  - a coleta de cotações;
  - pontos de restauração e backup;
  - tokens e sessões.
- **`scenario_diff`** compara o cenário com o principal em termos de domínio:
  - patrimônio total e investível;
  - alocação por classe, com a situação diante da banda;
  - posições que mudaram, com quantidade e valor;
  - lançamentos criados ou anulados desde a criação, no máximo 50 na resposta, com a contagem total;
  - a política, quando a versão difere;
  - a data projetada de cada meta no cenário base, quando há premissas.
- **`scenario_discard`** (S, com `confirm` e `reason`) marca `discarded_at` e tira a cópia de uso. A cópia fica guardada por 30 dias, e nesse prazo `audit_undo` a reabre. Depois a rotina `backup` a apaga, no mesmo passo que poda os backups antigos.
- Desfazer `scenario_create` descarta o cenário.
- As cópias ficam em `data/scenarios/` e não entram no backup diário.
- **FerrousDB:** as ramificações do FerrousDB trocam o banco ativo (`branch_switch`) e não abrem uma ramificação como conexão ao lado do principal em uso. Em banco criptografado, `branch_switch` e `branch_diff` ainda falham na 0.1.0 (FDB-13). Confirmado por um teste mínimo em `pfip-store` em 2026-12-08, o limite segue a regra de [AGENTS.md](../../../AGENTS.md#ferrousdb):
  - issue [#12](https://github.com/cleissonbarbosa/ferrousDB/issues/12) no FerrousDB: abrir uma ramificação como conexão própria;
  - item FDB-19 na lista de [ferrousdb.md](../../arquitetura/ferrousdb.md#lista-de-evolução);
  - o contorno fica só em `pfip-store`, com `save_copy` e `open_encrypted`, que são documentados, e o comentário `FERROUSDB(FDB-19)`.

  A comparação já é feita em termos de domínio e não depende de `branch_diff`.

---

## 3. Contratos

### 3.1 SQL

```sql
CREATE TABLE goal (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('amount', 'financial_independence')),
  scope TEXT NOT NULL,
  target_amount TEXT,
  currency TEXT NOT NULL DEFAULT 'BRL',
  target_date TEXT,
  priority INTEGER NOT NULL DEFAULT 0,
  params TEXT NOT NULL DEFAULT '{}',
  notes TEXT,
  status TEXT NOT NULL CHECK (status IN ('active', 'achieved', 'archived')),
  created_by TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);

CREATE TABLE stress_scenario (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  shocks TEXT NOT NULL,
  notes TEXT,
  builtin BOOLEAN NOT NULL DEFAULT FALSE,
  active BOOLEAN NOT NULL DEFAULT TRUE,
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX idx_stress_scenario_name ON stress_scenario (name);

CREATE TABLE scenario (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  storage TEXT NOT NULL,
  base_at TEXT NOT NULL,
  notes TEXT,
  created_by TEXT NOT NULL, created_at TEXT NOT NULL,
  discarded_at TEXT, discard_reason TEXT
);

ALTER TABLE asset ADD COLUMN risk TEXT NOT NULL DEFAULT '{}';

ALTER TABLE alert
  MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN (
    'allocation_drift', 'stale_valuation', 'missing_price', 'maturity',
    'month_close', 'routine_failed', 'integrity',
    'concentration_limit', 'fgc_limit', 'reserve_shortfall', 'sharp_drop'
  )),
  MODIFY COLUMN subject_kind TEXT NOT NULL CHECK (subject_kind IN (
    'account', 'asset', 'position', 'class', 'month', 'routine', 'system',
    'issuer', 'institution', 'portfolio'
  ));
```

- `scenario.storage` guarda o nome do arquivo da cópia, relativo a `data/scenarios/`, nunca um caminho absoluto. Substitui a coluna `branch` de [banco-de-dados.md](../../arquitetura/banco-de-dados.md#memória-e-operação), que é atualizado.
- O `ALTER TABLE` em `asset` recria logo depois o índice único (`kind`, `symbol`), e o de `alert` recria `idx_alert_live_group`, por causa do FDB-18. O `MODIFY COLUMN` também apaga a marca de único, conferido em `phase6_store_integration.rs` e comentado na [issue #9](https://github.com/cleissonbarbosa/FerrousDB/issues/9#issuecomment-7538064538).

### 3.2 Ferramentas

- **`exposure_get`** (L, `risk`): `{ dimension, scope?, as_of?, scenario? }` → `{ dimension, scope, total, items: [{ key, label, value, share_pct, adjusted }], incomplete, quality }`.
- **`concentration_get`** (L, `risk`): `{ top?, as_of?, scenario? }` → `{ investable_total, top_positions, top5_share_pct, concentration_index, largest_issuer, largest_institution, limit_breaches, fgc: { rule_set, groups: [{ issuer_group, covered, within_limit, above_limit }], within_limit_total, global_cap, above_global_cap }, incomplete, quality }`.
- **`liquidity_get`** (L, `risk`): `{ horizon_months?, as_of?, scenario? }` → `{ total, buckets, available_immediate, available_5_business_days, reserve, maturities: [{ month, amount, items }], incomplete, quality }`.
- **`stress_test_run`** (L, `risk`): `{ stress_scenario_id? | shocks?, as_of?, scenario? }` → `{ results: [{ stress_scenario, shocks, total, investable, loss_by_class, top_contributors, allocation_after, curve_rate_sensitive, not_shocked, approximations }], quality }`.
- **`stress_scenario_upsert`** (E, `risk`): `{ id?, name, shocks, notes?, active? }` → o cenário. Auditado e desfeito por `audit_undo`.
- **`risk_history_get`** (L, `risk`): `{ period?, scenario? }` → `{ period, daily_returns, volatility_pct, max_drawdown: { pct, peak_date, trough_date }, worst_month, negative_months_pct, insufficient }`.
- **`goal_list`** (L, `risk`): `{ status?, as_of?, scenario? }` → `{ items: [{ goal, current, target, progress_pct, projected: { <cenário>: data | null }, required_monthly_contribution, slack_months, warnings }], assumptions_used }`.
- **`goal_upsert`** (E, `risk`): os campos da seção 2.8 → a meta. Auditado e desfeito.
- **`projection_run`** (L, `risk`): entrada e saída das seções 2.9 e 2.10.
- **`scenario_create`** (E, `risk`): `{ name, notes? }` → `{ scenario }`.
- **`scenario_list`** (L, `risk`): `{ include_discarded? }` → `{ items: [{ id, name, notes, base_at, created_at, discarded_at? }] }`.
- **`scenario_diff`** (L, `risk`): `{ scenario, as_of? }` → as partes da seção 2.11.
- **`scenario_discard`** (S, `risk`): `{ scenario, confirm, reason }` → `{ scenario }`.
- **`policy_set`**: `rules.assumptions` com o esquema da seção 2.9 e `rules.risk_limits` com o da 2.7. A política sem esses campos continua válida.
- **`asset_upsert`**: aceita `risk`, com os ajustes da seção 2.1.
- **`overview_get`**: ganha `next_maturities` (até 5 títulos nos próximos 6 meses).
- O perfil `unattended` pode ler tudo e não pode criar nem descartar cenário.

### 3.3 HTTP e eventos

- Ficam liberadas na API `exposure_get`, `concentration_get`, `liquidity_get`, `stress_test_run`, `risk_history_get`, `goal_list` e `projection_run`, com um fixture cada.
- `goal` dispara a área `goals`, e `stress_scenario` dispara a área `risk`. `scenario` e as cópias não disparam evento.

### 3.4 Telas

- **Risco (`/risk`):**
  - **Exposição:** seletor de dimensão e recorte, barras horizontais e tabela.
  - **Concentração:** maiores posições, cinco maiores, índice e excessos.
  - **FGC:** por grupo de emissor, o que está dentro e acima do limite.
  - **Liquidez:** faixas, a reserva e o calendário de vencimentos.
  - **Estresse:** uma linha por cenário ativo, com a perda e as posições que mais pesam.
  - **Histórico:** volatilidade, maior queda e pior mês, ou "histórico insuficiente".
  - O modo discreto esconde os valores e deixa os percentuais.
- **Metas (`/goals`):**
  - Tabela de metas com progresso, data projetada por cenário, aporte necessário e folga.
  - Gráfico da projeção em SVG próprio ([ADR 0016](../../adr/0016-graficos-em-svg-proprio.md)), uma linha por cenário, com as premissas à vista.
  - Com `expected_volatility` na política, a faixa entre os percentis 10 e 90 da simulação e a proporção de simulações que alcança cada meta.
  - Sem premissas, a tela explica o que falta e sugere o pedido para a IA.
- **Visão geral:** gráfico de liquidez por prazo com disponibilidade imediata e em até cinco dias úteis de `liquidity_get` e bloco **Próximos vencimentos**, que vem de `overview_get.next_maturities`.
- **Alertas:** o assunto `issuer` leva a Risco; `reserve_shortfall` e `sharp_drop` também.
- **Menu:** Risco e Metas entram conforme a decisão de Q-80.

### 3.5 Prompt `risk_review`

Segue os passos de [fluxos-de-trabalho.md](../../ia/fluxos-de-trabalho.md#revisão-de-risco): exposição, concentração e limites, liquidez e reserva, estresse, histórico e relatório (`report_create`, tipo `risk_review`).

- Pede à IA que destaque o que passou de um limite e o que mudou desde a última revisão, lida com `report_list`.
- Pede também os percentuais dos cenários de exemplo, quando estiverem vazios.
- A plataforma não sugere ação; a IA mostra os números e a pessoa decide.

---

## 4. Decisões pedidas ao usuário

| Item | Proposta | Situação |
|---|---|---|
| Q-60: FGC | Regras da seção 2.3, verificadas em 2026-12-08 no site do FGC | **Aprovada** com a especificação (2026-12-08) |
| Q-62: choques dos exemplos | Os cinco exemplos de [risco.md](../../dominio/risco.md#cenários) entram sem percentuais. A revisão de risco pede os números ao usuário, e até lá `stress_test_run` diz que o cenário está vazio | **Decidida** (2026-12-08) |
| Q-80: menu | 15 itens em três grupos com título, sem recolher: **Patrimônio** (Visão geral, Contas, Posições, Lançamentos, Rentabilidade, Proventos), **Planejamento** (Alocação, Fluxo de caixa, Risco, Metas) e **Operação** (Importações, Relatórios, Alertas, Auditoria, Sistema) | **Decidida** (2026-12-08) |
| Simulação por sorteio | Proposta: fora da fase 6 | **Decidida** (2026-12-08): entra na fase 6, seção 2.10 |
| Cenários abertos | No máximo 5, com a cópia descartada guardada por 30 dias | **Aprovada** com a especificação (2026-12-08) |
| Reserva | O alerta compara a reserva com a liquidez imediata; `liquidity_get` mostra também o disponível em 5 dias úteis | **Aprovada** com a especificação (2026-12-08) |
| Juros no estresse | Aproximação de primeira ordem pelo prazo (seção 2.5), sem guardar a taxa do Tesouro | **Aprovada** com a especificação (2026-12-08) |

---

## 5. Critérios de pronto

- **Casos conferidos à mão antes do código:**
  - a regra de cada atributo da seção 2.1, tipo a tipo, e o ajuste por ativo;
  - exposição por dimensão, índice de concentração e cinco maiores;
  - FGC com um grupo abaixo, um igual e um acima do limite, e dois emissores do mesmo conglomerado;
  - liquidez com vencimento no mês, vencido e sem data;
  - estresse composto (exterior com bolsa e dólar), juros num prefixado, título pela curva, piso em zero;
  - volatilidade e maior queda numa série curta escrita à mão, e as fronteiras de 60 retornos e 6 meses;
  - projeção de 12 meses com aporte, com crescimento do aporte e com inflação; aporte necessário; independência financeira;
  - o gerador de números com semente conhecida, a normal com média e desvio conferidos numa amostra grande, e os percentis numa lista curta;
  - cada teto de `risk_limits` com excesso igual e acima.
- **Propriedades:**
  - a soma das categorias de cada dimensão é igual ao total;
  - o índice de concentração fica entre 0 e 1;
  - aumentar o aporte nunca atrasa a data projetada;
  - a mesma semente dá a mesma simulação, e volatilidade zero dá a projeção determinística.
- **Cenários:**
  - teste de que uma escrita no cenário não aparece no principal;
  - teste de que o descarte desfeito reabre a cópia;
  - teste mínimo do limite das ramificações do FerrousDB, com a issue aberta.
- **Contratos:** ferramentas no retrato do catálogo MCP (74), OpenAPI e fixtures (39) atualizados, fixtures decodificados no frontend.
- **Verificações:** `cargo fmt`, `clippy -D warnings`, testes do workspace e do frontend, `cargo audit` e `check-docs` limpos; cobertura de linhas acima de 80%.
- **Documentos atualizados:** [risco.md](../../dominio/risco.md) (atributos, FGC, reserva), [projecoes-e-fluxo-de-caixa.md](../../dominio/projecoes-e-fluxo-de-caixa.md) (fórmulas), [ferramentas.md](../../ia/ferramentas.md), [banco-de-dados.md](../../arquitetura/banco-de-dados.md), [ferrousdb.md](../../arquitetura/ferrousdb.md), [dashboard.md](../../interface/dashboard.md), o glossário e as questões resolvidas.
- **Critérios de saída de [fases.md](../fases.md),** demonstrados pelo usuário com o banco real:
  1. a primeira revisão de risco foi feita e gravada;
  2. ao menos uma meta tem data projetada;
  3. um cenário foi criado, comparado com o real e descartado.
