# Questões em aberto

Tudo o que a documentação ainda não decidiu ou não conseguiu verificar. Cada item diz quando precisa ser resolvido e o que afeta.

**Como usar:** ao resolver um item, leve a resposta para o documento indicado e apague o item daqui. Este arquivo deve encolher com o tempo.

Situação em **2026-12-10**. Q-58 (provedores de leitura de blockchain) foi decidida na especificação da fase 8 e levada para [integracoes/dados-de-mercado.md](../integracoes/dados-de-mercado.md#saldos-em-blockchain-fase-8); a mesma especificação abriu a Q-82. Q-50 (eventos da planilha de Movimentação da B3) foi decidida com o usuário e levada para [integracoes/importacao.md](../integracoes/importacao.md) e [dominio/lancamentos.md](../dominio/lancamentos.md); o imposto dos lançamentos novos ficou em Q-81. Q-60 (FGC), Q-62 (choques de estresse) e Q-80 (menu) foram decididas na especificação da fase 6 e levadas para [dominio/risco.md](../dominio/risco.md) e [interface/dashboard.md](../interface/dashboard.md). Q-71 a Q-75 e Q-78 (imposto) foram decididas na especificação da fase 7 e levadas para [dominio/impostos.md](../dominio/impostos.md).

## Antes da fase 0

Todas as questões pré-fase 0 (Q-01 a Q-04) foram decididas em 2026-12-07 e movidas para os respectivos documentos (`docs/arquitetura/ferrousdb.md`, `README.md`, `docs/roadmap/especificacoes/fase-0-fundacao.md`).

## FerrousDB

As perguntas técnicas a responder na fase 0 estão em [arquitetura/ferrousdb.md](../arquitetura/ferrousdb.md), na seção "A verificar na fase 0". Não são repetidas aqui. Além delas:

| Id | Questão | Quando | Afeta |
|---|---|---|---|
| Q-10 | Dispensar a ponte de stdio, deixando `pfip mcp` abrir o banco direto, já que o FerrousDB coordena processos por bloqueio de arquivo. Exigiria resolver quem roda o agendador e como os eventos chegam ao dashboard | Depois da fase 1 | [ia/servidor-mcp.md](../ia/servidor-mcp.md) |

## MCP e clientes de IA

| Id | Questão | Quando | Afeta |
|---|---|---|---|
| Q-22 | Como cada cliente trata prompts e recursos do servidor. Nem todo cliente os mostra | Fase 0 | [ia/servidor-mcp.md](../ia/servidor-mcp.md) |
| Q-23 | Se um prompt MCP funciona como comando em `claude -p`. As demais opções do comando do agente agendado foram verificadas em 2026-12-08 e estão em [ia/rotinas.md](../ia/rotinas.md#como-rodam); a alternativa é pedir em texto para seguir o prompt. Testar na avaliação da fase 5 | Avaliação da fase 5 | [ia/rotinas.md](../ia/rotinas.md) |
| Q-24 | Quantidade de ferramentas: cerca de 80 no total. Verificar se os clientes lidam bem com todas ou se é preciso carregar por grupos | Fase 3 | [ia/servidor-mcp.md](../ia/servidor-mcp.md) |

## Dados de mercado

| Id | Questão | Quando | Afeta |
|---|---|---|---|
| Q-40 | brapi, plano gratuito: quais ativos exigem chave, cobertura de FIIs, ETFs e BDRs, e se o endereço de proventos está disponível | Fase 1 | [integracoes/dados-de-mercado.md](../integracoes/dados-de-mercado.md) |
| Q-49 | Tabela de referência de preços de veículos como fonte de valor declarado. Não há API oficial conhecida | Opcional | [dominio/classes-de-ativos.md](../dominio/classes-de-ativos.md) |

## Instituições e importação

| Id | Questão | Quando | Afeta |
|---|---|---|---|
| Q-51 | Formato do histórico de transações da Coinbase em CSV | Fase 2 | [integracoes/importacao.md](../integracoes/importacao.md) |
| Q-52 | O que os bancos e as contas de pagamento de fato exportam para cripto. A pesquisa indica informes anuais e relatórios para imposto, sem extrato detalhado em alguns casos | Fase 2 | [dominio/contas-e-instituicoes.md](../dominio/contas-e-instituicoes.md) |
| Q-53 | Documentos disponíveis nas contas globais de bancos brasileiros: extratos de operações e de posição | Fase 2 | Idem |
| Q-54 | Conteúdo dos extratos de contas de negociação ativa, do FGTS e da previdência, e se trazem o necessário para o modo de saldo | Fase 2 | Idem |

## Domínio

| Id | Questão | Quando | Afeta |
|---|---|---|---|
| Q-61 | Prazos de validade dos valores declarados e limites dos alertas: os padrões documentados são hipóteses, a ajustar com o uso | Fases 1 e 5 | [dominio/classes-de-ativos.md](../dominio/classes-de-ativos.md), [ia/rotinas.md](../ia/rotinas.md) |
| Q-64 | Valor declarado de ativo com cotação, curva ou cota: pela ordem de preferência, ele vale só no dia declarado e no dia seguinte volta o método do tipo. Se o extrato diferir do mercado, a TWR ganha um degrau no dia do extrato e o desfaz no dia seguinte. Manter, usar o declarado só como conferência, ou outra regra | Antes de importar extratos com posições | [dominio/classes-de-ativos.md](../dominio/classes-de-ativos.md), [dominio/calculos.md](../dominio/calculos.md) |

## Impostos

As regras de [dominio/impostos.md](../dominio/impostos.md) foram pesquisadas em 2026-12-07 e conferidas na fonte primária em 2026-12-09, na especificação da fase 7. Os itens abaixo continuam sem confirmação em fonte primária. Enquanto não forem, o resultado das categorias afetadas sai marcado "a conferir".

| Id | Questão | Quando |
|---|---|---|
| Q-70 | Dividendos de BDR: tributação mensal pela tabela progressiva, ou 15% com crédito do imposto pago fora | Fase 7 |
| Q-76 | Tratamento tributário do resultado de contas de negociação ativa em instituição estrangeira, acompanhadas por saldo | Fase 7 |
| Q-77 | Situação das mudanças em andamento listadas em [dominio/impostos.md](../dominio/impostos.md), antes de criar o conjunto de regras de cada ano | A cada ano |
| Q-81 | Aluguel de ações: como são tributados, para o dono das ações, a remuneração do aluguel (`lending_fee`) e o reembolso de dividendo ou de JCP pago durante o aluguel; se o valor da planilha de Movimentação da B3 vem bruto ou líquido do imposto retido. Ponto de partida: IN RFB 1.585/2015 e normas posteriores | Fase 7 |
| Q-82 | Taxa de rede paga em criptoativo (`fee` com quantidade): se é alienação para o imposto e com que custo. Enquanto não for resolvida, o mês com essa taxa sai "a conferir", com o motivo `crypto_fee_in_kind` ([fase 8, seção 2.5](especificacoes/fase-8-conexoes-automaticas.md#25-taxa-de-rede-paga-no-próprio-ativo)) | Antes de a fase 8 sair da avaliação |

Toda regra de imposto deve ser conferida de novo, na fonte oficial, no momento da implementação. A pesquisa registrada é um ponto de partida, e não uma garantia.

## Publicação

A abertura do código foi decidida na [ADR 0033](../adr/0033-codigo-aberto-sob-agpl.md). Falta decidir:

| Id | Questão | Quando | Afeta |
|---|---|---|---|
| Q-91 | Contribuições externas: aceitar ou não, e com que termo. Sem um acordo de contribuição, o autor deixa de poder relicenciar o conjunto | Antes da primeira contribuição | [futuro-produto.md](futuro-produto.md#licenças-e-contribuições) |

## Produto

As questões sobre virar produto (regulação, licença das fontes de dados, licenças do código) estão em [futuro-produto.md](futuro-produto.md) e não precisam de resposta antes de uma decisão nesse sentido.
