# Catálogo de ferramentas

Lista de todas as ferramentas MCP da plataforma no estado final. Cada uma corresponde a uma capacidade do backend. As convenções de nome, entrada, saída e erro estão em [servidor-mcp.md](servidor-mcp.md).

Os esquemas completos de entrada e saída de cada ferramenta são escritos na especificação da fase em que ela entra. Este catálogo define o que existe, o que cada uma faz e em que fase aparece; as mais importantes estão detalhadas no fim.

São 84 ferramentas ao fim da fase 9. A fase 9 acrescenta `pluggy_investment_link`, da correção de 2026-12-10 ([fase 9, seção 2.12](../roadmap/especificacoes/fase-9-open-finance.md#212-investimentos-sem-ativo)), e estende as das conexões, das rotinas, dos alertas e da importação.

**Nível:** L = leitura, E = escrita reversível, S = escrita sensível (exige `confirm` e `reason`).
**Fase:** a fase do [roadmap](../roadmap/fases.md) em que a ferramenta entra.

## Contexto

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `overview_get` | L | 0 | Resumo do estado: patrimônio, data dos dados, alertas abertos, lotes pendentes. Primeira chamada de uma conversa |
| `data_quality_get` | L | 1 | Lista o que está faltando ou velho: posições sem valor, saldos desatualizados, contas com histórico incompleto, ajustes sem explicação |
| `schema_get` | L | 0 | Tabelas e colunas disponíveis para consulta, com descrição. Desde a fase 1, `database_file_only: true` consulta apenas o arquivo atual, com tamanho em MB e caminho absoluto (perfil `full`) |
| `sql_query` | L | 0 | Executa uma consulta SQL somente de leitura, com teto de linhas. Para perguntas que nenhuma outra ferramenta responde |
| `search_text` | L | 2 | Busca textual em documentos, relatórios, decisões e observações |

## Cadastro

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `institution_list` | L | 0 | Lista as instituições |
| `institution_upsert` | E | 0 | Cria ou atualiza uma instituição |
| `account_list` | L | 0 | Lista as contas, com modo, jurisdição e data da última atualização |
| `account_upsert` | E | 0 | Cria ou atualiza uma conta. Desde a fase 8, valida `external_refs.wallet` e `external_refs.coinbase` ([contas-e-instituicoes.md](../dominio/contas-e-instituicoes.md#carteira-de-autocustódia)), e desde a fase 9, `external_refs.pluggy`, a ligação com um item do Meu Pluggy ([contas-e-instituicoes.md](../dominio/contas-e-instituicoes.md#open-finance-pelo-meu-pluggy)) |
| `asset_search` | L | 0 | Procura ativos por código, nome ou identificador |
| `asset_get` | L | 0 | Detalhe de um ativo: tipo, termos, classe, fonte de cotação |
| `asset_upsert` | E | 0 | Cria ou atualiza um ativo. Desde a fase 6, `risk` grava os ajustes dos [atributos de risco](../dominio/risco.md#atributos-de-risco-de-cada-ativo). Desde a fase 8, valida o contrato por rede em `identifiers.chains` ([classes-de-ativos.md](../dominio/classes-de-ativos.md#criptoativos)) |
| `allocation_class_list` | L | 1 | Lista as classes de alocação e os tipos de ativo em cada uma |
| `allocation_class_upsert` | E | 1 | Cria ou atualiza uma classe e seus tipos padrão |

## Lançamentos e valores

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `entry_list` | L | 0 | Lista lançamentos, com filtro por conta, ativo, tipo e período |
| `entry_record` | E | 0 | Registra um ou mais lançamentos numa só operação: ou todos entram, ou nenhum |
| `entry_update` | E | 0 | Corrige campos de um lançamento. O valor anterior fica na auditoria |
| `entry_void` | S | 0 | Anula um lançamento, com motivo |
| `valuation_record` | E | 0 | Registra o valor declarado de uma posição numa data |
| `valuation_list` | L | 0 | Histórico de valores declarados de uma posição |

## Patrimônio

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `networth_get` | L | 0 | Patrimônio total e carteira investível, cada um com a sua qualidade, a variação no dia, no mês e no ano, e a quebra por classe, conta, instituição, moeda ou tipo |
| `position_list` | L | 0 | Posições, com quantidade, custo, valor, ganho não realizado e data do dado. Escopo investível e ordenação por valor são opcionais |
| `networth_history` | L | 1 | Série do patrimônio no tempo, por dia, mês ou ano, com datas explícitas ou período predefinido |
| `networth_change_get` | L | 4 | Decompõe a variação entre duas datas: aportes, resultado, câmbio, reavaliação |
| `performance_get` | L | 4 | Rentabilidade por período e recorte, comparada com referências |
| `income_get` | L | 4 | Proventos por período, ativo e classe, com rendimento sobre custo e sobre valor |

## Dados de mercado

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `price_get` | L | 1 | Cotação de um ativo numa data ou série num período |
| `price_record` | E | 1 | Registra uma cotação manualmente |
| `price_refresh` | E | 1 | Busca cotações, câmbio e índices nas fontes externas. A PTAX vem dos 10 dias até `as_of`, ou desde `fx_from`, para um lote com lançamentos em dólar mais antigos |
| `price_history_import` | E | 4 | Lê o arquivo anual de cotações da B3, grava as cotações antigas dos ativos do catálogo e refaz os retratos do período |
| `index_get` | L | 1 | Valor ou acumulado de um índice (CDI, Selic, meta Selic, IPCA, IGP-M, Ibovespa, índice dos EUA `US_EQUITY`) num período |
| `fx_get` | L | 1 | PTAX numa data ou série |

## Documentos e importação

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `document_register` | E | 2 | Guarda um arquivo original, por caminho ou por conteúdo, e devolve seu identificador |
| `document_list` | L | 2 | Lista documentos guardados, por conta e período |
| `import_run` | E | 2 | Aplica um importador a um documento e cria um lote em conferência |
| `import_batch_create` | E | 2 | Abre um lote vazio, para lançamentos lidos pela IA |
| `import_batch_add_entries` | E | 2 | Acrescenta lançamentos propostos a um lote, corrige ativos novos e responde aos bloqueios que pedem uma informação do usuário (`answers`). Com `companion_batch_ids`, valida o lote junto com os outros lotes do grupo |
| `import_batch_get` | L | 2 | Mostra o lote: lançamentos, resultado da validação, duplicatas, conferência com o documento |
| `import_batch_list` | L | 2 | Lista lotes por situação |
| `import_batch_commit` | E | 2 | Confirma o lote, ou vários lotes juntos com `companion_batch_ids`: os lançamentos entram no registro e o mapeamento de instituições guarda a conta de cada instituição do lote. Num lote do Open Finance, o mapa de investimentos guarda o ativo de cada investimento |
| `import_batch_discard` | S | 2 | Descarta um lote em conferência |

## Alocação e decisões

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `policy_get` | L | 3 | A política ativa ou a que valia numa data |
| `policy_set` | S | 3 | Grava uma versão nova da política |
| `allocation_get` | L | 3 | Alocação atual, alvo, desvio e situação de cada classe |
| `contribution_simulate` | L | 3 | Distribui um aporte entre as classes para reduzir o desvio, sem vender |
| `rebalance_simulate` | L | 3 | Calcula vendas e compras por classe para voltar ao alvo, com imposto estimado |
| `cashflow_record` | E | 3 | Registra receita e despesa de um mês |
| `cashflow_get` | L | 3 | Fluxo de caixa, taxa de poupança, aporte líquido e renda passiva por mês |
| `decision_record` | E | 3 | Grava uma entrada no diário: contexto, recomendação, decisão e motivo |
| `decision_list` | L | 3 | Consulta o diário de decisões |
| `report_create` | E | 3 | Grava um relatório |
| `report_list` | L | 3 | Lista relatórios por tipo e período |
| `report_get` | L | 3 | Lê um relatório |

## Rotinas e alertas

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `alert_list` | L | 5 | Alertas por situação, severidade e tipo, com a contagem por severidade. Desde a fase 9, inclui `connection_attention` |
| `alert_ack` | E | 5 | Marca um alerta como visto ou o dispensa |
| `routine_list` | L | 5 | Rotinas, agenda, última e próxima execução, resultado, erro e desde quando falham. Desde a fase 9, inclui `pluggy_sync` |
| `routine_run` | E | 5 | Executa uma rotina agora, inclusive `pluggy_sync` |

## Conexões

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `wallet_balance_get` | L | 8 | Conferência na rede por conta e ativo: quantidade na rede, na Coinbase ou na instituição do Open Finance e no registro, diferença, situação e quantidades por rede. Por padrão, a última leitura gravada pelas rotinas; com `refresh`, lê o provedor agora, sem gravar e sem mexer em alerta |
| `connection_list` | L | 8 | As conexões da carteira, da Coinbase e do Open Finance: se estão configuradas, redes e provedores, permissões da chave, credencial do Meu Pluggy e situação de cada item, investimentos sem ativo, confirmação automática, última execução e alertas abertos. Nunca mostra segredo, endereço nem identificador do item |
| `pluggy_investment_link` | E | 9 | Liga investimentos do Open Finance a ativos do catálogo, no mapa de investimentos, sem lote. A leitura seguinte de `pluggy_sync` confere esses ativos e completa os dados deles com os da instituição |

As três ficam no grupo `connections`. A gravação das leituras e os alertas são das rotinas `wallet_sync`, `coinbase_sync` e `pluggy_sync` ([rotinas.md](rotinas.md)).

## Risco, metas e projeções

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `exposure_get` | L | 6 | Distribuição do patrimônio por uma dimensão: classe, tipo, moeda, país, instituição, emissor, indexador, liquidez |
| `concentration_get` | L | 6 | Maiores posições, índice de concentração, cobertura do FGC, excessos sobre os tetos da política |
| `liquidity_get` | L | 6 | Patrimônio por faixa de liquidez, reserva e calendário de vencimentos |
| `stress_test_run` | L | 6 | Aplica um cenário de estresse, choques avulsos ou todos os cenários ativos, e mostra o efeito |
| `stress_scenario_upsert` | E | 6 | Cria ou altera um cenário de estresse |
| `risk_history_get` | L | 6 | Volatilidade, maior queda, pior mês e meses negativos, calculados do histórico |
| `goal_list` | L | 6 | Metas, com progresso, data projetada, aporte necessário e folga |
| `goal_upsert` | E | 6 | Cria ou atualiza uma meta |
| `projection_run` | L | 6 | Projeta o patrimônio pelas premissas da política ou por premissas informadas, com simulação por sorteio opcional |
| `scenario_create` | E | 6 | Cria um cenário: cópia isolada dos dados para testar hipóteses |
| `scenario_list` | L | 6 | Lista os cenários abertos |
| `scenario_diff` | L | 6 | Mostra o que o cenário difere dos dados reais |
| `scenario_discard` | S | 6 | Descarta um cenário. A cópia fica guardada por 30 dias |

Todas ficam no grupo `risk`. Leituras e escritas aceitam o parâmetro `scenario`, salvo as exceções de [`scenario_create`](#scenario_create).

## Impostos

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `tax_month_get` | L | 7 | Apuração de um mês por categoria, com isenções, prejuízo compensado e saldos |
| `tax_darf_list` | L | 7 | DARFs devidos e pagos, com código, valor e vencimento |
| `tax_payment_record` | E | 7 | Registra o pagamento de um DARF |
| `tax_carryforward_set` | E | 7 | Informa o prejuízo a compensar de uma categoria no início de um período |
| `tax_estimate` | L | 7 | Estima o imposto de uma venda hipotética |
| `tax_year_get` | L | 7 | Dados do ano organizados nos blocos da declaração |
| `tax_rules_get` | L | 7 | As regras em vigor numa data, com a fonte |

Todas ficam no grupo `tax` e aceitam o parâmetro `scenario`. Toda resposta de apuração traz `needs_review`, `review_reasons` e o aviso fixo `disclaimer`: é apoio à apuração, não substitui a conferência. As regras estão em [impostos.md](../dominio/impostos.md).

## Auditoria

| Ferramenta | Nível | Fase | O que faz |
|---|---|---|---|
| `audit_list` | L | 0 | Trilha de auditoria, por autor, capacidade e período |
| `audit_undo` | S | 0 | Desfaz uma operação pela sua inversa |
| `restore_point_create` | E | 0 | Cria um ponto de restauração do banco |
| `restore_point_list` | L | 0 | Lista os pontos de restauração |

Restaurar um ponto de restauração não é ferramenta: é feito pela linha de comando.

## Ferramentas em detalhe

### `overview_get`

Sem parâmetros. Devolve, em resposta curta:

```json
{
  "net_worth": { "amount": "0.00", "currency": "BRL" },
  "investable": { "amount": "0.00", "currency": "BRL" },
  "change_30d_pct": "0.00",
  "accounts": { "active": 15, "stale": 2 },
  "allocation": { "classes_out_of_band": 1 },
  "pending": {
    "import_batches": 1,
    "alerts": { "urgent": 0, "attention": 3, "info": 0, "total": 3 },
    "alerts_total": 3,
    "darfs_due": 0
  },
  "last_routines": { "price_refresh": "2026-12-07", "daily_snapshot": "2026-12-07" },
  "policy": { "version": 3, "effective_from": "2026-06-01" },
  "next_maturities": [
    { "account_id": 3, "asset_id": 8, "asset_name": "CDB Exemplo 2027", "maturity_date": "2027-05-10", "value_brl": "1000.00", "matured": false }
  ],
  "quality": { "as_of": "2026-12-07", "oldest_data": "2026-11-20", "stale": [], "missing": [], "incomplete_history": [] }
}
```

`next_maturities`, desde a fase 6, traz até cinco títulos que vencem nos próximos seis meses, do mais próximo ao mais distante, como no calendário de [`liquidity_get`](#risco-metas-e-projeções).

A descrição orienta o modelo a chamá-la no início de toda conversa e a mencionar pendências antes de responder ao que foi pedido.

`pending.alerts` conta os alertas `open` por severidade, desde a fase 5. `pending.alerts_total` repete o total, para quem lia o número único das fases anteriores.

### `entry_record`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `entries` | Lista | Um ou mais lançamentos, com os campos de [dominio/lancamentos.md](../dominio/lancamentos.md) |
| `dry_run` | Booleano | Só valida |
| `idempotency_key` | Texto | Evita duplicar em caso de repetição |

Todos os lançamentos são validados e gravados numa única transação. Se um falha, nenhum entra, e a resposta aponta qual falhou e por quê.

A resposta traz os identificadores criados e o efeito sobre as posições: quantidade e preço médio antes e depois.

Para muitos lançamentos vindos de um documento, o caminho é o lote de importação, e não esta ferramenta.

### `networth_get`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `as_of` | Data | Data de referência |
| `group_by` | Enumeração | `class`, `account`, `institution`, `currency`, `kind` |
| `scope` | Enumeração | `total` ou `investable`. Define a quebra e o denominador dos percentuais |

Devolve sempre os dois totais, a variação do patrimônio e a quebra pedida. Cada total e cada grupo trazem o próprio bloco de qualidade, para que nenhuma tela precise cruzar listas para saber a situação de uma parte.

| Campo | Conteúdo |
|---|---|
| `net_worth`, `investable` | Valor e bloco `quality` de cada total |
| `changes` | Variação do patrimônio total no dia, no mês e no ano. Cada item traz `period` (`day`, `month`, `year`), `from` (data do retrato de partida), `amount` e `pct`. Os períodos estão em [dominio/calculos.md](../dominio/calculos.md#evolução-do-patrimônio) |
| `groups` | Um item por grupo, em ordem decrescente de valor: identificador, nome, `amount`, `pct` sobre o escopo e bloco `quality` do grupo |

Na quebra por conta, toda conta ativa aparece, mesmo sem valor. Um grupo sem valor vem com `amount` e `pct` nulos e aparece em `quality.missing` do grupo e de cada total que deixou de compor. Sem retrato na data de partida, a variação daquele período vem com `amount` e `pct` nulos. Os retratos diários começam na fase 1; na fase 0, as variações vêm sempre nulas.

### `sql_query`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `sql` | Texto | Uma consulta `SELECT` ou `WITH` |
| `max_rows` | Inteiro | Teto de linhas. Padrão de 100, máximo de 500 |

Roda numa conexão do banco aberta em modo somente leitura. Qualquer tentativa de escrita é recusada pelo próprio FerrousDB, não por uma verificação da aplicação.

Valores monetários ficam gravados como texto decimal. Para ordenar e filtrar em SQL, as tabelas trazem colunas auxiliares com sufixo `_approx`, em ponto flutuante. A descrição avisa o modelo de que essas colunas servem para ordenar e filtrar, e que totais exatos vêm das ferramentas específicas. Ver [arquitetura/banco-de-dados.md](../arquitetura/banco-de-dados.md).

### Lote de importação

A sequência normal:

1. `document_register` guarda o arquivo.
2. `import_run`, quando há importador para o formato, ou `import_batch_create` seguido de `import_batch_add_entries`, quando a IA leu o documento.
3. `import_batch_get` mostra a validação. A IA corrige o que for preciso, com novas chamadas a `import_batch_add_entries` ou retirando lançamentos do lote.
4. `import_batch_commit` confirma. Lotes que dependem uns dos outros, como as planilhas de Negociação e de Movimentação do mesmo período, são confirmados juntos: `batch_id` recebe um deles e `companion_batch_ids` recebe os demais. A validação olha o grupo inteiro, em ordem de data, e a confirmação grava tudo ou nada, com um só registro de auditoria.

Os bloqueios de um lote validado com os seus companheiros são vistos e respondidos por `import_batch_add_entries` com a mesma lista `companion_batch_ids`. Uma chamada só com `batch_id` e `companion_batch_ids` valida o lote em conjunto e grava os bloqueios do grupo, que `import_batch_get` mostra com `entry_id`. Com `answers`, a validação conjunta vem antes da conferência das respostas.

Quando o documento traz várias instituições, `import_run` recebe `institution_map`, de nome de instituição para conta. O mapeamento usado em cada lançamento confirmado fica salvo e vale para as importações seguintes. Os avisos `unmapped_institution` e `skipped_line` dizem quais linhas ficaram sem conta e quais o importador deixou de fora. O aviso `uncertain_asset_kind` aponta ativo novo com a classe deduzida só pelo código: a IA confirma ou corrige a classe em `new_assets` de `import_batch_add_entries`, perguntando ao usuário quando não souber. O aviso `missing_coingecko_id` aponta criptoativo novo sem o identificador da CoinGecko, sem o qual a posição fica sem cotação: a IA confere o identificador com o usuário e reenvia o ativo em `new_assets`, com `identifiers.coingecko_id`. O bloqueio `missing_fx_rate` diz a chamada de `price_refresh`, com `fx_from`, que traz a PTAX que falta.

Três bloqueios pedem ao usuário o que o arquivo não traz: `subscription_amount_missing` (o valor pago numa subscrição, e o ativo subscrito quando o lote não o achou), `refund_kind_missing` (se um reembolso do aluguel de ações substitui dividendo ou JCP) e `asset_change_source_missing` (o ativo de origem numa troca de código, fusão ou incorporação). A IA pergunta e responde em `answers` de `import_batch_add_entries`, uma resposta por lançamento proposto. A origem de cada troca confirmada fica salva e vale para as importações seguintes, como o mapeamento de instituições.

`import_batch_add_entries` aceita também a **posição final declarada** no documento, por ativo. A validação compara essa posição com a que resulta dos lançamentos. O detalhe está em [integracoes/importacao.md](../integracoes/importacao.md).

Os lotes criados pelas rotinas de conexão têm `created_by = system:coinbase_sync` ou `system:pluggy_sync` e são lidos, validados, confirmados e descartados pelas mesmas ferramentas. Num lote do Open Finance, cada linha leva `source_ref = pluggy_investment:<id do investimento>`, e a confirmação grava no mapa de investimentos o ativo escolhido para cada investimento, que as leituras seguintes reaproveitam. `audit_undo` sobre a confirmação desfaz também essa gravação.

### `contribution_simulate`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `amount` | Valor | Valor do aporte |
| `exclude_classes` | Lista | Classes a ignorar nesta simulação |
| `lock` | Lista | Valores já decididos para certas classes |
| `as_of` | Data | Data de referência |

Devolve, por classe: valor a aportar, participação e desvio antes e depois, e as posições atuais da classe. Devolve também o desvio total antes e depois. A regra está em [dominio/alocacao.md](../dominio/alocacao.md).

### `alert_list`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `status` | Lista | Situações: `open`, `seen`, `dismissed`, `resolved`. Padrão: `open` e `seen` |
| `severity` | Enumeração | `info`, `attention` ou `urgent` |
| `kind` | Enumeração | Tipo do alerta, como em [rotinas.md](rotinas.md#alertas) |
| `recent_first` | Booleano | Se verdadeiro, ordena por atualização mais recente antes de paginar, independentemente da severidade |
| `limit`, `cursor` | Inteiro, texto | Paginação |

Devolve `items`, `counts` e `page`. Por padrão, os itens vêm por severidade, da maior para a menor, e depois por atualização mais recente. `counts` traz `urgent`, `attention`, `info` e `total` dos alertas nas situações pedidas, **sem** os filtros de severidade e tipo: o sino do dashboard pede só `open` e mostra o `total`.

Título e texto não levam valor em moeda. Os números da condição ficam em `data`, em texto decimal.

### `alert_ack`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `alert_id` | Inteiro | O alerta |
| `action` | Enumeração | `seen` ou `dismissed` |
| `reason` | Texto | Motivo, opcional, gravado na auditoria |

Devolve o alerta atualizado. Um alerta `resolved` recusa a ação. `audit_undo` devolve a situação anterior. Permitida ao perfil `unattended`.

### `routine_run`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `routine` | Texto | Nome da rotina, como em `routine_list` |

Executa agora, pelo mesmo executor do agendador e com a mesma regra de não rodar duas vezes ao mesmo tempo. Devolve `routine`, `status` (`ok`, `error` ou `skipped`, quando já havia uma execução em andamento), `run_id`, `attempts`, `summary`, só com contagens, e `error`.

A chamada fica na auditoria. As escritas da rotina têm entradas próprias, com autor `system:<rotina>`, e desfazer a chamada não desfaz a execução. Permitida ao perfil `unattended`.

### `exposure_get`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `dimension` | Enumeração | `class`, `asset_kind`, `currency`, `country`, `institution`, `issuer`, `indexer` ou `liquidity` |
| `scope` | Enumeração | `total` (padrão) ou `investable` |
| `as_of`, `scenario` | Data, inteiro | Data de referência e cenário |

Devolve `total_brl` e `items`, com `key`, `label`, `value_brl`, `share_pct` e `adjusted` (o atributo veio de ajuste do ativo), em ordem decrescente de valor. `incomplete` lista ativos com cadastro que falta, como título sem emissor. A soma dos itens é igual ao total. Os atributos de cada ativo seguem [risco.md](../dominio/risco.md#atributos-de-risco-de-cada-ativo).

### `stress_test_run`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `stress_scenario_id` | Inteiro | Um cenário cadastrado |
| `shocks` | Objeto | Choques avulsos, no lugar de um cenário: `equity_br`, `real_estate_funds`, `equity_foreign`, `usd_brl`, `crypto`, `property` em percentual e `interest_rate_pp` em pontos percentuais |
| `as_of`, `scenario` | Data, inteiro | Data de referência e cenário "e se" |

Sem cenário nem choques, roda todos os ativos. Cada resultado traz patrimônio total e carteira investível antes e depois, perda por classe, as cinco posições que mais pesam, a alocação depois do choque diante das bandas, `curve_rate_sensitive_brl`, `not_shocked` e as aproximações usadas. Um cenário sem percentuais volta marcado como vazio.

### `projection_run`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `months` | Inteiro | Horizonte, de 1 a 1200. Padrão: 360 |
| `granularity` | Enumeração | `month` ou `year` (padrão) |
| `include_goods` | Booleano | Inclui imóveis, veículos e FGTS, com `goods_real_growth` |
| `assumptions` | Objeto | Substitui as premissas da política só nesta chamada |
| `simulation` | Objeto | `runs` (100 a 10000, padrão 1000) e `seed` (padrão 1). Pede `expected_volatility` |
| `as_of`, `scenario` | Data, inteiro | Data de referência e cenário |

Devolve, por cenário de premissas, a série com patrimônio real e nominal, total aportado e total rendido, e o marco de cada meta ativa. Cada ponto traz `month`, contado a partir de `as_of`, e `date`, a data correspondente, para quem desenha a série não fazer conta de calendário. Com `simulation`, também os percentis 10, 50 e 90 em cada ponto, com `month` e `date` e, por meta, a proporção de simulações que a alcançam até a data e a data mediana. Sempre traz as premissas usadas e de onde veio cada uma. Sem `expected_real_return`, recusa com `assumptions_missing`. As regras estão em [projecoes-e-fluxo-de-caixa.md](../dominio/projecoes-e-fluxo-de-caixa.md#projeções).

### `scenario_create`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `name` | Texto | Nome do cenário |
| `notes` | Texto | A hipótese, em palavras |

Cria a cópia isolada do banco e devolve o cenário. No máximo 5 ficam abertos. Com o parâmetro `scenario`, leituras e escritas operam na cópia, com auditoria dentro dela, e a resposta traz `scenario: { id, name }`. Não aceitam `scenario`: as ferramentas `scenario_*`, `routine_*`, `alert_*`, a coleta de cotações, pontos de restauração, backup, tokens e sessões. Desfazer a criação descarta o cenário.

`scenario_diff` compara o cenário com o principal em termos de domínio: patrimônio, alocação, posições, lançamentos criados ou anulados, política e datas das metas. `scenario_discard` pede `confirm` e `reason`; a cópia fica guardada por 30 dias e `audit_undo` a reabre nesse prazo. Um cenário nunca é incorporado ao principal.

### `tax_month_get`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `month` | Texto | Mês de apuração, `AAAA-MM`, de 2024-01 até o mês corrente |
| `scenario` | Inteiro | Cenário "e se" |

Devolve o conjunto de regras usado, uma linha por categoria (`exchange_common`, `day_trade`, `fii_fiagro`, `crypto`) com total vendido, resultado, ganho isento, prejuízo antes, usado e depois, base, alíquota e imposto; o IRRF registrado, o esperado e o usado; os DARFs do mês; e até 200 operações, com a contagem total. Um mês que ainda não terminou sai com `closed: false` e sem DARF. Antes de 2024-01 recusa com `rules_unavailable`.

### `tax_payment_record` e `tax_carryforward_set`

`tax_payment_record` recebe `period`, `revenue_code`, `amount`, `paid_on` e, quando houve, `fine`, `interest`, `document_id` e `notes`. Recusa código de receita que nenhum conjunto de regras conhece, data futura e valor que não seja positivo. O alerta do DARF fecha na mesma transação quando o DARF fica pago, e reabre se o pagamento for desfeito. Desfazer anula o pagamento; nada é apagado.

`tax_carryforward_set` recebe `category`, `period` (`AAAA-MM`, ou `AAAA` na categoria `foreign`) e `loss`. Um saldo novo substitui o anterior da categoria; desfazer anula o novo e restaura o anterior. As apurações derivadas são refeitas na mesma transação.

### `tax_estimate`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `asset_id` | Inteiro | Ativo a vender |
| `account_id` | Inteiro | Conta. Padrão: a de maior posição no ativo |
| `quantity` ou `amount` | Decimal | Quantidade, ou valor em reais; um dos dois |
| `unit_price` | Decimal | Preço na moeda do ativo. Padrão: o da última avaliação da posição |
| `date` | Data | De hoje a um ano à frente. Padrão: hoje |

Devolve `estimate: true`, o regime (`monthly`, `annual`, `withheld`, `exempt` ou `not_estimated`), o ganho, o imposto, a alíquota efetiva, o prejuízo usado e o efeito no limite de isenção do mês. Em bolsa, criptoativos e exterior, o imposto é a diferença entre a apuração do período com a venda e sem ela. Não grava nada.

### `wallet_balance_get`

| Parâmetro | Tipo | Significado |
|---|---|---|
| `account_id` | Inteiro | A conta. Sem ele, todas as contas com conexão |
| `refresh` | Booleano | `false` (padrão): a última leitura gravada. `true`: lê o provedor agora, sem gravar e sem mexer em alerta |

Devolve, por conta, `account_id`, `account_name`, `source` (`wallet_sync`, `coinbase_sync` ou `pluggy_sync`), `read_at`, `unreadable` e `assets`. Cada ativo traz `chain_quantity`, `ledger_quantity`, `difference` (na rede menos no registro), `status` e `networks`, com a quantidade e o `block_ref` de cada rede. As situações (`match`, `mismatch`, `not_in_ledger`, `not_on_chain`, `unreadable`, `not_tracked`) estão na [fase 8, seção 2.4](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#24-conferência).

- O endereço não sai na resposta. A rede basta para explicar a diferença.
- Na conta da Coinbase ou do Open Finance, com um lote da rotina em conferência, `ledger_quantity` é a posição esperada depois do lote, a mesma base que a rotina usou. Sem lote vivo, é o registro.
- Sem leitura gravada e sem `refresh`, a conta volta com `read_at = null` e a sugestão de rodar `wallet_sync`.
- Com `refresh`, uma rede sem provedor configurado entra em `unreadable` com o motivo `not_configured`. Na conta da Coinbase, `refresh` lê os saldos, sem as transações.
- `refresh` envia o endereço ao provedor da rede. A pessoa deve saber disso antes.
- **Open Finance (fase 9).** Uma conta ligada a um item do Meu Pluggy entra com `source = pluggy_sync`, e a instituição faz o papel da rede, com `network = pluggy`. `read_at` é a última atualização do item no Meu Pluggy. Um ativo da conta que não aparece em nenhum investimento do item fica `not_on_chain`, e a previdência e os ativos de classe não interpretada ficam `not_tracked`. Quando a instituição mostra um investimento da mesma classe que nenhum ativo resolve, o ativo fica `unreadable`, com o motivo `unresolved_investment`, até a ligação por `pluggy_investment_link` ([fase 9, seção 2.12](../roadmap/especificacoes/fase-9-open-finance.md#212-investimentos-sem-ativo)). Sem leitura, a sugestão é rodar `pluggy_sync` com `routine_run`. Com `refresh`, a conta mantém a última leitura gravada, porque o item não se lê sob demanda, e nada vai à Pluggy. Ver [fase 9, seção 2.6](../roadmap/especificacoes/fase-9-open-finance.md#26-conferência-de-posição).

### `connection_list`

Sem parâmetros. Devolve, por conexão: `kind` (`wallet`, `coinbase` ou `pluggy`), `account_id`, `account_name` (nulos quando a conexão está configurada sem conta: a chave da Coinbase guardada, a credencial do Meu Pluggy guardada sem conta ligada, ou a chave do Alchemy ou um nó em `[connections.rpc]` sem carteira cadastrada), `configured` (só se o segredo existe, nunca o valor), `networks` com o provedor de cada rede (carteira; sem conta, todas as redes aceitas), `permissions` confirmadas na última verificação, com a data (Coinbase), `auto_commit` (Coinbase e Open Finance), `pluggy` (Open Finance), `last_run` da rotina e `open_alerts` de `wallet_mismatch`, `batch_review` e `connection_attention`.

**Open Finance (fase 9).** Há uma linha `pluggy` por conta ligada a um item. Com a credencial guardada e nenhuma conta ligada, uma linha sem conta. O bloco `pluggy` traz:

| Campo | Significado |
|---|---|
| `secret_registered_on`, `secret_age_days` | Data do cadastro da credencial e idade do segredo, em dias. O segredo vale 180 |
| `payment_check`, `payment_checked_at` | Resultado da última conferência de pagamento (`payments_not_allowed`, `no_check` ou `payments_allowed`) e a hora. Hoje é sempre `no_check`: a API não tem consulta só de leitura que revele a habilitação |
| `item` | O que `pluggy_sync` viu do item na última execução: `item_status`, `execution_status`, `error_code`, `last_updated_at`, `consent_expires_at`, `outcome` (`read`, `partial`, `waiting`, `attention`, `error` ou `error_transient`), `checked_at` e `unresolved_investments`. Nulo antes da primeira execução |
| `item.unresolved_investments` | Os investimentos ativos que nenhum ativo do catálogo resolve, da última leitura dos investimentos: `investment_id`, `name`, `kind` e, quando a instituição traz, `code`, `isin`, `maturity_date`, `issuer` e `issuer_cnpj`. Sem quantidade nem valor. Cada um se liga a um ativo com `pluggy_investment_link` |

`open_alerts.connection_attention` conta os alertas da conta e o do segredo. A resposta vem do banco, sem chamar a Pluggy, e nunca traz o identificador do item.

A falta de configuração aparece na saída, e não como erro. Configurar é pela linha de comando ([operacao.md](../arquitetura/operacao.md#linha-de-comando)) e, para os endereços, o item e a confirmação automática, por `account_upsert`.

### `pluggy_investment_link`

Liga investimentos do Open Finance a ativos do catálogo, sem lote ([fase 9, seção 2.12](../roadmap/especificacoes/fase-9-open-finance.md#212-investimentos-sem-ativo)).

| Parâmetro | Tipo | Significado |
|---|---|---|
| `links` | Lista | De 1 a 200 pares `investment_id` (UUID, de `connection_list`) e `asset_id` (ativo existente e ativo). Cada investimento uma vez |
| `dry_run`, `idempotency_key` | | Como nas outras escritas |

Devolve `changes`, com `investment_id`, `previous_asset_id` e `asset_id` de cada ligação gravada, e `unchanged`, os pares que já estavam no mapa.

- Uma ligação nova troca a anterior. `audit_undo` volta o mapa ao que era; uma ligação trocada depois fica como está.
- A ferramenta não lê a Pluggy. A próxima execução de `pluggy_sync` usa a ligação: confere a posição do ativo e completa os dados dele com os da instituição. Para não esperar, `routine_run`.
- O mapa é o mesmo que a confirmação de um lote do Open Finance grava ([lote de importação](#lote-de-importação)).
- Não tem rota HTTP: o dashboard mostra os investimentos sem ativo e manda para a conversa com a IA.

## Regras para acrescentar uma ferramenta

1. A capacidade é registrada no backend com descrição, tipo de entrada e tipo de saída.
2. A descrição diz quando usar, quando não usar e o que volta.
3. A saída traz os números prontos, com o bloco de qualidade quando há valor calculado.
4. Escritas aceitam `dry_run` e `idempotency_key`, e geram registro de auditoria.
5. A ferramenta entra neste catálogo, no grupo e na fase certos.
6. O retrato do contrato usado nos testes é atualizado na mesma mudança.
