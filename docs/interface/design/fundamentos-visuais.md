# Fundamentos visuais

Cada valor visual deste documento é um token com um valor só. Uma tela que precise de outro valor muda este documento antes. Os valores em pixels valem para zoom de 100%; a implementação usa `rem`.

## Identidade

- O patrimônio tem escala de título. Uma cifra principal por contexto estabelece a hierarquia. Datas, pendências e valores auxiliares ficam num plano mais discreto e permanecem legíveis.
- A composição é assimétrica. O resumo abre a tela, a tabela ocupa a largura principal e o painel de detalhe acompanha a seleção. Espaço e alinhamento aproximam informações relacionadas.
- O azul identifica navegação ativa, links, foco e seleção. A linha selecionada e o seu painel têm o mesmo indicador azul. Avisos de qualidade e resultados financeiros têm cores e rótulos próprios.
- O conteúdo fica em planos opacos, sem textura. A camada de navegação que flutua sobre ele usa [vidro](#vidro). Os controles migrados também podem usar vidro e movimento do Gleass, conforme a [ADR 0020](../../adr/0020-gleass-nos-componentes-do-dashboard.md).
- A forma é a do Gleass em toda a interface, conforme a [ADR 0021](../../adr/0021-forma-do-gleass-em-todo-o-dashboard.md): controles, selos e contagens em pílula, regiões de cantos largos e blocos internos de cantos concêntricos. Contornos são finos e nunca têm a cor plena de um estado.
- Os cartões de conteúdo são o cartão do Gleass, sólido, com as cores deste guia, conforme a [ADR 0022](../../adr/0022-cartoes-do-gleass-no-conteudo.md).
- O movimento acompanha pressão, seleção e mudança de contexto, sem atrasar a leitura. As cifras não se animam.
- A marca usa a sigla **PFIP** em fonte do sistema em negrito ao lado do símbolo: um **P** de vidro branco com uma dobra azul-clara na haste, sobre um quadrado azul-safira de cantos contínuos. O conjunto fica na navegação e na entrada. O símbolo tem no mínimo 20 px de largura. O link da marca leva à Visão geral e tem nome acessível.
- A [arte original](imagens/pfip-liquid-glass.png) tem fundo transparente ao redor do quadrado. A [versão de 256 px](../../../web/priv/static/pfip-icon-glass.png) é compartilhada entre navegação, entrada, aba do navegador e aplicativo desktop.

## Cores e temas

Componentes e gráficos usam o token pela função, nunca o valor. `divider` agrupa e não identifica controles; `control_border` identifica. O tema inicial segue a preferência do sistema. A escolha explícita entre **Sistema**, **Claro** e **Escuro** é uma preferência visual local do navegador.

| Token | Claro | Escuro | Uso |
|---|---|---|---|
| `background` | `#F3F5FA` | `#101216` | Fundo da página e cabeçalhos de tabela |
| `surface` | `#FFFFFF` | `#1C1F25` | Resumo, tabelas, gráficos, formulários, painel de detalhe, leitor de documento e alternativa sólida da navegação |
| `navigation` | `#E6ECF6` | `#242932` | Trilhos de gráficos, código e marcadores de carregamento |
| `text` | `#14171D` | `#F6F8FC` | Texto e cifras |
| `text_muted` | `#454C59` | `#BCC5D3` | Metadados, cabeçalhos auxiliares e eixos |
| `divider` | `#DCE1EA` | `#373D47` | Regras e contornos de agrupamento |
| `control_border` | `#666E7D` | `#939DAC` | Limite que identifica um controle |
| `accent` | `#0053B3` | `#72B7FF` | Link, seleção ativa, indicador e ação principal |
| `on_accent` | `#FFFFFF` | `#061B32` | Texto de botão preenchido |
| `selected` | `#DBEAFE` | `#19375A` | Fundo da linha ou do item escolhido |
| `focus` | `#005EC9` | `#88C4FF` | Contorno de foco |
| `info` / `info_surface` | `#284F87` / `#E5F0FF` | `#A6CCFF` / `#192E49` | Estado informativo |
| `warning` / `warning_surface` | `#844000` / `#FFF0D8` | `#FFC16B` / `#392B19` | Pendência e aviso de atenção |
| `critical` / `critical_surface` | `#A51D32` / `#FFE7EB` | `#FF98A2` / `#40212B` | Bloqueio, erro, perda ou alerta urgente |
| `positive` / `positive_surface` | `#00613D` / `#DFF7EB` | `#69DEAB` / `#123629` | Operação concluída ou ganho explícito |
| `chart_band` | `#DAE8FC` | `#253F63` | Faixa da banda de alocação e faixa de cenários |

O tema escuro usa fundo grafite, texto claro e azul luminoso. Os tokens de estado valem em todas as superfícies. No tema claro, `warning` e `critical` são próximos em cor; os dois estados se distinguem pelo rótulo e pelo ícone, nunca só pela cor. Um par de cores novo entra na tabela só depois de medido. Consulte os [critérios de contraste](acessibilidade-e-validacao.md#contraste-e-legibilidade).

### Referência do tema escuro

![Visão geral da carteira de demonstração em tema escuro](imagens/visao-geral-escuro.png)

## Tipografia

Use a fonte do sistema (`system-ui`) com ajuste óptico automático e escala em `rem`. A mesma família atende aos títulos, números, controles e gráficos. Comandos e identificadores técnicos podem usar a monoespaçada do sistema.

| Token | Uso | Peso | Tamanho de referência | Entrelinha |
|---|---|---|---|---|
| `type_total` | Patrimônio principal | 700 | 24 a 56 px, conforme o espaço e o comprimento | 1,05 |
| `type_metric` | Métrica de seção | 600 | 30 px, 26 px em largura reduzida | 1,15 |
| `type_page_title` | Título de página | 700 | 34 px, 28 px em largura reduzida | 1,1 |
| `type_section_title` | Título de seção ou painel | 600 | 21 px, 19 px em largura reduzida | 1,2 |
| `type_body` | Leitura contínua | 400 | 16 px | 1,5 |
| `type_ui` | Tabelas, rótulos e controles | 400 ou 600 | 14 px | 1,4 |
| `type_meta` | Datas, legendas e metadados | 400 ou 600 | 13 px | 1,4 |

Aproxime as letras nos títulos grandes (−0,03 em), use espaço normal no corpo e abra levemente os metadados (0,01 em). No total, moeda e centavos usam metade do tamanho da cifra na mesma linha de base. Preserve o valor inteiro e o nome acessível. Use `lining-nums tabular-nums` e alinhe as colunas numéricas à direita.

## Espaço e composição

| Token | Valor | Uso |
|---|---|---|
| `space_1` | 4 px | Rótulo e valor; ícone e texto |
| `space_2` | 8 px | Elementos relacionados, como valor e data |
| `space_3` | 12 px | Controles de um mesmo grupo; campo e instrução |
| `space_4` | 16 px | Blocos de uma região; preenchimento interno de superfície |
| `space_5` | 24 px | Título de seção e conteúdo; tabela e painel |
| `space_6` | 32 px | Entre regiões de leitura |
| `space_7` | 40 px | Intervalo amplo |
| `space_8` | 48 px | Entre o resumo e a primeira região |

| Elemento | A partir de 1280 px | De 1024 a 1279 px | Abaixo de 1024 px |
|---|---|---|---|
| Barra superior | Flutuante, 56 px com recuo superior de 12 px | Igual | 52 px com recuo de 8 px |
| Barra lateral | Flutuante, 224 px, marca no topo e grupos com ícone e texto | Recolhida até 1199 px | Aberta por **Menu** |
| Margem da área principal | 32 px | 24 px | 16 px |
| Painel de detalhe | 320 px ao lado da tabela | 280 px ao lado da tabela | Abaixo da tabela |
| Visão geral | Resumo e evolução em duas colunas | Duas colunas quando couberem | Uma coluna |

O cabeçalho alinha título e contexto. A primeira grade aproxima o resumo da evolução quando dispõe de pelo menos 62 rem. A seguinte distribui composição, proventos e liquidez em até três colunas. As variações ocupam uma faixa no resumo e podem quebrar linha. Grades e barras se ajustam sem esconder ações. Abaixo de 1200 px a marca volta à barra superior e o botão **Menu** abre a navegação. Escape devolve o foco ao acionador. Na largura compacta use ícones com nome acessível e preserve contagens e pausa. Limite rolagem horizontal às regiões bidimensionais. Mantenha datas e quantias inteiras quando houver espaço.

## Forma, superfícies e ícones

| Token | Valor | Uso |
|---|---|---|
| `radius_pill` | Metade da altura: pílula | Botões, campos, seletores, selos, contagens, pendências e trilhos de barra |
| `radius_item` | 16 px | Item da navegação, alerta, resultado de busca e aviso fora de uma superfície |
| `radius_card` | 28 px, o do cartão do Gleass | Cartões de conteúdo: informação, estado, entrada, envio, decisão da importação, simulação, formulário de fluxo de caixa, leitor de relatórios, gráfico, visualizador de documento e cartão de variação solto na página |
| `radius_surface` | 24 px | Tabela, painel de detalhe, barras de filtro e de busca, blocos do relatório anual de imposto, menu e barra lateral sobreposta |
| `radius_nested` | 8 px | Bloco dentro de uma superfície ou de um cartão: aviso, cartão de variação, caixa de pedido, área de envio, linhas de documento e código |
| `indicator` | Trilho de 3 px de `accent`, de pontas arredondadas, a 4 px da borda esquerda | Linha selecionada e painel de detalhe |
| `shadow_card` | A do cartão do Gleass: `0 16.5px 36px` e `0 26.4px 55.9px`, de preto a 8% | Cartões de conteúdo |
| `shadow_overlay` | `0 8px 24px`, com azul profundo a 16% no tema claro e preto a 40% no escuro | Só diálogo, menu e barra lateral sobreposta |

Os raios vêm do Gleass 1.0.3, medidos em 12/12/2026: pílula nos controles, 16 px nos itens de menu, 24 px nos menus e 28 px no cartão. Um bloco dentro de outro tem raio concêntrico, o de fora menos o recuo entre as bordas: dentro de uma superfície de 24 px com recuo de 16 px, 8 px; dentro de um cartão de 28 px com recuo de 20 px, também 8 px. Contorno de superfície e de cartão tem 1 px de `divider`.

O cartão é o componente do Gleass, sempre sólido: o fundo é `surface`, o texto é `text` e a sombra é a dele. Um cartão de variação dentro de outro cartão é um bloco interno, com `radius_nested` e sem sombra.

A barra superior é de vidro, com a borda de rolagem na base e as extremidades em pílula. A barra lateral usa a camada de vidro e passa a `surface` quando opaca. Seus itens ficam recuados 8 px das bordas, com `radius_item`; o item ativo tem fundo `selected` e texto `accent` em negrito, sem trilho. Os títulos de grupo da navegação têm 12 px, em negrito e `text_muted`, sem caixa alta, como os rótulos de grupo do Gleass.

O painel de detalhe usa `surface`, contorno `divider` e o mesmo `indicator` da linha selecionada. Na linha, o trilho fica a 8 px do topo e da base; no painel, a 24 px, fora da curva dos cantos. O painel não tem sombra: fica ao lado da tabela, sem se sobrepor a ela. Separe blocos pelo espaço e por `divider`.

Um aviso usa a superfície do estado, com contorno da cor do estado a 35% sobre ela. O ícone e o rótulo distinguem o estado, nunca só a cor.

Ícones têm 20 px na navegação e nas ações, e 16 px junto de texto `type_ui` ou `type_meta`. O tamanho do ícone é independente da área acionável. Use ícones próprios de traço arredondado na navegação e Material Icons selecionados nas ações, embutidos como SVG, com rótulo visível nas ações importantes e nome acessível quando o ícone estiver sozinho. Não use a fonte de ícones: antes de carregar, ela mostra o nome do ícone como texto. Preserve o aviso de licença na distribuição. Licença Apache 2.0 verificada em 07/12/2026. [Material Design Icons](https://github.com/google/material-design-icons) · [Licença](https://github.com/google/material-design-icons/blob/master/LICENSE)

## Vidro

A [ADR 0027](../../adr/0027-liquid-glass.md) aplica o Liquid Glass em uma camada funcional sobre os dados. O fundo recebe luz azul discreta junto à navegação. A barra e a lateral flutuam com reflexo interno, cantos concêntricos e sombra suave. A lateral permanente reserva espaço para o conteúdo. No modo compacto, a lateral sobreposta e os diálogos usam véu. O painel de detalhe permanece ao lado da tabela, sem véu.

| Token | Claro | Escuro | Uso |
|---|---|---|---|
| `glass_tint` | `#F3F5FA` a 84% | `#101216` a 84% | Barra, lateral e prévia do sino |
| `glass_blur` | `blur(28px) saturate(160%)` | Igual | Navegação |
| `glass_edge` | Branco a 90% | Branco a 18% | Reflexo interno |
| `shadow_glass` | Azul profundo a 9% | Preto a 32% | Elevação da navegação |
| `scroll_edge` | Gradiente de 24 px com desfoque de 8 px | Igual | Dissolve o conteúdo que passa sob a barra |
| `scrim` | Preto a 24% com desfoque de 4 px | Preto a 50% com desfoque de 4 px | Véu modal |

Os controles compatíveis usam o material do Gleass. Não empilhe painéis translúcidos. Use tinta sólida em seleções, avisos, resumos, tabelas, gráficos, formulários, documentos e detalhes. Mantenha o foco fora da área coberta com `scroll-padding-top`.

![Barra flutuante durante a rolagem, com o menu Tema aberto sobre dados fictícios](imagens/vidro-claro.png)

### Contraste

Calcule os extremos da composição da tinta sobre preto e branco nos dois temas. Esses extremos limitam cada canal de qualquer fundo sRGB, mesmo quando uma figura ou um gráfico ocupa toda a área sob a barra. Confira texto, contorno e foco nos dois extremos. A legibilidade dispensa hipóteses sobre a largura dos elementos que passam por baixo.

### Alternativa sólida

Use superfícies opacas com **Reduzir transparência**, `prefers-reduced-transparency: reduce`, `prefers-contrast: more`, modo discreto, documento original ou ausência de suporte ao desfoque. Nessas condições, retire o reflexo e o desfoque e preserve os limites físicos. Reforce contornos com contraste aumentado. O modelo usa `data-glass-solid` e `data-discreet` na raiz. A integração com o Gleass segue a [especificação da fase 1](../../roadmap/especificacoes/fase-1-gleass.md).

## Movimento

O movimento mostra de onde veio o conteúdo e como o controle respondeu ao gesto. Use curvas que desaceleram e deslocamentos curtos, sem quique.

Na [página pública](../../roadmap/especificacoes/fase-1-pagina-publica.md), a ilustração tem uma coreografia própria. A abertura separa o anel em três partes, as ondas acompanham a pergunta e a resposta, e a seleção do visitante amplia trechos da captura. A rolagem revela as seções sem prender a página. A marca, a navegação flutuante e as preferências de acessibilidade seguem este guia. Os limites de deslocamento dos controles continuam valendo no dashboard.

| Token | Valor | Uso |
|---|---|---|
| `duration_instant` | 100 ms | Passar o cursor e pressionar |
| `duration_fast` | 150 ms | Seleção, troca de cor, ícone, dica de gráfico e toda saída |
| `duration_surface` | 240 ms | Menu, aba, contagem nova e confirmação |
| `duration_overlay` | 320 ms | Diálogo, `scrim` e barra lateral sobreposta |
| `duration_page` | 180 ms | Entrada de cada região de uma tela |
| `duration_chart` | 700 ms no primeiro desenho da sessão; 400 ms na atualização | Gráficos |
| `duration_highlight` | 1200 ms | Realce do valor que mudou numa atualização ao vivo |
| `duration_loading` | 1600 ms por ciclo | Brilho dos marcadores de carregamento |
| `ease_standard` | `cubic-bezier(0.2, 0, 0, 1)` | Mudança dentro da tela |
| `ease_enter` | `cubic-bezier(0.05, 0.7, 0.1, 1)` | Entrada |
| `ease_exit` | `cubic-bezier(0.23, 1, 0.32, 1)` | Saída. Começa rápido: o olho acompanha o início do movimento |
| `ease_drawer` | `cubic-bezier(0.32, 0.72, 0, 1)` | Saída da barra lateral sobreposta |
| `ease_chart` | `cubicOut`, do ECharts | Gráficos |
| `motion_distance` | 8 px | Deslocamento de entrada. O máximo é 16 px |

Só o giro do ícone de andamento e o brilho de carregamento são lineares.

### Catálogo

| Momento | Movimento |
|---|---|
| Entrada da tela | Regiões disponíveis juntas, com entrada curta em `duration_page`. Atualização ao vivo preserva a leitura e muda apenas os dados necessários |
| Cursor e pressão | Fundo de linha, link e botão mudam em `duration_instant`. O botão pressionado vai a 97% do tamanho e volta em `duration_fast` |
| Seleção de linha | O fundo `selected` aparece em `duration_fast`. O `indicator` cresce do centro para as pontas em `duration_surface`, com `ease_enter`. O da linha anterior se recolhe em `duration_fast` |
| Conteúdo do painel | O conteúdo do item escolhido troca na hora, sem animação: escolher uma linha é navegar numa lista, coisa feita muitas vezes seguidas e também pelo teclado. O painel fica parado |
| Aba | O indicador desliza da aba anterior para a escolhida em `duration_surface`, com `ease_standard`. O conteúdo troca na hora, como o do painel |
| Menu | Abre a partir do controle, com opacidade, escala de 96% a 100% e descida de 4 px, em `duration_surface`. Fecha só com opacidade |
| Diálogo | O `scrim` escurece e desfoca a página em `duration_overlay`. O diálogo entra junto, com opacidade, escala de 96% a 100% e subida de `motion_distance` |
| Barra lateral sobreposta | Entra pela esquerda, com 16 px de deslocamento e o `scrim`, em `duration_overlay`. Ao fechar, volta pelo mesmo caminho em `duration_fast`, com `ease_drawer`. Entrada e saída são transições: fechar durante a entrada inverte o movimento de onde ele está |
| Barra superior ao rolar | O conteúdo se desfoca e se dissolve na borda de rolagem ao chegar à barra. A própria rolagem conduz o efeito, sem animação |
| Carregando pela primeira vez | Um brilho atravessa os marcadores neutros da esquerda para a direita, em `duration_loading`. Para em 5 s; o rótulo **Carregando** continua |
| Atualizando | O ícone de andamento gira junto do rótulo **Atualizando**, uma volta por segundo. Para em 5 s; o rótulo continua. Nos botões de ação, o Gleass exibe o indicador enquanto aguarda a resposta |
| Valor atualizado ao vivo | O valor passa direto ao novo texto formatado. O fundo do valor recebe `selected`, que se apaga em `duration_highlight` com `ease_standard`, uma vez. Uma linha nova numa tabela ao vivo entra por opacidade, com o mesmo realce |
| Contagem nova | Uma contagem nova de pendências ou de alertas entra com escala de 80% a 100% e opacidade, em `duration_surface`, uma vez |
| Pendência resolvida | O item sai da lista sem animação. Quando o total fica sem pendência, **Em dia** entra por opacidade, com o ícone de confirmação crescendo de 80% a 100%, em `duration_surface` |
| Gráfico | No primeiro desenho da sessão, a linha se traça da esquerda para a direita e as barras crescem a partir do eixo, em `duration_chart` com `ease_chart`. A faixa aparece por opacidade depois da série. Numa atualização, a forma anterior passa à nova em 400 ms. Os rótulos de valor aparecem só com o valor final. Ao voltar a uma tela, o gráfico aparece já desenhado. A dica acompanha o cursor em `duration_fast` |
| Copiar pedido para a IA | O botão de ação do Gleass mostra **Copiando…** e, após confirmação do navegador, **Pedido copiado** com o ícone de confirmação por 2 s. O foco não se move |
| Resultado de uma gravação | O ícone de confirmação e a mensagem de resultado entram com opacidade e subida de `motion_distance`, em `duration_surface`. A mensagem de erro entra do mesmo modo, sem tremor |
| Erro de campo | O contorno passa a `critical` em `duration_fast`. A mensagem entra com opacidade e descida de 4 px, em `duration_surface` |
| Modo discreto | A substituição no documento é imediata. Na tela, o marcador **Valor oculto** surge por opacidade em `duration_fast`, e os valores voltam do mesmo modo |
| Rolagem para um ponto da página | Um link para uma linha ou uma pendência e **Voltar à linha** rolam com suavidade |
| Foco | O contorno de foco aparece sem animação |
| Troca de tema | Imediata. Os gráficos são redesenhados no tema novo, e uma transição de cor nas superfícies terminaria fora de tempo com eles |

### Regras

1. **Movimento explica uma mudança.** Nada se move sem uma mudança de estado, de lugar ou de dado. Não há camada ambiente: fundo que se desloca, pulsação contínua, paralaxe ou partícula. A tela serve à conferência, e o que se move sozinho compete com os números.
2. **Movimento não atrasa a leitura nem a ação.** A tela aceita clique e teclado desde o primeiro quadro. Uma ação durante uma animação vale na hora, e a animação segue para o novo estado a partir de onde está. Nenhum conteúdo espera uma animação para estar no documento ou receber foco.
3. **Cifras não se animam.** Um valor passa direto do texto anterior ao novo, sem contagem progressiva nem rolagem de dígitos. Um valor intermediário seria um número que o domínio não calculou. Ver o [princípio 2](../../02-principios.md#2-números-vêm-do-código-nunca-do-modelo).
4. **Só transformação e opacidade se movem.** Além delas, só as cores de estado e o desfoque do `scrim` mudam com transição. Largura, altura e posição no fluxo não são animadas: um deslocamento de layout move o que a pessoa está lendo.
5. **Distâncias curtas, sem quique.** O conteúdo se desloca no máximo 16 px, e a escala vai de 96% a 100%, ou de 80% a 100% num ícone ou numa contagem. Um indicador que acompanha uma escolha, como o da aba, percorre a distância entre as opções. Nenhuma curva passa do valor final.
6. **A entrada é mais longa que a saída.** Toda saída usa `duration_fast` e `ease_exit`; a barra lateral sobreposta usa `ease_drawer`. Só sai com animação o que continua no documento e muda de estado: menu, diálogo, barra lateral sobreposta e confirmações temporárias. Um elemento retirado pela renderização sai sem animação.
7. **Repetição tem limite.** Só o brilho de carregamento e o ícone de andamento repetem, e os dois param em 5 s. Nada pisca: o realce de valor é um único esmaecimento. Critérios verificados em 07/12/2026. [Pausar, parar, ocultar](https://www.w3.org/WAI/WCAG22/Understanding/pause-stop-hide.html) · [Três flashes](https://www.w3.org/WAI/WCAG22/Understanding/three-flashes-or-below-threshold.html)
8. **Movimento reduzido.** Com `prefers-reduced-motion: reduce`, saem os deslocamentos, as escalas, a rolagem suave, o traçado dos gráficos, o brilho de carregamento e o giro do ícone de andamento, que fica parado ao lado do rótulo. Ficam as trocas por opacidade, em `duration_fast`, e o realce de valor, que é mudança de cor. Assim o guia atende também ao critério AAA [Animação a partir de interações](https://www.w3.org/WAI/WCAG22/Understanding/animation-from-interactions.html).

### Implementação

- Os componentes locais usam os tokens de movimento do tema em transições e `@keyframes`. Os controles migrados usam as transições do Gleass e respeitam a preferência por movimento reduzido.
- Conteúdo novo entra por ter chave nova. Com [`lustre/element/keyed`](https://hexdocs.pm/lustre/5.8.0/lustre/element/keyed.html), uma chave nova cria um nó novo, e a animação de entrada do CSS corre nele. O conteúdo do painel tem como chave o item selecionado, sem animação.
- O modelo controla o estado do botão de ação. Um temporizador encerra a confirmação de sucesso após 2 s. Uma resposta ou um temporizador de uma cópia anterior não altera o retorno de uma nova cópia.
- A barra lateral sobreposta continua no documento durante a saída: o modelo só a retira quando a transição termina.
- O elemento `<pfip-chart>` guarda, durante a sessão, quais gráficos já foram desenhados, pelo identificador de cada um.
- As animações dos gráficos são configuradas em `ui/chart.gleam`. O elemento `<pfip-chart>` lê `prefers-reduced-motion` e desliga a animação, inclusive quando a preferência muda com a tela aberta.
- Suporte conferido em 07/12/2026 nos dados de compatibilidade do MDN: `@starting-style` a partir de Chrome 117, Firefox 129 e Safari 17.5; `transition-behavior` a partir de Chrome 117, Firefox 129 e Safari 17.4; `backdrop-filter` a partir de Chrome 76, Firefox 103 e Safari 18. [Dados de compatibilidade](https://github.com/mdn/browser-compat-data)
