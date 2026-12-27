# Especificação — Fase 7: Impostos

**Situação:** aprovada pelo usuário em 2026-12-09, com todas as propostas da [seção 4](#4-decisões-pedidas-ao-usuário). Em implementação. As decisões tomadas durante a implementação estão na [seção 2.15](#215-decisões-da-implementação).  
**Roteiro:** [fases.md](../fases.md#fase-7-impostos)  
**Leia antes:** [dominio/impostos.md](../../dominio/impostos.md), [dominio/lancamentos.md](../../dominio/lancamentos.md), [dominio/calculos.md](../../dominio/calculos.md), [dominio/alocacao.md](../../dominio/alocacao.md), [ia/rotinas.md](../../ia/rotinas.md), [interface/dashboard.md](../../interface/dashboard.md)

> As fases 0 a 6 estão construídas, com a avaliação pendente. A regra de [fases.md](../fases.md) pede os critérios de saída da fase anterior antes de começar a seguinte. A fase 7 começa assim por pedido do usuário, e a avaliação das anteriores continua pendente.

> **Aviso.** O módulo é um apoio à apuração. O resultado deve ser conferido antes de pagar um DARF ou entregar a declaração. As regras desta especificação foram conferidas em **2026-12-09** nas fontes citadas em cada seção. O que não foi achado em fonte primária está dito, e o resultado afetado sai marcado "a conferir".

---

## 1. Objetivo e escopo

Ao final da fase 7, o usuário sabe quanto imposto deve no mês, de onde veio cada valor, o que precisa pagar e até quando. Tem também os dados do ano organizados nos blocos da declaração. A plataforma apura a bolsa brasileira e os criptoativos em custódia brasileira mês a mês, e o exterior ano a ano. Confere as retenções dos proventos e estima o imposto de uma venda antes de ela acontecer.

### Componentes novos

1. **Crate `pfip-tax`** ([backend.md](../../arquitetura/backend.md#pfip-tax)), código puro, sem `f64`/`f32`, com as mesmas regras do `clippy` de `pfip-domain`:
   - `rules`: os conjuntos de regras com vigência (seção 2.1).
   - `category`: a categoria de apuração de cada operação (seção 2.2).
   - `monthly`: apuração mensal da bolsa e dos criptoativos, saldos de prejuízo, IRRF e DARFs (seções 2.4 a 2.7).
   - `foreign`: apuração anual do exterior (seção 2.8).
   - `income`: proventos e conferência das retenções (seção 2.9).
   - `estimate`: imposto de uma venda hipotética (seção 2.12).
   - `annual`: blocos da declaração (seção 2.13).
2. **Domínio (`pfip-domain`):**
   - `position.rs`: o reprocessamento identifica o day trade e o deixa fora do preço médio (seção 2.3). Cada ganho realizado passa a levar data, conta, quantidade, valor da venda e a marca de day trade.
   - `alert.rs`: tipo de alerta `darf_due`.
   - `allocation.rs`: a simulação de rebalanceamento recebe o imposto estimado.
3. **Migração `migrations/0009_phase7_tax.sql`** (`CURRENT_SCHEMA_VERSION = 9`):
   - Tabelas `tax_payment` e `tax_carryforward`, de origem, e `tax_assessment`, derivada.
   - Tipo `darf_due` no `CHECK` de `alert`, com o índice único parcial recriado (FDB-18).
   - Rotinas `tax_month_assess` e `darf_due_reminder`.
   - Exportação lógica com 42 tabelas.
4. **7 ferramentas MCP novas (total: 81), no grupo `tax`** de [servidor-mcp.md](../../ia/servidor-mcp.md#grupos-de-ferramentas):
   - Leitura: `tax_month_get`, `tax_darf_list`, `tax_estimate`, `tax_year_get`, `tax_rules_get`.
   - Escrita reversível: `tax_payment_record` e `tax_carryforward_set`. A segunda não estava no catálogo (seção 4).
5. **Prompts `tax_month` e `tax_year`**, com os passos de [fluxos-de-trabalho.md](../../ia/fluxos-de-trabalho.md#apuração-mensal-de-imposto). O prompt `monthly_close` passa a executar o passo 6.
6. **Rotinas `tax_month_assess` e `darf_due_reminder`** (`pfip-scheduler`), que abrem e fecham os alertas de DARF.
7. **`rebalance_simulate`** devolve o imposto estimado. **`overview_get`** preenche `pending.darfs_due`.
8. **API HTTP (`pfip-http`):** as 3 leituras do dashboard em `POST /api/v1/call/*` (53 no total), com 3 fixtures novos (42 no total). Área SSE `tax`.
9. **Dashboard (`web/`):** tela **Impostos** (`/tax`), no grupo Planejamento; menu com 16 itens.
10. **Carteira de demonstração:** ganha os casos de imposto que faltam (seção 5).

### Fora do escopo

- Emitir DARF, e calcular multa e juros de um DARF vencido. A plataforma mostra o valor do período e manda conferir os acréscimos no programa da Receita.
- Apurar renda fixa, fundos e previdência. O imposto deles é retido pela instituição. Entram na visão anual pelo que os lançamentos registram, e a renda fixa entra em `tax_estimate`.
- Venda de imóvel ou de veículo. O caminho é o programa de ganho de capital da Receita ([impostos.md](../../dominio/impostos.md#imóveis-e-fgts)).
- Opções, termo, futuro, ouro e venda a descoberto. A plataforma não tem esses ativos.
- O imposto mínimo de alta renda. `tax_year_get` informa os componentes, sem o cálculo.
- IOF, de câmbio ou de previdência. Não é imposto de renda, e a plataforma não o calcula.
- O conjunto de regras de 2027 ([Q-77](../questoes-em-aberto.md)).
- Valor líquido em `position_list` e em `networth_get`. `tax_estimate` responde por posição.
- Cruzar os blocos com os informes de rendimentos. A IA lê os informes e compara; a plataforma entrega os blocos.
- Registrar pagamento ou saldo inicial pelo dashboard. Na fase 7, as duas escritas existem só pelo MCP, e a tela sugere o pedido para a IA.
- Carnê-leão.

---

## 2. Regras

### 2.1 Conjuntos de regras

Um `TaxRuleSet` tem `id`, `valid_from`, `valid_to`, `verified_on`, `verified_through` (o último ano-calendário para o qual foi conferido), `sources` e os valores abaixo. Fica escrito como dado em `pfip-tax`, com a fonte em comentário, no padrão do `FgcRuleSet`.

| Regra | Valor | Fonte |
|---|---|---|
| Ações, ETFs e BDRs, operações comuns | 15% do ganho líquido do mês | Lei 11.033/2004, art. 2º, II; IN RFB 1.585/2015, arts. 27, 56 e 57 |
| Day trade | 20% | Lei 11.033/2004, art. 2º, I; IN RFB 1.585/2015, art. 65 |
| FII e Fiagro | 20% | Lei 8.668/1993, arts. 18, II, e 20-D, II; IN RFB 1.585/2015, art. 37 |
| Isenção de ações | Total de vendas de ações à vista no mês de até R$ 20.000,00 | Lei 11.033/2004, art. 3º, I; IN RFB 1.585/2015, art. 59 |
| IRRF de operações comuns | 0,005% do valor da venda; dispensado quando o total do mês é de até R$ 1,00 | Lei 11.033/2004, art. 2º, §§ 1º, 4º e 5º; IN RFB 1.585/2015, art. 63 |
| IRRF de day trade | 1% do resultado positivo | IN RFB 1.585/2015, art. 65 |
| DARF da bolsa | Código 6015; vence no último dia útil do mês seguinte | IN RFB 1.585/2015, art. 56, § 5º |
| Vencimento em dezembro | O último dia útil do ano não conta: o DARF vence no dia útil anterior | Agenda Tributária de dezembro de 2024 e de 2025 (ADE Corat 18/2024 e 28/2025); Resolução CMN 4.880/2020, art. 3º |
| DARF mínimo | R$ 10,00; abaixo disso, o valor soma ao do mesmo código nos períodos seguintes | Lei 9.430/1996, art. 68 |
| Centavos | As frações de centavo são desprezadas no fim do cálculo | Lei 9.069/1995, art. 1º, § 5º |
| Criptoativos: isenção | Total de vendas no mês de até R$ 35.000,00 | Lei 9.250/1995, art. 22; Solução de Consulta Cosit 214/2021 |
| Criptoativos: alíquotas | 15% até R$ 5 milhões de ganho; 17,5% até R$ 10 milhões; 20% até R$ 30 milhões; 22,5% acima | Lei 8.981/1995, art. 21 |
| DARF de criptoativos | Código 4600 e, para vencimentos desde 2026-04-29, código 1897 | Ato Declaratório Executivo Codar 16/2026 |
| Criptoativos: informação mensal | Operações do mês acima de R$ 30.000,00 até junho de 2026; acima de R$ 35.000,00 desde julho de 2026 | IN RFB 1.888/2019, art. 6º; IN RFB 2.291/2025, arts. 5º e 19 |
| Exterior | 15% do rendimento líquido do ano, na declaração | Lei 14.754/2023, art. 2º; IN RFB 2.180/2024, arts. 9º a 12 |
| JCP | 15% retido até 2025; 17,5% desde 2026-01-01; definitivo | Lei 9.249/1995, art. 9º, §§ 2º e 3º, com a redação da Lei Complementar 224/2025 |
| Dividendos | Isentos. Desde 2026, 10% retido sobre o total quando a mesma empresa paga à mesma pessoa mais de R$ 50.000,00 no mês | Lei 9.250/1995, art. 6º-A, incluído pela Lei 15.270/2025 |
| Distribuição de ETF de renda variável | 15% retido | Lei 14.754/2023, art. 24 |
| Renda fixa | 22,5% até 180 dias; 20% até 360; 17,5% até 720; 15% acima | Lei 11.033/2004, art. 1º |
| Códigos de Bens e Direitos | Tabela da seção 2.13 | Programa IRPF 2026 |

**Conjuntos entregues:**

| `id` | Vigência | O que muda |
|---|---|---|
| `br-2024-01` | 2024-01-01 a 2025-12-31 | JCP a 15%; sem retenção sobre dividendos; DARF de cripto 4600; limite de informação de R$ 30.000,00 |
| `br-2026-01` | 2026-01-01 a 2026-02-28 | JCP a 17,5%; retenção de 10% sobre dividendos acima de R$ 50.000,00 |
| `br-2026-03` | 2026-03-01 a 2026-06-30 | DARF de cripto 1897. Março é o primeiro período com vencimento depois de 2026-04-29 |
| `br-2026-07` | Desde 2026-07-01, conferido até 2026 | Limite de informação de R$ 35.000,00 |

- Um mês usa o conjunto vigente no seu último dia. Um ano usa o vigente em 31 de dezembro.
- **Antes de 2024-01-01 não há conjunto.** `tax_month_get` recusa com `rules_unavailable`. O custo dos ativos continua vindo de todo o histórico; só a apuração não é feita. O prejuízo acumulado até ali entra pelo saldo inicial (seção 2.10).
- **Depois de `verified_through`,** a apuração usa o último conjunto e sai marcada `rules_not_reverified`, até as regras do ano novo serem conferidas (Q-77).
- Mudar uma regra é acrescentar um conjunto. Os casos de teste de um conjunto antigo ficam.

### 2.2 Categorias de apuração

A categoria é a unidade com alíquota e saldo de prejuízo próprios. Vem do tipo do ativo, da jurisdição da conta e da natureza da operação.

| Categoria | Operações | Regime |
|---|---|---|
| `exchange_common` | Vendas comuns de `stock_br`, `etf_br` e `bdr` em conta `br`. A resposta separa as linhas `stocks` e `etf_bdr`, porque só a primeira tem isenção | Mensal, DARF 6015 |
| `day_trade` | A parte de day trade das vendas de `stock_br`, `etf_br` e `bdr` em conta `br` | Mensal, DARF 6015 |
| `fii_fiagro` | Vendas de `fii` e `fiagro` em conta `br`, comuns ou de day trade | Mensal, DARF 6015 |
| `crypto` | Vendas de `crypto` e `stablecoin` em conta `br`, o que inclui a autocustódia | Mensal, DARF 4600 ou 1897 |
| `foreign` | Vendas, resgates e rendimentos em conta `foreign`, de qualquer tipo de ativo | Anual, na declaração |

- Só contas de modo `ledger` são apuradas. Uma conta de saldo aparece no relatório anual com o resultado declarado e o aviso de [impostos.md](../../dominio/impostos.md#contas-de-saldo).
- Renda fixa, `etf_fixed_income_br`, `fund`, `pension` e `fgts` não têm categoria: o imposto é retido na fonte ou não existe.
- `redemption` de ativo de bolsa, como a liquidação de um FII, não é apurado: o imposto é retido pela fonte. O mês sai com o motivo `redemption_not_assessed`.
- **Data do fato gerador:** a data do pregão (`date`), como faz o programa de renda variável da Receita (seção 4).

### 2.3 Day trade e preço médio

Fonte: Lei 9.959/2000, art. 8º, § 1º; IN RFB 1.585/2015, art. 65, §§ 2º a 4º.

- **Onde vale:** `buy` e `sell` do mesmo ativo, no mesmo dia, em contas `br` da mesma instituição, para `stock_br`, `etf_br`, `bdr`, `fii` e `fiagro`.
- **Casamento:** a primeira compra do dia com a primeira venda do dia, e assim por diante, na ordem de `sequence`, até a menor das duas quantidades. Um lançamento casado em parte é dividido na proporção da quantidade, com o valor e os custos.
- **Resultado do day trade:** valor das vendas casadas, menos os custos delas, menos o valor das compras casadas, menos os custos delas. A posição de dias anteriores não entra.
- **O que sobra é operação comum.** A compra que sobra entra no preço médio; a venda que sobra sai pelo preço médio.
- **Um só preço médio.** O casamento acontece no reprocessamento (`position.rs`), e `position_list` e a apuração usam o mesmo custo. Sem compra e venda do mesmo ativo no mesmo dia, nada muda em relação às fases anteriores.

Exemplo, sem custos: posição de 100 a 8,00. No dia, compra de 50 a 10,00 e venda de 80 a 11,00.

- Day trade: 50 casadas, resultado de 50 × (11,00 − 10,00) = **50,00**.
- Operação comum: 30 vendidas contra o preço médio de 8,00, ganho de 30 × (11,00 − 8,00) = **90,00**.
- Depois: posição de 70, preço médio de **8,00**.

### 2.4 Apuração mensal da bolsa

Para cada mês, em reais:

1. **Resultado de cada linha:** a soma dos ganhos e perdas das vendas do mês. O ganho de uma venda é o de [calculos.md](../../dominio/calculos.md#preço-médio-e-custo): valor bruto, menos custos, menos quantidade × preço médio.
2. **Isenção das ações:**
   - `stock_sales` é a soma do valor bruto de todas as vendas de `stock_br` do mês em contas `br`, comuns e de day trade, de todas as instituições.
   - Com `stock_sales` de até R$ 20.000,00 e resultado positivo na linha `stocks`, o ganho é isento: sai da categoria e vai para os rendimentos isentos do ano.
   - Resultado negativo na linha `stocks` entra na categoria, com isenção ou sem ela (IN RFB 1.585/2015, art. 59, § 1º).
   - O ganho isento não consome saldo de prejuízo (seção 4, Q-75).
3. **Resultado da categoria:** `exchange_common` é a linha `stocks` tributável mais a linha `etf_bdr`. `day_trade` e `fii_fiagro` são a soma das suas operações.
4. **Prejuízo:**
   - resultado negativo soma ao saldo da categoria, sem prazo;
   - resultado positivo consome o saldo até onde ele alcança, e o que resta é a base;
   - cada categoria tem o seu saldo, e um não compensa o outro.
5. **Imposto da categoria:** base × alíquota, com as frações de centavo desprezadas. É a exceção fiscal prevista em [calculos.md](../../dominio/calculos.md#convenções-numéricas).
6. **Imposto do mês:** a soma das três categorias, menos o IRRF usado (seção 2.5).

A resposta traz as operações do mês, uma por venda ou parte de venda: lançamento, ativo, quantidade, valor da venda, custo e resultado.

### 2.5 IRRF

- **Registrado:** a soma de `tax_withheld` dos lançamentos `sell` de ativos de bolsa em contas `br` no mês. É o único que abate o imposto.
- **Esperado**, só como informação:
  - operações comuns: 0,005% do total das vendas do mês, zero quando o resultado é de até R$ 1,00;
  - day trade: 1% do resultado positivo de cada dia e instituição, com as perdas do mesmo dia compensadas.
- Com IRRF esperado e nenhum registrado, a resposta traz o motivo `irrf_not_recorded` e manda conferir a nota de corretagem. A planilha de Negociação da B3 não traz o retido.
- **Uso:** o IRRF registrado no mês, mais o saldo de meses anteriores do mesmo ano, abate o imposto do mês nas três categorias. O que sobra passa ao mês seguinte, até dezembro.
- **Fim do ano:** o saldo de dezembro aparece no relatório anual e não passa para janeiro. O de operações comuns é abatido na declaração; o de day trade é restituído a pedido (IN RFB 1.585/2015, arts. 63, § 8º, e 65, §§ 8º e 9º).

### 2.6 DARF

Um DARF é um par de período e tributo. Não fica gravado: sai das apurações e dos pagamentos.

- **Tributos:** `exchange`, de código 6015, e `crypto`, de código 4600 ou 1897 conforme o conjunto de regras.
- **Valor do período:** o imposto do mês depois do IRRF, na bolsa, ou o imposto dos criptoativos.
- **Acumulado:** a soma dos períodos anteriores do mesmo tributo que ficaram abaixo de R$ 10,00 e não foram pagos.
- **Situação:**
  - `waived` (dispensado): valor mais acumulado maior que zero e menor que R$ 10,00. O valor passa ao período seguinte;
  - `due` (a pagar): valor mais acumulado de R$ 10,00 ou mais, com saldo a pagar;
  - `paid` (pago): os pagamentos do período cobrem o valor mais o acumulado.
- **Vencimento:** último dia útil do mês seguinte ao período, pelo calendário de feriados da fase 1. Em dezembro, o último dia útil do ano não conta.
- **Código:** o de cada conjunto de regras; um DARF `due` sai com o código em vigor hoje, que é o que a pessoa vai usar para pagar. Um DARF de criptoativos de 2025 ainda em aberto sai, assim, com 1897.
- **`overdue`:** hoje passou do vencimento e ainda há saldo. A resposta diz que há multa e juros e que a plataforma não os calcula.
- **Pagamento:** `tax_payment_record` grava período, código, valor principal, multa, juros, data e documento. O pagamento casa com o DARF pelo período e pelo tributo; 4600 e 1897 são o mesmo tributo, porque um DARF antigo pago depois de 2026-04-29 leva o código novo. Um pagamento não é apagado: desfazer o registro o anula.

### 2.7 Criptoativos em custódia brasileira

Fonte: Lei 9.250/1995, art. 22; Lei 8.981/1995, art. 21; Solução de Consulta Cosit 214/2021; Perguntas e Respostas IRPF 2026, perguntas 583, 653 e 679.

- **Total do mês:** a soma do valor bruto das vendas de `crypto` e `stablecoin` em contas `br`. A troca de um criptoativo por outro são dois lançamentos, uma venda e uma compra, pelo valor de mercado em reais na data.
- **Até R$ 35.000,00:** o ganho é isento e vai para os rendimentos isentos do ano.
- **Acima:** o ganho de todas as vendas do mês é tributado. Cada venda é apurada sozinha: a base é a soma das vendas com ganho, e uma venda com perda não abate outra. Não há saldo de prejuízo.
- **Alíquota:** a plataforma calcula a primeira faixa, de 15%. Quando o ganho somado do mesmo ativo, desde a primeira venda até o fim do ano seguinte, passa de R$ 5 milhões, o mês sai com o motivo `higher_bracket`.
- **Limite com vendas no exterior:** a Receita soma as vendas "no Brasil ou no exterior" para o limite, e a Lei 14.754/2023 pôs os criptoativos custodiados fora no regime anual. Quando as vendas em contas `br` ficam no limite e a soma com as de contas `foreign` passa dele, o mês sai com o motivo `crypto_limit_foreign_sales`.
- **Informação mensal:** a resposta soma o valor das compras, vendas e recompensas do mês em contas de autocustódia (`crypto_wallet`) e em corretoras estrangeiras, e diz se passou do limite do conjunto de regras. É um aviso: a declaração é feita pelo usuário, no sistema da Receita. Transferências não têm valor no lançamento e ficam fora da soma, e a resposta diz isso.
- **Não coberto:** recompensa (`reward`) como rendimento. Ela entra no custo pelo valor de mercado, como em [calculos.md](../../dominio/calculos.md#preço-médio-e-custo), e o mês com recompensa sai com o motivo `reward_not_assessed`.

### 2.8 Exterior

Fonte: Lei 14.754/2023, arts. 2º a 4º, 9º e 15; IN RFB 2.180/2024, arts. 9º a 12 e 57; Perguntas e Respostas IRPF 2026, perguntas 142, 469 e 474 a 476.

Para cada ano, com todas as contas `foreign` de modo `ledger`:

1. **Rendimentos:** `dividend`, `interest`, `fund_distribution` e `lending_fee`, pelo valor bruto, convertidos pela PTAX de venda da data do recebimento, que é a taxa gravada no lançamento.
2. **Ganhos e perdas:** o resultado em reais de cada `sell` e `redemption`. O custo usa a PTAX de venda da data de cada compra, e a venda, a da data da venda. A variação cambial do principal compõe o resultado.
3. **Resultado do ano:** rendimentos mais ganhos, menos perdas.
4. **Prejuízo:** resultado negativo vira saldo da categoria `foreign`, sem prazo. Resultado positivo consome o saldo, e o que resta é a base. Não compensa ganho no Brasil.
5. **Imposto:** base × 15%.
6. **Imposto pago no exterior:**
   - o `tax_withheld` de cada rendimento, convertido pela PTAX de compra do dia;
   - limitado, rendimento a rendimento, a 15% do valor bruto dele em reais, e no total ao imposto do ano;
   - a resposta mostra o imposto antes e depois do abatimento, com o motivo `foreign_tax_credit`: o abatimento depende de tratado ou de reciprocidade com o país, que a plataforma não conhece.
7. O imposto do exterior não vira DARF: é pago na declaração. `tax_year_get` o mostra como estimado.

- **Custo médio:** a norma não diz o método de custo para ativos no exterior. A plataforma usa o preço médio de [calculos.md](../../dominio/calculos.md#preço-médio-e-custo) (seção 4).
- **Saldo em conta:** a variação cambial de depósito não remunerado não é tributada, e a plataforma não a calcula.
- **Sem a taxa de compra** numa data, o abatimento daquele rendimento usa a taxa gravada no lançamento, com o motivo `fx_buy_rate_missing`.

### 2.9 Proventos e retenções

O módulo classifica cada provento no bloco da declaração e confere a retenção registrada contra a regra.

| Lançamento em conta `br` | Bloco | Conferência |
|---|---|---|
| `dividend` de `stock_br` | Rendimento isento | Desde 2026, soma por ativo e mês acima de R$ 50.000,00 pede retenção de 10% do total. Lucros de até 2025 aprovados no prazo da lei ficam fora, e a plataforma não sabe quais são: a diferença sai como aviso |
| `dividend` de `bdr` | "A conferir" (Q-70) | — |
| `jcp` | Tributação exclusiva, pelo valor líquido | Retido esperado: valor bruto × alíquota do conjunto |
| `fund_distribution` de `fii` e `fiagro` | Rendimento isento. As condições do fundo e do cotista (Lei 11.033/2004, art. 3º, III) não são verificadas, e a resposta diz isso | — |
| `fund_distribution` de `etf_br` | Tributação exclusiva | Retido esperado: 15% |
| `interest` e ganho de `redemption` de `treasury`, `bank_bond` e `corporate_bond` | Tributação exclusiva | Alíquota esperada pelo prazo de cada lote |
| `interest` e ganho de `redemption` de `exempt_bond` | Rendimento isento | — |
| `lending_fee` | Tributação exclusiva. "A conferir" (Q-81) | — |
| `come_cotas` | Listado como imposto antecipado, pela quantidade de cotas | — |

- Proventos em conta `foreign` entram na seção 2.8.
- Uma retenção registrada diferente da esperada em mais de R$ 0,01 aparece em `withholding_checks`, com o lançamento, o esperado e o registrado. A plataforma não corrige o lançamento.
- O reembolso de dividendo ou de JCP do aluguel de ações já entra como `dividend` ou `jcp` ([importacao.md](../../integracoes/importacao.md)) e segue a linha correspondente.

### 2.10 Saldo inicial de prejuízo

Quem já tinha prejuízo a compensar antes do histórico da plataforma informa o saldo, como consta da última declaração.

- `tax_carryforward_set` grava, por categoria (`exchange_common`, `day_trade`, `fii_fiagro` ou `foreign`), o prejuízo no início de um período: um mês, ou um ano para `foreign`.
- A apuração da categoria parte desse saldo e ignora os resultados anteriores ao período, que já estão dentro dele.
- Há um saldo inicial vivo por categoria. Gravar outro anula o anterior, e `audit_undo` desfaz.
- Sem saldo inicial, a categoria parte de zero no primeiro mês com conjunto de regras. Se houver venda da categoria antes dessa data, o primeiro mês apurado sai com o motivo `loss_before_rules_unknown`.

### 2.11 Cobertura e "a conferir"

Toda apuração leva `needs_review` e a lista `review_reasons`, cada item com código, texto e a que se refere.

| Código | Quando |
|---|---|
| `incomplete_history` | Alguma conta da jurisdição tem `history_complete_since` vazio ou depois do início do período. Lista as contas |
| `rules_not_reverified` | Período depois de `verified_through` |
| `rule_unverified` | A categoria depende de item não confirmado em fonte primária. Leva o identificador da questão |
| `loss_before_rules_unknown` | Seção 2.10 |
| `irrf_not_recorded` | Seção 2.5 |
| `redemption_not_assessed` | Seção 2.2 |
| `stock_limit_day_trade` | As vendas comuns de ações ficam no limite e a soma com as de day trade passa dele (seção 4) |
| `settlement_next_month` | Venda cuja liquidação cai no mês seguinte ao do pregão (seção 4) |
| `higher_bracket`, `crypto_limit_foreign_sales`, `reward_not_assessed` | Seção 2.7 |
| `foreign_tax_credit`, `fx_buy_rate_missing` | Seção 2.8 |
| `adjustment_in_period` | Há lançamento `adjustment` que muda o custo de ativo vendido no período |
| `code_unverified` | Código de Bens e Direitos não confirmado na Receita (seção 2.13) |

Itens não confirmados que marcam `rule_unverified`:

- saldo único de FII e Fiagro (Q-71), quando um tipo compensa o outro;
- dividendos de BDR (Q-70);
- aluguel de ações (Q-81);
- conta de negociação ativa acompanhada por saldo (Q-76).

### 2.12 Estimativa

`tax_estimate` recebe um ativo e uma quantidade ou um valor, com preço e data opcionais. O preço padrão é a última cotação, e a data padrão é hoje.

- **Bolsa, criptoativos e exterior:** a estimativa é a diferença entre a apuração do período com a venda e sem ela. Assim, o efeito de perder uma isenção ou de usar um saldo de prejuízo entra no número.
- **Renda fixa** (`treasury`, `bank_bond`, `corporate_bond`): ganho de cada lote, do mais antigo ao mais novo, pela alíquota do prazo. Resgate com menos de 30 dias leva o aviso de que o IOF não é estimado. `exempt_bond` sai como isento.
- **Sem estimativa**, com o motivo: `etf_fixed_income_br`, `fund`, `pension`, `fgts`, `trading_balance`, `real_estate` e `vehicle`.
- A resposta traz a categoria, o ganho, o imposto, a alíquota efetiva, o efeito no limite de isenção do mês (antes, depois e se a isenção se perde) e o prejuízo usado. Sempre com `estimate: true`.

**No rebalanceamento:**

- a venda de cada classe é distribuída entre as posições vendáveis da classe, na proporção do valor;
- a estimativa do conjunto é a diferença entre a apuração com todas as vendas simuladas e sem elas;
- `rebalance_simulate` passa a devolver `estimated_tax_brl` no total e por classe, com `tax_estimate_available: true`;
- as compras encolhem na proporção, para fechar a conta de [alocacao.md](../../dominio/alocacao.md#simulação-de-rebalanceamento);
- o imposto de cada classe é a parte do imposto conjunto proporcional ao imposto de cada venda calculada sozinha (ou ao valor vendido, quando nenhuma dá imposto), com os centavos distribuídos para a soma das classes fechar com o total;
- as posições sem estimativa aparecem em `tax_not_estimated`, com classe, ativo, conta, valor vendido e motivo, e `tax_estimate_partial: true` diz que o total é parcial;
- com `as_of` antes de hoje não há estimativa: `tax_estimate_available` volta `false`, com o motivo em `tax_note`, porque a apuração usa as regras e o calendário de hoje.

### 2.13 Relatório anual

`tax_year_get` devolve os blocos de [impostos.md](../../dominio/impostos.md#declaração-anual):

- **Bens e Direitos:** um item por conta e ativo com posição em 31 de dezembro do ano ou do ano anterior. Traz grupo, código, instituição, identificador do ativo, quantidade e o custo nas duas datas. O custo do item é a quantidade na conta × o preço médio da jurisdição; no exterior, em reais pela PTAX de venda de cada compra. A plataforma lista todos os itens; os valores mínimos que obrigam a declarar cada um ficam com o usuário.
- **Rendimentos isentos** e **tributação exclusiva:** pelas linhas da seção 2.9, com total e quebra por ativo. Entram também os ganhos isentos de ações e de criptoativos.
- **Renda variável:** mês a mês, o resultado de cada categoria, o prejuízo compensado, a base, o imposto, o IRRF e o que foi pago.
- **Criptoativos:** mês a mês, vendas, ganho, isenção e imposto.
- **Exterior:** as parcelas da seção 2.8.
- **Prejuízos a compensar** em 31 de dezembro, por categoria, e o **IRRF não usado** do ano.
- **Conferência das retenções** (`withholding_checks`).
- **Contas de saldo:** o resultado declarado do ano, com o aviso de que a apuração depende dos documentos da instituição.
- **Componentes do imposto mínimo:** dividendos, JCP, ganhos líquidos de bolsa, rendimentos do exterior e o que foi retido sobre dividendos, sem cálculo.

Códigos de Bens e Direitos, do programa IRPF 2026:

| Ativo | Grupo/código | Situação em 2026-12-09 |
|---|---|---|
| `cash` | 06/01 | Confirmado na Receita. Saldo no exterior pela PTAX de venda de 31 de dezembro |
| `crypto` de símbolo `BTC`; demais `crypto`; `stablecoin` | 08/01; 08/02; 08/03 | Confirmado na Receita |
| `pension` VGBL | 99/06, pelo valor dos prêmios pagos | Confirmado na Receita. PGBL não entra em Bens e Direitos |
| `stock_br` | 03/01 | Nome oficial conferido; número só em fonte secundária |
| `treasury`, `bank_bond`, `corporate_bond` | 04/02 | Idem |
| `exempt_bond` | 04/03; poupança em 04/01 | Idem |
| `bdr` | 04/04 | Idem |
| `fund` | 07/01 | Idem. Fundo de ações usa 07/04, e o cadastro não distingue os dois |
| `fiagro`; `fii` | 07/02; 07/03 | Idem |
| `etf_br`; `etf_fixed_income_br` | 07/06; 07/08 | Idem |
| `etf_foreign` | 07/99 | Idem |
| `stock_foreign`, `reit` | 04/99 | Divergente: guias dizem 03/01, e o manual da Receita manda participação não controlada no exterior para 04/99 |
| `fgts`, `trading_balance`, `real_estate`, `vehicle` | Fora do relatório | — |

- Só os itens "Confirmado na Receita" saem sem marca. Os demais saem com `code_unverified`.
- Os códigos do programa de 2027 não tinham sido publicados. O relatório de 2026 usa a mesma tabela, e todos os códigos saem com `rules_not_reverified`.

### 2.14 Rotinas e alertas

| Rotina | Agenda | O que faz |
|---|---|---|
| `tax_month_assess` | `monthly 5 08:00` | Refaz as apurações e reconcilia os alertas de DARF |
| `darf_due_reminder` | `daily 09:00` | Reconcilia os alertas de DARF, para a severidade subir perto do vencimento |

- **Condição:** um DARF `due` com saldo. Tipo `darf_due`, assunto `month`, chave `darf_due:<tributo>:<período>`.
- **Severidade:** `attention`; `urgent` a 7 dias corridos do vencimento ou depois dele (`urgent_days`, na configuração da rotina).
- O alerta fecha como `resolved` quando o DARF é pago ou deixa de existir. `tax_payment_record`, `tax_carryforward_set` e o desfazer de cada um reconciliam na mesma transação, como `system:darf_due_reminder`.
- Um alerta dispensado reabre quando a severidade sobe, pela regra da fase 5.
- Título e texto sem valor em moeda; os valores ficam em `data`.
- O resumo da execução traz só contagens.
- `overview_get.pending.darfs_due` conta os DARFs `due` com saldo.

### 2.15 Decisões da implementação

Pontos que a especificação aprovada não fixava e que a implementação decidiu assim:

- **Apuração derivada:** a tabela `tax_assessment` é refeita em toda escrita que reprocessa lançamentos, na mesma transação. Um erro na apuração faz a escrita falhar, em vez de deixar a tabela velha.
- **Arredondamento:** os valores em reais das respostas saem com duas casas, pelo arredondamento bancário (meio para o par). O imposto continua com as frações de centavo desprezadas (seção 4).
- **Saldo antes de 2024:** quando há vendas de uma categoria antes do primeiro conjunto de regras e nenhum saldo inicial informado, a categoria sai `loss_before_rules_unknown` e parte de zero.
- **Liquidação no mês seguinte:** `settlement_next_month` só aparece quando o lançamento tem `settlement_date` gravada. Sem ela, a plataforma não presume o prazo de liquidação.
- **Retenção da renda fixa:** `withholding_checks` só confere o resgate de um título com os lotes gravados, porque a alíquota depende do prazo de cada lote. Sem os lotes, o resgate fica fora da conferência; no mês, todo resgate sai `redemption_not_assessed`.
- **Estimativa na bolsa:** a diferença é medida no imposto das categorias antes do IRRF, para que o saldo de IRRF do mês não esconda o imposto da venda.
- **Prazo do IOF:** o aviso de IOF da renda fixa usa `fixed_income_iof_days` (30) do conjunto de regras.
- **Relatório anual:** além dos blocos da seção 2.13, traz o saldo em dinheiro das contas nas duas datas, as contas de previdência e as contas de saldo de corretoras de negociação, estas com aportes líquidos, resultado e `needs_review`.

---

## 3. Contratos

### 3.1 SQL

```sql
CREATE TABLE tax_payment (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  period TEXT NOT NULL,
  revenue_code TEXT NOT NULL,
  amount TEXT NOT NULL,
  amount_approx REAL AS (CAST(amount AS REAL)) STORED,
  fine TEXT, interest TEXT,
  paid_on TEXT NOT NULL,
  document_id INTEGER REFERENCES document (id),
  notes TEXT,
  created_by TEXT NOT NULL, created_at TEXT NOT NULL,
  voided_at TEXT, void_reason TEXT
);
CREATE INDEX idx_tax_payment_period ON tax_payment (period, revenue_code);

CREATE TABLE tax_carryforward (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  category TEXT NOT NULL CHECK (category IN (
    'exchange_common', 'day_trade', 'fii_fiagro', 'foreign'
  )),
  period TEXT NOT NULL,
  loss TEXT NOT NULL,
  notes TEXT,
  created_by TEXT NOT NULL, created_at TEXT NOT NULL,
  voided_at TEXT
);
CREATE UNIQUE INDEX idx_tax_carryforward_live
  ON tax_carryforward (category) WHERE voided_at IS NULL;

CREATE TABLE tax_assessment (
  period TEXT NOT NULL,
  category TEXT NOT NULL CHECK (category IN (
    'exchange_common', 'day_trade', 'fii_fiagro', 'crypto', 'foreign'
  )),
  jurisdiction TEXT NOT NULL CHECK (jurisdiction IN ('br', 'foreign')),
  rule_set TEXT NOT NULL,
  sales_total TEXT NOT NULL,
  result TEXT NOT NULL,
  exempt_gain TEXT NOT NULL,
  loss_used TEXT NOT NULL,
  loss_balance TEXT NOT NULL,
  tax_base TEXT NOT NULL,
  tax TEXT NOT NULL,
  tax_approx REAL AS (CAST(tax AS REAL)) STORED,
  needs_review BOOLEAN NOT NULL,
  review_reasons TEXT NOT NULL DEFAULT '[]'
);
CREATE UNIQUE INDEX idx_tax_assessment_key
  ON tax_assessment (period, category, jurisdiction);

ALTER TABLE alert
  MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN (
    'allocation_drift', 'stale_valuation', 'missing_price', 'maturity',
    'month_close', 'routine_failed', 'integrity',
    'concentration_limit', 'fgc_limit', 'reserve_shortfall', 'sharp_drop',
    'darf_due'
  ));

INSERT INTO routine (name, schedule, enabled, config) VALUES
  ('tax_month_assess', 'monthly 5 08:00', true, '{}'),
  ('darf_due_reminder', 'daily 09:00', true, '{"urgent_days":7}');
```

- `period` é `AAAA-MM`, ou `AAAA` na categoria `foreign`.
- `tax_assessment` é derivada: é refeita inteira junto com `position`, `holding` e `lot`, a cada reprocessamento. Tem uma linha por período e categoria com operação, imposto ou saldo de prejuízo. As leituras calculam dos lançamentos; a tabela serve a `sql_query` e à exportação.
- `tax_payment` e `tax_carryforward` são dados de origem: entram na exportação lógica e nunca são apagados.
- O `MODIFY COLUMN` em `alert` recria `idx_alert_live_group` logo depois (FDB-18).
- O SQL segue o dialeto já usado nas migrações `0001` a `0008`. Qualquer limite novo do FerrousDB segue a regra de [AGENTS.md](../../../AGENTS.md#ferrousdb).

### 3.2 Ferramentas

Todas no grupo `tax`. As leituras e as duas escritas aceitam `scenario`.

- **`tax_month_get`** (L): `{ month, scenario? }` → `{ month, rule_set: { id, verified_on, verified_through }, categories: [{ category, sales_total_brl, result_brl, exempt_gain_brl, loss_before_brl, loss_used_brl, loss_after_brl, tax_base_brl, rate_pct, tax_brl, lines?, exemption?: { limit_brl, sales_total_brl, applied }, reporting?, needs_review, review_reasons }], irrf: { recorded_brl, expected_brl, balance_before_brl, used_brl, balance_after_brl }, darfs: [...], operations: { count, items }, needs_review, review_reasons, disclaimer }`. `operations.items` traz no máximo 200 operações.
- **`tax_darf_list`** (L): `{ year?, status?, scenario? }` → `{ as_of, items: [{ period, tax, revenue_code, label, amount_brl, carried_in_brl, total_brl, paid_brl, balance_brl, due_date, status, overdue, payments: [{ id, paid_on, revenue_code, amount_brl }] }], totals: { due_brl, paid_brl } }`. Sem `year`, o ano corrente e tudo o que ainda está `due`.
- **`tax_payment_record`** (E): `{ period, revenue_code, amount, paid_on, fine?, interest?, document_id?, notes? }` → `{ payment, darf }`. Recusa código que nenhum conjunto de regras conhece, data futura e valor que não seja positivo. Auditado e desfeito por `audit_undo`.
- **`tax_carryforward_set`** (E): `{ category, period, loss, notes? }` → `{ carryforward, replaced? }`. Auditado e desfeito.
- **`tax_estimate`** (L): `{ asset_id, account_id?, quantity? | amount?, unit_price?, date?, scenario? }` → `{ estimate: true, asset, category, regime, quantity, sale_brl, cost_brl, gain_brl, tax_brl, effective_rate_pct, month_effect?: { limit_brl, sales_before_brl, sales_after_brl, exemption_lost }, loss_used_brl, notes, needs_review, review_reasons }`. `regime` é `monthly`, `annual`, `withheld`, `exempt` ou `not_estimated`.
- **`tax_year_get`** (L): `{ year, scenario? }` → os blocos da seção 2.13: `assets`, `exempt_income`, `exclusive_income`, `variable_income`, `crypto`, `foreign`, `loss_balances`, `irrf_unused_brl`, `withholding_checks`, `balance_accounts`, `minimum_tax_components`, `needs_review`, `review_reasons`, `disclaimer`.
- **`tax_rules_get`** (L): `{ date? }` → o conjunto vigente na data, com todos os valores da seção 2.1, `verified_on`, `verified_through`, as fontes e os itens não confirmados.
- **`rebalance_simulate`**: `estimated_tax_brl` e `tax_estimate_available` preenchidos, `estimated_tax_brl` por classe, `tax_estimate_partial` e a lista `tax_not_estimated: [{ allocation_class_id, asset_id, asset_name, account_id, account_name, sale_brl, reason }]`.
- **`overview_get`**: `pending.darfs_due` com a contagem.
- **Erro novo:** `rules_unavailable`, para período sem conjunto de regras.
- **Perfis:** `unattended` e `read_only` leem tudo. As duas escritas pedem o perfil `full`.
- Toda resposta de apuração leva `disclaimer`, o aviso fixo de que o resultado é um apoio e deve ser conferido.

### 3.3 HTTP e eventos

- Ficam liberadas na API `tax_month_get`, `tax_darf_list` e `tax_year_get`, com um fixture cada.
- `tax_payment`, `tax_carryforward` e `tax_assessment` disparam a área `tax`.

### 3.4 Tela Impostos (`/tax`)

Segue [dashboard.md](../../interface/dashboard.md#impostos-tax--fase-7) e o guia de [telas e fluxos](../../interface/design/telas-e-fluxos.md).

- **Cabeçalho:** seletor de mês e de ano no endereço (`?month=AAAA-MM&year=AAAA`), o conjunto de regras usado com a data da conferência, e o aviso fixo.
- **Mês:** uma linha por categoria, com vendas, resultado, isenção, prejuízo compensado, base, alíquota e imposto. Abaixo, o IRRF registrado e o esperado, e as operações do mês.
- **DARFs:** período, código, valor, acumulado, pago, vencimento e situação. Um DARF vencido aparece destacado.
- **Prejuízos a compensar:** o saldo de cada categoria no fim do mês escolhido.
- **Ano:** os blocos de `tax_year_get`, cada um numa seção que abre e fecha.
- **"A conferir"** aparece junto da categoria, do item ou do bloco afetado, com o texto do motivo.
- O modo discreto esconde os valores e deixa alíquotas, datas e situações.
- Sem conjunto de regras para o mês, a tela diz desde quando a apuração é feita.
- **Alertas:** `darf_due` ganha rótulo, entra no filtro e leva a Impostos no mês do DARF.
- **Menu:** Impostos entra em Planejamento, depois de Metas.

### 3.5 Prompts

- **`tax_month`** (`month`):
  - confirmar que as operações do mês estão registradas (`data_quality_get`, `entry_list`);
  - apurar (`tax_month_get`) e listar o que há a pagar (`tax_darf_list`);
  - depois do pagamento, registrá-lo (`tax_payment_record`).
  - A IA explica cada valor, repete todo motivo de "a conferir" e pergunta pelo IRRF da nota de corretagem quando ele não está registrado.
- **`tax_year`** (`year`):
  - guardar os informes de rendimentos (`document_register`) e levantar os blocos (`tax_year_get`);
  - comparar bloco a bloco com os informes e listar as divergências;
  - gravar o relatório (`report_create`, tipo `tax_year`).
- Nos dois, a plataforma não recomenda: a IA mostra os números, e a pessoa confere e paga.

---

## 4. Decisões pedidas ao usuário

### Desenho

| Item | Proposta |
|---|---|
| Começar a fase 7 | Com a avaliação das fases 0 a 6 pendente, como na fase 6. Pedida pelo usuário em 2026-12-09 |
| Cobertura | Apurar desde 2024-01-01, com os quatro conjuntos da seção 2.1. Antes disso, só o saldo inicial de prejuízo |
| Ferramenta nova | `tax_carryforward_set`, a sétima do grupo. Sem ela, quem tem prejuízo de antes do histórico não chega a uma apuração certa |
| Um só preço médio | O casamento do day trade entra no reprocessamento, e `position_list` e a apuração usam o mesmo custo (seção 2.3) |
| IRRF | Só o `tax_withheld` registrado abate o imposto. O esperado pela regra aparece ao lado, como informação. Alternativa: abater o esperado quando nada foi registrado |
| Criptoativos: faixas | Só a faixa de 15% é calculada. Ganho acima de R$ 5 milhões sai "a conferir" |
| Rebalanceamento | Venda de cada classe distribuída entre as posições na proporção do valor (seção 2.12) |

### Pontos sem resposta em fonte primária

| Item | O que se achou | Proposta |
|---|---|---|
| Limite de R$ 20.000,00 e day trade | A lei fala no total de vendas de ações à vista no mês. Nenhum exemplo da Receita mostra se as vendas de day trade entram | Somar as vendas comuns e as de day trade, e marcar `stock_limit_day_trade` quando a escolha muda o resultado |
| Data do fato gerador | O programa de renda variável da Receita apura pelo pregão. A pergunta 745 do Perguntas e Respostas conta o prazo pelo mês da liquidação | Usar o pregão. Venda liquidada no mês seguinte sai com `settlement_next_month` |
| Centavos | Nenhuma norma de imposto trata disso. A Lei 9.069/1995 manda desprezar as frações no fim, e o exemplo do manual da Receita é compatível | Desprezar as frações de centavo do imposto |
| Custo no exterior | A norma dá a taxa de câmbio e não dá o método de custo | Preço médio, como no Brasil |
| Códigos de Bens e Direitos | Só saldo em conta, criptoativos e VGBL têm o número confirmado na Receita. Ação no exterior diverge | Usar a tabela da seção 2.13, com `code_unverified` no resto |

### Questões em aberto de imposto

| Questão | O que se achou em 2026-12-09 | Proposta |
|---|---|---|
| Q-70: dividendos de BDR | O Perguntas e Respostas IRPF 2026 e a IN RFB 2.180/2024 não citam BDR. As fontes secundárias divergem | Continua aberta. A linha sai "a conferir" |
| Q-71: prejuízo de FII e Fiagro | A IN RFB 1.585/2015, art. 37, § 2º, fala em "fundo da mesma espécie" e não cita Fiagro. O programa da Receita usa um grupo só, sem separar day trade | Um saldo só. Quando um tipo compensa o outro, o mês sai "a conferir". Resolvida, com essa marca |
| Q-72: IOF de câmbio | 1,10% na remessa com finalidade de investimento (Decreto 6.306/2007, art. 15-B, XXI-A) | Resolvida: a plataforma não calcula IOF, e o custo da remessa entra em `fx_conversion` |
| Q-73: IOF em VGBL | Desde 2026, alíquota zero até R$ 600.000,00 de aportes no ano, somadas as seguradoras, e 5% sobre o excedente (Decreto 6.306/2007, art. 22, § 1º) | Resolvida: fora do módulo, porque previdência é conta de saldo |
| Q-74: contestações da retenção sobre dividendos | ADI 7912 no STF, sem julgamento de mérito. A liminar só prorrogou um prazo de transição; a retenção continua | Resolvida: não muda o cálculo, porque a retenção é da empresa e a plataforma só a confere |
| Q-75: meses isentos e prejuízo | O prejuízo de mês com isenção soma ao saldo (IN RFB 1.585/2015, art. 59, § 1º). O ganho isento não consome saldo: é o que mostra o manual do programa da Receita, sem texto de norma | Resolvida, como na seção 2.4 |
| Q-76: contas de negociação ativa | Nenhuma orientação oficial | Continua aberta. A plataforma informa o resultado declarado do ano |
| Q-77: mudanças em andamento | Imposto mínimo em vigor para 2026. IOF sobre títulos isentos: só o anúncio de 2026-12-07, sem decreto. PL 5853/2026, de imposto sobre títulos isentos, em comissão. PL 5855/2026, de JCP a 20%, sem despacho | Continua aberta, a cada ano. O conjunto vale até 2026 |
| Q-78: come-cotas | Regra confirmada (Lei 14.754/2023, art. 17) | Resolvida: o lançamento `come_cotas` já reduz as cotas; a apuração não calcula fundos e só lista as ocorrências do ano |
| Q-81: aluguel de ações | A IN RFB 1.585/2015, arts. 73 e 74, trata a remuneração como renda fixa, retida e exclusiva, e o reembolso de JCP como líquido. A Lei 15.265/2025 revogou os artigos da Lei 13.043/2014 em que ela se apoia, e a regra nova não foi conferida. A B3 não diz se a planilha traz o valor bruto ou o líquido | Continua aberta. A linha sai "a conferir" |

---

## 5. Critérios de pronto

- **Casos conferidos à mão antes do código,** um por regra de cada conjunto:
  - ações com vendas abaixo, iguais e acima de R$ 20.000,00; ganho isento que não consome prejuízo; prejuízo em mês isento;
  - ETF e BDR sem isenção, somados às ações na mesma categoria;
  - prejuízo de um mês compensado em parte e por inteiro nos seguintes; categorias que não se compensam;
  - day trade puro, day trade com posição anterior (o exemplo da seção 2.3), compra que sobra, venda que sobra, lançamento dividido e duas instituições no mesmo dia;
  - FII e Fiagro a 20%, com day trade na mesma categoria;
  - imposto com fração de centavo desprezada;
  - IRRF registrado que abate, sobra que passa de mês e para em dezembro; IRRF esperado com o total do mês abaixo e acima de R$ 1,00;
  - DARF abaixo de R$ 10,00 que acumula e depois passa do mínimo; vencimento com feriado no fim do mês e em dezembro; pagamento parcial e total;
  - criptoativos com vendas abaixo e acima de R$ 35.000,00; perda que não abate ganho; troca entre criptoativos; códigos 4600 e 1897;
  - exterior com ganho que inclui variação cambial, perda levada ao ano seguinte e imposto pago fora dentro e acima do limite;
  - JCP a 15% em 2025 e a 17,5% em 2026; dividendo acima de R$ 50.000,00 no mês;
  - o mês de mudança de cada conjunto, e um mês antes de 2024;
  - saldo inicial de prejuízo, e a troca dele;
  - estimativa que perde a isenção, que usa prejuízo e de renda fixa em cada faixa de prazo;
  - Bens e Direitos com posição nas duas datas, numa só e em duas contas.
- **Propriedades:**
  - reapurar dá o mesmo resultado;
  - o saldo de prejuízo nunca fica negativo;
  - a soma do resultado de day trade com o das operações comuns é o resultado total das vendas;
  - sem compra e venda no mesmo dia, o reprocessamento dá as mesmas posições e custos de antes;
  - a estimativa de uma venda de quantidade zero é zero.
- **Capacidades:**
  - comportamento, contrato, auditoria, simulação, idempotência, desfazer e perfil das 7 ferramentas;
  - `scenario` nas que o aceitam;
  - `darf_due` aberto, elevado a urgente, resolvido pelo pagamento e reaberto pelo pagamento desfeito.
- **Contratos:** ferramentas no retrato do catálogo MCP (81), OpenAPI e fixtures (42) atualizados, fixtures decodificados no frontend.
- **Carteira de demonstração:** ganha, em 2026, um mês com venda de ações acima do limite, um day trade, um prejuízo compensado, uma venda de criptoativos acima do limite e um DARF pago. Os fixtures anteriores são regerados.
- **Verificações:** `cargo fmt`, `clippy -D warnings` com a regra de ponto flutuante ativa em `pfip-tax`, testes do workspace e do frontend, `cargo audit` e `check-docs` limpos; cobertura de linhas acima de 80%.
- **Documentos atualizados:**
  - [impostos.md](../../dominio/impostos.md): regras conferidas, categorias, código 1897, códigos de bens;
  - [calculos.md](../../dominio/calculos.md) e [lancamentos.md](../../dominio/lancamentos.md): day trade no preço médio;
  - [alocacao.md](../../dominio/alocacao.md), [ferramentas.md](../../ia/ferramentas.md), [servidor-mcp.md](../../ia/servidor-mcp.md), [rotinas.md](../../ia/rotinas.md) e [fluxos-de-trabalho.md](../../ia/fluxos-de-trabalho.md);
  - [banco-de-dados.md](../../arquitetura/banco-de-dados.md), [api-http.md](../../arquitetura/api-http.md) e [dashboard.md](../../interface/dashboard.md);
  - o glossário e as [questões em aberto](../questoes-em-aberto.md).
- **Critérios de saída de [fases.md](../fases.md),** demonstrados pelo usuário com o banco real:
  1. a apuração de um mês com vendas foi conferida com um cálculo independente;
  2. o relatório de um ano foi comparado com os informes de rendimentos;
  3. os itens não verificados de imposto estão resolvidos ou marcados "a conferir" no resultado.
