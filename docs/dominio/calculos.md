# Cálculos

Todo número que a plataforma mostra é calculado pelo código descrito aqui, nunca pelo modelo de IA ([princípio 2](../02-principios.md)). Este documento define cada cálculo com precisão suficiente para ser implementado e testado.

## Convenções numéricas

- **Decimal exato.** Quantidades, preços e valores usam aritmética decimal, sem ponto flutuante.
- **Precisão guardada.** Valores em moeda com até 8 casas, quantidades com até 18, taxas de câmbio com até 8.
- **Arredondamento só na saída.** Cálculos intermediários mantêm a precisão cheia. O arredondamento para 2 casas acontece na resposta da ferramenta e na tela, pela regra de metade para o par.
- **Exceção fiscal.** Onde a regra de imposto define um arredondamento próprio, vale a regra de imposto. O imposto despreza as frações de centavo no fim do cálculo (Lei 9.069/1995, art. 1º, § 5º), em vez de arredondar.
- **Percentuais.** Guardados como fração decimal (0,125 para 12,5%) e devolvidos pelas ferramentas já em percentual, com 2 casas.
- **Moeda de consolidação.** Real. Todo total é em reais, e valores em outra moeda vêm acompanhados do original.

## Preço médio e custo

O custo de um ativo (`holding`) é calculado por ativo e por jurisdição, somando todas as contas daquela jurisdição.

| Lançamento | Quantidade | Custo total |
|---|---|---|
| `opening_position` | Define | Define: quantidade × preço médio informado |
| `buy`, `subscription` | Soma | Soma valor bruto mais custos |
| `sell`, `redemption` | Subtrai | Subtrai quantidade vendida × preço médio |
| `amortization` | Não muda | Subtrai o valor amortizado |
| `split`, `reverse_split` | Multiplica ou divide | Não muda |
| `bonus_shares` | Soma | Soma quantidade × custo unitário informado |
| `reward` | Soma | Soma o valor de mercado na data |
| `come_cotas` | Subtrai | Não muda |
| `transfer_in`, `transfer_out` | Não muda | Não muda |

**Preço médio** = custo total ÷ quantidade. Uma venda não altera o preço médio do que sobra.

**Ganho realizado** numa venda = valor bruto da venda − custos da venda − quantidade vendida × preço médio.

**Day trade.** Compras e vendas do mesmo ativo de bolsa (`stock_br`, `etf_br`, `bdr`, `fii`, `fiagro`) no mesmo dia, em contas `br` da mesma instituição, são casadas na ordem de `sequence`, até a menor das duas quantidades. Um lançamento casado em parte é dividido na proporção da quantidade, com o valor e os custos. A parte casada não mexe no preço médio: o resultado dela é o valor das vendas casadas menos o das compras casadas, cada um com os seus custos. O que sobra é operação comum: a compra entra no preço médio, e a venda sai por ele. O casamento acontece no reprocessamento, e a posição e a apuração de [impostos.md](impostos.md#identificação-de-day-trade) usam o mesmo custo. Sem compra e venda do mesmo ativo no mesmo dia, nada muda.

Para ativos em moeda estrangeira, o custo é mantido nas duas moedas. O custo em reais de cada compra usa a PTAX de venda da data da compra, e o valor em reais de cada venda usa a PTAX da data da venda. O ganho em reais inclui, portanto, a variação cambial.

Renda fixa não usa preço médio: cada compra é um lote, e o rendimento é calculado lote a lote.

## Valor de mercado

O valor de cada posição segue o método do tipo do ativo, descrito em [classes-de-ativos.md](classes-de-ativos.md): cotação, curva, cota ou valor declarado.

Toda resposta de valor traz, por posição:

- o valor em reais e, quando for o caso, na moeda original;
- a data do dado usado (da cotação, do índice ou do valor declarado);
- o método;
- uma marca quando o dado está velho ou ausente.

Um total traz a **data do dado mais antigo** entre as posições que o compõem e a lista das posições sem valor.

## Conversão cambial

- **Fonte:** PTAX de venda do Banco Central.
- **Para avaliar:** a PTAX da data pedida. Não havendo cotação naquele dia (fim de semana, feriado), a do dia útil anterior.
- **Para registrar um lançamento:** a PTAX da data do lançamento, gravada nele. Um reprocessamento futuro usa a taxa gravada.
- **Conversão efetiva:** numa troca de moeda real (`fx_conversion`), vale a taxa efetivamente paga, informada no lançamento.

## Retratos

O retrato (`portfolio_snapshot`) é a fotografia do patrimônio num dia: uma linha por posição, com quantidade, valor em reais, método e data do dado.

- **Quando é tirado:** uma vez por dia, pela rotina diária, depois da atualização das cotações.
- **Dias sem máquina ligada:** na próxima execução, a rotina preenche os dias faltantes com as cotações históricas.
- **Reprocessamento:** quando um lançamento com data passada é criado, editado ou anulado, os retratos a partir daquela data são refeitos.
- **Dias não úteis:** têm retrato, repetindo a última cotação. Criptoativos têm cotação todos os dias.

Totais por conta, por classe e geral são somas das linhas do retrato.

## Rentabilidade

### Fronteira

A rentabilidade é medida sobre as **posições investidas**, sem o saldo em conta.

Como o saldo em conta é declarado, e não derivado dos lançamentos, não é possível distinguir dinheiro novo de dinheiro parado. Tratar toda compra como entrada na fronteira e toda venda ou provento como saída dá uma medida correta sem exigir o registro de cada depósito.

**Fluxo do dia** F = compras − vendas − renda recebida em dinheiro.

**O que fica dentro:** as posições dos retratos cujo ativo não é `cash`, `real_estate` nem `vehicle`. Contas de saldo (`pension`, `fgts`, `trading_balance`) entram pelo valor declarado.

**Fluxo por lançamento**, em reais, só de lançamentos não anulados:

| Lançamento | Conta `ledger` | Conta `balance` |
|---|---|---|
| `buy`, `subscription` | + valor líquido | — |
| `sell`, `redemption`, `amortization` | − valor líquido | — |
| `dividend`, `jcp`, `fund_distribution`, `interest`, `lending_fee` de ativo dentro da fronteira | − valor líquido | — (fica no saldo, como resultado) |
| `deposit` | — | + valor |
| `withdrawal` | — | − valor |
| `opening_position`, `transfer_in`, `bonus_shares`, `reward` | + valor de mercado da quantidade na data | + valor de mercado (`opening_position`) |
| `transfer_out` | − valor de mercado da quantidade na data | — |

- O valor de mercado na data é a quantidade × (valor em reais ÷ quantidade) do mesmo ativo no retrato do dia. Sem esse dado, o fluxo fica fora e a resposta avisa (`flow_unvalued`).
- Bonificação e recompensa entram como fluxo porque aumentam a quantidade sem dinheiro saindo da fronteira; sem isso, apareceriam como rendimento.
- Moeda estrangeira: a taxa gravada no lançamento; sem ela, a PTAX de venda da data.

### Rentabilidade ponderada pelo tempo (TWR)

Mede o desempenho dos ativos, sem o efeito do tamanho e do momento dos aportes. É a medida usada para comparar com referências.

Para cada dia:

```
retorno do dia = (V_hoje − F_hoje) / V_ontem − 1
```

onde V é o valor das posições investidas no retrato. O retorno de um período é o produto de (1 + retorno do dia) de todos os dias, menos 1.

Dias em que V de ontem é zero são tratados como início de série.

- **Dias sem retrato:** o passo vai do último retrato disponível ao próximo, com F somado no intervalo.
- **Posições comparáveis:** cada passo usa só as posições (conta, ativo) que têm valor nos dois retratos, ou quantidade zero num deles. Uma posição com quantidade e sem valor numa das pontas sai de V e de F daquele passo, com aviso (`partial_valuation`). Uma cotação ausente não vira ganho nem perda.
- **Resultado dos ativos:** a soma, passo a passo, de V_hoje − V_ontem − F_hoje, só com as posições comparáveis. Com todas as posições valoradas em todos os dias, é igual a V final − V inicial − ΣF. Uma posição que ganha ou perde o seu valor no período não entra como ganho ou perda.
- **Anualização:** só para períodos de 365 dias ou mais: (1 + TWR)^(365/dias) − 1.

### Rentabilidade ponderada pelo dinheiro (MWR)

Mede o resultado efetivo do investidor, com o efeito dos aportes. É a taxa interna de retorno dos fluxos:

- valor inicial das posições como saída na data inicial;
- cada fluxo F na sua data;
- valor final das posições como entrada na data final.

A taxa é anualizada e encontrada por método numérico. Se não houver solução única, a ferramenta diz isso em vez de devolver um número.

- **Equação:** Σ cfᵢ / (1 + r)^(tᵢ/365) = 0, com tᵢ em dias corridos desde o início e os fluxos do ponto de vista do investidor (−V inicial, −F, +V final).
- **Método:** grade de taxas entre −99% e +1.000% ao ano. Exatamente uma troca de sinal leva à bisseção em decimal, até a diferença ser menor que 10⁻¹⁰. Nenhuma troca: sem solução. Mais de uma: sem solução única.
- **Saída:** a taxa anual e a do período, (1 + r)^(dias/365) − 1.

### Recortes

A mesma conta vale para qualquer recorte: carteira investível inteira, uma classe, uma conta, um ativo. Os períodos padrão são mês, ano corrente, 12 meses, 24 meses, 36 meses e desde o início.

| Período | Começa no fim do dia |
|---|---|
| Mês | Último dia do mês anterior |
| Ano corrente | Último dia do ano anterior |
| 12, 24, 36 meses | A data de referência menos 12, 24 ou 36 meses |
| Desde o início | Primeiro retrato com valor no recorte |

Um período que começa antes do primeiro retrato é encurtado até ele, com aviso.

### Referências

| Referência | Como se calcula |
|---|---|
| CDI | Produto dos fatores diários dos dias úteis do período |
| IPCA | Produto das variações mensais dos meses inteiros contidos no período. Mês ainda não publicado fica fora, e a resposta diz até que mês a série cobre |
| IPCA mais taxa | (1 + IPCA acumulado) × (1 + taxa real)^(meses/12) − 1, com a taxa da política |
| Ibovespa | Variação do índice no período |
| Dólar | Variação da PTAX de venda |
| Índice de ações dos EUA em reais | (1 + variação do índice em dólar) × (1 + variação da PTAX) − 1 |

A comparação mostra a rentabilidade da carteira, a da referência e a diferença, em pontos percentuais. Uma referência sem dados que cubram o período vem marcada como indisponível, nunca com um número parcial.

O campo `benchmark` da política aceita `CDI`, `IPCA`, `IBOV`, `US_EQUITY_BRL`, `USD` ou `IPCA+<taxa>%` (por exemplo `IPCA+6%` ou `IPCA+5,5%`). Outro valor não impede a política, mas gera aviso na rentabilidade.

### Rentabilidade real

Rentabilidade real = (1 + nominal) ÷ (1 + IPCA do período) − 1. É a medida ligada ao objetivo de preservar o patrimônio. Só é calculada quando o IPCA cobre o período inteiro.

### Limites da medida

- A rentabilidade só é confiável a partir da data em que os lançamentos da conta são completos (`history_complete_since`). Um período que começa antes disso vem com aviso.
- Contas de saldo entram com o resultado declarado, que não permite decompor por ativo.
- Imóveis e veículos ficam fora da rentabilidade da carteira. Sua variação aparece só na evolução do patrimônio.

## Resultado de contas de saldo

Para uma conta `balance`, entre dois valores declarados:

```
resultado = valor final − valor inicial − depósitos + retiradas
```

O percentual usa como base o valor inicial mais os depósitos ponderados pelo tempo em que ficaram na conta.

## Proventos

- **Renda do período:** soma de `dividend`, `jcp`, `fund_distribution`, `interest` e `lending_fee`, por ativo, por classe e por mês. Mostra bruto e líquido de imposto retido; o retido é a diferença. A lista por mês traz todos os meses do período, com zero nos meses sem provento.
- **Rendimento sobre o custo:** renda líquida dos últimos 12 meses ÷ custo total atual do ativo em reais. Sem custo, sem número.
- **Rendimento sobre o valor:** renda líquida dos últimos 12 meses ÷ valor de mercado atual. Sem valor, sem número.
- **Renda mensal média:** renda dos últimos 12 meses ÷ 12. Com menos de 12 meses de histórico completo, vem marcada como de baixa confiança.

Renda em moeda estrangeira é convertida pela PTAX da data do recebimento.

## Evolução do patrimônio

A **variação do patrimônio** é a diferença entre o patrimônio total na data de referência e o de um retrato anterior. Ela soma aportes e resultado, e por isso não é rentabilidade.

| Período | Retrato de partida |
|---|---|
| Dia | Retrato do dia anterior |
| Mês | Retrato do último dia do mês anterior |
| Ano | Retrato do último dia do ano anterior |

O percentual é a variação dividida pelo patrimônio do retrato de partida. Sem retrato na data de partida, a variação daquele período não é calculada.

A variação do patrimônio total entre duas datas é decomposta em:

| Parcela | Origem |
|---|---|
| Aportes líquidos | Soma dos fluxos F da fronteira no período (compras − vendas − renda em dinheiro, mais depósitos em contas de saldo), mais compras − vendas de imóveis e veículos |
| Resultado dos ativos | Variação de valor da fronteira, descontados os fluxos e a variação cambial |
| Variação cambial | Soma, por dia e por posição em moeda estrangeira, do valor na moeda original na véspera × (PTAX do dia − PTAX da véspera) |
| Reavaliação de bens | Mudança nos valores de imóveis e veículos, descontadas compras e vendas deles |
| Variação do caixa | Mudança nos saldos em conta declarados |

A soma das cinco parcelas é exatamente a variação do patrimônio. Os dois retratos, de partida e de chegada, precisam existir. Uma posição sem valor num dos dois retratos conta como zero naquela ponta, e o valor que ela ganha ou perde entra no resultado dos ativos; a resposta avisa (`partial_valuation`).

A decomposição responde à pergunta "o patrimônio cresceu porque investi mais ou porque rendeu?".

## Frescor dos dados

Todo cálculo devolve, junto com o resultado, um bloco de qualidade:

| Campo | Significado |
|---|---|
| `as_of` | Data a que o resultado se refere |
| `oldest_data` | Data do dado mais antigo usado |
| `stale` | Posições com dado mais velho que o prazo do tipo |
| `missing` | Posições sem valor, fora do total |
| `incomplete_history` | Contas cujo histórico não cobre o período pedido |

A IA é instruída a mencionar esses avisos sempre que algum deles não estiver vazio.

## Como os cálculos são testados

Cada cálculo tem casos de teste com entrada e resultado conferidos à mão, incluindo os casos-limite: venda total, posição zerada e reaberta, desdobramento entre compra e venda, ativo em moeda estrangeira, dia sem cotação. Ver [arquitetura/qualidade.md](../arquitetura/qualidade.md).
