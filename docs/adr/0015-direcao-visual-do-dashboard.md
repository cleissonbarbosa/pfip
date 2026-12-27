# ADR 0015 · Direção visual do dashboard

- **Situação** Aceita
- **Data** 2026-12-07

## Contexto

O dashboard é a superfície em que a pessoa acompanha o patrimônio e confere os resultados da plataforma. O desenho precisa atender à leitura rápida de um total e à investigação da sua origem, inclusive quando há saldo ausente, avaliação vencida ou alteração feita pela IA.

As telas são escritas, na maior parte, por um agente de IA. O que o guia deixa em aberto vira uma escolha diferente em cada tela.

## Decisão

São quatro decisões, registradas juntas porque formam uma só linguagem visual e foram avaliadas sobre a mesma tela.

1. **Organização: conferência por conta.** Na Visão geral, o patrimônio total abre a leitura, com as pendências que o afetam logo abaixo. A tabela de contas e o painel de detalhe levam da situação à evidência.
2. **Tipografia editorial.** Cifras e títulos em serifa (Gelasio). Interface e tabelas em sem serifa (Lato). Toda cifra usa algarismos alinhados e de largura fixa.
3. **Conteúdo opaco, vidro na navegação.** O conteúdo fica em planos de cor, sem textura. Só a camada de navegação e controle que flutua sobre ele (barra superior, menus, barra lateral sobreposta e o véu atrás do diálogo) é de vidro, com tinta de 75%, desfoque forte, reflexo na borda e uma borda de rolagem sob a barra, como na orientação de materiais da Apple. Cifra para conferir fica sempre sobre superfície opaca. O índigo liga a linha selecionada ao seu painel.
4. **Movimento expressivo e funcional.** Cada mudança de estado ou de lugar é animada: entrada da tela, seleção, painel, menus, diálogos, carregamento, atualização ao vivo, gráficos e confirmações. O movimento explica a mudança e não se move sozinho. As cifras não se animam.

Os dois temas usam a mesma hierarquia e as mesmas regras de estado. Cada valor visual é um token com um valor só. O [guia de design](../interface/design/README.md) contém os tokens, a referência da Visão geral e a aplicação por tela.

## Alternativas consideradas

| Decisão | Alternativa | Por que não |
|---|---|---|
| Organização | **Demonstrativo patrimonial**: evolução primeiro, contas depois | Serve a uma consulta periódica, mas deixa a investigação das contas para o fim da leitura |
| Superfícies | **Textura de papel e vidro localizado**, do estudo inicial | O vidro ficava no painel de detalhe, na camada de conteúdo, sobre um fundo quase liso, onde não aparece. Exigia uma segunda paleta de estados, e o mesmo estado saía em duas cores na mesma tela. Com tinta mais transparente, o contraste sobre o fundo composto só se verificava olhando, e não há teste de navegador. Ver o [princípio 9](../02-principios.md#9-simples-para-um-usuário) |
| Superfícies | **Tudo opaco**, inclusive a navegação | A barra fixa não mostra que o conteúdo passa por baixo dela, e menus e véu perdem a profundidade que separa controle de conteúdo. O vidro usa a mesma paleta de estados, e o contraste sobre ele é calculado a partir dos tokens |
| Superfícies | **Vidro sem contar com o desfoque**, com tinta de 90% | O contraste fica garantido para qualquer fundo, inclusive preto ou branco puro, mas o conteúdo sob a barra quase não aparece, e o vidro perde a razão de existir |
| Superfícies | **Vidro claro**, a variante transparente do Liquid Glass | Com tinta de 72% ou menos, o contraste falha no pior fundo mesmo contando com o desfoque. A Apple adapta o vidro ao conteúdo por baixo; o CSS não faz isso |
| Movimento | **Movimento mínimo**: só seleção e abertura de superfícies | Atualização ao vivo, carregamento e troca de painel ficam sem explicação visual, e a pessoa perde de onde veio o conteúdo novo |
| Movimento | **Biblioteca de animação em JavaScript** | Exige JavaScript além do previsto. Transições e animações do CSS cobrem o catálogo. O custo é que um elemento retirado pela renderização sai sem animação |
| Movimento | **Contagem animada das cifras** | Cada quadro mostra um valor que o domínio não calculou. Ver o [princípio 2](../02-principios.md#2-números-vêm-do-código-nunca-do-modelo) |
| Movimento | **Camada ambiente**: fundo que se desloca, pulsação contínua | Compete com a conferência e exigiria um controle de pausa. Ver [Pausar, parar, ocultar](https://www.w3.org/WAI/WCAG22/Understanding/pause-stop-hide.html) |

A tipografia não teve alternativa avaliada. O critério de revisão abaixo a cobre.

## Consequências

- O total principal nunca aparece sem as pendências que o afetam. A qualidade fica junto de cada cifra e da linha afetada.
- A Visão geral mostra só o que a capacidade entrega pronto: [`networth_get`](../ia/ferramentas.md#networth_get) devolve a variação do patrimônio e a qualidade de cada total e de cada grupo.
- Seleção, estados semânticos e superfícies são reutilizados em Contas, Importações e Auditoria.
- O contraste sobre o vidro conta com o desfoque. Ele depende dos tokens e de uma regra da camada de conteúdo: área maior que 36 px usa só cores de fundo, e uma tela com documento original tem o vidro opaco. Um teste confere o pior fundo que a regra permite. Uma tela que precise quebrar a regra torna o vidro opaco ou muda o guia.
- Nem todo navegador expõe a preferência de transparência reduzida do sistema. Por isso o menu Tema tem a opção **Reduzir transparência**.
- O movimento obedece à preferência por movimento reduzido. Os laços param em 5 s e nada pisca.
- A referência visual usa dados fictícios. Ao fechar a fase 1, ela é substituída por capturas da tela implementada, com a carteira de demonstração.

## Quando rever

- A avaliação da fase mostra que a pessoa tem dificuldade de localizar o total, explicar uma pendência, alcançar a origem ou operar a conferência por teclado.
- Os algarismos serifados atrapalham a conferência de valores.
- O movimento atrasa ou distrai a conferência, por exemplo quando a pessoa espera uma entrada terminar para ler.
- O vidro atrapalha a leitura da barra superior ou dos menus.
- Uma tela precisa de um valor visual fora dos tokens.
- Um componente do guia não pode ser feito sem JavaScript além do previsto em [arquitetura/frontend.md](../arquitetura/frontend.md#javascript-mínimo).

Registre a evidência no fechamento da fase.
