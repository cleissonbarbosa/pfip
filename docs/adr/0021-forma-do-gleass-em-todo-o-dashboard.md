# ADR 0021 · Forma do Gleass em todo o dashboard

- **Situação** Aceita
- **Data** 2026-12-12

## Contexto

A [ADR 0020](0020-gleass-nos-componentes-do-dashboard.md) levou o estilo do Gleass só às peças migradas: botões, campos, seletores, abas, menus e diálogos. O resto do dashboard continuou com a forma da [ADR 0015](0015-direcao-visual-do-dashboard.md): cantos de 4 e 8 px, selos retangulares e uma barra reta de 3 px na borda da linha selecionada e do painel.

Lado a lado, as duas formas não pareciam da mesma interface. Na mesma tela, um seletor em pílula ficava dentro de uma barra de filtros de cantos quase retos, um botão em pílula ficava ao lado de um selo retangular, e um painel de cantos largos não comportava uma borda lateral reta.

As medidas do Gleass 1.0.2, tiradas das classes dos componentes em 2026-12-12:

| Peça do Gleass | Forma |
|---|---|
| Botão, campo, seletor, aba, selo | Pílula. Alturas de 28, 32, 40 e 48 px |
| Item de menu e de lista do seletor | Cantos de 16 px, 40 px de altura |
| Menu e lista do seletor | Cantos de 24 px, recuo interno de 6 px |
| Cartão | Cantos de 28 px, contorno de 1 px a 10% no claro e 15% no escuro |
| Rótulo de grupo do menu | 12 px, sem caixa alta, em cor secundária |

## Decisão

Os componentes locais seguem a forma do Gleass. Controles, selos e contagens são pílulas. Itens de lista e blocos compactos têm cantos de 16 px, e regiões delimitadas têm cantos de 24 px, o raio dos menus do Gleass. Um bloco dentro de uma região usa raio concêntrico. A barra reta da seleção dá lugar a um trilho de pontas arredondadas, recuado da borda, que liga a linha selecionada ao seu painel. Os títulos de grupo da navegação deixam a caixa alta, como os rótulos de grupo do Gleass.

O resto da [ADR 0015](0015-direcao-visual-do-dashboard.md) continua valendo: a tipografia, a paleta, os estados semânticos, o conteúdo opaco, o vidro só na camada de navegação e o movimento. Os tokens estão em [Fundamentos visuais](../interface/design/fundamentos-visuais.md#forma-superfícies-e-ícones).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| **Manter a forma da ADR 0015** e adaptar o Gleass a ela | Exigiria sobrescrever a forma interna dos controles do Gleass no CSS, fora da API pública, o que a [ADR 0020](0020-gleass-nos-componentes-do-dashboard.md) evita |
| **Vidro também no conteúdo**: cartões, tabelas e painel como superfícies do Gleass | O contraste sobre o vidro só é garantido pela regra da camada de conteúdo da ADR 0015. Uma cifra para conferir não fica sobre vidro |
| **Tipografia do Gleass**, a fonte do sistema | A serifa nas cifras e títulos é uma decisão própria da ADR 0015, e os controles do Gleass já recebem a Lato do dashboard |

## Consequências

- A seleção continua com o mesmo índigo na linha e no painel, agora num trilho que cresce do centro.
- Os tokens `radius_control` e `border_indicator` deixam o guia. Entram `radius_pill`, `radius_item`, `radius_nested` e `indicator`; `radius_surface` passa a 24 px.
- Os avisos perdem o contorno na cor plena do estado. Mantêm a superfície de estado, o ícone e o rótulo, que já os distinguem.

## Quando rever

- Uma versão nova do Gleass muda a forma dos controles.
- Os cantos largos atrapalham a leitura de tabelas densas ou cortam conteúdo em largura estreita.
