# Fluxo de caixa, projeções e metas

A plataforma acompanha o fluxo de caixa só no nível necessário para duas coisas: medir quanto o usuário consegue poupar e projetar a evolução do patrimônio.

## Fluxo de caixa mensal

O usuário informa, uma vez por mês, dois números: **receita total** e **despesa total**. Não há categorias de gasto, por decisão de escopo registrada em [01-visao.md](../01-visao.md).

### Registro (`cashflow_month`)

| Campo | Significado |
|---|---|
| `month` | Mês de referência |
| `income` | Receita total do mês, líquida de impostos sobre o salário |
| `expenses` | Despesa total do mês |
| `notes` | Observação: um gasto atípico, uma receita extraordinária |
| `extraordinary_income`, `extraordinary_expenses` | Parte da receita e da despesa que não se repete |

A separação do que é extraordinário evita que um mês atípico distorça as médias usadas nas projeções.

### Medidas derivadas

| Medida | Cálculo |
|---|---|
| Poupança do mês | Receita − despesa |
| Taxa de poupança | Poupança ÷ receita |
| Aporte líquido do mês | Compras − vendas − renda em dinheiro, mais depósitos em contas de saldo |
| Diferença | Poupança − aporte líquido |
| Despesa média recorrente | Média de 12 meses da despesa sem a parte extraordinária |
| Renda passiva | Proventos do mês, vindos dos lançamentos |
| Cobertura da despesa | Renda passiva média de 12 meses ÷ despesa média recorrente |

A **diferença** entre poupança e aporte mostra dinheiro que foi poupado e não foi investido, ou o contrário. Uma diferença grande e persistente indica saldo parado em conta, ou dado faltando.

O aporte líquido e a renda passiva não são informados: vêm dos lançamentos. O usuário só informa receita e despesa.

### Coleta

No fechamento mensal, a IA pergunta os dois números se ainda não foram registrados. Sem eles, o fechamento prossegue e as medidas que dependem do fluxo de caixa aparecem como indisponíveis.

## Projeções

Uma projeção responde: "mantidas estas premissas, como o patrimônio evolui?". O resultado depende inteiramente das premissas, e por isso elas são explícitas, pertencem ao usuário e ficam gravadas na política.

### Premissas (`assumptions`)

Todas em percentual ao ano, em termos reais, como texto decimal (`"6.0"` é 6% ao ano).

| Premissa | Obrigatória | Significado |
|---|---|---|
| `expected_real_return` | Sim | Retorno real anual esperado, por classe de alocação (`{ "acoes_br": "6.0" }`), para toda classe com alvo maior que zero |
| `inflation` | Para a série nominal | Inflação anual esperada |
| `monthly_contribution` | Não | Aporte mensal, em reais. Sem ela, a média do aporte líquido dos últimos 12 meses |
| `contribution_growth` | Não | Crescimento real anual do aporte. Sem ela, zero |
| `withdrawal_rate` | Para independência financeira | Taxa de retirada anual |
| `goods_real_growth` | Para incluir bens | Valorização real anual de imóveis, veículos e FGTS |
| `expected_volatility` | Para a simulação por sorteio | Desvio padrão anual do retorno real, por classe |
| `scenarios` | Não | Cenários além do `base`, como `pessimistic` e `optimistic`. Cada um substitui só as premissas que informa |

Sem `expected_real_return`, a projeção é recusada com a lista das classes que faltam. A resposta sempre diz de onde veio cada premissa: da política, da chamada ou de um padrão calculado.

A plataforma não traz valores de retorno esperado embutidos. No cadastro da política, a IA explica o que cada premissa significa, pode mostrar o histórico da própria carteira e das referências como contexto, e o usuário escolhe os números.

### Projeção determinística

Para cada cenário de premissas, mês a mês:

```
taxa mensal         m   = (1 + R)^(1/12) − 1
patrimônio do mês   V_t = V_{t−1} × (1 + m) + C_t
aporte do mês       C_t = C × (1 + g)^⌊(t−1)/12⌋
```

- `R` é o retorno da carteira: a média dos retornos esperados das classes, ponderada pelos **alvos** da política. A projeção supõe que a carteira será mantida no alvo.
- O aporte entra no fim do mês e cresce uma vez por ano, pela taxa `g` de `contribution_growth`.
- A série nominal é `V_t × (1 + inflação)^(t/12)`.
- O arredondamento para centavos acontece só na saída.
- Tudo é calculado em valores reais, ou seja, em moeda de hoje. A ferramenta também devolve a série em valores nominais, aplicando a inflação esperada.
- O ponto de partida é a carteira investível atual. Imóveis, veículos e FGTS podem ser incluídos, com premissa própria de valorização.

### Saída

Série mensal ou anual, por cenário, com patrimônio, total aportado e total rendido. Mais os marcos: em que data cada meta é atingida em cada cenário. O horizonte vai de 1 a 1200 meses, com 360 por padrão.

### Simulação com incerteza

A simulação por sorteio entra na fase 6, junto com a projeção determinística (decidido em 2026-12-08). Em vez de um retorno fixo, sorteia o retorno de cada classe a cada ano e devolve a faixa de resultados e a proporção de simulações que atinge cada meta.

- A cada ano de cada simulação, o retorno real de cada classe sai de uma normal com a média de `expected_real_return` e o desvio de `expected_volatility`, limitado a −100%.
- As classes são sorteadas de forma independente, sem correlação entre elas. A resposta diz isso.
- O retorno da carteira no ano é a média ponderada pelos alvos, com a carteira reequilibrada uma vez por ano. Dentro do ano, o patrimônio segue a regra determinística, com a taxa mensal do ano sorteado.
- O gerador de números é escrito no código e usa uma semente: a mesma semente e as mesmas premissas dão o mesmo resultado. A semente padrão é 1.
- A saída traz os percentis 10, 50 e 90 do patrimônio em cada ponto, a proporção de simulações que alcança cada meta até a data desejada e a data mediana em que ela é alcançada.
- São 1000 simulações por padrão, de 100 a 10000, só sobre o cenário `base` das premissas.

## Metas

Uma meta (`goal`) é um valor a atingir até uma data.

| Campo | Significado |
|---|---|
| `name` | Nome da meta |
| `target_amount` | Valor, em moeda de hoje |
| `target_date` | Data desejada. Opcional |
| `scope` | Sobre o que a meta é medida: patrimônio total, carteira investível ou uma classe |
| `kind` | `amount` (valor fixo) ou `financial_independence` |
| `priority` | Ordem entre as metas |

### Acompanhamento

Uma meta tem escopo: patrimônio total (`net_worth`), carteira investível (`investable`) ou uma classe (`class:<código>`), e situação `active`, `achieved` ou `archived`. Para cada meta, a plataforma calcula:

| Medida | Significado |
|---|---|
| Progresso | Valor atual ÷ valor da meta |
| Data projetada | Quando a meta é atingida em cada cenário de premissas |
| Aporte necessário | Aporte mensal que atinge a meta na data desejada, no cenário base. O patrimônio projetado é linear no aporte, e o valor sai de duas projeções: com aporte zero e com aporte de R$ 1, com o mesmo crescimento |
| Folga ou atraso | Diferença entre a data projetada e a desejada |

### Independência financeira

A meta do tipo `financial_independence` não tem valor fixo. Ele é derivado:

```
valor da meta = despesa anual recorrente ÷ taxa de retirada
```

A despesa anual é 12 vezes a média mensal recorrente de até 12 meses do fluxo de caixa, e a taxa de retirada vem das premissas. Como a despesa muda, o valor da meta é recalculado a cada fechamento, e a variação fica visível. Sem fluxo registrado ou sem taxa de retirada, o valor sai indisponível, com o motivo.

Uma meta sobre o patrimônio total só tem data projetada quando a projeção inclui os bens, com `goods_real_growth`.

## Onde os números aparecem

| Momento | Uso |
|---|---|
| Fechamento mensal | Taxa de poupança, aporte, cobertura da despesa pela renda passiva |
| Revisão da política | Projeções com as premissas novas antes de confirmá-las |
| Conversa livre | "Se eu aportar tanto a mais por mês, quando chego lá?" |
| Dashboard | Painel de metas, com progresso e data projetada |

## Limites

- Projeção não é previsão. A resposta de toda ferramenta de projeção traz as premissas usadas, e a IA as menciona junto com o resultado.
- Com menos de três meses de fluxo de caixa registrado, as médias são marcadas como pouco confiáveis.
- Impostos sobre rendimentos futuros não são modelados em detalhe. O retorno esperado informado pelo usuário é tratado como líquido.
