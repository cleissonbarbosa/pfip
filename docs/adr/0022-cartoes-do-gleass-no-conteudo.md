# ADR 0022 · Cartões do Gleass no conteúdo

- **Situação** Aceita
- **Data** 2026-12-12

## Contexto

A [ADR 0021](0021-forma-do-gleass-em-todo-o-dashboard.md) deu aos cartões locais a forma do Gleass: cantos de 24 px e contorno fino. Eles continuaram como peças locais, com marcação e CSS próprios, enquanto o Gleass oferece um cartão pronto em `gleass/card`.

O cartão do Gleass 1.0.2 é de vidro por padrão. Com `solid(True)`, não tem vidro: é uma superfície opaca e não abre contexto WebGL. Medidas tiradas do código do componente em 2026-12-12:

| Parte | Valor |
|---|---|
| Cantos | 28 px, a menos que as classes tragam os seus |
| Contorno | 1 px, preto a 10% no tema claro e branco a 15% no escuro |
| Fundo sólido | Branco no claro, `neutral-800` no escuro |
| Sombra | Duas camadas, `0 16.5px 36px` e `0 26.4px 55.9px`, de preto a 8% |
| Recuo nos exemplos | 20 px |

O componente aplica o preflight do Gleass a tudo o que fica dentro dele. Zera margens, recuos e contornos, tira o marcador das listas, faz títulos e links herdarem tamanho, peso e cor, e põe imagens e SVG em bloco.

## Decisão

Os cartões de conteúdo são o cartão do Gleass, sempre sólido, pelo módulo `ui/controls`. Isso vale para:

- os cartões de informação, de estado, de entrada e de envio;
- o bloco de decisão da importação, o resultado de simulação e o formulário de fluxo de caixa;
- o leitor de relatórios, os alertas da Visão geral, o bloco de gráfico e o visualizador de documento;
- os cartões de variação que ficam direto na página.

Do cartão do Gleass vêm os cantos de 28 px e a sombra. Da [ADR 0015](0015-direcao-visual-do-dashboard.md) continuam:

- a paleta: fundo `surface`, contorno `divider` e texto `text`;
- a tipografia;
- o conteúdo opaco.

O recuo interno é de 20 px. Com ele, os blocos internos ficam com o raio concêntrico de 8 px: 28 − 20.

Algumas superfícies continuam locais e seguem a [ADR 0021](0021-forma-do-gleass-em-todo-o-dashboard.md), com 24 px e sem sombra: as tabelas e o painel de detalhe ao lado delas, as barras de filtro e de busca, os blocos que abrem e fecham do relatório anual de imposto, os menus e a barra lateral sobreposta. Um cartão de variação dentro de outro cartão é um bloco interno, não um cartão do Gleass.

Dentro dos cartões, o CSS do dashboard declara o que o conteúdo usa e o preflight do Gleass tira:

- os marcadores e o recuo das listas do leitor;
- as margens de parágrafos e títulos;
- a cor e o sublinhado dos links;
- os ícones na linha do texto.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| **Cartão de vidro** | Uma cifra para conferir não fica sobre vidro, pela [ADR 0015](0015-direcao-visual-do-dashboard.md). E cada cartão de vidro desenharia em WebGL |
| **Cores do Gleass no cartão sólido**: branco e `neutral-800` | O cinza neutro destoa do tema escuro, de tom violeta, e o contraste dos estados foi conferido sobre `surface` |
| **Cartão local que imita o do Gleass** | Copiaria a forma do componente no CSS, e ela se afastaria do Gleass a cada versão |
| **24 px também nos cartões**, com uma classe de cantos | O cartão deixaria de ter a forma do Gleass, que é o objetivo da troca |
| **Todas as superfícies como cartão**, inclusive tabelas e painel | A rolagem horizontal da tabela cortaria a sombra. O painel de detalhe fica ao lado da tabela, no mesmo plano, e não deve parecer mais alto que ela |

## Consequências

- Entram os tokens `radius_card`, de 28 px, e `shadow_card`, a sombra do cartão do Gleass. A sombra deixa de ser exclusiva das camadas sobrepostas.
- Cada cartão leva dois elementos do Gleass: um `canvas` vazio, sem contexto WebGL, e um `span` com a sombra.
- Uma regra do CSS do dashboard que dependia do estilo padrão do navegador dentro de um cartão passa a declará-lo.

## Quando rever

- Uma versão nova do Gleass muda o cartão ou o preflight.
- A sombra pesa em telas com muitos cartões.
