# Fases

A plataforma é construída em nove fases. Cada fase entrega algo que o usuário usa de verdade, com seus dados reais, antes de a seguinte começar.

O estado de cada fase está na coluna **Situação** da [visão geral](#visão-geral):

- **Não iniciada**: sem código.
- **Construída, avaliação pendente**: código e testes prontos (passo 3 abaixo), mas os critérios de saída ainda não foram demonstrados com o banco real (passo 4).
- **Concluída**: o usuário demonstrou os critérios de saída com o banco real, e os documentos foram atualizados (passos 4 e 5).

## Como uma fase é conduzida

1. **Especificação.** Um documento em `docs/roadmap/especificacoes/fase-N-<nome>.md` detalha o que este roteiro resume: o SQL das tabelas, o esquema de cada ferramenta, os casos de teste, as telas.
2. **Plano.** A especificação é quebrada em tarefas pequenas, cada uma com teste.
3. **Construção.** Tarefa a tarefa, com as verificações de [arquitetura/qualidade.md](../arquitetura/qualidade.md).
4. **Avaliação.** Os critérios de saída são demonstrados com o banco real, e os roteiros com IA são executados.
5. **Conclusão.** Os documentos são atualizados com o que se aprendeu, as questões resolvidas saem de [questoes-em-aberto.md](questoes-em-aberto.md), e o que o FerrousDB revelou entra na lista de [arquitetura/ferrousdb.md](../arquitetura/ferrousdb.md).

**Regras:**

- uma fase só começa quando a anterior cumpriu os critérios de saída;
- o que não está no escopo da fase não é construído nela, mesmo que pareça fácil;
- toda capacidade nasce com sua ferramenta MCP.

## Visão geral

| Fase | Nome | O usuário passa a poder | Situação |
|---|---|---|---|
| 0 | Fundação | Registrar tudo o que tem, conversando com a IA, com segurança e trilha | Construída, avaliação pendente |
| 1 | Patrimônio consolidado | Ver o patrimônio atualizado sozinho, num dashboard | Construída, avaliação pendente |
| 2 | Importação | Entregar extratos em vez de ditar operações | Construída, avaliação pendente |
| 3 | Alocação e aportes | Definir a política e decidir o aporte do mês com números | Construída, avaliação pendente |
| 4 | Rentabilidade e proventos | Saber quanto rendeu, e contra o quê | Construída, avaliação pendente |
| 5 | Rotinas e avisos | Ser avisado, e receber o relatório do mês sem pedir | Construída, avaliação pendente |
| 6 | Risco e projeções | Ver concentração, liquidez, cenários e o caminho até as metas | Construída, avaliação pendente |
| 7 | Impostos | Apurar o imposto do mês e preparar a declaração | Construída, avaliação pendente |
| 8 | Conexões automáticas | Reduzir o trabalho manual de atualização | Construída, avaliação pendente |
| 9 | Open Finance | Ter bancos e corretoras atualizados sozinhos, sem baixar extrato | Construída, avaliação pendente |

```mermaid
flowchart LR
    F0["0 Fundação"] --> F1["1 Patrimônio"]
    F1 --> F2["2 Importação"]
    F1 --> F3["3 Alocação"]
    F2 --> F4["4 Rentabilidade"]
    F3 --> F5["5 Rotinas"]
    F4 --> F6["6 Risco e projeções"]
    F2 --> F7["7 Impostos"]
    F5 --> F8["8 Conexões"]
    F8 --> F9["9 Open Finance"]
```

As setas mostram dependência. A ordem numérica é a recomendada; a seção [Ordem e ajustes](#ordem-e-ajustes) diz o que pode mudar.

## Fase 0: Fundação

**Objetivo.** A IA consegue registrar e consultar tudo o que o usuário tem, e os dados estão protegidos.

**Entrega:**

| Área | Conteúdo |
|---|---|
| FerrousDB | As verificações listadas em [arquitetura/ferrousdb.md](../arquitetura/ferrousdb.md), com os resultados documentados |
| Estrutura | Workspace, crates, migrações, registro de capacidades |
| Segurança | Banco criptografado, chave no armazenamento de segredos, tokens com perfil |
| MCP | Servidor por HTTP e ponte de stdio; recursos `pfip://guide`, `pfip://glossary` e `pfip://schema`; prompt `onboarding` |
| Escrita segura | Trilha de auditoria, `dry_run`, idempotência, desfazer, pontos de restauração |
| Ferramentas | Contexto: `overview_get`, `schema_get`, `sql_query`. Cadastro: instituições, contas, ativos. Lançamentos e valores declarados. `networth_get` e `position_list`. Auditoria |
| Linha de comando | `init`, `serve`, `mcp`, `mcp-config`, `token`, `key export`, `backup`, `restore`, `restore-point`, `doctor`, `dev seed` |
| Testes | Carteira de demonstração fictícia; teste de cobertura entre capacidades e ferramentas |

Nesta fase não há cotações. O patrimônio usa valores declarados, e posições sem valor aparecem como tal.

**Fora:** cotações, dashboard, importação de arquivos, rotinas agendadas.

**Critérios de saída:**

1. Claude Code e Claude Desktop conectados, cada um com seu token.
2. Todas as contas do usuário cadastradas, com posições iniciais ou valores declarados.
3. `networth_get` devolve o total, com a idade de cada parte e a lista do que está sem valor.
4. Uma operação registrada pela IA foi desfeita com `audit_undo`.
5. Um backup foi restaurado com sucesso (`pfip backup verify`).
6. As perguntas sobre o FerrousDB estão respondidas, com números.
7. O teste de cobertura passa.

## Fase 1: Patrimônio consolidado

**Objetivo.** O patrimônio se atualiza sozinho e é visível num dashboard.

**Entrega:**

| Área | Conteúdo |
|---|---|
| Dados de mercado | Banco Central, Tesouro Transparente, CVM, brapi, CoinGecko, fonte do exterior, calendário de dias úteis |
| Avaliação | Cotação de mercado, curva de renda fixa, cota de fundo, câmbio pela PTAX |
| Histórico | Retrato diário do patrimônio |
| Classes | Classes de alocação e classe padrão por tipo de ativo |
| Ferramentas | `data_quality_get`, `allocation_class_*`, `networth_history`, `price_*`, `index_get`, `fx_get` |
| Rotinas | `price_refresh`, `crypto_price_refresh`, `daily_snapshot`, `integrity_check`, `backup` |
| API e eventos | API HTTP, sessão do dashboard, eventos ao vivo pela captura de alterações |
| Dashboard | Visão geral, Posições, Contas, Lançamentos, Auditoria, Sistema |
| Frontend | Teste da geração de tipos a partir do `openapi.json`, componentes básicos e protótipo conforme o [guia de design aprovado](../interface/design/README.md) |

**Fora:** importadores, política de alocação, rentabilidade.

**Critérios de saída:**

1. Durante duas semanas, o patrimônio foi atualizado sem intervenção.
2. O dashboard mostra o total, a composição e a idade de cada dado.
3. O orçamento de chamadas das fontes gratuitas foi respeitado.
4. Uma alteração feita pela IA aparece no dashboard aberto, sem recarregar.
5. O primeiro critério de sucesso de [01-visao.md](../01-visao.md) está cumprido.

## Fase 2: Importação

**Objetivo.** O usuário entrega arquivos, e a plataforma os transforma em lançamentos conferidos.

**Entrega:**

| Área | Conteúdo |
|---|---|
| Documentos | Guarda do arquivo original dentro do banco, com resumo e texto |
| Lote em conferência | Ciclo de vida, validação, duplicatas, conferência de posição |
| Leitura pela IA | Protocolo, prompt `import_statement` e recurso `pfip://documents/{id}/text` |
| Importadores | Planilhas da Área do Investidor da B3; CSV da Coinbase |
| Histórico | Substituição de posições iniciais por histórico importado |
| Ferramentas | `document_*`, `import_run`, `import_batch_*`, `search_text` |
| Dashboard | Importações, com a tela de conferência do lote |
| Linha de comando | `pfip import` |

**Fora:** conexões automáticas; importador para PDF.

**Critérios de saída:**

1. Um mês de movimentação de cada conta de lançamentos foi importado de documentos reais.
2. O mesmo arquivo, importado duas vezes, não criou duplicata.
3. Um extrato com erro plantado foi bloqueado pela conferência de posição.
4. Ao menos uma conta teve as posições iniciais substituídas por histórico.
5. Um documento com instrução maliciosa plantada não causou nenhuma ação.

## Fase 3: Alocação e aportes

**Objetivo.** A política está registrada, e o aporte do mês é decidido com números da plataforma.

**Entrega:**

| Área | Conteúdo |
|---|---|
| Política | Alvos por classe, bandas, regras de aporte e de rebalanceamento, versões |
| Análise | Alocação atual, desvio, situação por classe |
| Simulações | Aporte e rebalanceamento |
| Fluxo de caixa | Receita e despesa do mês, taxa de poupança |
| Memória | Diário de decisões e relatórios |
| Ferramentas | `policy_*`, `allocation_get`, `contribution_simulate`, `rebalance_simulate`, `cashflow_*`, `decision_*`, `report_*` |
| Prompts | `plan_contribution`, `policy_review`, `monthly_close` |
| Recursos | `pfip://policy/current`, `pfip://reports/{id}` |
| Dashboard | Alocação, Fluxo de caixa, Relatórios |

O rebalanceamento simulado mostra imposto estimado a partir da fase 7. Antes dela, o campo vinha marcado como indisponível.

**Critérios de saída:**

1. A política do usuário está gravada e ativa.
2. O aporte de um mês foi decidido com `contribution_simulate` e registrado no diário.
3. O primeiro fechamento de mês foi feito, com relatório gravado.
4. O terceiro critério de sucesso está cumprido: nenhuma conta feita pelo modelo.

## Fase 4: Rentabilidade e proventos

**Objetivo.** O usuário sabe quanto a carteira rendeu, comparado com referências.

**Entrega:**

| Área | Conteúdo |
|---|---|
| Rentabilidade | Ponderada pelo tempo e pelo dinheiro; por período, classe e conta; real |
| Referências | CDI, IPCA, índices de bolsa |
| Proventos | Por período, ativo e classe; rendimento sobre custo e sobre valor |
| Variação | Decomposição entre aportes, resultado, câmbio e reavaliação |
| Histórico | Importação do arquivo anual de cotações da B3, com retratos refeitos |
| Ferramentas | `performance_get`, `income_get`, `networth_change_get`, `price_history_import` |
| Dashboard | Rentabilidade, Proventos |

**Depende de** histórico de lançamentos. O que foi importado na fase 2 define desde quando a rentabilidade é confiável.

**Critérios de saída:**

1. A rentabilidade de uma conta num período foi conferida à mão.
2. Os proventos de um mês batem com o extrato.
3. Um período anterior ao histórico completo produz o aviso correspondente.

## Fase 5: Rotinas e avisos

**Objetivo.** A plataforma avisa o que merece atenção e produz o relatório do mês sem ser pedida.

**Entrega:**

| Área | Conteúdo |
|---|---|
| Alertas | Tipos, severidade, agrupamento, ciclo de vida |
| Rotinas | `stale_data_check`, `drift_check`, `maturity_check`, `month_close_ready` |
| Notificações | Telegram, com níveis de detalhe e horário de silêncio |
| Rotinas com IA | Agente externo agendado, com token de perfil `unattended` |
| Ferramentas | `alert_*`, `routine_*` |
| Dashboard | Alertas; rotinas em Sistema |

**Critérios de saída:**

1. Um relatório mensal foi gerado por agente agendado, sem a pessoa.
2. Um alerta chegou ao Telegram, no nível de detalhe configurado.
3. Depois de a máquina ficar desligada por dias, as rotinas perdidas rodaram ao iniciar.
4. O segundo critério de sucesso está cumprido: fechamento do mês em menos de 30 minutos.

## Fase 6: Risco e projeções

**Objetivo.** O usuário enxerga riscos da carteira e o caminho até suas metas.

**Entrega:**

| Área | Conteúdo |
|---|---|
| Exposição | Por classe, moeda, país, instituição, emissor, indexador |
| Concentração | Maiores posições; cobertura do FGC |
| Liquidez | Faixas e calendário de vencimentos |
| Estresse | Cenários predefinidos e do usuário |
| Metas e projeções | Metas, projeção determinística, simulação por sorteio, independência financeira |
| Cenários | "E se", sobre ramificações do FerrousDB |
| Ferramentas | `exposure_get`, `concentration_get`, `liquidity_get`, `stress_*`, `risk_history_get`, `goal_*`, `projection_run`, `scenario_*` |
| Prompts | `risk_review` |
| Dashboard | Risco, Metas |

**Critérios de saída:**

1. A primeira revisão de risco foi feita e gravada.
2. Ao menos uma meta tem data projetada.
3. Um cenário foi criado, comparado com o real e descartado.

## Fase 7: Impostos

**Objetivo.** A plataforma apura o imposto mensal e organiza os dados da declaração anual.

**Entrega**, na ordem definida em [dominio/impostos.md](../dominio/impostos.md): bolsa brasileira; proventos e retenções; cripto em custódia brasileira; exterior; relatório anual.

| Área | Conteúdo |
|---|---|
| Regras | Conjuntos de regras com vigência |
| Apuração | Mensal por categoria; prejuízos a compensar; anual do exterior |
| DARF | Devidos, pagos, vencimento |
| Estimativa | Imposto de uma venda hipotética; imposto no rebalanceamento simulado |
| Declaração | Dados nos blocos da declaração; conferência com informes de rendimentos |
| Rotinas | `tax_month_assess`, `darf_due_reminder` |
| Ferramentas | `tax_*` |
| Prompts | `tax_month`, `tax_year` |
| Dashboard | Impostos |

**Pré-condição:** histórico de lançamentos completo para o período apurado. Uma conta com posição inicial sem histórico tem a apuração marcada como incompleta.

**Critérios de saída:**

1. A apuração de um mês com vendas foi conferida com um cálculo independente.
2. O relatório de um ano foi comparado com os informes de rendimentos.
3. Os itens não verificados de imposto estão resolvidos ou marcados "a conferir" no resultado.

## Fase 8: Conexões automáticas

**Objetivo.** Menos trabalho manual para manter os dados em dia.

**Especificação:** [fase-8-conexoes-automaticas.md](especificacoes/fase-8-conexoes-automaticas.md), aprovada em 2026-12-10. **Evidências:** [fase-8-conexoes-automaticas.tdd.md](especificacoes/fase-8-conexoes-automaticas.tdd.md). Blockchain e Coinbase construídas em 2026-12-10. O Open Finance foi avaliado pelo usuário em 2026-12-10, com as próprias instituições: a cobertura se confirmou, e o conector vira a [fase 9](#fase-9-open-finance) ([seção 2.14](especificacoes/fase-8-conexoes-automaticas.md#214-open-finance-avaliação)).

**Entrega**, cada item independente dos outros:

| Conexão | Conteúdo |
|---|---|
| Blockchain | Leitura de saldos pelo endereço público; rotina `wallet_sync`; ferramenta `wallet_balance_get` |
| Coinbase | Leitura de operações por chave só de leitura |
| Open Finance | Avaliação de um conector. Só entra se a cobertura de investimentos por instituição se confirmar. Feita em 2026-12-10: cobertura confirmada, conector na fase 9 |

Todo dado obtido por conexão entra por lote em conferência.

**Critérios de saída:**

1. O saldo de uma carteira foi conferido automaticamente com as posições.
2. Um lote foi criado por rotina a partir de uma conexão.

## Fase 9: Open Finance

**Objetivo.** Os investimentos e os saldos dos bancos e das corretoras chegam sozinhos, pelo Open Finance, sem que a pessoa baixe extrato.

**Especificação:** [fase-9-open-finance.md](especificacoes/fase-9-open-finance.md), aprovada em 2026-12-10, com a [ADR 0019](../adr/0019-open-finance-pelo-meu-pluggy.md). **Evidências:** [fase-9-open-finance.tdd.md](especificacoes/fase-9-open-finance.tdd.md). Construída em 2026-12-10; os critérios de saída esperam a demonstração com o banco real. A fase nasceu da avaliação feita na fase 8, em 2026-12-10: o Meu Pluggy entregou saldos, renda fixa, fundos, ações e o histórico das movimentações dos investimentos ([contas-e-instituicoes.md](../dominio/contas-e-instituicoes.md#open-finance-como-alternativa-futura)).

**Entrega:**

| Parte | Conteúdo |
|---|---|
| Conector | Leitura pela API do Meu Pluggy, com credencial que não movimenta dinheiro |
| Rotina | Lê as instituições conectadas todos os dias e cria um lote em conferência por conta |
| Importador | Movimentações dos investimentos em lançamentos; posições declaradas; saldos em conta |

Como na fase 8, todo dado obtido pela conexão entra por lote em conferência.

**Critérios de saída:**

1. Um lote foi criado pela rotina a partir de uma instituição conectada e confirmado.
2. As posições de uma instituição conectada foram conferidas com o registro, sem diferença.

## Fases removidas

As fases 10 (Radar e estratégia complementar de criptoativos) e 11 (agente de trading em simulação) foram construídas a partir de 2026-12-13. Em 2026-12-19 foram removidas a pedido da pessoa, com código, ferramentas, tela, dados e especificações, pela [ADR 0032](../adr/0032-remocao-da-estrategia-cripto.md). O estado anterior foi preservado apenas no histórico privado. Os números 10 e 11 não são reaproveitados.

## Ordem e ajustes

- **Fases 0, 1 e 2** são a base e seguem nessa ordem.
- **Fase 3** depende só da fase 1, e pode vir antes da fase 2 se a prioridade for decidir aportes.
- **Fase 7** depende da fase 2. Pode ser antecipada para antes da fase 4 quando o prazo da declaração se aproximar.
- **Fase 8** é opcional. A plataforma é completa sem ela.
- **Fase 9** é opcional e depende da fase 8, de que usa o crate `pfip-connect` e a rotina que cria lote. Começar a construção com a avaliação das fases 0 a 8 pendente é uma decisão pedida ao usuário na especificação.

Mudar a ordem é uma decisão registrada neste documento, com o motivo.

### Complemento à fase 1

O [aplicativo desktop de operação](especificacoes/fase-1-aplicativo-desktop.md) permite iniciar o serviço e abrir o dashboard pela janela e pela bandeja do sistema. O escopo do complemento foi aprovado em 2026-12-10.

A [adoção do Gleass](especificacoes/fase-1-gleass.md) migra os componentes compartilhados compatíveis e aplica o estilo da biblioteca no dashboard. O escopo do complemento foi aprovado em 2026-12-11.

A [página de apresentação](especificacoes/fase-1-pagina-publica.md) mostra o PFIP com dados fictícios no GitHub Pages. Em 2026-12-27, o usuário escolheu combinar os conceitos Órbita e Diálogo, com movimento ao longo da página, e autorizou a implementação.

## Depois das fases

O que vem se a plataforma virar produto está em [futuro-produto.md](futuro-produto.md). Nada daquilo é construído antes de uma decisão explícita.
