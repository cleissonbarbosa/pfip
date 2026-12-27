# ADR 0027 · Apple Design e Liquid Glass no PFIP

- **Situação** Aceita em 2026-12-13 por solicitação da pessoa.
- **Alcance** Substitui a direção visual da [ADR 0015](0015-direcao-visual-do-dashboard.md) e as referências à sua paleta, tipografia e composição nas ADRs [0021](0021-forma-do-gleass-em-todo-o-dashboard.md) e [0022](0022-cartoes-do-gleass-no-conteudo.md).

## Contexto

O projeto passa a seguir uma única diretriz para layout, tipografia, cor, materiais e interação em todas as interfaces gráficas. A conferência de cada número e sua origem continua sendo a tarefa central.

## Decisão

Adotar a [diretriz do PFIP](../interface/design/README.md) inspirada em [Meet Liquid Glass](https://developer.apple.com/videos/play/wwdc2025/219/), consultada em 13/12/2026. No dashboard, a camada de navegação flutua em torno do conteúdo. As telas compartilham fonte do sistema, escala tipográfica, cores semânticas, estados e geometria, inclusive no Radar. A Visão geral aproxima os totais de sua evolução. No aplicativo GTK, usar controles nativos e a variante sólida com as cores do tema do sistema.

## Alternativas e consequências

Aplicar desfoque a tabelas e gráficos prejudicaria a leitura de colunas sobrepostas. O vidro fica na navegação e nos controles. Os planos de dados ficam sólidos. O contraste da tinta é verificado contra os extremos de luminosidade, sem depender da cor ou do tamanho do elemento que passa ao fundo.

A integração com Gleass continua pela [ADR 0020](0020-gleass-nos-componentes-do-dashboard.md). Mantemos cartões sólidos, algarismos tabulares, atalhos e rótulos em português. Nenhuma fonte externa ou biblioteca nova é necessária. Reavaliar se os controles encobrirem foco, consumirem espaço de leitura ou dificultarem a conferência com zoom.
