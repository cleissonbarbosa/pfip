# Classes e tipos de ativos

Há dois níveis de classificação:

- **Tipo de ativo** (`asset_kind`): lista fixa, definida pelo sistema. Determina como o ativo é identificado, avaliado e tributado.
- **Classe de alocação** (`allocation_class`): definida pelo usuário. É sobre ela que a política fixa alvos.

Cada tipo tem uma classe padrão, que o usuário pode trocar, por tipo ou por ativo.

## Tipos de ativo

| `asset_kind` | O que é | Identificação | Avaliação | Classe padrão |
|---|---|---|---|---|
| `cash` | Saldo em conta, em qualquer moeda | Moeda | Valor declarado | Caixa |
| `treasury` | Título do Tesouro Direto | Nome do título e vencimento | Preço de mercado do dia | Renda fixa |
| `bank_bond` | CDB, LC, RDB | Emissor, indexador, taxa, vencimento | Curva | Renda fixa |
| `exempt_bond` | LCI, LCA, CRI, CRA, LIG, debênture incentivada | Emissor, indexador, taxa, vencimento | Curva | Renda fixa |
| `corporate_bond` | Debênture comum | Código do papel | Curva | Renda fixa |
| `fund` | Fundo aberto de renda fixa, multimercado ou ações | CNPJ | Cota diária | Conforme o fundo |
| `stock_br` | Ação negociada na B3 | Código de negociação | Cotação | Ações Brasil |
| `fii` | Fundo imobiliário | Código de negociação | Cotação | FIIs |
| `fiagro` | Fundo do agronegócio | Código de negociação | Cotação | FIIs |
| `etf_br` | ETF de renda variável na B3 | Código de negociação | Cotação | Ações Brasil |
| `etf_fixed_income_br` | ETF de renda fixa na B3 | Código de negociação | Cotação | Renda fixa |
| `bdr` | Recibo de ativo estrangeiro na B3 | Código de negociação | Cotação | Exterior |
| `stock_foreign` | Ação negociada no exterior | Código e bolsa | Cotação em moeda estrangeira | Exterior |
| `etf_foreign` | ETF negociado no exterior | Código e bolsa | Cotação em moeda estrangeira | Exterior |
| `reit` | Fundo imobiliário estrangeiro | Código e bolsa | Cotação em moeda estrangeira | Exterior |
| `crypto` | Criptoativo de preço livre | Símbolo; para tokens, contrato e rede | Cotação | Cripto |
| `stablecoin` | Criptoativo atrelado a uma moeda | Símbolo, contrato e rede | Cotação | Caixa em dólar |
| `pension` | Plano PGBL ou VGBL | Nome do plano e seguradora | Valor declarado | Previdência |
| `fgts` | Saldo do FGTS | Único por pessoa | Valor declarado | Fora da carteira investível |
| `trading_balance` | Saldo de conta de negociação acompanhada por saldo | Nome da conta | Valor declarado | Definida pelo usuário |
| `real_estate` | Imóvel | Apelido | Valor declarado | Fora da carteira investível |
| `vehicle` | Veículo | Apelido; código de tabela de referência | Valor declarado | Fora da carteira investível |

Um tipo novo só entra quando tem regra de avaliação e de imposto diferente dos existentes.

## Métodos de avaliação

O valor de uma posição é sempre obtido por um destes quatro métodos, definido pelo tipo do ativo.

### Cotação (`market_price`)

Valor = quantidade × última cotação disponível. Se a moeda do ativo não é o real, converte pela PTAX de venda da mesma data.

Aplica-se a ações, FIIs, Fiagros, ETFs, BDRs, ativos no exterior, criptoativos e Tesouro Direto.

Para o Tesouro Direto a cotação é o preço de mercado do título, publicado pelo Tesouro. O valor oscila com os juros, e é o que seria recebido numa venda antecipada.

### Curva (`curve`)

Valor = valor aplicado corrigido pelo indexador e pela taxa contratados, da data da compra até a data pedida. Aplica-se a títulos bancários e de crédito, lote por lote.

| Indexação | Cálculo |
|---|---|
| Percentual do CDI | Aplicado × produto diário de (1 + CDI do dia × percentual) |
| CDI mais taxa | Aplicado × produto diário de (1 + CDI do dia) × (1 + taxa) elevado a dias úteis / 252 |
| IPCA mais taxa | Aplicado × variação do IPCA no período × (1 + taxa) elevado a dias úteis / 252 |
| Prefixado | Aplicado × (1 + taxa) elevado a dias úteis / 252 |

A curva é uma estimativa do valor bruto. O valor que a instituição mostra pode diferir alguns centavos, por convenção de arredondamento, ou muito, se ela marcar a mercado. Quando o usuário informa o valor do extrato, o sistema guarda como valor declarado e mostra a diferença. Numa conta ligada ao Open Finance, a rotina `pluggy_sync` grava todo dia o valor bruto que a instituição mostra, na data da leitura, para cada título bancário, isento ou de crédito com a posição conferida ([fase 9, seção 2.7](../roadmap/especificacoes/fase-9-open-finance.md#27-valores-declarados)).

O cálculo depende do calendário de dias úteis brasileiro, que inclui os feriados nacionais.

### Cota (`fund_quota`)

Valor = quantidade de cotas × cota do dia, publicada pela CVM. Aplica-se a fundos abertos.

### Valor declarado (`declared`)

Valor = o último valor informado, com a data. Aplica-se a saldo em conta, previdência, FGTS, contas de saldo, imóveis e veículos.

O valor declarado envelhece. Cada tipo tem um prazo depois do qual o dado é considerado velho e gera alerta:

| Tipo | Prazo |
|---|---|
| `cash`, `trading_balance` | 35 dias |
| `pension`, `fgts` | 100 dias |
| `vehicle` | 190 dias |
| `real_estate` | 370 dias |

Os prazos são configuráveis.

## Ordem de preferência

Quando há mais de uma informação sobre uma posição, vale esta ordem:

1. Valor declarado na própria data pedida.
2. O método do tipo (cotação, curva ou cota).
3. O valor declarado mais recente anterior à data, marcado como velho quando passar do prazo.

Sem nenhuma das três, a posição aparece como **sem valor** e fica fora dos totais, e os totais informam que estão incompletos. Ver [princípio 8](../02-principios.md).

## Valor bruto e valor líquido

O patrimônio é mostrado pelo valor **bruto**, que é o padrão dos extratos. Para renda fixa tributada, fundos e ativos com ganho acumulado, o sistema também estima o **valor líquido**: o bruto menos o imposto que seria devido numa venda hoje.

O valor líquido é uma estimativa, e as ferramentas o entregam separado do bruto, com essa indicação. Ele serve para comparar alternativas, por exemplo um título isento com um tributado.

## Particularidades por tipo

### Renda fixa bancária

- Cada compra é um **lote** com taxa, vencimento e data próprios. O imposto regressivo conta o prazo de cada lote.
- O emissor é guardado, porque a exposição por emissor e a cobertura do FGC dependem dele. Ver [risco.md](risco.md).
- No vencimento, uma rotina gera alerta. O resgate vira lançamento quando o usuário ou a IA o registra.

### Fundos

- Identificados pelo CNPJ, que também é a chave da cota na CVM.
- O come-cotas reduz a quantidade de cotas em maio e novembro e entra como lançamento próprio.

### Ativos no exterior

- Cotados em moeda estrangeira. Posição e custo são guardados na moeda original e em reais.
- O custo em reais usa a PTAX da data de cada compra, o que faz a variação cambial compor o ganho.

### Criptoativos

- O símbolo não basta: tokens diferentes usam o mesmo símbolo em redes diferentes. O ativo guarda o identificador da fonte de cotação, `identifiers.coingecko_id`, e, para tokens, contrato e rede. O ativo novo de um lote de importação recebe esse identificador pela [tabela de códigos conhecidos](../integracoes/dados-de-mercado.md#criptoativos-coingecko); sem ele, o lote avisa com `missing_coingecko_id`.
- Quantidades chegam a 18 casas decimais.
- O contrato de cada rede fica em `identifiers.chains`, um objeto de rede para contrato. É o que a leitura de saldos da carteira usa ([fase 8, seção 2.2](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#22-cadastro-dos-ativos)). Um mesmo ativo pode estar em várias redes:

  ```json
  { "chains": { "ethereum": "native", "arbitrum": "native", "base": "native" } }
  ```

  ```json
  { "chains": { "ethereum": "0x00000000000000000000000000000000000000aa", "polygon": "0x00000000000000000000000000000000000000bb" } }
  ```

  | Regra | Detalhe |
  |---|---|
  | Redes | As da lista fechada de [contas-e-instituicoes.md](contas-e-instituicoes.md#carteira-de-autocustódia): `ethereum`, `arbitrum`, `optimism`, `base`, `polygon`, `bnb`, `bitcoin` e `solana` |
  | `native` | A moeda própria da rede: ETH no Ethereum e nas camadas 2 que usam ETH, BNB na BNB Chain, POL na Polygon, BTC no Bitcoin, SOL na Solana |
  | Contrato | Nas redes EVM, `0x` seguido de 40 dígitos hexadecimais, com o dígito de controle conferido se houver maiúsculas e minúsculas misturadas (EIP-55). Na Solana, o endereço do *mint*, em Base58 |
  | Um `native` por rede | Entre todos os ativos ativos. Um segundo é recusado com `conflict` |
  | Um ativo por contrato | O mesmo contrato na mesma rede não pode estar em dois ativos ativos (`conflict`) |
  | Tipos | Só `crypto` e `stablecoin`. Nos outros tipos, `chains` é recusado com `not_supported` |

- A posição é por conta e ativo, sem separar a rede. O ETH na Ethereum e o ETH na Arbitrum somam na mesma posição.
- `stablecoin` é um tipo separado porque sua exposição é à moeda de referência, não ao mercado de cripto. Na alocação e no risco ela conta como caixa em dólar.

### Imóveis e veículos

- Entram com uma posição inicial (data e custo de aquisição) e valores declarados ao longo do tempo.
- O custo de aquisição é guardado porque o ganho numa venda futura depende dele.
- Veículos podem usar uma tabela de referência de preços como fonte do valor declarado. A integração é opcional e está em [roadmap/questoes-em-aberto.md](../roadmap/questoes-em-aberto.md).

### Previdência e FGTS

- Acompanhados por saldo. Contribuições entram como depósitos, para separar o que é dinheiro novo do que é rendimento.
- Numa conta ligada ao Open Finance, a rotina `pluggy_sync` grava o valor da previdência como valor declarado, quando o ativo já está na conta. Sem ISIN, o plano é achado entre os de previdência com valor declarado na conta: pelo nome e, sobrando um de cada lado, um ao outro ([fase 9, seção 2.11](../roadmap/especificacoes/fase-9-open-finance.md#211-decisões-da-implementação)). As movimentações da previdência ficam de fora do lote, como linhas ignoradas por regra.
- O plano de previdência guarda o tipo (PGBL ou VGBL) e o regime de tributação (progressivo ou regressivo), que mudam o valor líquido estimado.
