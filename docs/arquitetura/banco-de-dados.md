# Banco de dados

Este documento define o esquema físico: tabelas, convenções e migrações. O significado de cada entidade está em [dominio/modelo.md](../dominio/modelo.md). As particularidades do FerrousDB estão em [ferrousdb.md](ferrousdb.md), que deve ser lido antes.

As listas de colunas abaixo são a referência de desenho. O SQL exato de cada tabela é escrito na especificação da fase que a cria.

## Convenções

| Assunto | Regra |
|---|---|
| Nomes | `snake_case`, em inglês, tabela no singular, igual ao termo do [glossário](../03-glossario.md). O FerrousDB diferencia maiúsculas de minúsculas |
| Chave primária | `id INTEGER PRIMARY KEY AUTOINCREMENT`, salvo onde a chave natural é indicada |
| Chave estrangeira | `<entidade>_id`, sempre declarada. O FerrousDB sempre as verifica |
| Obrigatoriedade | `NOT NULL` em tudo o que é obrigatório no domínio |
| Enumerações | `TEXT` com `CHECK (coluna IN (...))` |
| Booleanos | `BOOLEAN` |
| Estruturas variáveis | `TEXT` com JSON, lido pelas funções de JSON do banco |
| Exclusão | Tabelas de origem não têm linhas apagadas. Há colunas de anulação |

### Dinheiro, quantidades e taxas

O FerrousDB recusa tipos decimais. Todo valor exato é gravado como **texto decimal**.

- **Forma canônica:** dígitos, ponto como separador decimal, sinal de menos opcional, sem separador de milhar e sem notação científica. Exemplo: `-1234.5`.
- **Moeda** em coluna própria, `TEXT`, com o código de três letras.
- **Coluna de apoio:** cada coluna decimal relevante para filtro ou ordenação tem uma coluna gerada `<nome>_approx REAL`, calculada pelo banco a partir do texto.

```sql
-- Ilustrativo.
net_amount        TEXT NOT NULL,
net_amount_approx REAL AS (CAST(net_amount AS REAL)) STORED,
currency          TEXT NOT NULL,
```

**Regras de uso:**

- o código Rust lê e grava só a coluna de texto, e faz toda a aritmética em decimal exato;
- as colunas `_approx` servem a `ORDER BY`, a filtros de faixa e à exploração por `sql_query`;
- **nenhum número mostrado ao usuário vem de uma coluna `_approx` nem de `SUM` no banco.** Somas são feitas em Rust.

Ver [ADR 0007](../adr/0007-dinheiro-como-texto-decimal.md).

### Datas e instantes

O FerrousDB recusa o tipo de data e trabalha só em UTC.

| Dado | Formato | Exemplo |
|---|---|---|
| Data civil | `TEXT`, `AAAA-MM-DD` | `2026-12-07` |
| Mês | `TEXT`, `AAAA-MM` | `2026-12` |
| Instante | `TEXT`, UTC, ISO 8601 | `2026-12-07T14:03:11Z` |

A ordem alfabética desses textos é a ordem cronológica, então índices e comparações funcionam.

Os instantes são preenchidos pela aplicação, com o relógio injetado, e não por valor padrão do banco. Assim os testes controlam o tempo.

## Tabelas de origem

Nunca são recalculadas. Perder uma linha é perder informação.

### Cadastro

**`institution`**

| Coluna | Tipo | Nota |
|---|---|---|
| `id` | INTEGER | |
| `name` | TEXT | Único |
| `kind` | TEXT | `bank`, `broker`, `crypto_exchange`, `wallet`, `government`, `insurer`, `self` |
| `country` | TEXT | Código de duas letras |
| `created_at` | TEXT | |

**`account`**

| Coluna | Tipo | Nota |
|---|---|---|
| `id` | INTEGER | |
| `institution_id` | INTEGER | |
| `name` | TEXT | Único |
| `kind` | TEXT | Tipos de conta do domínio |
| `tracking_mode` | TEXT | `ledger` ou `balance` |
| `jurisdiction` | TEXT | `br` ou `foreign` |
| `currency` | TEXT | |
| `status` | TEXT | `active` ou `closed` |
| `history_complete_since` | TEXT | Data, pode ser nula |
| `synthetic_asset_id` | INTEGER | Para contas de saldo: o ativo sintético |
| `external_refs` | TEXT | JSON. Endereço público de carteira e redes; ligação com a Coinbase; ligação com um item do Meu Pluggy; nomes pelos quais a instituição aparece em extratos |
| `notes` | TEXT | |
| `created_at`, `updated_at` | TEXT | |

Formas de `external_refs` usadas pelas conexões das fases 8 e 9, validadas por `account_upsert` ([fase 8, seções 2.1 e 2.9](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#21-cadastro-da-carteira), [fase 9, seção 2.2](../roadmap/especificacoes/fase-9-open-finance.md#22-cadastro)):

| Chave | Forma | Uso |
|---|---|---|
| `wallet` | `{"addresses": [{"network": "ethereum", "address": "0x…"}]}` | Conta `crypto_wallet`. Uma rede da lista fechada e um endereço válido para ela por item. O endereço é guardado como foi informado |
| `coinbase` | `{"sync": true, "auto_commit": false}` | A conta que recebe os lotes de `coinbase_sync`. Só uma com `sync = true` |
| `pluggy` | `{"item_id": "7c4f0b6e-0000-4000-8000-000000000001", "since": "2026-12-10", "auto_commit": false}` | Conta `ledger` ligada a um item do Meu Pluggy, lida por `pluggy_sync`. `item_id` é um UUID, guardado em minúsculas, e um item liga a uma conta só. Sem `since`, vale a data do cadastro; sem `auto_commit`, `false` |

**`allocation_class`**

| Coluna | Tipo | Nota |
|---|---|---|
| `id` | INTEGER | |
| `code` | TEXT | Único. Identificador estável, como `acoes_br` |
| `name` | TEXT | Nome exibido |
| `sort_order` | INTEGER | |
| `archived` | BOOLEAN | |

**`asset_kind_class`**: classe padrão de cada tipo de ativo. Chave: `asset_kind`. Coluna: `allocation_class_id`.

**`asset`**

| Coluna | Tipo | Nota |
|---|---|---|
| `id` | INTEGER | |
| `kind` | TEXT | Os tipos de [dominio/classes-de-ativos.md](../dominio/classes-de-ativos.md) |
| `symbol` | TEXT | Pode ser nulo |
| `name` | TEXT | |
| `currency` | TEXT | |
| `identifiers` | TEXT | JSON: ISIN, CNPJ, código do título, identificador na fonte de cotação. Contrato por rede em `chains`, de rede para contrato ou `native`, só em `crypto` e `stablecoin` ([classes-de-ativos.md](../dominio/classes-de-ativos.md#criptoativos)) |
| `terms` | TEXT | JSON: emissor, indexador, taxa, vencimento |
| `allocation_class_id` | INTEGER | Nulo: usa a classe padrão do tipo |
| `reserved` | BOOLEAN | |
| `price_source` | TEXT | Fonte de cotação preferida. Nulo: a padrão do tipo |
| `status` | TEXT | `active` ou `inactive` |
| `risk` | TEXT | JSON: ajustes dos atributos de risco. Ver [dominio/risco.md](../dominio/risco.md#atributos-de-risco-de-cada-ativo) |
| `created_at`, `updated_at` | TEXT | |

Índice único em (`kind`, `symbol`) onde `symbol` não é nulo.

### Fatos

**`ledger_entry`**: os campos de [dominio/lancamentos.md](../dominio/lancamentos.md).

| Coluna | Tipo | Nota |
|---|---|---|
| `id` | INTEGER | |
| `account_id` | INTEGER | |
| `date` | TEXT | |
| `settlement_date` | TEXT | |
| `sequence` | INTEGER | Ordem dentro de conta e data |
| `type` | TEXT | Tipos de lançamento |
| `asset_id` | INTEGER | |
| `quantity`, `unit_price`, `gross_amount`, `fees`, `tax_withheld`, `net_amount`, `fx_rate` | TEXT | Decimais |
| `net_amount_approx`, `quantity_approx` | REAL | Geradas |
| `currency` | TEXT | |
| `counterpart_account_id` | INTEGER | |
| `related_entry_id` | INTEGER | |
| `external_id` | TEXT | |
| `fingerprint` | TEXT | |
| `source` | TEXT | `import`, `ai`, `manual` |
| `import_batch_id` | INTEGER | |
| `document_id` | INTEGER | |
| `notes` | TEXT | |
| `created_by`, `created_at` | TEXT | |
| `voided_at`, `voided_by`, `void_reason` | TEXT | |

Índices:

- único em (`account_id`, `date`, `sequence`);
- (`asset_id`, `date`);
- (`fingerprint`);
- único em (`account_id`, `external_id`) onde `external_id` não é nulo e `voided_at` é nulo;
- (`import_batch_id`).

**`valuation`**

| Coluna | Tipo | Nota |
|---|---|---|
| `id` | INTEGER | |
| `account_id`, `asset_id` | INTEGER | |
| `date` | TEXT | |
| `amount` | TEXT | Decimal |
| `amount_approx` | REAL | Gerada |
| `currency` | TEXT | |
| `source` | TEXT | `statement`, `manual`, `appraisal`, `reference_table` |
| `document_id` | INTEGER | |
| `notes` | TEXT | |
| `created_by`, `created_at` | TEXT | |
| `voided_at` | TEXT | |

Índice único em (`account_id`, `asset_id`, `date`) onde `voided_at` é nulo.

Os valores declarados gravados pela rotina `pluggy_sync` (fase 9) usam `source = statement`, o autor `system:pluggy_sync` e uma nota que diz que vieram do Open Finance.

**`cashflow_month`**: chave `month`. Colunas conforme [dominio/projecoes-e-fluxo-de-caixa.md](../dominio/projecoes-e-fluxo-de-caixa.md).

**`tax_payment`**: pagamento de DARF registrado pela pessoa: `period` (`AAAA-MM`), `revenue_code`, `amount` (com `amount_approx`), `fine`, `interest`, `paid_on`, `document_id`, `notes`, autor e data. Nunca é apagado: desfazer preenche `voided_at` e `void_reason`. Índice em (`period`, `revenue_code`).

**`tax_carryforward`**: saldo inicial de prejuízo informado pela pessoa: `category` (`exchange_common`, `day_trade`, `fii_fiagro` ou `foreign`), `period` (`AAAA-MM`, ou `AAAA` em `foreign`), `loss` e `notes`. Um só vivo por categoria (índice único em `category` onde `voided_at` é nulo); um saldo novo anula o anterior.

### Dados de mercado

| Tabela | Chave única | Colunas |
|---|---|---|
| `price` | (`asset_id`, `date`) | `close`, `close_approx`, `currency`, `source`, `collected_at`, `suspect` |
| `fx_rate` | (`currency`, `date`) | `buy`, `sell`, `source`, `collected_at` |
| `index_value` | (`index_code`, `date`) | `value`, `source`, `collected_at` |
| `holiday` | (`calendar`, `date`) | `name` |
| `market_usage` | (`source`, `month`) | `calls`: consumo do orçamento de cada fonte, na unidade dela: chamadas, ou unidades de cálculo (CU) para o Alchemy. Inclui os provedores das conexões das fases 8 e 9, pelo nome do provedor: `pluggy` conta em chamadas |
| `wallet_reading` | `id` | Leitura de saldo das fases 8 e 9: `account_id`, `asset_id`, `network` (uma rede, `coinbase` ou `pluggy`), `source` (`wallet_sync`, `coinbase_sync` ou `pluggy_sync`), `provider`, `quantity` (com `quantity_approx`), `block_ref` (bloco ou *slot*, quando o provedor informa) e `read_at`. Índice em (`account_id`, `asset_id`, `read_at`) |

`wallet_reading` guarda o que a rede, a Coinbase ou a instituição do Open Finance informou, como `price` guarda o que a fonte informou, e não o endereço nem o identificador do item: a conta e a rede bastam. Na leitura de `pluggy_sync`, `read_at` é a última atualização do item no Meu Pluggy, e não a hora da consulta. O histórico serve para diagnóstico, e não para cálculo.

Há uma cotação por ativo por dia. Uma cotação manual prevalece sobre a coletada; entre fontes, vale a preferida do ativo.

Em `index_value`, taxas (CDI, Selic, meta Selic, IPCA, IGP-M) ficam como fração decimal do período da série (0,00043739 para 0,043739% ao dia); índices em pontos (Ibovespa, S&P 500) ficam no próprio nível.

### Política e metas

| Tabela | Colunas principais |
|---|---|
| `allocation_policy` | `version`, `status` (`active`, `archived`), `effective_from`, `rules` (JSON: bandas, regra de aporte, regra de rebalanceamento, exclusões, referência, premissas), `text` (a política em linguagem natural), `reason`, `created_by`, `created_at` |
| `policy_target` | `policy_id`, `allocation_class_id`, `target_pct`, `band_pct` |
| `goal` | `name`, `kind`, `scope`, `target_amount`, `currency`, `target_date`, `priority`, `params` (JSON), `notes`, `status`, `created_by`, `created_at`, `updated_at` |
| `stress_scenario` | `name` (único), `shocks` (JSON), `notes`, `builtin`, `active`, `created_at`, `updated_at` |

Índice único parcial em `allocation_policy (status)` onde `status = 'active'` garante uma só política ativa.

### Documentos e importação

| Tabela | Colunas principais |
|---|---|
| `document` | `sha256` (único), `filename`, `mime`, `size_bytes`, `content` (BLOB), `text`, `kind`, `account_id`, `period_start`, `period_end`, `registered_by`, `registered_at` |
| `import_batch` | `document_id`, `status`, `importer`, `created_by`, `period_start`, `period_end`, `new_assets` (JSON), `validation` (JSON), `restore_point`, `committed_at`, `committed_by`, `reverted_at` |
| `import_entry` | `batch_id`, `line_no`, `payload` (JSON, no formato de entrada de `entry_record`), `source_ref`, `status` (`pending`, `duplicate`, `excluded`, `committed`), `issues` (JSON), `ledger_entry_id` |
| `import_declared_position` | `batch_id`, `account_id`, `asset_ref`, `date`, `quantity` |

O lançamento proposto guarda um JSON no mesmo formato da entrada de `entry_record`. Existe um só validador de lançamento, usado nos dois caminhos.

`document.kind` aceita os tipos de [integracoes/importacao.md](../integracoes/importacao.md#documentos). A migração `0010` acrescenta `connection_data`, o JSON gravado pelas rotinas de conexão: `coinbase_sync` e, desde a fase 9, `pluggy_sync`.

### Memória e operação

| Tabela | Colunas principais |
|---|---|
| `report` | `kind`, `title`, `period`, `body` (Markdown), `data` (JSON), `created_by`, `created_at` |
| `decision` | `date`, `title`, `body`, `context` (JSON com os números do momento), `report_id`, `review_on`, `created_by`, `created_at` |
| `audit_log` | `at`, `actor`, `capability`, `level`, `input` (JSON), `effect` (JSON: o que foi criado e alterado, com antes e depois), `reason`, `undoes_id`, `undone_by_id`, `restore_point` |
| `idempotency_key` | `key`, `actor`, `capability`, `result` (JSON), `created_at` |
| `routine` | `name` (chave), `schedule`, `enabled`, `config` (JSON), `last_run_at`, `next_run_at` |
| `routine_run` | `routine`, `started_at`, `finished_at`, `status`, `summary` (JSON), `error` |
| `alert` | Campos de [ia/rotinas.md](../ia/rotinas.md#alertas): `kind`, `severity`, `group_key`, `subject_kind`, `subject_ref`, `subject_label`, `title`, `body`, `data` (JSON), `status`, `created_by`, `created_at`, `updated_at`, `seen_at`, `dismissed_at`, `resolved_at`. Um índice único parcial garante no máximo um alerta vivo por `group_key` |
| `notification` | `channel`, `alert_id`, `report_id`, `severity`, `status` (`pending`, `sent`, `failed`, `skipped`), `attempts`, `created_at`, `next_attempt_at`, `sent_at`, `error`. A fila de [integracoes/notificacoes.md](../integracoes/notificacoes.md#fila-e-despacho). `error` guarda só um texto fixo, nunca a resposta do serviço |
| `scenario` | `name`, `storage` (o arquivo da cópia, relativo a `data/scenarios/`), `base_at`, `notes`, `created_by`, `created_at`, `discarded_at`, `discard_reason`. Ver [ferrousdb.md](ferrousdb.md#cenários-fase-6) |
| `api_token` | `name` (único), `token_hash`, `profile`, `created_at`, `last_used_at`, `revoked_at` |
| `dashboard_session` | `token_hash`, `created_at`, `last_seen_at`, `expires_at` |
| `setting` | `key`, `value` (JSON): preferências alteráveis por ferramenta, como o mapeamento de nomes de instituição |

Tokens e sessões são gravados só como resumo criptográfico. O valor original não fica em lugar nenhum da plataforma.

Configurações do Open Finance (fase 9), em `setting`. Nenhuma é criada pela migração: cada uma é gravada no primeiro uso.

| Chave | Conteúdo | Gravada por |
|---|---|---|
| `pluggy_secret_registered_on` | Data de São Paulo do último cadastro da credencial do Meu Pluggy. Dela sai a idade do segredo e o alerta `secret_expiring` | `pfip connect pluggy`. `--remove` não a apaga |
| `pluggy_payment_check` | `{"result": "no_check", "checked_at": "…"}`: o resultado da última conferência de pagamento (`payments_not_allowed`, `no_check` ou `payments_allowed`) e a hora | `pfip connect pluggy` e `pluggy_sync` |
| `pluggy_items` | Por conta ligada, o que a rotina viu do item na última execução: `item_status`, `execution_status`, `error_code`, `last_updated_at`, `consent_expires_at`, `outcome`, `checked_at`, os investimentos sem ativo (`unresolved_investments`, sem quantidade nem valor) e os ativos que ficaram sem leitura por causa deles (`unresolved_assets`). Sem o identificador do item. Metadado operacional, sem auditoria, lido por `connection_list`, `wallet_balance_get` e `pfip doctor` sem chamar a Pluggy | `pluggy_sync` |
| `import.pluggy_investment_map` | De identificador de investimento para ativo, como o mapeamento de instituições | `import_batch_commit`, com auditoria; `audit_undo` desfaz |

`alert.kind` aceita os tipos de [ia/rotinas.md](../ia/rotinas.md#alertas). A migração `0010` acrescenta `wallet_mismatch` e `batch_review`, e a `0011`, `connection_attention`.

## Tabelas derivadas

Podem ser esvaziadas e refeitas a partir das tabelas de origem.

| Tabela | Chave | Conteúdo |
|---|---|---|
| `position` | (`account_id`, `asset_id`) | Quantidade atual |
| `holding` | (`asset_id`, `jurisdiction`) | Quantidade total, custo total e preço médio, na moeda do ativo e em reais |
| `lot` | `id` | Lotes de renda fixa: lançamento de origem, data, quantidade inicial e restante, custo unitário |
| `portfolio_snapshot` | `date` | Patrimônio total, carteira investível, fluxo do dia. A rentabilidade acumulada é calculada na leitura, a partir dos retratos |
| `snapshot_position` | (`date`, `account_id`, `asset_id`) | Quantidade, preço usado, data do preço, método de avaliação, valor na moeda e em reais, classe de alocação |
| `tax_assessment` | (`period`, `category`, `jurisdiction`) | Resultado da apuração de cada mês com lançamentos, e de cada ano no exterior: conjunto de regras, total vendido, resultado, ganho isento, prejuízo usado e saldo, base, imposto (com `tax_approx`), `needs_review` e `review_reasons` em JSON. Refeita em toda escrita que reprocessa lançamentos, na mesma transação |

`snapshot_position` é a maior tabela: uma linha por posição por dia. Com 200 posições, são cerca de 73 mil linhas por ano.


## Visões para consulta

A ferramenta `sql_query` dá à IA leitura livre em SQL. Para que ela não precise conhecer cada junção, há visões estáveis:

| Visão | Conteúdo |
|---|---|
| `v_entry` | Lançamentos válidos, com nomes de conta, instituição e ativo |
| `v_position` | Posições atuais, com ativo, conta, classe e último valor |
| `v_networth_daily` | Série diária do patrimônio |
| `v_allocation_daily` | Valor por classe por dia |
| `v_price_latest` | Última cotação de cada ativo |
| `v_income` | Proventos e juros recebidos: lançamentos válidos de `dividend`, `jcp`, `fund_distribution`, `interest` e `lending_fee`, com conta, instituição e ativo |

As visões fazem parte do contrato com a IA: mudam com o mesmo cuidado que uma ferramenta. As tabelas podem mudar por migração sem aviso.

`schema_get` e o recurso `pfip://schema` descrevem visões e tabelas, com o significado de cada coluna e o lembrete sobre as colunas `_approx`.

Em `sql_query`, colunas `BLOB` voltam como o tamanho em bytes, nunca como conteúdo.

## Busca textual

Índices de texto completo do FerrousDB sobre:

| Tabela | Colunas |
|---|---|
| `document` | `filename`, `text` |
| `report` | `title`, `body` |
| `decision` | `title`, `body` |
| `ledger_entry` | `notes` |
| `asset` | `symbol`, `name` |

A ferramenta `search_text` consulta todos e devolve resultados ordenados por relevância.

## Migrações

- Arquivos SQL numerados em `migrations/`, um por fase, embutidos no binário: de `0001_phase0_foundation.sql` a `0007_phase6_risk_goals_scenarios.sql`, `0009_phase7_tax.sql`, `0010_phase8_connections.sql` e `0011_phase9_open_finance.sql`. Uma correção entre fases ganha o número seguinte, como `0008_lending_fee_income.sql`, que acrescenta o tipo `lending_fee` à restrição de `ledger_entry.type` e a `v_income`. A `0009` cria `tax_payment`, `tax_carryforward` e `tax_assessment`, acrescenta `darf_due` aos tipos de alerta e cadastra as rotinas `tax_month_assess` e `darf_due_reminder`. A `0010` cria `wallet_reading`, acrescenta `connection_data` aos tipos de documento e `wallet_mismatch` e `batch_review` aos tipos de alerta, e cadastra as rotinas `coinbase_sync` e `wallet_sync`. As restrições alteradas recriam o índice único de `document.sha256` e o índice único parcial de `alert`, como na `0009` (FDB-18). A exportação lógica passa a ter 43 tabelas. A `0011` acrescenta `pluggy_sync` às origens aceitas em `wallet_reading.source` e `connection_attention` aos tipos de alerta, recriando o índice único parcial de `alert` (FDB-18), e cadastra a rotina `pluggy_sync`. Não cria tabela: os valores declarados usam `valuation`, e as configurações são gravadas no primeiro uso. As migrações `0012_crypto_funding.sql` e `0013_crypto_radar.sql`, da estratégia de criptoativos das fases 10 e 11, ficam em `crates/pfip-store/src/` só para que um banco antigo avance na ordem. A `0014_remove_crypto_strategy.sql` apaga as tabelas e os dados dessa estratégia, revoga os tokens do agente e preserva a trilha de auditoria ([ADR 0032](../adr/0032-remocao-da-estrategia-cripto.md)). Antes do script, um passo em `pfip-store` apaga as notificações dos alertas removidos (FDB-21). A exportação lógica volta a ter 43 tabelas, e a importação de uma exportação anterior faz a mesma limpeza.
- A versão do esquema fica em `PRAGMA user_version`. A atual é 14.
- **Só avançam.** Não há migração de volta: voltar é restaurar o ponto de restauração.
- Uma migração aplicada nunca é editada. Corrigir é escrever a seguinte.

Execução, na partida do serviço:

1. Ler `PRAGMA user_version`.
2. Havendo migração pendente, criar um ponto de restauração chamado `pre-migration-<versão>`.
3. Aplicar cada migração numa transação.
4. Rodar `PRAGMA integrity_check` e `PRAGMA foreign_key_check`.
5. Se algo falhar, restaurar o ponto e encerrar com a mensagem do erro.
6. Reconstruir as tabelas derivadas, se a migração pedir.

**Ensaio.** Antes de aplicar no banco real, `pfip doctor --rehearse-migration` aplica as migrações pendentes numa ramificação do banco e roda as verificações de integridade, sem tocar nos dados principais.

**Migrações de dados** que precisam de lógica de domínio (por exemplo, recalcular um campo) são funções Rust registradas com o mesmo número, executadas na mesma transação.

## Integridade

A rotina `integrity_check` verifica, toda semana:

| Verificação | Como |
|---|---|
| Estrutura do arquivo | Verificação de integridade física e lógica do FerrousDB |
| Chaves estrangeiras | `PRAGMA foreign_key_check` |
| Derivados reproduzíveis | Reprocessa os lançamentos em memória e compara com `position`, `holding` e `lot` |
| Retrato reproduzível | Recalcula o retrato de uma amostra de datas |
| Política | Uma ativa, alvos somando 100% |
| Forma dos decimais | Toda coluna decimal está na forma canônica |

Qualquer diferença gera um alerta `urgent`, e nada é corrigido automaticamente.

## Crescimento

| Dado | Por ano |
|---|---|
| Lançamentos | Poucos milhares de linhas |
| Cotações | Dezenas de milhares de linhas |
| Retratos por posição | Dezenas de milhares de linhas |
| Documentos | Dezenas a centenas de megabytes |

O arquivo cresce, sobretudo, pelos documentos. Um banco de alguns gigabytes depois de anos é esperado e aceitável. O comportamento do FerrousDB com conteúdos binários desse porte é um dos itens a medir na fase 0, listado em [ferrousdb.md](ferrousdb.md).
