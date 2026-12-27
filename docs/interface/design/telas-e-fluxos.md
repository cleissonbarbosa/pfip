# Telas e fluxos

O [inventário do dashboard](../dashboard.md) define conteúdo, ações e capacidades. Este documento define a ordem de leitura, o uso de componentes e a indicação de origem. Cada fase entrega somente as telas e extensões do [roteiro](../../roadmap/fases.md).

## Fase 1 · Patrimônio consolidado

### Visão geral

1. **Patrimônio.** Ponha o patrimônio total em destaque, com a data de referência, a idade do dado mais antigo e, logo abaixo, cada pendência que o afeta, como **1 conta fora do total · 1 avaliação vencida**. Cada pendência leva à linha correspondente da tabela. A carteira investível fica abaixo do total, com a própria idade e as próprias pendências. A variação do patrimônio no dia, no mês e no ano fica abaixo dela, cada uma com a data de partida, como a capacidade entrega. As cifras abrem as posições do respectivo recorte.
2. **Evolução, composição, proventos e liquidez.** A evolução, em linha, aparece logo após o resumo, seguida da composição em barras horizontais. Em largura suficiente, a evolução fica ao lado do resumo. Composição, proventos e liquidez formam a grade seguinte. Período e acesso à tabela equivalente ficam junto dos títulos. Proventos mensais e liquidez por prazo apresentam os valores de destaque e os links para Proventos e Risco. Em telas estreitas, empilhe os gráficos na ordem de leitura. Os alertas recentes ficam no menu do sino.
3. **Conferência por conta.** Mostre conta, valor no patrimônio, data do dado mais antigo e situação, tudo da quebra por conta de `networth_get` e do bloco de qualidade de cada conta. As contas com pendência vêm primeiro; dentro de cada grupo, vale a ordem da resposta. A pessoa seleciona uma linha e lê o detalhe ao lado, sem perder a tabela. O painel mostra a consequência da pendência e o pedido para a IA que a resolve.
4. **Maiores posições.** Abaixo dos gráficos, mostre as posições previstas no inventário com valor e participação, e permita abrir os respectivos detalhes.

Alocação e alvo entram na fase 3, alertas na fase 5 e próximos vencimentos na fase 6. As pendências aparecem junto dos totais e das linhas que afetam; a lista completa fica em Sistema.

### Posições e detalhe do ativo

Mostre recorte, filtros e agrupamento antes da tabela. O ativo é a âncora de leitura. Contas, quantidade, cotação, data, valor, participação, custo e ganho ficam em colunas comparáveis, com os estados da posição junto do valor ou da data. Cada posição abre o ativo com o contexto da conta quando possível e guarda o recorte para o retorno. Em celular, os filtros ficam recolhidos e a tabela de posições mostra ativo, conta, valor e situação, com a conta junto ao nome do ativo. O detalhe do ativo apresenta os demais dados. No detalhe, organize posição e base de avaliação antes de gráfico, lançamentos, proventos e lotes aplicáveis. **Atualizar valor** fica junto do histórico para ativos com valor declarado. A cotação mostra a fonte e a data disponíveis.

### Contas

Uma tabela reúne as contas por instituição sob o mesmo cabeçalho. Em largura estreita, nome, saldo e situação ficam lado a lado. Modo, jurisdição e datas aparecem como metadados da conta. No detalhe, as abas quebram em duas colunas no celular e cada tabela extensa rola na própria região. Ao abrir uma conta, o cabeçalho preserva a instituição e destaca o modo. Use seções ou abas para posições, lançamentos e, conforme a fase, documentos e lotes. Contas acompanhadas por saldo abrem com o saldo ou sua ausência e reservam **Atualizar saldo** para o histórico dos valores declarados.

### Lançamentos

Mostre os filtros e uma lista com data, tipo, conta e ativo nomeados. O detalhe reúne o efeito na posição, os campos do lançamento, a origem e as alterações. Um lançamento anulado permanece identificável pelo rótulo **Anulado**, risco no texto e motivo. Quando houver documento e lote, seus acessos ficam próximos do trecho que justificam. **Copiar pedido para a IA** oferece o caminho de correção autorizado para o objeto.

### Auditoria

A lista é uma linha do tempo das escritas com data e hora, autor, capacidade e filtros. Ao selecionar uma operação, mostre sua entrada, seu efeito, o motivo quando houver, e a comparação em três colunas **Campo**, **Antes** e **Depois**. Separe horário e autor do texto do efeito. **Desfazer** aparece quando a operação oferece inversa, com diálogo que identifica efeito e pede motivo. Depois de concluída, a inversa aparece na trilha e o resultado original continua consultável.

### Sistema

Qualidade dos dados é a primeira seção. Cada pendência identifica objeto, data disponível, consequência e acesso ao contexto. Disponha fontes de mercado, backups, clientes e versões em listas de informação com rótulos alinhados. A fase 5 acrescenta as rotinas com agenda, execução mais recente, resultado e **Executar agora** nas condições do inventário. A entrada do dashboard mantém os estados de sessão descritos na [API HTTP](../../arquitetura/api-http.md#autenticação-do-dashboard).

## Fase 2 · Importações

Na lista, organize envio, documentos e lotes. Quando o arquivo for registrado, mostre o importador reconhecido ou o pedido pronto para a IA com o identificador do documento. Cada lote mostra o estado como texto, com origem e período.

No lote em conferência, a ordem é **identificação do lote**, **bloqueios e avisos**, **conferência de posição**, **lançamentos propostos e ativos novos** e **decisão**.

- No cabeçalho, deixe documento, conta, período e autor visíveis. Agrupe avisos com o item afetado e mantenha o resumo dos bloqueios no topo.
- Por ativo, alinhe posição esperada, declarada e diferença. Uma divergência de posição é uma constatação sobre o ativo. Marque um lançamento individual somente com o estado que a validação atribuir a ele.
- Alinhe a tabela e o documento original lado a lado. Ao escolher uma linha com fonte localizada, destaque a página ou o trecho quando a informação estiver disponível. Em largura estreita, a ação de origem leva ao documento abaixo e oferece retorno à linha.
- Mantenha **Confirmar lote** junto do estado de validação. Enquanto houver bloqueio, mostre o motivo perto da ação indisponível. **Descartar lote** aparece separado, com a confirmação e o motivo previstos. O resultado mostra o estado final e o acesso ao efeito na Auditoria. [Validação e confirmação](../../integracoes/importacao.md#validação) · [Ações sensíveis](../../arquitetura/api-http.md#o-que-o-dashboard-pode-chamar)

Exemplo fictício para revisar o desenho. Um fundo tem 110 cotas esperadas e 120 cotas declaradas. O quadro mostra **10 cotas de diferença**, e o painel de origem aponta a linha do extrato que declara 120. O aviso explica que a confirmação normal está bloqueada. O caso de divergência conhecida segue o contrato de importação.

## Fases 3 a 8

| Fase e tela | Primeira pergunta | Ordem e pontos de conferência |
|---|---|---|
| 3 · Alocação | Onde a carteira está em relação ao alvo? | Política ativa e data → atual, alvo, banda e desvio por classe → simulações de aporte e rebalanceamento. A faixa inicial mostra versão, status e vigência. Os detalhes e o histórico da política ficam recolhidos. Cada linha do gráfico agrupa atual, alvo, banda e desvio com rótulos que quebram de acordo com a largura. Mostre parâmetros, alocação antes e depois e estado da simulação. A estimativa de imposto segue a disponibilidade da fase 7 |
| 3 · Fluxo de caixa | Como fechou o mês? | Mês selecionado → receita, despesa, poupança e aporte → histórico → formulário de registro ou correção. Destaque os números do mês em uma grade compacta e aproxime as médias dos indicadores nas telas largas e coloque o formulário ao lado do histórico quando houver espaço para ler a tabela. No celular, o histórico mostra mês, poupança e aporte. Selecionar um mês revela o conjunto de indicadores no resumo. O cabeçalho oferece acesso direto ao formulário. Mostre a unidade nos campos e preserve o mês após salvar |
| 3 · Relatórios | O que foi registrado sobre este período ou decisão? | Lista por período e tipo → relatório com título, autoria e data → diário com contexto, recomendação, decisão, motivo e revisão. Use um plano de leitura opaco e a renderização de texto prevista na arquitetura |
| 4 · Rentabilidade | Quanto rendeu e qual é a referência? | Recorte e cobertura do histórico → carteiras e referências no mesmo período → tabela de desempenho e decomposição. Use rótulos distintos para rentabilidade e variação de patrimônio |
| 4 · Proventos | De onde vieram os rendimentos do período? | Período e média → barras por mês e tipo → tabela por ativo e classe. Mantenha unidades e bases de rendimento no cabeçalho dos resultados |
| 5 · Alertas | O que pede minha atenção? | Abertos por severidade → contexto e origem → histórico. Use **Informativo**, **Atenção** e **Urgente** para os estados de severidade. **Marcar como visto** obedece à situação do alerta |
| 5 · Sistema | Quando a rotina rodou e o que aconteceu? | Agenda e última execução → resultado → **Executar agora**, quando aplicável. Use mensagem de progresso junto da rotina em execução |
| 6 · Risco | Em que se concentram exposição e liquidez? | Exposição, concentração, liquidez, estresse e histórico em seções. Dê peso ao limite ou cenário relevante e permita chegar às posições que o explicam |
| 6 · Metas | Qual é o progresso e quais premissas sustentam a data projetada? | Meta e progresso → premissas → projeção com faixa de cenários. Distinga realizado, projetado e cenário pelo rótulo e pelo traço |
| 7 · Impostos | O que precisa ser conferido neste mês ou ano? | Período e cobertura do histórico → apuração por categoria e DARFs → prejuízos a compensar e visão anual. Mantenha **A conferir** e o aviso do inventário perto da categoria ou do resultado afetado |
| 8 · Conexões automáticas | Qual lote veio de uma rotina ou conector? | Use o fluxo de conferência da fase 2 para o lote com sua origem e autoria. A navegação da fase segue o roteiro aprovado |

## Percursos para revisar

### Do patrimônio à evidência

Abra a Visão geral, confira a data de referência e a idade dos dois totais. Selecione uma conta com avaliação vencida ou saldo ausente e leia a consequência ao lado da tabela. A partir do total, abra as posições no mesmo recorte. Do detalhe de posição siga para os lançamentos e a fonte. Se o lançamento foi importado, abra o documento quando a fase o disponibilizar. Voltar preserva o recorte e devolve o contexto da seleção.

### Da divergência à decisão

Abra um lote com divergência e localize o ativo na conferência de posição. Compare as quantidades e abra a página correspondente do documento. Confirme visualmente o motivo da ação indisponível. Depois de uma correção pelo fluxo disponível, leia a nova validação e, quando liberado, confirme o lote. Acesse a operação e seu efeito na Auditoria.

### Da alteração ao desfazer

Abra uma operação feita pela IA ou pelo sistema. Confira autor, data e efeito. Use **Desfazer** se o registro oferecer a ação, revise o efeito e informe o motivo. A resposta mostra o resultado e a nova ocorrência auditada. A atualização da lista e das telas relacionadas preserva o contexto de leitura.
