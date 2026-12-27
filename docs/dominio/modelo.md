# Modelo de domínio

Este documento descreve as entidades, como se relacionam e as regras que sempre valem. O esquema físico, com tabelas e colunas, está em [arquitetura/banco-de-dados.md](../arquitetura/banco-de-dados.md).

## Visão em uma página

```mermaid
erDiagram
    INSTITUTION ||--o{ ACCOUNT : "tem"
    ACCOUNT ||--o{ LEDGER_ENTRY : "recebe"
    ASSET ||--o{ LEDGER_ENTRY : "é objeto de"
    ACCOUNT ||--o{ POSITION : "deriva"
    ASSET ||--o{ POSITION : "deriva"
    ASSET ||--o{ PRICE : "tem"
    POSITION ||--o{ VALUATION : "pode ter"
    ASSET }o--|| ALLOCATION_CLASS : "pertence a"
    ALLOCATION_POLICY ||--o{ POLICY_TARGET : "define"
    ALLOCATION_CLASS ||--o{ POLICY_TARGET : "recebe"
    DOCUMENT ||--o{ IMPORT_BATCH : "origina"
    IMPORT_BATCH ||--o{ LEDGER_ENTRY : "confirma"
```

A leitura é: uma **instituição** tem **contas**; contas recebem **lançamentos** sobre **ativos**; dos lançamentos derivam as **posições**; posições são avaliadas por **cotações** ou por **valores declarados**; ativos pertencem a **classes de alocação**, sobre as quais a **política** fixa alvos.

## Dados de origem e dados derivados

| Origem (nunca recalculados) | Derivados (podem ser apagados e refeitos) |
|---|---|
| Instituições, contas, ativos | Posições |
| Lançamentos | Custo e preço médio |
| Valores declarados | Retratos do patrimônio |
| Cotações, câmbio e índices coletados | Apurações de imposto |
| Política, metas, fluxo mensal | Alertas |
| Documentos, relatórios, decisões | |
| Trilha de auditoria | |

Essa separação é o que sustenta o [princípio 3](../02-principios.md): se um cálculo mudar, basta reprocessar.

## Entidades

### Instituição (`institution`)

Onde uma conta existe. Tem nome, tipo (`bank`, `broker`, `crypto_exchange`, `wallet`, `government`, `insurer`, `self`) e país.

A instituição `self` representa o próprio usuário e abriga os bens que não estão em lugar nenhum: imóveis e veículos.

### Conta (`account`)

Um lugar onde há ativos. É a unidade de importação: um extrato sempre se refere a uma conta.

| Atributo | Significado |
|---|---|
| `institution` | A instituição a que pertence |
| `name` | Nome dado pelo usuário, como "Corretora Atlântico" |
| `kind` | `brokerage`, `bank`, `crypto_exchange`, `crypto_wallet`, `trading`, `pension`, `fgts`, `personal_assets` |
| `tracking_mode` | `ledger` ou `balance`. Ver abaixo |
| `jurisdiction` | `br` ou `foreign`. Decide o regime de imposto |
| `currency` | Moeda principal da conta |
| `status` | `active` ou `closed` |

**Modo de acompanhamento.** É a decisão mais importante de uma conta.

- **`ledger`**: cada operação é um lançamento. Posição, preço médio e imposto são calculados. Usado para corretoras, exchanges e carteiras.
- **`balance`**: a conta tem um único ativo sintético, e o valor dele é declarado de tempos em tempos. Só aceita lançamentos de depósito, retirada, renda e taxa. O resultado de um período é a variação do valor menos os depósitos líquidos. Usado para contas de negociação ativa, FGTS e previdência.

**Jurisdição.** A mesma classe de ativo tem regime de imposto diferente conforme a custódia. Criptoativos em instituição brasileira ou em autocustódia seguem a apuração mensal; em instituição estrangeira, a apuração anual. A jurisdição é da conta, não do ativo. Ver [impostos.md](impostos.md).

### Ativo (`asset`)

Algo que se pode possuir e avaliar. O catálogo é único: a mesma ação em duas corretoras é um ativo só.

| Atributo | Significado |
|---|---|
| `kind` | Tipo fixo do sistema. Define avaliação e tributação. Ver [classes-de-ativos.md](classes-de-ativos.md) |
| `symbol` | Código usado para buscar cotação, quando existe |
| `name` | Nome legível |
| `currency` | Moeda em que é cotado |
| `identifiers` | Códigos externos: ISIN, CNPJ do fundo, endereço de contrato e rede, código do título |
| `terms` | Para renda fixa: emissor, indexador, taxa, vencimento |
| `allocation_class` | Classe de alocação, quando diferente do padrão do tipo |
| `reserved` | Marca o ativo como reserva (por exemplo, de emergência), fora da carteira investível |

### Classe de alocação (`allocation_class`)

Agrupamento definido pelo usuário, sobre o qual a política fixa alvos. Cada tipo de ativo tem uma classe padrão, e um ativo pode ter a sua própria.

Separar tipo e classe permite que o sistema saiba tributar um FII como FII enquanto o usuário decide se FIIs formam uma classe própria ou entram junto com ações.

### Lançamento (`ledger_entry`)

Registro de um fato. Tem conta, data, tipo, e conforme o tipo: ativo, quantidade, preço unitário, valor bruto, custos, imposto retido, moeda e taxa de câmbio usada. O catálogo de tipos está em [lancamentos.md](lancamentos.md).

Todo lançamento guarda sua origem: o lote de importação e o documento, ou a marca de que foi digitado, e por quem.

### Posição (`position`) e custo (`holding`)

- **Posição** é a quantidade de um ativo numa conta. Responde "quanto tenho, e onde".
- **Custo** é o preço médio de um ativo somando todas as contas da mesma jurisdição. Responde "quanto paguei".

São separados porque a regra de imposto calcula o preço médio por pessoa, não por corretora. Transferir um ativo entre duas corretoras muda as posições e não muda o custo.

Renda fixa também guarda **lotes** (`lot`): cada compra tem taxa, vencimento e data próprios, e o imposto depende do prazo de cada uma.

### Cotação, câmbio e índice (`price`, `fx_rate`, `index_value`)

Séries diárias coletadas de fontes externas, cada registro com a fonte e a data de coleta. Ver [integracoes/dados-de-mercado.md](../integracoes/dados-de-mercado.md).

### Valor declarado (`valuation`)

Valor de uma posição numa data, para o que não tem cotação: saldo de conta de saldo, imóvel, veículo, saldo em conta corrente. Guarda a fonte: `statement` (lido de extrato), `manual`, `appraisal` (laudo ou estimativa) ou `reference_table` (tabela de referência de veículos).

### Retrato (`portfolio_snapshot`)

Fotografia diária do patrimônio: valor por posição, por conta e por classe, em reais. É derivado, mas fica gravado, porque históricos e rentabilidade leem dele.

### Política (`allocation_policy`)

Documento versionado com os alvos por classe, as bandas, as regras de aporte e as premissas de projeção. Só uma versão está ativa. Versões antigas ficam guardadas, para que uma análise sobre o passado use a política daquela época. Ver [alocacao.md](alocacao.md).

### Demais entidades

| Entidade | Papel | Detalhe em |
|---|---|---|
| `goal` | Meta com valor e data | [projecoes-e-fluxo-de-caixa.md](projecoes-e-fluxo-de-caixa.md) |
| `cashflow_month` | Receita e despesa totais do mês | [projecoes-e-fluxo-de-caixa.md](projecoes-e-fluxo-de-caixa.md) |
| `tax_assessment`, `tax_payment` | Apuração e pagamento de imposto | [impostos.md](impostos.md) |
| `document`, `import_batch`, `import_entry` | Arquivo original e lançamentos propostos | [integracoes/importacao.md](../integracoes/importacao.md) |
| `report`, `decision` | Relatórios e diário de decisões | [ia/fluxos-de-trabalho.md](../ia/fluxos-de-trabalho.md) |
| `routine`, `routine_run`, `alert` | Rotinas agendadas e avisos | [ia/rotinas.md](../ia/rotinas.md) |
| `audit_log` | Trilha de auditoria | [ia/estrategia.md](../ia/estrategia.md) |

## Dois totais

- **Patrimônio total** soma tudo: ativos financeiros, saldo em conta, imóveis, veículos, previdência e FGTS.
- **Carteira investível** é a parte sobre a qual a política de alocação vale. Exclui imóveis, veículos, FGTS e todo ativo marcado como `reserved`.

Os alvos da política somam 100% da carteira investível. Um imóvel não distorce os percentuais, e a reserva de emergência não é tratada como dinheiro a alocar.

A previdência entra na carteira investível por padrão, e o usuário pode excluí-la na política.

## Começar pelas posições atuais

O usuário não reconstrói o histórico antes de usar a plataforma. Cada ativo começa com um lançamento de **posição inicial**, que declara quantidade, preço médio e data.

Quando o histórico de uma conta é importado depois:

1. Os lançamentos históricos anteriores à posição inicial são conferidos no lote de importação.
2. O sistema reprocessa e compara: a quantidade e o custo obtidos pelo histórico precisam bater com a posição inicial.
3. Se batem, a posição inicial é anulada e o histórico passa a valer.
4. Se não batem, o lote não é confirmado e a diferença é mostrada para investigação.

Rentabilidade e imposto só são confiáveis a partir da data em que os lançamentos são completos. Cada conta guarda essa data (`history_complete_since`), e os cálculos avisam quando um período pedido começa antes dela.

## Invariantes

Regras que valem sempre e são verificadas por teste e por uma rotina de integridade:

1. **Posição não fica negativa.** Venda maior que a quantidade em carteira é rejeitada. Venda a descoberto está fora do escopo.
2. **Lançamento não é apagado.** Anular marca o lançamento, com motivo e autor, e ele deixa de contar.
3. **Derivado é reproduzível.** Reprocessar todos os lançamentos, na ordem de data e sequência, produz as mesmas posições e custos.
4. **Valor monetário tem moeda.** O equivalente em reais usa a PTAX da data, e a taxa usada fica gravada no lançamento.
5. **Um ativo tem um tipo.** O tipo não muda depois de haver lançamentos.
6. **Uma política ativa.** Seus alvos somam exatamente 100%.
7. **Conta de saldo só aceita seus tipos de lançamento:** depósito, retirada, renda, taxa e posição inicial.
8. **Escrita deixa rastro.** Toda alteração de dado de origem gera um registro na trilha de auditoria.
9. **Dinheiro não usa ponto flutuante.** Quantidades e valores são decimais exatos, do banco à tela. Ver [ADR 0007](../adr/0007-dinheiro-como-texto-decimal.md).

## Saldo em conta

O saldo em dinheiro de uma conta é um ativo do tipo `cash`, com valor **declarado**, não calculado a partir dos lançamentos.

Calcular o caixa exigiria registrar todo depósito e toda retirada desde o início, o que não combina com começar pelas posições atuais. O saldo declarado entra no patrimônio e na alocação, na classe de caixa, e fica fora do cálculo de rentabilidade. Ver [calculos.md](calculos.md).
