# Risco

O objetivo da plataforma inclui **preservar** o patrimônio. Este documento define o que é medido para mostrar onde ele está exposto.

As medidas daqui descrevem a carteira. Não preveem o futuro, e os cenários de estresse são hipóteses escolhidas pelo usuário, não probabilidades.

## Exposição

Exposição é a distribuição do patrimônio segundo uma dimensão. Cada dimensão responde a uma pergunta.

| Dimensão | Pergunta | De onde vem |
|---|---|---|
| Classe de alocação | Em que tipo de investimento está o dinheiro? | Classe do ativo |
| Tipo de ativo | Qual a composição detalhada? | `asset_kind` |
| Moeda | Quanto depende do real e quanto de outras moedas? | Moeda de exposição do ativo |
| País | Quanto está fora do Brasil? | Jurisdição da conta e país do ativo |
| Instituição | Quanto está sob custódia de cada uma? | Conta |
| Emissor | Quanto depende da saúde de um banco ou empresa? | Emissor do título |
| Indexador | Quanto acompanha CDI, inflação, taxa fixa, câmbio ou bolsa? | Termos do ativo e tipo |
| Liquidez | Em quanto tempo o dinheiro fica disponível? | Faixa de liquidez do ativo |

A ferramenta de exposição aceita a dimensão e o recorte (patrimônio total ou carteira investível) e devolve valor e percentual por categoria.

### Atributos de risco de cada ativo

Cada atributo vem do ajuste gravado no ativo (`asset.risk`), quando existe, e senão da regra do tipo. A resposta diz quando um valor veio de ajuste.

| Atributo | Regra do tipo | Ajuste |
|---|---|---|
| Moeda de exposição | `bdr` → `USD`; `crypto` → `crypto`; demais → moeda do ativo | `exposure_currency` |
| País | `crypto`, `stablecoin` → sem país; `stock_foreign`, `etf_foreign`, `reit`, `bdr` → exterior sem país informado; `cash` → país da instituição da conta; demais → `BR` | `country` |
| Emissor | Renda fixa bancária e de crédito → `terms.issuer`; `treasury` → Tesouro Nacional; `stock_br` → raiz do código (`PETR4` → `PETR`); `cash`, `pension`, `fgts`, `trading_balance` → instituição da conta; fundos, ETFs, FIIs, Fiagros, BDRs, ativos no exterior e `stablecoin` → o próprio ativo; `crypto`, `real_estate`, `vehicle` → sem emissor | `issuer` |
| Grupo do emissor | O próprio emissor | `issuer_group`, para somar um conglomerado |
| Indexador | Pela tabela da seção [Indexador](#indexador), com os termos do título e o nome do Tesouro; `fund`, `etf_fixed_income_br`, `pension`, `fgts` e `trading_balance` → outros | `indexer` |
| Liquidez | Pela tabela da seção [Liquidez](#liquidez); `bank_bond` é `immediate` só com `terms.daily_liquidity` | `liquidity` |
| Coberto pelo FGC | `bank_bond` → sim; `exempt_bond` → sim para `terms.product` `lci`, `lca`, `lcd`, `lh` ou `li`; `cash` → sim quando a instituição é `bank`; demais → não | `fgc_covered` |
| Fator de estresse | Pela tabela da seção [Fatores](#fatores) | `stress_factor` |

Nomes de emissor e de grupo são comparados sem diferenciar maiúsculas e acentos. Renda fixa sem emissor e título isento sem produto informado aparecem como cadastro incompleto, para a IA completar.

### Moeda de exposição

É a moeda da qual o valor do ativo depende, que pode diferir da moeda em que ele é cotado.

| Ativo | Cotado em | Exposição |
|---|---|---|
| Ação brasileira | Real | Real |
| Ação americana | Dólar | Dólar |
| BDR | Real | Dólar |
| ETF brasileiro que replica índice estrangeiro | Real | Dólar |
| Stablecoin de dólar | Dólar | Dólar |
| Criptoativo | Dólar | Cripto, tratada como categoria própria |

O sistema atribui a exposição pelo tipo e permite ajustar por ativo.

### Indexador

| Categoria | Ativos |
|---|---|
| Pós-fixado (CDI/Selic) | Títulos atrelados ao CDI, Tesouro Selic, saldo remunerado |
| Inflação | Títulos e Tesouro atrelados ao IPCA |
| Prefixado | Títulos e Tesouro de taxa fixa |
| Câmbio | Saldo em dólar, stablecoins |
| Renda variável | Ações, FIIs, ETFs, ativos no exterior |
| Cripto | Criptoativos |
| Bens | Imóveis e veículos |

### Liquidez

| Faixa | Significado | Exemplos |
|---|---|---|
| `immediate` | Disponível no mesmo dia | Saldo em conta, título com liquidez diária |
| `days` | Até 5 dias úteis | Ações, FIIs, ETFs, Tesouro Direto, cripto |
| `month` | Até 30 dias | Fundos com prazo de resgate |
| `at_maturity` | Só no vencimento | Títulos sem liquidez antecipada |
| `restricted` | Saque sujeito a regras | FGTS, previdência |
| `illiquid` | Venda demorada e incerta | Imóveis, veículos |

A faixa vem do tipo do ativo e pode ser ajustada por ativo. Para `at_maturity`, a resposta inclui o calendário de vencimentos: quanto fica disponível em cada mês.

A medida mais usada daqui é **quanto do patrimônio pode virar dinheiro em até 5 dias úteis**: as faixas `immediate` e `days`. A reserva que o usuário define na política (`risk_limits.reserve`, em reais ou em meses da despesa média recorrente) é comparada com a liquidez imediata, e é essa comparação que gera o alerta de reserva insuficiente.

O calendário de vencimentos soma por mês as posições `at_maturity` com data de vencimento. Um vencimento já passado entra no mês corrente, marcado como vencido.

## Concentração

| Medida | Definição |
|---|---|
| Maiores posições | Os N maiores ativos e seu percentual da carteira investível |
| Participação dos cinco maiores | Soma dos percentuais dos cinco maiores ativos |
| Índice de concentração | Soma dos quadrados das participações. Perto de zero, carteira pulverizada; perto de 1, concentrada |
| Maior emissor | Emissor com maior exposição somada, em títulos e ações |
| Maior instituição | Instituição com maior custódia |

O índice de concentração usa as participações como fração. As medidas são sobre a carteira investível, somando o mesmo ativo em todas as contas.

A política pode definir tetos em `risk_limits`: `max_asset_pct`, `max_issuer_pct` e `max_institution_pct`. Passar do teto gera alerta; ficar exatamente no teto, não. A plataforma não traz valores para esses tetos.

### Cobertura do FGC

Títulos bancários cobertos têm garantia do FGC até um limite por pessoa e por instituição emissora, e um limite global por período. Para cada emissor, a plataforma soma o valor dos títulos cobertos e mostra quanto está dentro e quanto está acima do limite.

A cobertura é medida sobre o patrimônio total, porque a reserva também conta, pelo valor do dia: principal e rendimento. Os créditos do mesmo conglomerado são somados pelo grupo do emissor.

As regras formam um conjunto com vigência (`FgcRuleSet`), escrito como dados no código, com a fonte citada. Verificadas em **2026-12-08** nas páginas [Sobre a garantia](https://www.fgc.org.br/en/sobre-garantia-fgc) e [Perguntas frequentes](https://www.fgc.org.br/en/faq) do FGC:

| Regra | Valor |
|---|---|
| Limite por CPF, por instituição ou conglomerado | R$ 250.000,00, com principal e rendimentos até a decretação do regime especial |
| Teto global | R$ 1.000.000,00 por CPF para garantias pagas em cada período de quatro anos. Aplicações feitas até 2017-12-21 não entram nele |
| Cobertos | Depósitos à vista, poupança, CDB, RDB, LC, LI, LH, LCI, LCA. A LCD aparece no material do FGC para corretoras de dezembro de 2025 |
| Não cobertos | LIG, títulos públicos, CRI, fundos de investimento, instrumentos com cláusula de subordinação. CRA e debêntures não estão na lista de cobertos |
| Conta conjunta | O limite é dividido igualmente entre os titulares. Não é modelada: a plataforma atende uma pessoa |

O teto global é mostrado só como informação: a plataforma compara com ele a soma do que fica dentro do limite em cada grupo.

## Cenários de estresse

Um cenário de estresse aplica choques a fatores de risco e mostra o efeito sobre o patrimônio.

### Fatores

| Fator | Aplica-se a | Efeito |
|---|---|---|
| `equity_br` | Ações e ETFs brasileiros | Variação percentual do valor |
| `real_estate_funds` | FIIs e Fiagros | Variação percentual do valor |
| `equity_foreign` | Ações, ETFs e REITs no exterior, BDRs | Variação percentual do valor em moeda original |
| `usd_brl` | Tudo com exposição ao dólar | Variação percentual do câmbio |
| `crypto` | Criptoativos | Variação percentual do valor |
| `interest_rate` | Títulos marcados a mercado | Variação em pontos percentuais da taxa |
| `property` | Imóveis | Variação percentual do valor |

Os choques se compõem: um ativo no exterior sofre o choque de `equity_foreign` e o de `usd_brl`.

Os choques de mercado e de câmbio são percentuais (`"-30"` é −30%, nunca abaixo de −100); o de juros (`interest_rate_pp`) é em pontos percentuais. Por posição:

```
depois = valor × (1 + choque do fator) × (1 + usd_brl, quando a exposição é ao dólar)
```

O choque de juros afeta apenas títulos avaliados a preço de mercado, como o Tesouro Direto prefixado e atrelado ao IPCA:

```
depois = valor × (1 − D × Δ)      D = dias úteis até o vencimento ÷ 252
```

É uma aproximação de primeira ordem, sem convexidade, que trata o título como sem cupom, e a resposta diz isso. O valor depois do choque nunca fica abaixo de zero. Títulos avaliados pela curva não mudam de valor no cenário, mas a resposta informa quanto estaria sujeito a esse efeito numa venda antecipada. Exposição a outras moedas que não o dólar não recebe choque de câmbio, e a resposta a lista.

### Cenários

Um cenário é um nome e um conjunto de choques. O usuário cria os seus, e a plataforma traz alguns exemplos editáveis, sem valor de previsão:

| Exemplo | Choques |
|---|---|
| Queda forte de bolsa | Ações e FIIs brasileiros caem; exterior cai menos |
| Disparada do dólar | Câmbio sobe; ações brasileiras caem |
| Queda do dólar | Câmbio cai |
| Alta de juros | Taxa sobe; FIIs e ações caem |
| Inverno cripto | Criptoativos caem muito |

Os percentuais de cada exemplo são do usuário. Os exemplos entram sem percentuais, e a revisão de risco os pede (decidido em 2026-12-08). Um cenário pode ser desativado, e nunca é apagado.

### Saída

Para cada cenário: patrimônio antes e depois, perda em reais e em percentual, perda por classe e as cinco posições que mais contribuem. A alocação depois do choque também é mostrada, porque uma queda grande numa classe tira a carteira da banda.

## Medidas históricas

Calculadas da série diária da rentabilidade ponderada pelo tempo da carteira investível, que já tira o efeito dos aportes, quando há histórico suficiente:

| Medida | Definição | Mínimo de histórico |
|---|---|---|
| Volatilidade | Desvio padrão amostral dos retornos diários × √252 | 60 retornos diários |
| Maior queda | Maior perda do pico ao vale no índice da rentabilidade, com as datas | 60 retornos diários |
| Pior mês | Menor retorno de um mês civil completo | 6 meses completos |
| Meses negativos | Proporção de meses completos com retorno negativo | 6 meses completos |

Com menos histórico que o mínimo, a ferramenta devolve "histórico insuficiente" em vez de um número.

## Revisão de risco

A revisão de risco é um fluxo conduzido pela IA, pelo prompt `risk_review`, descrito em [ia/fluxos-de-trabalho.md](../ia/fluxos-de-trabalho.md). Ela percorre exposição, concentração, liquidez e estresse, compara com os limites da política e produz um relatório. Um agente agendado pode dispará-la a cada trimestre, como em [ia/rotinas.md](../ia/rotinas.md).

## Alertas de risco

A rotina `risk_check` avalia todo dia, depois das cotações, os quatro primeiros. O vencimento próximo é da rotina `maturity_check`.

| Alerta | `kind` | Condição |
|---|---|---|
| Limite de concentração | `concentration_limit` | Ativo, emissor ou instituição acima do teto da política |
| Acima do FGC | `fgc_limit` | Cobertos de um grupo de emissor acima do limite |
| Reserva insuficiente | `reserve_shortfall` | Liquidez imediata abaixo da reserva definida na política |
| Queda acentuada | `sharp_drop` | Rentabilidade da carteira investível nos últimos `sharp_drop.days` dias abaixo de −`sharp_drop.pct`, quando definido |
| Vencimento próximo | `maturity` | Título vence nos próximos 30 dias |
