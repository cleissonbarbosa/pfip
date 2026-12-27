# Acessibilidade e validação

## Contraste e legibilidade

O alvo de implementação é **WCAG 2.2 nível AA** nos dois temas. Use contraste mínimo de **4,5:1** para texto comum, **3:1** para texto grande nos termos da norma e **3:1** para contornos, marcações e componentes gráficos necessários à leitura. As linhas decorativas podem ser sutis quando a separação ou o controle também é identificado de outra forma. O conteúdo é opaco. Verifique o [vidro](fundamentos-visuais.md#contraste) nos extremos de luminosidade. Os testes conferem texto, foco e limites dos controles com a tinta de 84% nos dois temas. Requisitos verificados em 07/12/2026. [WCAG 2.2](https://www.w3.org/TR/WCAG22/) · [Contraste não textual](https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html)

Use ícone, forma, sinal ou texto para reforçar os estados que dependem de cor. Ganho e perda têm sinal. Pendências e bloqueios têm rótulos. A seleção usa marcador e estado acessível. A data e o aviso precisam ser legíveis junto do número principal. Confira o comportamento com zoom de 200% e reordenação a 320 px de largura equivalente. Regiões que exigem duas dimensões, como tabelas de conferência, podem rolar dentro da própria região. O conteúdo textual e as ações da página continuam acessíveis. [Uso de cor](https://www.w3.org/WAI/WCAG22/Understanding/use-of-color.html) · [Redimensionamento de texto](https://www.w3.org/WAI/WCAG22/Understanding/resize-text.html) · [Refluxo](https://www.w3.org/WAI/WCAG22/Understanding/reflow.html)

## Teclado, foco e leitores de tela

- Use as regiões de cabeçalho, navegação, conteúdo principal e painel complementar com nomes acessíveis. Ofereça **Ir para o conteúdo** quando a navegação se repete.
- Use elementos nativos para links, botões, campos e tabelas. Associe rótulos, cabeçalhos de coluna, descrições de erro e nomes dos botões de ícone. Exponha o estado pressionado do modo discreto e a aba atual. Cada elemento que recebe foco tem função e nome acessíveis.
- Represente o foco com contorno visível de referência de 2 px e afastamento de 2 px, inclusive em linhas selecionadas. A barra fixa, os diálogos e as regiões roláveis deixam o foco visível. Reserve área acionável mínima de 24 por 24 px como padrão do PFIP, com área maior nas ações frequentes.
- Mantenha ordem de teclado coerente com a ordem de leitura. Nos diálogos, mova o foco para conteúdo útil, permita sair por teclado conforme o fluxo e devolva o foco ao disparador. Se o disparador desaparecer, escolha o próximo ponto de ação do mesmo contexto.
- Anuncie conclusão, erro ou estado novo relevante sem reanunciar um painel inteiro a cada evento ao vivo. Uma operação pendente informa progresso. Atualizações preservam foco, seleção e recorte.
- Dê um nome e resumo ao gráfico. A tabela equivalente é acessível por teclado, mesmo quando o gráfico é desenhado como imagem ou em uma superfície gráfica. Uma informação apresentada sob o cursor tem alternativa por foco ou pelo controle da tabela.
- Obedeça à preferência por movimento reduzido, conforme as [regras de movimento](fundamentos-visuais.md#regras). Nenhuma animação contínua passa de 5 s, nada pisca, e nenhuma cifra mostra valor intermediário. Diálogo, seleção e foco continuam distinguíveis sem animação.
- Obedeça à preferência por transparência reduzida e à opção **Reduzir transparência**: o vidro fica opaco. Com contraste aumentado, também.

Critérios de interação verificados em 07/12/2026. [Teclado](https://www.w3.org/WAI/WCAG22/Understanding/keyboard.html) · [Foco visível](https://www.w3.org/WAI/WCAG22/Understanding/focus-visible.html) · [Foco não encoberto](https://www.w3.org/WAI/WCAG22/Understanding/focus-not-obscured-minimum.html) · [Tamanho mínimo de alvo](https://www.w3.org/WAI/WCAG22/Understanding/target-size-minimum.html) · [Mensagens de estado](https://www.w3.org/WAI/WCAG22/Understanding/status-messages.html) · [Pausar, parar, ocultar](https://www.w3.org/WAI/WCAG22/Understanding/pause-stop-hide.html) · [Três flashes](https://www.w3.org/WAI/WCAG22/Understanding/three-flashes-or-below-threshold.html) · [Animação a partir de interações](https://www.w3.org/WAI/WCAG22/Understanding/animation-from-interactions.html)

## Roteiro de revisão

Use a carteira de demonstração e extratos sintéticos. Os valores a conferir vêm dos casos de domínio ou do contrato da API. As capturas e os retratos ficam livres de dados reais.

| Caso | O que conferir |
|---|---|
| Primeiro acesso e tema | Aparência segue o sistema na primeira abertura, controles têm nome e estado e ambos os temas mantêm a hierarquia |
| Visão geral com dados completos | Cifras, origem, participação e datas estão coerentes. Maior valor se distingue dos auxiliares. Gráficos e tabelas têm o mesmo recorte |
| Dado vencido e dado ausente | Um valor vencido continua identificado com data e aviso. Um saldo ausente exibe traço, rótulo e efeito sobre o total. Abaixo de cada total aparecem as pendências que o afetam, sem depender da linha selecionada. Cada cifra tem a idade dos seus próprios dados |
| Histórico incompleto | A lacuna e o início da cobertura aparecem na série e na tabela. Um retrato disponível com cobertura parcial mantém o aviso junto do ponto ou período |
| Conferência com teclado | Seleção, painel de detalhe, retorno à tabela, filtros e diálogos são alcançáveis sem mouse. Foco permanece visível |
| Largura menor e zoom | Rótulos, números e ações continuam legíveis. O patrimônio total de sete dígitos cabe em 320 px sem rolagem. Tabelas largas rolam dentro da região. O documento e a tabela de importação têm ordem coerente |
| Modo discreto | Valores e quantidades ficam ocultos no texto visível e acessível, eixos, detalhes dos gráficos, tabelas, documentos e mensagens que possam expor valores. Percentuais permitidos vêm do resultado da API |
| Lote com divergência | Evidência de origem aparece ao lado ou após a linha correspondente, com quantidade declarada, esperada e diferença. O motivo do bloqueio fica identificável sem acionar o botão indisponível |
| Auditoria e desfazer | Autor, horário, antes e depois são legíveis. Motivo e efeito aparecem na confirmação. O resultado leva ao novo registro auditado |
| Vazio, carregamento e erro | Cada estado tem mensagem própria. A releitura em erro preserva contexto e entrada quando aplicável |
| Atualização ao vivo e reconexão | O total e a qualidade mudam após a resposta. A tela preserva seleção, filtros e foco; a data anterior permanece identificável até a atualização |
| Formato e precisão | Teste valor longo, negativo, moeda estrangeira, quantidade de alta precisão e diferença em pontos percentuais. Compare com os dados de demonstração do contrato |
| Preferências do sistema | Contraste aumentado, transparência reduzida e movimento reduzido mantêm rótulos, estados e ações legíveis. Com contraste aumentado ou transparência reduzida, o vidro fica opaco. Com movimento reduzido, não há deslocamento, escala, traçado de gráfico nem rolagem suave |
| Vidro | Com o conteúdo rolando sob a barra superior e com um menu aberto sobre um gráfico, texto e controles seguem legíveis nos dois temas. Nenhuma cifra para conferir fica sobre vidro, e nenhum vidro fica sobre outro. Um elemento em foco nunca fica sob a barra nem sob a borda de rolagem. Meça na captura o contraste do texto da barra com o total principal e com um botão principal passando por baixo. A tela de importação, com documento, mostra o vidro opaco |
| Movimento | A entrada da tela termina em até 650 ms e aceita clique e teclado desde o início. Uma cifra atualizada passa direto ao valor novo, com um único realce. O carregamento para de se mover em 5 s. Cada momento segue o [catálogo](fundamentos-visuais.md#catálogo) |
| Painel sem seleção | Sem pendência, nenhuma linha fica selecionada e o painel diz que todas as contas estão em dia. Se o item selecionado sumir numa atualização, o painel avisa e o foco continua válido |

## Aceitação visual por fase

1. Na fase 1, use a referência da Visão geral como base de hierarquia. Mostre no protótipo a Visão geral, uma tabela densa, o painel de detalhe e o estado de erro nos dois temas. O percurso da cifra até a origem precisa ficar compreensível na largura principal e em largura reduzida. Mantenha as capturas de referência atualizadas com a carteira de demonstração.
2. Em cada fase, revise os estados que a tela consegue atingir. Use os retratos previstos pela [Arquitetura do frontend](../../arquitetura/frontend.md#testes) e a revisão visual manual. Execute os percursos pertinentes deste guia sobre dados sintéticos.
3. Compare o que a tela mostra com o contrato da capacidade e com o inventário do dashboard. Confira moeda, unidade, recorte, origem, estados e efeitos. O guia visual complementa os testes de contrato, domínio, auditoria e cobertura MCP da [Qualidade](../../arquitetura/qualidade.md).
4. Ao mudar regra ou aparência aprovada, atualize o trecho de referência e a especificação da fase que a usa. Guarde a captura de referência apenas quando ela esclarece a decisão e foi produzida com dados fictícios.

## Revisão do Liquid Glass em 13/12/2026

Com a carteira de demonstração no Chromium, verificamos as 17 seções em 320, 390, 768, 1200 e 1440 px. A camada de desenho dos campos de Impostos e Auditoria ultrapassava a largura da página. Depois do ajuste nas barras de filtros, conferimos novamente as duas telas em 320, 390, 768 e 1200 px.

Na Visão geral, verificamos os dois temas, o modo discreto, o contraste aumentado, a redução de transparência, o menu compacto e o retorno de foco com Escape. As imagens do guia vêm desse ambiente. Na janela GTK, verificamos criação e disponibilidade das ações em cinco estados simulados nos temas claro e escuro, com bandeja simulada.
