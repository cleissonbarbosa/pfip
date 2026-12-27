# Lançamentos

Um lançamento (`ledger_entry`) registra um fato que altera uma posição, gera renda ou movimenta dinheiro numa conta. É o dado de origem mais importante da plataforma: posições, custo, rentabilidade e imposto são todos calculados a partir dele.

## Campos

| Campo | Obrigatório | Significado |
|---|---|---|
| `account` | Sim | Conta em que o fato ocorreu |
| `date` | Sim | Data do fato. Para negociação, a data do pregão |
| `settlement_date` | Não | Data de liquidação, quando difere |
| `sequence` | Sim | Ordem entre lançamentos da mesma conta e data. Atribuída pelo sistema |
| `type` | Sim | Tipo, da lista abaixo |
| `asset` | Conforme o tipo | Ativo envolvido |
| `quantity` | Conforme o tipo | Quantidade do ativo, sempre positiva |
| `unit_price` | Conforme o tipo | Preço por unidade, na moeda do lançamento |
| `gross_amount` | Conforme o tipo | Valor bruto: quantidade × preço, ou o valor da renda |
| `fees` | Não | Corretagem, emolumentos, taxas de rede e demais custos |
| `tax_withheld` | Não | Imposto retido na fonte |
| `net_amount` | Sim | Valor que efetivamente entrou ou saiu em dinheiro |
| `currency` | Sim | Moeda dos valores |
| `fx_rate` | Se a moeda não é o real | PTAX usada para converter em reais, gravada no momento do registro |
| `counterpart_account` | Para transferências | A outra conta |
| `related_entry` | Não | Lançamento ao qual este se liga: o outro lado de uma transferência, o original de uma correção |
| `external_id` | Não | Identificador da operação na instituição, quando existe |
| `fingerprint` | Sim | Resumo dos campos principais, usado para detectar duplicatas |
| `source` | Sim | `import`, `ai` ou `manual` |
| `import_batch` | Se veio de importação | Lote que o confirmou |
| `notes` | Não | Observação livre |
| `voided_at`, `void_reason` | Não | Preenchidos quando o lançamento é anulado |

O sinal nunca está na quantidade nem no valor. Quem diz se o lançamento aumenta ou reduz a posição é o tipo.

## Tipos

### Abertura

| Tipo | Efeito |
|---|---|
| `opening_position` | Declara quantidade e preço médio de um ativo numa data. Cria posição e custo sem histórico |

### Negociação

| Tipo | Posição | Custo | Dinheiro |
|---|---|---|---|
| `buy` | Aumenta | Soma valor bruto mais custos | Sai |
| `sell` | Reduz | Reduz na proporção vendida; gera ganho ou perda | Entra |
| `subscription` | Aumenta | Soma o valor pago | Sai |
| `redemption` | Reduz ou zera | Reduz na proporção; gera rendimento | Entra |

`subscription` cobre o exercício de direito de subscrição. `redemption` cobre vencimento e resgate de renda fixa e de fundos.

### Renda

| Tipo | Efeito |
|---|---|
| `dividend` | Provento isento de ação |
| `jcp` | Juros sobre capital próprio, com imposto retido |
| `fund_distribution` | Rendimento de FII, Fiagro ou ETF |
| `interest` | Juros ou cupom de título, e rendimento de saldo em conta |
| `lending_fee` | Remuneração recebida pelo aluguel de ações, lançada no ativo emprestado |
| `amortization` | Devolução de capital: reduz o custo, sem reduzir a quantidade |
| `reward` | Recompensa recebida em ativo: staking, airdrop, bonificação em cripto |

Renda em dinheiro não altera posição. `reward` aumenta a quantidade do ativo recebido, com custo igual ao valor de mercado na data.

### Eventos societários

| Tipo | Efeito |
|---|---|
| `split` | Multiplica a quantidade por um fator; o custo total não muda |
| `reverse_split` | Divide a quantidade por um fator; o custo total não muda |
| `bonus_shares` | Acrescenta ações recebidas em bonificação, com o custo unitário informado pela empresa |
| `symbol_change` | Troca o ativo da posição por outro, mantendo o custo total. A quantidade se mantém, ou passa a ser a quantidade nova informada no lançamento quando a troca tem proporção. Cobre mudança de código, fusão e incorporação |

### Movimentação

| Tipo | Efeito |
|---|---|
| `transfer_out` e `transfer_in` | Move um ativo entre duas contas. São sempre um par ligado por `related_entry`. O custo não muda |
| `deposit` | Dinheiro que entra na conta vindo de fora |
| `withdrawal` | Dinheiro que sai da conta para fora |
| `fx_conversion` | Troca de moeda dentro da conta ou entre contas, com a taxa efetiva e os custos |

### Custos e impostos

| Tipo | Efeito |
|---|---|
| `fee` | Custo que não pertence a uma operação: custódia, tarifa, taxa de administração cobrada à parte. Com `asset` e `quantity`, é a taxa de rede paga no próprio ativo (abaixo) |
| `tax_withheld` | Imposto retido que não pertence a uma operação |
| `come_cotas` | Reduz a quantidade de cotas de um fundo pelo imposto antecipado |

**Taxa de rede paga no próprio ativo.** Toda transação enviada de uma carteira de autocustódia consome a moeda da rede. Para registrar esse consumo, `fee` aceita `asset` e `quantity`, só em ativo do tipo `crypto` ou `stablecoin`:

- reduz a quantidade do ativo na conta;
- reduz o custo total na mesma proporção, e o preço médio não muda;
- não é venda: não tem valor de venda e não gera resultado;
- `net_amount` é zero, e `gross_amount` é o valor de mercado da quantidade na data, só para informação.

O tratamento de imposto dessa taxa não foi conferido em fonte primária ([Q-82](../roadmap/questoes-em-aberto.md#domínio)). Até a questão ser resolvida, o mês com `fee` em quantidade sai "a conferir", com o motivo `crypto_fee_in_kind`. Ver [fase 8, seção 2.5](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#25-taxa-de-rede-paga-no-próprio-ativo).

Levar um ativo de uma rede para outra dentro da mesma carteira não é lançamento: a posição é por conta e ativo, sem separar a rede. Só a taxa de rede é.

### Ajuste

| Tipo | Efeito |
|---|---|
| `adjustment` | Corrige quantidade ou custo quando nenhum outro tipo explica a diferença. Exige observação |

`adjustment` é o último recurso. Cada uso aparece na verificação de qualidade dos dados, porque indica algo que a plataforma não soube explicar.

## Tipos permitidos por modo de conta

| Modo | Tipos aceitos |
|---|---|
| `ledger` | Todos |
| `balance` | `opening_position`, `deposit`, `withdrawal`, `interest`, `fee`, `tax_withheld` |

## Validações

Todo lançamento passa por estas verificações antes de ser gravado, venha de onde vier:

1. **Campos do tipo.** Os campos obrigatórios para aquele tipo estão presentes e os demais ausentes.
2. **Coerência de valores.** Valor bruto igual a quantidade × preço, dentro de uma tolerância de arredondamento. Valor líquido coerente com bruto, custos e imposto.
3. **Posição suficiente.** Uma venda, transferência ou resgate não deixa a posição negativa na data do lançamento.
4. **Data plausível.** Não está no futuro e não é anterior à abertura da conta.
5. **Ativo compatível.** O tipo do ativo aceita aquele tipo de lançamento: não há `come_cotas` em ação.
6. **Duplicata.** Não existe outro lançamento com o mesmo `fingerprint` ou o mesmo `external_id`. Havendo, o lançamento é sinalizado, e não descartado em silêncio.
7. **Câmbio.** Para moeda estrangeira, existe PTAX para a data.

Uma validação que falha devolve um erro com o campo, o motivo e uma sugestão de correção. Ver [arquitetura/qualidade.md](../arquitetura/qualidade.md).

## Correções

Lançamentos não são apagados. Há três formas de corrigir:

| Situação | O que fazer | Ferramenta |
|---|---|---|
| Campo errado (preço, data, custo) | Editar o lançamento. O valor anterior fica na trilha de auditoria | `entry_update` |
| Lançamento que não deveria existir | Anular, com motivo. Deixa de contar, mas continua visível | `entry_void` |
| Lote de importação inteiro errado | Desfazer a confirmação do lote, o que anula todos os seus lançamentos | `audit_undo` |

Depois de qualquer correção, posições, custos e retratos a partir da data afetada são reprocessados.

## Ordem de processamento

Os cálculos processam os lançamentos por data e, dentro da data, por `sequence`.

Dentro de um mesmo dia, o sistema atribui a sequência de modo que entradas venham antes de saídas, salvo quando a origem informa a ordem real. Isso evita que uma compra e uma venda no mesmo dia apareçam como venda sem posição.

Day trade (compra e venda do mesmo ativo de bolsa no mesmo dia, na mesma instituição) é casado no reprocessamento das posições, na ordem de `sequence`, antes de mexer no preço médio. A parte casada não entra no preço médio, e a posição e a apuração de imposto usam o mesmo custo. Ver [calculos.md](calculos.md#preço-médio-e-custo) e [impostos.md](impostos.md#identificação-de-day-trade).

## Exemplos

Compra de 10 ações a R$ 20,00 com R$ 0,50 de custos:

```json
{
  "account": 3, "date": "2026-11-10", "type": "buy", "asset": 41,
  "quantity": "10", "unit_price": "20.00",
  "gross_amount": "200.00", "fees": "0.50", "net_amount": "200.50",
  "currency": "BRL", "source": "import"
}
```

Rendimento de FII de R$ 8,40:

```json
{
  "account": 3, "date": "2026-11-14", "type": "fund_distribution", "asset": 57,
  "gross_amount": "8.40", "net_amount": "8.40",
  "currency": "BRL", "source": "import"
}
```

Posição inicial de um token, com preço médio em dólar:

```json
{
  "account": 9, "date": "2026-12-01", "type": "opening_position", "asset": 88,
  "quantity": "0.531274890000000000", "unit_price": "2140.00",
  "gross_amount": "1136.93", "net_amount": "1136.93",
  "currency": "USD", "fx_rate": "5.4321", "source": "ai"
}
```

Os valores dos exemplos são fictícios. Todo valor monetário e toda quantidade trafegam como texto decimal.
