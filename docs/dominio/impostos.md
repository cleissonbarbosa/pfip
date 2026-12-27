# Impostos

O módulo de impostos apura o imposto de renda sobre os investimentos do usuário, a partir dos lançamentos, e prepara os dados para a declaração anual.

> **Aviso.** Este módulo é um apoio à apuração. O resultado deve ser conferido antes de pagar um DARF ou entregar a declaração, de preferência com um contador. As regras abaixo foram pesquisadas em 2026-12-07 e **conferidas de novo na fonte primária em 2026-12-09**, na especificação da [fase 7](../roadmap/especificacoes/fase-7-impostos.md#21-conjuntos-de-regras), que traz a fonte de cada uma. A legislação estava em mudança nessas datas. Confira cada regra na fonte oficial antes de criar um conjunto novo.

## Como o módulo funciona

### Regras com vigência

Nenhuma alíquota, limite ou código fica solto no código. Cada um pertence a um **conjunto de regras** (`TaxRuleSet`) com data de início e de fim. Apurar um mês usa o conjunto que valia naquele mês ([princípio 6](../02-principios.md)).

Mudar uma regra é acrescentar um conjunto novo. Os antigos nunca são editados, e reapurar um mês passado dá o mesmo resultado.

| Conjunto | Vigência | O que muda |
|---|---|---|
| `br-2024-01` | 2024-01-01 a 2025-12-31 | JCP a 15%; sem retenção sobre dividendos; DARF de criptoativos 4600; limite de informação de criptoativos de R$ 30.000 |
| `br-2026-01` | 2026-01-01 a 2026-02-28 | JCP a 17,5%; retenção de 10% sobre dividendos acima de R$ 50.000 no mês |
| `br-2026-03` | 2026-03-01 a 2026-06-30 | DARF de criptoativos 1897 |
| `br-2026-07` | Desde 2026-07-01, conferido até 2026 | Limite de informação de criptoativos de R$ 35.000 |

- Um mês usa o conjunto vigente no seu último dia; um ano, o vigente em 31 de dezembro.
- **A apuração começa em 2024-01.** Antes disso não há conjunto, e a apuração recusa com `rules_unavailable`. O custo dos ativos continua vindo de todo o histórico. O prejuízo acumulado até ali entra pelo saldo inicial, com `tax_carryforward_set`.
- **Depois do último ano conferido,** a apuração usa o último conjunto e sai marcada `rules_not_reverified`, até as regras do ano novo serem conferidas.
- `tax_rules_get` mostra o conjunto vigente numa data, com as fontes e os itens não confirmados.

### Categoria de apuração

Cada venda, resgate ou rendimento cai numa **categoria de apuração**, definida por três coisas: o tipo do ativo, a jurisdição da conta e a natureza da operação (comum ou day trade).

| Categoria | Operações | Regime |
|---|---|---|
| `exchange_common` | Vendas comuns de `stock_br`, `etf_br` e `bdr` em conta `br`, em duas linhas: `stocks`, com isenção, e `etf_bdr` | Mensal, DARF 6015 |
| `day_trade` | A parte de day trade das vendas de `stock_br`, `etf_br` e `bdr` em conta `br` | Mensal, DARF 6015 |
| `fii_fiagro` | Vendas de `fii` e `fiagro` em conta `br`, comuns ou de day trade | Mensal, DARF 6015 |
| `crypto` | Vendas de `crypto` e `stablecoin` em conta `br`, o que inclui a autocustódia | Mensal, DARF 4600 ou 1897 |
| `foreign` | Vendas, resgates e rendimentos em conta `foreign` | Anual, na declaração |

Só contas de modo `ledger` são apuradas. Renda fixa, ETF de renda fixa, fundos, previdência e FGTS não têm categoria: o imposto é retido na fonte ou não existe. O fato gerador é a data do pregão, como no programa de renda variável da Receita.

A categoria define o regime:

| Regime | Quem calcula e paga | Papel do módulo |
|---|---|---|
| Mensal, pago pelo investidor | O investidor, por DARF, até o último dia útil do mês seguinte | Apura, mostra o DARF devido e controla prejuízos |
| Retido na fonte | A instituição | Registra o retido, estima o valor líquido das posições |
| Anual, na declaração | O investidor, na declaração do ano seguinte | Acumula o resultado do ano e mostra o imposto estimado |

### Saídas

| Saída | Conteúdo |
|---|---|
| Apuração do mês (`tax_assessment`) | Por categoria: total vendido, ganho ou prejuízo, isenção aplicada, prejuízo compensado, base, imposto, retido a abater, valor a pagar |
| DARFs | Código, período, valor, vencimento, situação (a pagar, pago, dispensado) |
| Prejuízo a compensar | Saldo por categoria |
| Estimativa | Imposto de uma venda hipotética, para as simulações de rebalanceamento |
| Relatório anual | Dados organizados no formato da declaração |

O pagamento de um DARF é registrado pelo usuário (`tax_payment`). A plataforma não paga nem emite a guia.

## Regras em vigor em dezembro de 2026

### Bolsa brasileira: regime mensal

| Categoria | Ativos | Alíquota | Isenção | Código |
|---|---|---|---|---|
| Ações, operações comuns | `stock_br` | 15% sobre o ganho líquido do mês | Ganho isento quando o total de vendas de ações no mês é de até R$ 20.000 | 6015 |
| ETFs e BDRs, operações comuns | `etf_br`, `bdr` | 15% | Nenhuma | 6015 |
| Day trade | Qualquer ativo de bolsa | 20% | Nenhuma | 6015 |
| FIIs e Fiagros | `fii`, `fiagro` | 20% | Nenhuma | 6015 |

- **Imposto retido como antecipação (IRRF):** 0,005% do total das vendas comuns do mês, dispensado quando dá até R$ 1,00, e 1% do resultado positivo de day trade de cada dia e instituição. Só o retido registrado no lançamento (`tax_withheld`) abate o imposto; o esperado pela regra aparece ao lado, como informação, e a falta do registro sai `irrf_not_recorded`. O que sobra passa ao mês seguinte, até dezembro; o saldo de dezembro vai para o relatório anual.
- **Prejuízos:** são compensados com ganhos futuros da mesma categoria, sem prazo. Operações comuns e day trade têm saldos separados. O prejuízo precisa constar na declaração anual.
- **A isenção de R$ 20.000** vale só para o ganho de ações em operações comuns. Não cobre day trade, ETFs, BDRs, FIIs nem opções. O total de vendas que a decide soma as vendas de ações comuns e de day trade, de todas as instituições; quando a escolha muda o resultado, o mês sai `stock_limit_day_trade`.
- **Meses isentos:** o ganho isento não consome saldo de prejuízo, e o prejuízo de ações de um mês isento soma ao saldo (IN RFB 1.585/2015, art. 59, § 1º).
- **Imposto:** base × alíquota, com as frações de centavo desprezadas (Lei 9.069/1995, art. 1º, § 5º).
- **Vencimento:** último dia útil do mês seguinte ao da venda. Em dezembro, o último dia útil do ano não conta, e o DARF vence no dia útil anterior.

### Proventos de bolsa

| Provento | Tratamento |
|---|---|
| Dividendos | Isentos. Desde 2026, há retenção de 10% sobre o valor total quando uma mesma empresa paga a uma mesma pessoa mais de R$ 50.000 no mês. O retido é abatido na declaração. A lei é contestada no STF (ADI 7912), sem julgamento de mérito em 2026-12-09; a retenção continua, e a plataforma só a confere |
| JCP | 17,5% retido na fonte desde 2026 (antes, 15%) |
| Rendimentos de FII e Fiagro | Isentos para pessoa física quando o fundo é negociado em bolsa e tem ao menos 100 cotistas, e o investidor tem menos de 10% das cotas |
| Distribuições de ETF de renda variável | 15% retido na fonte |

### Renda fixa: retido na fonte

| Prazo da aplicação | Alíquota sobre o rendimento |
|---|---|
| Até 180 dias | 22,5% |
| De 181 a 360 dias | 20% |
| De 361 a 720 dias | 17,5% |
| Acima de 720 dias | 15% |

- Aplica-se a `treasury`, `bank_bond` e `corporate_bond`, lote por lote.
- Resgates em menos de 30 dias também pagam IOF regressivo.
- **Isentos para pessoa física:** LCI, LCA, CRI, CRA, LIG, LCD, debêntures incentivadas e poupança (`exempt_bond`).
- **ETF de renda fixa** (`etf_fixed_income_br`): retido na fonte a 25%, 20% ou 15%, conforme o prazo médio da carteira do fundo. Não permite compensar prejuízo.

### Fundos: retido na fonte

- **Come-cotas** no último dia útil de maio e de novembro: 15%, ou 20% em fundos de curto prazo (Lei 14.754/2023, art. 17). O complemento é cobrado no resgate. O lançamento `come_cotas` reduz as cotas; a apuração não calcula o imposto dos fundos, e o relatório anual lista as ocorrências do ano.
- **Fundos de ações** e fundos enquadrados como entidade de investimento: 15% só no resgate.

### Exterior: regime anual

Vale para toda conta com jurisdição `foreign`: ações, ETFs, REITs, saldo remunerado e criptoativos mantidos em instituição estrangeira.

- **Alíquota:** 15% sobre o rendimento líquido do ano, apurado e pago na declaração anual.
- **O que entra:** dividendos, juros e ganho de capital, incluindo a variação cambial do principal. Vale o regime de caixa: conta o que foi efetivamente recebido ou realizado.
- **Isenção por valor de venda:** não há.
- **Prejuízos:** compensam ganhos do mesmo ano e podem ser levados aos anos seguintes.
- **Câmbio:** cotação de fechamento de venda do Banco Central na data de cada evento.
- **Variação cambial de saldo não remunerado:** isenta.
- **Imposto pago no exterior:** pode ser abatido quando há tratado ou reciprocidade, limitado ao imposto brasileiro sobre o mesmo rendimento.
- **Custo:** preço médio, em reais, com o câmbio de cada compra. A norma dá a taxa de câmbio e não dá o método de custo.
- **IOF de câmbio:** 1,10% na remessa com finalidade de investimento (Decreto 6.306/2007, art. 15-B, XXI-A). A plataforma não calcula IOF: o custo da remessa entra no lançamento `fx_conversion`.

### Criptoativos

O regime depende de onde está a custódia.

| Custódia | Regime |
|---|---|
| Instituição brasileira ou autocustódia (conta `br`) | Mensal. Ganho isento quando o total de vendas de criptoativos no mês, somados todos os tipos, é de até R$ 35.000. Acima disso, alíquota de 15% a 22,5% conforme o valor do ganho; a plataforma calcula só a faixa de 15%, e ganho acima de R$ 5 milhões sai `higher_bracket`. Código 4600 e, para vencimentos desde 2026-04-29 (períodos desde março de 2026), 1897 (ADE Codar 16/2026). Vencimento no último dia útil do mês seguinte. A perda não forma saldo a compensar |
| Instituição estrangeira (conta `foreign`) | Anual, como os demais ativos no exterior: 15%, sem isenção |

- **Troca de um criptoativo por outro** é uma venda para fins de imposto.
- **Obrigação de informar:** quem opera por exchange estrangeira, sem intermediário ou em DeFi presta informações mensais à Receita quando as operações do mês passam de R$ 35.000. A norma anterior foi substituída em julho de 2026.

A plataforma calcula o total do mês para avisar quando os limites de isenção e de informação são atingidos.

### Previdência

| Regime | Tributação |
|---|---|
| Progressivo | 15% retido no resgate, com ajuste na declaração pela tabela progressiva |
| Regressivo | De 35% a 10%, conforme o tempo de cada contribuição; definitivo |

No PGBL o imposto incide sobre o valor total resgatado; no VGBL, só sobre o rendimento. A escolha do regime pode ser feita até o primeiro resgate.

**IOF em VGBL:** desde 2026, alíquota zero até R$ 600.000 de aportes no ano, somadas as seguradoras, e 5% sobre o excedente (Decreto 6.306/2007, art. 22, § 1º). Fica fora do módulo, porque a previdência é acompanhada por saldo.

### Imóveis e FGTS

- **Venda de imóvel:** ganho de capital de 15% a 22,5%, conforme o valor do ganho, com isenções e fatores de redução próprios. A plataforma guarda o custo de aquisição e não apura esse ganho: a venda de um imóvel é rara, e o programa oficial de ganho de capital é o caminho.
- **FGTS:** os saques são isentos.

## Compensação de prejuízos

O módulo mantém um saldo de prejuízo por categoria:

| Saldo | Compensa ganhos de |
|---|---|
| Bolsa, operações comuns | Ações, ETFs e BDRs em operações comuns |
| Bolsa, day trade | Day trade |
| FIIs e Fiagros | FIIs e Fiagros |
| Exterior | Rendimentos e ganhos no exterior, no ano e nos seguintes |

A cada apuração mensal, o prejuízo do mês soma ao saldo, e o ganho do mês consome o saldo antes de virar base de imposto. O saldo nunca fica negativo. Criptoativos em conta `br` não têm saldo: a perda de um mês não abate o ganho de outro.

- **FII e Fiagro têm um saldo só,** como no programa da Receita. Quando um tipo compensa o outro, o mês sai "a conferir" (Q-71, em [Não verificado](#não-verificado)).
- **Saldo inicial:** o prejuízo acumulado antes do histórico registrado é informado com `tax_carryforward_set`, por categoria e período. Um saldo novo substitui o anterior da categoria. Havendo vendas da categoria antes de 2024 e nenhum saldo informado, a categoria parte de zero e sai `loss_before_rules_unknown`.

## Identificação de day trade

Num mesmo dia, as compras e vendas do mesmo ativo de bolsa em contas `br` da mesma instituição são casadas, na ordem dos lançamentos, até a menor das duas quantidades (Lei 9.959/2000, art. 8º; IN RFB 1.585/2015, art. 65). Essa parte é day trade, com resultado calculado pelos preços do próprio dia, sem mexer no preço médio. O que sobra é operação comum: a compra entra no preço médio, e a venda sai por ele.

O casamento acontece no reprocessamento das posições, e a posição e a apuração usam o mesmo custo ([calculos.md](calculos.md#preço-médio-e-custo)). O exemplo conferido está na [especificação da fase 7](../roadmap/especificacoes/fase-7-impostos.md#23-day-trade-e-preço-médio).

## DARF

Um DARF é um par de período e tributo (`exchange`, de código 6015, ou `crypto`). Não fica gravado: sai das apurações e dos pagamentos registrados.

- **Situação:** `waived` quando o valor mais o acumulado de períodos anteriores fica abaixo de R$ 10,00, e o valor passa ao período seguinte (Lei 9.430/1996, art. 68); `due` com R$ 10,00 ou mais e saldo a pagar; `paid` quando os pagamentos cobrem o total.
- **`overdue`:** passou o vencimento e há saldo. A plataforma não calcula multa nem juros.
- **Pagamento:** a pessoa registra com `tax_payment_record` o período, o código, o principal, a multa, os juros e a data. O pagamento casa com o DARF pelo período e pelo tributo. Desfazer anula o registro.
- **Alerta:** um DARF a pagar abre o alerta `darf_due`, que fica urgente a 7 dias do vencimento ([rotinas.md](../ia/rotinas.md)).

## Estimativas para simulação

A ferramenta de estimativa (`tax_estimate`) recebe uma venda hipotética e devolve o ganho, a categoria, o regime, o imposto estimado, a alíquota efetiva, o prejuízo usado e o efeito sobre a isenção do mês. É usada pela simulação de rebalanceamento ([alocacao.md](alocacao.md#simulação-de-rebalanceamento)).

- **Bolsa, criptoativos e exterior:** o imposto é a diferença entre a apuração do período com a venda e sem ela, de modo que perder a isenção ou usar saldo de prejuízo entra no número.
- **Renda fixa:** ganho de cada lote, do mais antigo ao mais novo, pela alíquota do prazo. Resgate com menos de 30 dias leva o aviso de que o IOF não é estimado. Título isento sai como isento.
- **Sem estimativa,** com o motivo: ETF de renda fixa, fundos, previdência, FGTS, contas de saldo, imóveis e veículos.

Toda estimativa vem marcada como tal (`estimate: true`).

## Declaração anual

O relatório anual organiza os dados nos blocos da declaração.

### Bens e Direitos

Posição de cada ativo em 31 de dezembro, pelo custo de aquisição, com grupo e código:

| Ativo | Grupo/código |
|---|---|
| Ações, no Brasil ou no exterior | 03/01 |
| Poupança | 04/01 |
| Tesouro Direto, CDB | 04/02 |
| LCI, LCA, CRI, CRA, debêntures incentivadas | 04/03 |
| BDRs | 04/04 |
| Saldo em conta, no Brasil ou no exterior | 06/01 |
| Fundos com come-cotas | 07/01 |
| Fiagro | 07/02 |
| FII | 07/03 |
| Fundos de ações | 07/04 |
| ETFs de renda variável | 07/06 |
| ETFs de renda fixa | 07/08 |
| Fundos e ETFs no exterior | 07/99 |
| Bitcoin, outras criptomoedas, stablecoins, demais criptoativos | 08/01, 08/02, 08/03, 08/99 |
| VGBL | 99/06 |

Os códigos são os do programa de 2026. Apenas os de saldo em conta, criptoativos e VGBL foram confirmados em fonte da Receita; os demais vêm de guias de bancos, da B3 e da imprensa, e saem `code_unverified`. O código de ETF de renda variável aparece como 07/09 em alguns guias. Os códigos de 2027 ainda não tinham sido publicados.

Os códigos pertencem ao conjunto de regras do ano, como qualquer outra regra.

### Demais blocos

| Bloco | Conteúdo |
|---|---|
| Rendimentos isentos | Dividendos, rendimentos de FII, rendimentos de títulos isentos, ganhos isentos em ações e em cripto |
| Tributação exclusiva | JCP, rendimentos de renda fixa e de fundos, ganhos de bolsa já tributados |
| Renda variável | Resultado mês a mês, por natureza, com imposto retido e pago |
| Exterior | Rendimentos e ganhos do ano, imposto pago fora, imposto devido |
| Prejuízos a compensar | Saldos em 31 de dezembro |
| IRRF não usado | Saldo de IRRF de dezembro, a abater na declaração ou a pedir de volta |
| Conferência das retenções | O retido registrado nos proventos e resgates diante do que a regra prevê (`withholding_checks`) |
| Come-cotas | As ocorrências do ano |
| Contas de saldo | Aportes líquidos e resultado declarado, "a conferir" |
| Imposto mínimo | Os componentes da renda que entram na base, sem o cálculo |

`tax_year_get` devolve esses blocos, e o prompt `tax_year` conduz a conferência. A conferência cruza cada bloco com os informes de rendimentos das instituições, que a IA lê e compara com o que a plataforma calculou.

## Mudanças em andamento

Situação em 2026-12-07. Cada item deve ser verificado antes de criar um conjunto de regras para 2027.

| Item | Situação |
|---|---|
| Imposto mínimo para alta renda | Em vigor desde 2026 para renda anual acima de R$ 600.000, cobrado pela primeira vez na declaração de 2027. A base inclui dividendos isentos e ganhos de bolsa, e exclui poupança, títulos isentos e rendimentos de FII. A plataforma informa os componentes; o cálculo fica fora da primeira versão |
| IOF sobre títulos isentos | Anunciado pelo Ministério da Fazenda em 7 de dezembro de 2026, para novos investimentos. Decreto não publicado; alíquota, títulos e data desconhecidos |
| Imposto de renda sobre títulos isentos | Projeto de lei apresentado em novembro de 2026, sem relator |
| Retenção sobre todos os dividendos, JCP a 20% | Projetos de lei no mesmo pacote. Aprovação considerada improvável pela imprensa |

## Não verificado

A conferência de 2026-12-09 não achou em fonte primária:

- **Dividendos de BDR** (Q-70): há fontes que indicam tributação mensal pela tabela progressiva e outras que indicam 15% com crédito do imposto pago fora.
- **Prejuízo de FII compensado com ganho de Fiagro,** e o contrário (Q-71): a IN RFB 1.585/2015, art. 37, § 2º, fala em "fundo da mesma espécie" e não cita Fiagro. O programa da Receita usa um grupo só. A plataforma usa um saldo só e marca o mês em que um tipo compensa o outro.
- **Resultado das contas de negociação acompanhadas por saldo** (Q-76).
- **Aluguel de ações** (Q-81): a lei em que a regra se apoiava foi revogada em 2025.
- **Limite de R$ 20.000 e day trade:** nenhum exemplo da Receita mostra se as vendas de day trade entram no total.
- **Códigos de Bens e Direitos** fora dos três confirmados.

Os itens com número estão em [roadmap/questoes-em-aberto.md](../roadmap/questoes-em-aberto.md), salvo Q-71, decidida assim na fase 7 com a marca. Enquanto não forem confirmados, o módulo marca o resultado das categorias afetadas como "a conferir" (`rule_unverified`).

## Contas de saldo

Uma conta acompanhada por saldo não tem operações registradas, e por isso o módulo não consegue apurar imposto sobre ela. Para uma conta de negociação ativa, a plataforma informa o resultado declarado do ano e avisa que a apuração depende dos extratos da própria instituição.

## Fases

O módulo entrou na fase 7 ([especificação](../roadmap/especificacoes/fase-7-impostos.md)), no crate `pfip-tax`: bolsa brasileira, proventos e retenções, criptoativos em custódia brasileira, exterior e relatório anual. Renda fixa e fundos entraram antes, na fase 1, só como estimativa de valor líquido.

## Fontes

- Receita Federal, Perguntas e Respostas do IRPF 2026.
- Leis 11.033/2004, 14.754/2023, 15.270/2025; Lei Complementar 224/2025.
- Instrução Normativa RFB 2.291/2025.
- Leis 8.668/1993, 8.981/1995, 9.069/1995, 9.249/1995, 9.250/1995, 9.430/1996 e 9.959/2000.
- Instruções Normativas RFB 1.585/2015 e 2.180/2024.
- Decreto 6.306/2007 (IOF).
- Ato Declaratório Executivo Codar 16/2026 (código 1897).
- Guias de declaração publicados pela B3 em 2026.
