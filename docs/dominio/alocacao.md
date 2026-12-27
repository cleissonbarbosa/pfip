# Alocação, aporte e rebalanceamento

Este é o centro da plataforma: comparar a carteira com o alvo que o usuário definiu e indicar o que fazer com o dinheiro novo.

Todas as saídas são no nível de **classe de alocação**. A plataforma diz quanto direcionar a cada classe; a escolha do ativo dentro da classe é do usuário, que pode discutir as opções com a IA.

## Política de investimentos

A política (`allocation_policy`) é o documento do usuário que rege a carteira. Tem uma parte estruturada, usada nos cálculos, e uma parte em texto, lida pela IA.

### Parte estruturada

| Campo | Significado |
|---|---|
| `effective_from` | Data a partir da qual a versão vale |
| `targets` | Lista de classe, alvo e banda. Os alvos somam 100% |
| `band_type` | `absolute` (pontos percentuais) ou `relative` (percentual do alvo) |
| `contribution_rule` | Valor mínimo por classe num aporte e classes que não recebem aporte |
| `rebalance_rule` | Quando sugerir rebalanceamento: `band_breach`, `calendar` ou `never` |
| `investable_overrides` | Tipos ou ativos incluídos ou excluídos da carteira investível além do padrão |
| `benchmark` | Referência principal da carteira, como IPCA mais uma taxa |
| `assumptions` | Premissas de projeção. Ver [projecoes-e-fluxo-de-caixa.md](projecoes-e-fluxo-de-caixa.md#premissas-assumptions) |
| `risk_limits` | Tetos de concentração, reserva e queda acentuada, todos opcionais. Ver [risco.md](risco.md#alertas-de-risco) |

### Parte em texto

Um documento livre em que o usuário registra objetivos, horizonte, tolerância a perdas, o que não quer na carteira e os critérios para escolher ativos dentro de cada classe. A IA o lê como recurso MCP antes de qualquer análise de alocação.

### Versões

Mudar a política cria uma versão nova, com data de vigência. As anteriores ficam guardadas. Uma análise sobre o passado usa a versão que valia na época, e o diário de decisões registra por que a política mudou.

A plataforma não sugere alvos por conta própria. Se o usuário pedir ajuda para defini-los, a IA conduz a conversa e registra o resultado, e os números são decisão dele.

## Classes de alocação

As classes são do usuário. Um ponto de partida comum, que ele ajusta no cadastro inicial:

| Classe | Tipos de ativo que entram por padrão |
|---|---|
| Caixa | `cash` em reais |
| Renda fixa | `treasury`, `bank_bond`, `exempt_bond`, `corporate_bond`, `etf_fixed_income_br`, fundos de renda fixa |
| Ações Brasil | `stock_br`, `etf_br`, fundos de ações |
| FIIs | `fii`, `fiagro` |
| Exterior | `stock_foreign`, `etf_foreign`, `reit`, `bdr` |
| Caixa em dólar | `cash` em dólar, `stablecoin` |
| Cripto | `crypto` |
| Previdência | `pension` |

Um ativo marcado como `reserved` fica fora de todas, por ser reserva.

## Alocação atual e desvio

Para cada classe da carteira investível:

```
participação = valor da classe / valor da carteira investível
desvio       = participação − alvo
```

O desvio é dado em pontos percentuais e também em reais: quanto falta ou sobra para a classe estar no alvo.

**Situação da classe** em relação à banda:

| Situação | Condição |
|---|---|
| `within_band` | Desvio dentro da banda |
| `underweight` | Abaixo do limite inferior |
| `overweight` | Acima do limite superior |

Com banda `absolute` de 5 pontos, um alvo de 20% aceita de 15% a 25%. Com banda `relative` de 25%, o mesmo alvo aceita de 15% a 25%, e um alvo de 4% aceita de 3% a 5%.

A resposta também traz a alocação por tipo de ativo, por moeda e por instituição, como contexto. Esses recortes não têm alvo.

## Simulação de aporte

Responde: "tenho este valor para investir; para onde ele vai?". O aporte nunca envolve venda.

### Regra

Dado um aporte C, a carteira investível V, o valor v de cada classe e o alvo w de cada classe:

1. Valor ideal de cada classe depois do aporte: `ideal = w × (V + C)`.
2. Falta de cada classe: `falta = max(0, ideal − v)`. Classes acima do ideal têm falta zero.
3. Remover as classes que a política exclui de aportes.
4. Distribuir o aporte na proporção das faltas: `parcela = C × falta / soma das faltas`.
5. Parcelas abaixo do valor mínimo da política são zeradas, e o valor é redistribuído entre as demais.

O resultado leva a carteira o mais perto possível do alvo sem vender nada. Se o aporte for grande o bastante para zerar todas as faltas, o que sobra é distribuído pelos alvos.

### Saída

Para cada classe: valor a aportar, participação antes e depois, desvio antes e depois. Para o conjunto: o desvio total antes e depois, medido pela soma dos desvios absolutos.

Junto de cada classe que recebe aporte, a ferramenta lista as posições atuais daquela classe, com valor e peso dentro dela, para apoiar a escolha do ativo.

### Variações

| Parâmetro | Efeito |
|---|---|
| `amount` | Valor do aporte |
| `exclude_classes` | Classes a ignorar só nesta simulação |
| `lock` | Valores já decididos para certas classes; o restante é distribuído entre as outras |
| `as_of` | Data de referência, para refazer uma simulação passada |

## Simulação de rebalanceamento

Responde: "o que seria preciso vender e comprar para voltar ao alvo?".

### Regra

1. Identificar as classes fora da banda.
2. Calcular, para cada classe, o movimento que a leva ao destino escolhido: o alvo exato (`to_target`) ou a borda da banda mais próxima (`to_band`), que movimenta menos.
3. Fechar a conta: o total vendido é igual ao total comprado, descontada a estimativa de imposto e de custos.

### Restrições consideradas

- **Liquidez.** Títulos sem liquidez antes do vencimento não entram como vendáveis. Uma classe composta só por eles é marcada como não ajustável por venda.
- **Imposto** (desde a fase 7). A venda de cada classe é distribuída entre as posições vendáveis da classe, na proporção do valor. O imposto do conjunto é a diferença entre a apuração com todas as vendas simuladas e sem elas, de modo que perder a isenção do mês ou usar saldo de prejuízo entra no número. Ver [impostos.md](impostos.md#estimativas-para-simulação).
  - O imposto de cada classe é a parte do total proporcional ao imposto de cada venda calculada sozinha, com os centavos distribuídos para a soma fechar com o total.
  - As compras encolhem na proporção do imposto, para o total comprado ser o total vendido menos o imposto. Os percentuais depois do ajuste são refeitos sobre o valor que sobra.
  - As posições sem estimativa (fundos, previdência, contas de saldo e outras) aparecem numa lista, com o motivo, e o total sai marcado como parcial.
  - Uma simulação com data de referência anterior a hoje não estima imposto, porque a apuração usa as regras e o calendário de hoje.
- **Aporte no lugar de venda.** A simulação informa quantos meses de aporte, pelo ritmo recente, levariam ao mesmo resultado sem vender.

A saída é por classe: quanto vender, quanto comprar, imposto estimado, e a carteira antes e depois.

### O que a simulação não faz

Não escolhe quais ativos vender, não gera ordens e não altera dados. O usuário executa na corretora o que decidir, e as operações entram na plataforma pela importação normal.

## Do cálculo à decisão

O fluxo do aporte mensal, conduzido pela IA, está em [ia/fluxos-de-trabalho.md](../ia/fluxos-de-trabalho.md). Em resumo:

1. A IA verifica a qualidade dos dados. Com dado velho ou ausente em parte relevante da carteira, avisa antes de prosseguir.
2. Lê a política e chama a simulação de aporte.
3. Apresenta o resultado, com o raciocínio.
4. O usuário decide, seguindo ou não a simulação.
5. A IA grava no diário de decisões o que foi simulado, o que foi decidido e por quê.

## Alertas de alocação

A rotina de verificação de desvio gera alerta quando:

- uma classe sai da banda;
- uma classe que estava fora volta para dentro (alerta informativo);
- um único ativo passa de um percentual da carteira definido na política, quando definido.

Um alerta de desvio não se repete todo dia. Ele fica aberto até a classe voltar à banda ou o usuário dispensá-lo.

## Cenários

Uma simulação de aporte ou de rebalanceamento pode ser aplicada num **cenário**: uma cópia isolada dos dados em que as operações hipotéticas são registradas como se tivessem ocorrido. No cenário, todas as outras análises (risco, imposto, projeção) funcionam sobre a carteira hipotética.

Cenários usam os branches do FerrousDB, nunca são mesclados aos dados reais e são descartados quando não servem mais. Entram na fase 6. Ver [arquitetura/ferrousdb.md](../arquitetura/ferrousdb.md).
