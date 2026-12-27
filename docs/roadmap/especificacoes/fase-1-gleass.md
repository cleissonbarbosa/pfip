# Especificação do complemento da Fase 1 · Gleass no dashboard

**Escopo aprovado em 2026-12-11.** Migrar os componentes compartilhados compatíveis com o Gleass e adotar o estilo da biblioteca nas peças migradas. A [ADR 0027](../../adr/0027-liquid-glass.md) de 13/12/2026 atualiza layout, cores, tipografia e materiais de todas as telas. Os contratos das operações permanecem os mesmos.

## Integração

- Fixar a versão 1.0.2 do Gleass e as dependências npm indicadas pela biblioteca. Empacotar JavaScript e CSS no build do dashboard e servi-los com o binário.
- Aplicar o estilo Gleass a botões, campos, áreas de texto, seletores, abas, diálogos e menus que mantenham os comportamentos exigidos pelo [guia de componentes](../../interface/design/componentes-e-estados.md). Usar a implementação local onde houver lacunas. Preservar os estados de gravação, erro, seleção e foco.
- Acessar o Gleass só pelo módulo `ui/controls`. As telas escolhem o tipo do botão (principal, secundário, discreto ou destrutivo) e o tamanho por valores tipados, sem montar classes.
- Usar só a API pública do Gleass e os atributos que a documentação dele descreve. O CSS do dashboard não depende de atributos internos da biblioteca.
- Manter as preferências de tema e transparência no dashboard. Conferir o tema claro e escuro, navegação por teclado, contraste, modo discreto, movimento reduzido e a alternativa opaca ou sem o efeito de vidro quando necessária.
- Exibir todas as opções dos seletores segmentados. Quando faltar espaço, distribuir as opções em mais de uma linha, preservando a seleção e a navegação por teclado.
- Manter o título, o botão de fechar e as ações visíveis nos diálogos. Se faltar altura, rolar o conteúdo do diálogo na vertical.
- Relatar lacunas reutilizáveis em issues do Gleass com exemplos genéricos e fictícios. Verificar antes se já existe uma issue equivalente.

## Transparência

O modelo decide se o vidro fica opaco. A superfície é opaca quando a pessoa liga **Reduzir transparência**, quando o sistema pede menos transparência ou mais contraste, quando o documento original está aberto e no modo discreto.

- Seletores e menus recebem a opção `solid` do Gleass.
- Botões, campos, abas e diálogos ainda não têm essa opção ([issue 7](https://github.com/cleissonbarbosa/gleass/issues/7)). Para eles, o atributo `data-glass-solid` na raiz da página troca o vidro pela superfície opaca do guia.
- Um controle que o Gleass já desenhou recebe `data-glass-ready`, atributo descrito na documentação da biblioteca, e o Gleass apaga o fundo e a borda dele com `!important`. Por isso a superfície opaca do `pfip.css` também usa `!important`, até a biblioteca oferecer a opção.

## Botões

- Principal e destrutivo usam vidro tingido, na cor de fundo do botão. Secundário e discreto usam vidro claro.
- Um botão de alternância pressionado (`aria-pressed`) usa vidro tingido na cor `selected`. Com vidro claro, o estado sumiria junto com o fundo.
- Para ações assíncronas na mesma tela, usar o [botão de ação do Gleass](https://cleissonbarbosa.github.io/gleass/#/components/action-button) pelo módulo `ui/controls` (exemplos e API 1.0.3 conferidos em 2026-12-13). A ação acionada mostra andamento e, após a resposta, sucesso temporário ou erro com nova tentativa. Se o controle sair da tela ao concluir, a confirmação fica no resultado, no aviso ou no estado atualizado. A mudança de página, a seleção, os filtros e a abertura de diálogos mantêm os controles próprios.

O botão de ação do Gleass 1.0.3 fixa `type="button"`. Nos formulários de aporte e fluxo de caixa, o clique e o envio por Enter disparam a mesma mensagem. Um controle de envio nativo oculto preserva o Enter nos formulários com vários campos. Os dois caminhos bloqueiam envios repetidos enquanto a ação está em andamento ou mostra sucesso.

## Campos

- O controle é o `input` ou o `textarea` do Gleass. Rótulo, dica e erro ficam no dashboard, pelo `controls.field`, que liga `aria-describedby` e `aria-invalid`.
- O erro do Gleass é uma pílula que flutua sobre o campo de baixo. O guia pede a mensagem no fluxo, abaixo do campo, até o valor ser corrigido ([issue 9](https://github.com/cleissonbarbosa/gleass/issues/9)).
- Caixas de seleção e a escolha de arquivo da importação continuam locais.

## Abas

- Abas de seção (relatórios, alertas, conta) usam o `tab_panels` do Gleass, pelo `controls.tab_panels`, com ativação manual: as setas movem o foco e Enter ou Espaço trocam a aba. A aba escolhida continua no endereço da página.
- Só o painel da aba escolhida recebe conteúdo. Em tela estreita, a faixa de abas quebra em mais de uma linha.

## Diálogos

- Título e descrição usam as partes do diálogo do Gleass, que ligam o nome e a descrição acessíveis.
- Escape fecha o diálogo enquanto não houver gravação em andamento. Durante o envio, o diálogo mantém o botão de ação visível e bloqueia o fechamento e o reenvio até a resposta. Um clique fora dele não fecha, para não perder o que foi digitado. O diálogo do Gleass recusa os dois e, desde a 1.0.3, diz o motivo da recusa (`on_dismiss_attempt`): o dashboard fecha quando o motivo é o Escape e ignora os demais. Até a 1.0.2, o Escape era tratado à parte no dashboard ([issue 6](https://github.com/cleissonbarbosa/gleass/issues/6)).
- Ao fechar, o foco volta ao botão que abriu o diálogo.

## Verificação

- Compilar o bundle de produção e executar os testes do frontend. Conferir o tamanho dos arquivos e sua entrega local.
- Validar os componentes em tela larga e estreita com a carteira de demonstração. Exercitar filtros, seleção, diálogos, estados de erro e preferências visuais, de acordo com cada peça migrada.

A decisão de arquitetura está na [ADR 0020](../../adr/0020-gleass-nos-componentes-do-dashboard.md).

## Tamanho dos arquivos

Medido em 2026-12-11, no build minificado.

| Arquivo | Antes do Gleass | Com o Gleass |
|---|---|---|
| `pfip_web.mjs` | 690 KB | 1,58 MB |
| `gleass.css` | n/a | 84 KB |

Com o Gleass 1.0.3, medido em 2026-12-12: `pfip_web.mjs` com 1,60 MB e `gleass.css` com 86 KB.

Qualquer módulo do Gleass carrega os 23 elementos do UI SDK e o motor inteiro, mesmo os componentes que o dashboard não usa. O dashboard é servido localmente pelo binário, então o tamanho é aceito. A redução depende do Gleass ([issue 8](https://github.com/cleissonbarbosa/gleass/issues/8)).

## Lacunas identificadas no Gleass

Resolvidas no Gleass 1.0.2 e adotadas no dashboard:

- [Seleção acessível e área para soltar arquivos](https://github.com/cleissonbarbosa/gleass/issues/1). A importação continua com a área local até a migração do fluxo de envio.
- [Modo opaco para menus, seletores e popovers](https://github.com/cleissonbarbosa/gleass/issues/2)
- [Abas com papéis e painéis associados](https://github.com/cleissonbarbosa/gleass/issues/3)
- [Campo de texto multilinha](https://github.com/cleissonbarbosa/gleass/issues/4)

Resolvida no dashboard com a API do Gleass 1.0.3, em 2026-12-12:

- [Fechar o diálogo com Escape sem fechar com clique fora](https://github.com/cleissonbarbosa/gleass/issues/6). O diálogo informa o motivo de cada fechamento recusado, e o dashboard escolhe.

Abertas em 2026-12-11, com contorno local no dashboard:

- [Modo opaco para botões, campos, abas e diálogos](https://github.com/cleissonbarbosa/gleass/issues/7)
- [Registrar só os componentes usados](https://github.com/cleissonbarbosa/gleass/issues/8)
- [Erro de campo no fluxo da página](https://github.com/cleissonbarbosa/gleass/issues/9)
