# Design do PFIP

**Apple Design com Liquid Glass · 13/12/2026.** A [ADR 0027](../../adr/0027-liquid-glass.md) orienta todas as telas atuais e futuras, da entrada a Sistema, e a janela de operação. A linguagem visual é a mesma nos temas claro e escuro.

- A navegação flutua sobre o conteúdo. A seleção tem posição, forma e rótulo previsíveis. Preserve os nomes das ações e a ordem de teclado ao mudar de largura.
- A fonte é a do sistema. Peso, tamanho e espaço mostram a hierarquia. O azul identifica a interação. Ganho, perda e pendência têm sinal ou texto próprio.
- A resposta começa ao pressionar. A ação ocorre ao confirmar. Uma transição pode ser interrompida e nenhuma cifra passa por valores intermediários.
- A camada de leitura é sólida. Ofereça a mesma experiência com transparência e movimento reduzidos. Na janela GTK, use a variante sólida com controles e cores nativos, comandos arredondados e a ação principal destacada. A bandeja segue o ambiente gráfico.

O dashboard apresenta o patrimônio de uma pessoa e permite conferir o que sustenta cada total. O caminho começa no valor, passa pela conta e pela posição, e chega ao lançamento e à origem. Uma pessoa que abre o PFIP deve conseguir reconhecer o total, entender o efeito de dados vencidos ou ausentes e encontrar a evidência correspondente.

![Visão geral com o resumo ao lado da evolução e os gráficos por assunto](imagens/visao-geral-claro.png)

*Carteira fictícia de demonstração. [Ver no tema escuro](fundamentos-visuais.md#referência-do-tema-escuro).*

## Onde encontrar cada regra

| Documento | Conteúdo |
|---|---|
| [Fundamentos visuais](fundamentos-visuais.md) | Identidade e tokens: cores dos dois temas, tipografia, espaço, forma, superfícies, vidro e movimento |
| [Componentes e estados](componentes-e-estados.md) | Navegação, tabelas, detalhe, ações, formulários, mensagens e modo discreto |
| [Dados e gráficos](dados-e-graficos.md) | Formatação, bloco de qualidade, séries, tabelas equivalentes e acesso à origem |
| [Telas e fluxos](telas-e-fluxos.md) | Hierarquia das telas por fase e percursos de conferência |
| [Acessibilidade e validação](acessibilidade-e-validacao.md) | Requisitos de interação, casos para revisão visual e critérios de aceitação |

## Como aplicar

1. Consulte o inventário de telas, capacidades e escopo no [Dashboard](../dashboard.md). Use a especificação da fase para decidir o que entra na entrega.
2. Defina a primeira pergunta da tela. Dê a ela o maior peso tipográfico e coloque contexto, qualidade e origem junto do valor correspondente.
3. Use os mesmos tokens de design, componentes e estados nos dois temas. Um valor visual fora dos tokens é uma mudança no guia, não uma escolha da tela. Reaproveite padrões de tabela e detalhe na conferência de contas, de lotes e da auditoria.
4. Revise a tela com a carteira de demonstração nos casos normais e nos casos em que faltam dados. Registre a validação prevista para a fase.

A [Arquitetura do frontend](../../arquitetura/frontend.md) define os contratos e a implementação. A [API HTTP](../../arquitetura/api-http.md) e o [catálogo MCP](../../ia/ferramentas.md) definem as capacidades. As referências visuais usam exclusivamente a carteira de demonstração ou exemplos sintéticos. A fase 1 aplica o sistema ao primeiro dashboard e valida os estados e os dois temas no protótipo.

## Referências de desenho

A referência é a orientação da Apple para superfícies flutuantes, hierarquia e resposta ao toque em [Meet Liquid Glass](https://developer.apple.com/videos/play/wwdc2025/219/), consultada em 13/12/2026. Os tokens e os critérios de conferência são próprios do PFIP.
