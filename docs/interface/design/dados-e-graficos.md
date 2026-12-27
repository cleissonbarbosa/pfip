# Dados e gráficos

## Formato e precisão

O domínio entrega os números e o frontend os formata em português do Brasil. Valores de dinheiro, quantidade e taxa permanecem em texto decimal. A aproximação para coordenadas de um gráfico acontece no componente de desenho. Os valores exatos continuam nos rótulos que mostram a observação, na tabela equivalente e no detalhe. [Arquitetura do frontend](../../arquitetura/frontend.md#dinheiro-é-texto) · [ADR dos gráficos](../../adr/0014-graficos-por-componente-javascript.md)

| Informação | Exemplo fictício | Regra visual |
|---|---|---|
| Dinheiro | `R$ 1.234.567,89`, `-US$ 250,00` | Indique a moeda. Use ponto para agrupamento e vírgula para casas decimais |
| Participação | `39,52%` | Use o percentual fornecido para o recorte. Identifique se é do patrimônio total ou da carteira investível |
| Variação ou desvio | `+0,56%`, `-2,00 p.p.` | Use sinal e unidade; a cor, quando houver, só complementa. Pontos percentuais e porcentagem têm unidades distintas. A variação do patrimônio inclui aportes e não é rotulada como rentabilidade |
| Quantidade | `0,01234567` | Preserve a precisão necessária ao ativo e ao caso de uso |
| Data de referência | `Posição de 07/12/2026` | Momento ou dia a que o resultado se refere |
| Dado mais antigo | `Dado mais antigo 12/08/2025` | Data do insumo mais antigo usado naquele resultado |
| Zero | `R$ 0,00` | Use quando a resposta contém zero |
| Valor ausente | `—` e `Saldo ausente` | Traço na célula e estado explícito. A descrição do traço indica ausência |
| Valor ocultado | `•••` | Nome acessível **Valor oculto**. A legenda explica o modo discreto |

Tabelas usam algarismos tabulares e valores alinhados à direita. Abreviações como **R$ 900 mil** servem à escala do gráfico, e todas as marcas de um eixo usam a mesma forma: **R$ 0**, **R$ 300 mil**, **R$ 600 mil**. O valor observado aparece em formato exato quando selecionado. Datas aparecem sempre como dd/mm/aaaa, inclusive em cabeçalhos; meses abreviados, como **Jul**, ficam só nos eixos. Arredondamento de apresentação usa a regra da [arquitetura](../../arquitetura/frontend.md#dinheiro-é-texto). Preserve o valor recebido ao representar agregados e a soma aparente de percentuais arredondados. A capacidade entrega também totais, diferenças, ordenações financeiras, unidades e a qualidade de cada grupo, como faz [`networth_get`](../../ia/ferramentas.md#networth_get). O frontend não infere métricas a partir de linhas.

## Qualidade ao lado dos valores

| Campo ou condição | Tratamento |
|---|---|
| `as_of` | Mostre o período ou a data do resultado no cabeçalho da página ou seção que ele delimita |
| `oldest_data` | Mostre a data mais antiga de cada total junto da cifra. Quando a resposta não tiver uma data utilizável, mostre **Data indisponível** |
| `stale` | Mostre o valor retornado e a data usada. Identifique o que venceu, como **Avaliação vencida** ou **Cotação vencida**, e leve à pendência |
| `missing` | Mostre o objeto como sem valor e, logo abaixo de cada total que ele deixou de compor, a consequência, como **1 conta fora do total** |
| `incomplete_history` | Coloque o aviso junto do seletor e do resultado do período. Identifique desde quando o histórico é completo quando essa data estiver disponível |
| Variação sem retrato de partida | Mostre `—` no lugar do valor e **Histórico incompleto** |
| Lacuna em uma série | Interrompa o traço e a área quando falta a observação inteira. Quando há um retrato calculado com cobertura parcial, mantenha a observação disponível com a indicação da cobertura |

Dois totais podem ter a mesma data de referência e insumos de idades diferentes. Cada um mostra a qualidade do seu próprio recorte. Um aviso global conta as pendências e leva à lista. A conta, o total e a linha afetada mantêm a evidência local. Os campos e efeitos vêm do [bloco de qualidade](../../dominio/calculos.md#frescor-dos-dados).

## Composição de um gráfico

1. Dê título à pergunta que a visualização responde. Mostre período, moeda, unidade e recorte no mesmo bloco quando forem necessários à interpretação.
2. Use o azul para a série principal. Em vários traços, diferencie também por rótulo direto, tipo de linha ou marcador. Selecione cores que funcionem nos dois temas. Mesma série e mesma classe conservam seu papel visual dentro do contexto.
3. Use marcações de escala suficientes para interpretar a série. Barras partem de zero. Uma linha pode usar escala ajustada ao intervalo dos dados, com a primeira e a última marca do eixo rotuladas. Não use área sob uma série cuja variação é pequena perto do total: a área ocupa o gráfico e a variação some. Séries de variação com sinal preservam a linha zero. Intervalos, janelas e escalas declaradas mantêm a comparação verificável.
4. Mostre detalhes exatos por seleção, por foco ou ação acessível equivalente. Posicione o aviso de qualidade no próprio bloco. Uma mensagem global de erro fica reservada ao que afeta toda a tela.
5. Disponibilize **Ver tabela** junto ao gráfico. A tabela mantém período, recorte, unidade, ordem dos pontos, precisão, avisos e modo discreto. A ação de retorno se chama **Ver gráfico**.

| Uso | Claro | Escuro | Propriedade visual |
|---|---|---|---|
| Série principal | `#0053B3` | `#72B7FF` | Linha contínua e rótulo direto |
| Referências em ordem de exibição | `#7043AC`, `#00696F`, `#A12C66` | `#C6A8FF`, `#65D9DE`, `#FF99C5` | Traço ou marcador distinto e nome na legenda ou na série |
| Barras de composição | `accent` | `accent` | Uma cor para todas as classes. A classe é identificada pelo rótulo |
| Faixa de banda ou de cenários | `chart_band` | `chart_band` | Região atrás da série, com nome na legenda |

Distribua as cores das referências por identidade de série, preservando o vínculo quando a ordenação muda. Na composição, todas as barras têm a mesma cor, e o número de classes não depende da paleta. Cores de séries identificam a série. Cores de estado explicam qualidade, perda ou ganho por meio de rótulos e sinais próprios.

## Aplicação por visualização

| Visualização | Especificação |
|---|---|
| Evolução do patrimônio | Linha azul, sem área, com escala ajustada ao intervalo e valor exato no ponto em foco. No estado inicial, rotule o ponto mais recente. O seletor de período e **Ver tabela** ficam no cabeçalho do gráfico |
| Composição por classe | Barras horizontais em ordem decrescente de participação, partindo de zero. Cada barra mostra classe, participação e valor. O subtítulo identifica o denominador, como **Participação no patrimônio total** |
| Atual e alvo | Barras horizontais. Distinga a marca do alvo e a faixa da banda por forma e rótulo. Mantenha atual, alvo, desvio e estado na tabela |
| Rentabilidade e referências | Linhas com período comum. Diferencie a carteira das referências por peso, tipo de traço e rótulo. Indique períodos com histórico incompleto |
| Decomposição da variação | Cascata com totais de abertura e fechamento e parcelas entregues pelo domínio. Diferencie contribuições positivas e negativas também pelo sinal |
| Proventos | Barras empilhadas com legenda por tipo. Mostre o detalhamento exato por período e tipo na tabela |
| Projeção | Linha e faixa de cenários com premissas perto do gráfico. Identifique o trecho projetado e o início da simulação |
| Exposição | Barras com recorte e unidade explícitos. Indique excessos pelo valor e pelo estado. Use tabela para comparar exposições precisas |

## Percurso até a origem

O total leva às posições do mesmo escopo. O detalhe de posição leva aos lançamentos e mostra cotação, valor declarado ou outra fonte aplicável. Um lançamento importado aponta ao lote e ao documento. A auditoria permite conferir autor, momento, entrada e efeito de uma alteração. Preserve o recorte pelo endereço quando a rota admitir filtros. Se a fonte estiver ausente, informe a ausência no lugar em que o acesso apareceria. [Princípios do PFIP](../../02-principios.md#7-todo-dado-tem-origem) · [Telas e fluxos](telas-e-fluxos.md)
