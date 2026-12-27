# Dashboard

O dashboard é a tela onde o usuário **vê** o patrimônio. Para **fazer** algo (registrar, importar, simular, decidir), o caminho é a conversa com a IA. Este documento descreve as telas, o que cada uma mostra e de onde vêm os dados.

A arquitetura do frontend está em [arquitetura/frontend.md](../arquitetura/frontend.md), e a API, em [arquitetura/api-http.md](../arquitetura/api-http.md).

O [guia de design](design/README.md) aplica Apple Design e Liquid Glass a todas as telas, inclusive entrada e Sistema. O desenho abaixo indica as regiões funcionais. As dimensões e a composição adaptável seguem os [fundamentos visuais](design/fundamentos-visuais.md).

## Papel do dashboard

| O dashboard faz | O dashboard não faz |
|---|---|
| Mostra patrimônio, alocação, rentabilidade, imposto | Registra ou edita lançamentos |
| Mostra a idade e a origem de cada dado | Calcula qualquer número |
| Deixa conferir e confirmar lotes de importação | Conversa com IA |
| Deixa atualizar valores declarados e o fluxo do mês | Altera a política de alocação |
| Mostra o que a IA fez, e deixa desfazer | Envia ordens ou movimenta dinheiro |

**Por que não editar lançamentos na tela.** Um formulário de lançamento completo, com todos os tipos e validações, é a parte mais cara de uma interface financeira, e duplicaria o que a IA já faz melhor: ler um documento e registrar. O dashboard recebe só as ações em que ver e clicar é mais natural que conversar: confirmar um lote olhando as linhas, atualizar o valor de um imóvel, marcar um alerta como visto.

## Regras de todas as telas

1. **Todo valor mostra sua situação e idade (Q-79 decidido).** Cada total destaca a situação (**Em dia** ou a contagem de pendências que o afetam, como **1 conta fora do total · 1 avaliação vencida**) e apresenta `Dado mais antigo dd/mm/aaaa` como metadado secundário logo ao lado. Dado vencido ou ausente aparece com aviso, nunca escondido.
2. **Todo número leva à origem.** Um total abre as posições; uma posição abre os lançamentos; um lançamento abre o documento.
3. **Nenhum cálculo na tela.** Os números vêm prontos da API.
4. **Atualização ao vivo.** Quando a IA ou uma rotina altera algo, a tela aberta se atualiza sozinha.
5. **Endereço reproduzível.** Filtros ficam na URL. A IA pode indicar ao usuário um endereço exato.
6. **Ponte para a IA.** Cada tela sugere pedidos prontos para copiar e colar no cliente de IA, com os identificadores certos. Exemplo, na tela de um documento: "Leia o documento 42 e crie o lote de importação".
7. **Modo discreto.** Um botão esconde valores absolutos e deixa só percentuais, para quando a tela está à vista de outras pessoas.
8. **Estados explícitos.** Carregando, erro, vazio e com dados são sempre distinguíveis. A tela vazia explica o que fazer.
9. **Horário no fuso de referência.** Instantes chegam da API em UTC e aparecem no fuso `America/Sao_Paulo`, como `DD/MM/AAAA HH:MM`, sem sufixo de fuso: `2026-12-07T14:03:11Z` aparece como `07/12/2026 11:03`. Converter o fuso é formatação; a tela não faz nenhuma outra conta com datas. Ver [frontend.md](../arquitetura/frontend.md#instantes-no-fuso-de-referência).

## Estrutura

```
┌────────────────────────────────────────────────────────────────┐
│ PFIP  Dado mais antigo 05/12/2026  ⚠ 2 pendências  🔔 3  ◐  👁 │
├──────────────┬─────────────────────────────────────────────────┤
│ PATRIMÔNIO   │                                                 │
│ Visão geral  │                                                 │
│ Contas       │                                                 │
│ Posições     │                                                 │
│ Lançamentos  │                                                 │
│ Rentabilidade│                 área da tela                    │
│ Proventos    │                                                 │
│ PLANEJAMENTO │                                                 │
│ Alocação     │                                                 │
│ Fluxo de cx. │                                                 │
│ Risco        │                                                 │
│ Metas        │                                                 │
│ Impostos     │                                                 │
│ OPERAÇÃO     │                                                 │
│ Importações  │                                                 │
│ Relatórios   │                                                 │
│ Alertas      │                                                 │
│ Auditoria    │                                                 │
│ Sistema      │                                                 │
└──────────────┴─────────────────────────────────────────────────┘
```

A barra superior é fixa e mostra: a data do dado mais antigo, as pendências de qualidade, os alertas abertos, o tema e o modo discreto. Os alertas aparecem num sino, com a contagem dos `open` escrita em número e a cor da maior severidade; ele leva à tela Alertas. A contagem vem da plataforma (`alert_list` com `status: ["open"]`). Ao passar o mouse ou focar o sino pelo teclado, um menu mostra até cinco alertas abertos, do mais recentemente atualizado ao mais antigo, com severidade, data, hora e link do assunto. A prévia permanece aberta enquanto o ponteiro ou foco está nela e fecha com Escape. Clique, toque ou Enter no sino abre a tela Alertas. Consultar a prévia não marca nada como visto.

Itens de menu de fases ainda não entregues não aparecem. A partir da fase 6, com 15 itens, o menu tem três grupos com título, sempre abertos: **Patrimônio**, **Planejamento** e **Operação** (Q-80, decidido em 2026-12-08). A tela Impostos, da fase 7, entra em Planejamento, depois de Metas, e o menu passa a 16 itens.

## Telas

### Visão geral (`/`) · fase 1

A resposta a "como estou".

| Bloco | Conteúdo | Capacidade |
|---|---|---|
| Patrimônio | Total e carteira investível, com variação no dia, no mês e no ano | `networth_get` |
| Patrimônio por conta | Valor, data do dado mais antigo, situação e acesso ao detalhe de cada conta, com o pedido para a IA quando há pendência | `networth_get`, `account_list` |
| Evolução | Gráfico do patrimônio no tempo, com recortes dos últimos 3, 6 ou 12 meses, do início do ano ou de todo o histórico | `networth_history` |
| Composição | Valor por classe de alocação | `networth_get` |
| Alocação e alvo | Atual, alvo e desvio por classe, com destaque para o que saiu da banda (fase 3) | `allocation_get` |
| Maiores posições | Até dez posições avaliadas, ordenadas por valor em reais antes da paginação, com participação no patrimônio total | `position_list` |
| Pendências | As que afetam cada total, logo abaixo dele, e as de cada conta, na linha. A lista completa fica em Sistema | `networth_get`, `data_quality_get` |
| Proventos | Gráfico mensal por tipo, total líquido e média mensal dos últimos 12 meses, com aviso de baixa confiança quando aplicável (fase 4) | `income_get` |
| Liquidez | Gráfico por faixa de prazo, valores disponíveis na hora e em até cinco dias úteis (fase 6) | `liquidity_get` |
| Próximos vencimentos | Até cinco títulos que vencem nos próximos seis meses, com o link para Risco (fase 6) | `overview_get` |

### Posições (`/positions`) · fase 1

Tabela de tudo o que o usuário tem.

- **Agrupamento:** por classe, por conta, por instituição ou por tipo.
- **Colunas:** ativo, conta, quantidade, preço, data do preço, valor, percentual da carteira, custo, ganho não realizado.
- **Filtros:** conta, classe, tipo, moeda, só investível.
- **Marcas:** posição sem valor, valor vencido, ativo reservado.

**Detalhe do ativo** (`/assets/{id}`): dados do ativo, posição por conta, custo e preço médio, gráfico de preço, lançamentos, proventos recebidos e, para renda fixa, os lotes.

Para ativos de valor declarado (imóvel, veículo, saldo), o detalhe tem o histórico de valores e o botão **Atualizar valor** (`valuation_record`).

**Atualizar valor** e **Atualizar saldo** pedem uma taxa PTAX positiva em reais por unidade da moeda quando o valor é em moeda estrangeira. O formulário envia a taxa como texto decimal em `valuation_record` e preserva os campos se o registro falhar.

### Contas (`/accounts`) · fase 1

Lista de contas por instituição: valor, modo de acompanhamento, jurisdição, data da última atualização e data a partir da qual o histórico é completo.

Uma conta encerrada (`status = closed`) fica fora do patrimônio e não aparece na quebra de `networth_get` por conta. Na lista, ela tem a situação **Encerrada**, em tom neutro, e o valor `—` descrito como "Conta encerrada, fora do patrimônio". O aviso **Saldo ausente** fica só para conta ativa sem valor.

**Detalhe da conta:** posições, lançamentos, documentos e lotes daquela conta. Para contas de saldo, o histórico de valores e o botão **Atualizar saldo**.

**Conferência na rede** (fase 8), no detalhe de uma conta conectada: a carteira de autocustódia e a conta da Coinbase. Capacidade: `wallet_balance_get`.

- Tabela por ativo: na rede, no registro, diferença e situação, com a data da leitura. Cada linha abre as quantidades por rede.
- Situações: `match` "Confere", `mismatch` "Diverge", `not_in_ledger` "Só na rede", `not_on_chain` "Só no registro", `unreadable` "Sem leitura", com o motivo, e `not_tracked` "Não acompanhado".
- Botão **Ler agora** (`wallet_balance_get` com `refresh = true`), com o aviso "Consulta o provedor com o endereço da carteira", ou, na conta da Coinbase, "Consulta a Coinbase com a chave só de leitura". O resultado aparece sem ser gravado, no lugar da leitura gravada até **Ver a leitura gravada**, e o texto diz que a próxima execução da rotina grava. Uma falha mostra o erro e mantém a leitura gravada.
- Sem leitura gravada, a tela diz que a rotina ainda não gravou e leva a Sistema. Sem provedor configurado para nenhuma rede, `wallet_sync` é pulada, e esse estado dura até a chave ser guardada.
- Na situação `mismatch`, a tela sugere o pedido para a IA: "Explique a diferença de ETH na Carteira própria".
- O modo discreto esconde as quantidades.
- Na conta da Coinbase, o mesmo bloco, com as leituras de `coinbase_sync`, e a lista dos lotes criados pela rotina.
- **Conta ligada a um item do Meu Pluggy** (fase 9): o bloco se chama **Conferência com a instituição**, com as colunas "Na instituição" e "Diferença (instituição − registro)", as leituras de `pluggy_sync` e os lotes da rotina. A data é a da última atualização do Meu Pluggy. `not_on_chain` aparece como "Não aparece na instituição" e `not_in_ledger` como "Só na instituição". Um ativo de uma classe com investimento sem ativo no item fica sem leitura, com o motivo `unresolved_investment` explicado ([fase 9, seção 2.12](../roadmap/especificacoes/fase-9-open-finance.md#212-investimentos-sem-ativo)). Não há **Ler agora**, porque o item não se atualiza sob demanda: a tela diz que a leitura vem da rotina e leva a Sistema.

Sem conexão, o bloco não aparece: a tela pede `wallet_balance_get` sem conta e mostra o bloco só para as contas que voltam, sem repetir a regra de conta conectada. Cadastrar endereços e ligar a confirmação automática é pela IA (`account_upsert`).

### Lançamentos (`/entries`) · fase 1

Lista com filtros por conta, ativo, tipo, período e origem.

- A lista vem em páginas de 100, do mais antigo para o mais recente. **Carregar mais** traz a página seguinte de `entry_list`, pelo `cursor`, enquanto houver.
- Lançamentos anulados aparecem riscados, com o motivo, e podem ser escondidos.
- **Detalhe:** todos os campos, o efeito na posição e no custo, o documento e o lote de origem, e o histórico de alterações.
- Não há botão de editar. A tela sugere o pedido para a IA: "Corrija o lançamento 1234: …".

### Importações (`/imports`) · fase 2

| Parte | Conteúdo |
|---|---|
| Envio | Área para soltar um arquivo. Depois do envio: o importador reconhecido, ou a sugestão de pedir a leitura à IA |
| Documentos | Arquivos guardados, com conta, período e os lotes que saíram de cada um |
| Lotes | Em conferência, confirmados, descartados e desfeitos |

**Detalhe do lote** (`/imports/{id}`) é a tela de conferência:

- cabeçalho com documento, contas, período e quem criou. O lote criado por rotina de conexão mostra "Criado pela rotina coinbase_sync" (fase 8) ou "Rotina do Open Finance", também na coluna Origem da lista (fase 9);
- **bloqueios e avisos** no topo, em linguagem direta;
- **conferência de posição:** por ativo, a posição esperada, a declarada no documento e a diferença;
- tabela dos lançamentos propostos, cada um com situação, avisos e o trecho do documento de origem;
- ativos novos que o lote cria;
- o documento original, ao lado, para comparar;
- botões **Confirmar** e **Descartar**. Confirmar fica desabilitado enquanto houver bloqueio.

É a tela mais importante da fase 2: é onde a pessoa confere o que a IA leu.

### Alocação (`/allocation`) · fase 3

| Bloco | Conteúdo | Capacidade |
|---|---|---|
| Alvo e atual | Por classe: alvo, banda, atual, desvio em pontos e em valor, situação | `allocation_get` |
| Política | O texto da política ativa, a data e o histórico de versões | `policy_get` |
| Simulação de aporte | Campo de valor; resultado por classe, com a alocação antes e depois | `contribution_simulate` |
| Simulação de rebalanceamento | Vendas e compras por classe, com imposto estimado | `rebalance_simulate` |

As simulações são leituras: não gravam nada. Para registrar a decisão, a tela sugere o pedido para a IA.

### Rentabilidade (`/performance`) · fase 4

- Rentabilidade da carteira no período, comparada com CDI, IPCA e os índices de referência da política.
- Tabela por período: mês, ano, 12 meses, desde o início.
- Recortes por classe e por conta.
- Rentabilidade real, descontada a inflação.
- **Decomposição da variação do patrimônio:** quanto veio de aportes, de resultado, de câmbio e de reavaliação.
- Aviso quando o período pedido começa antes da data em que o histórico é completo.

Capacidades: `performance_get`, `networth_change_get`.

### Proventos (`/income`) · fase 4

- Barras por mês, separadas por tipo.
- Tabela por ativo e por classe, com rendimento sobre o custo e sobre o valor.
- Média mensal dos últimos 12 meses.

Capacidade: `income_get`.

### Risco (`/risk`) · fase 6

| Bloco | Conteúdo | Capacidade |
|---|---|---|
| Exposição | Por classe, tipo, moeda, país, instituição, emissor, indexador e liquidez, com seletor de dimensão e de recorte (patrimônio total ou carteira investível) | `exposure_get` |
| Concentração | Maiores posições, participação das cinco maiores, índice de concentração, maior emissor e instituição, e os excessos sobre os tetos da política | `concentration_get` |
| FGC | Por grupo de emissor, o que está dentro e o que passa do limite, e a comparação com o teto global | `concentration_get` |
| Liquidez | Patrimônio por faixa de liquidez, a reserva da política diante da liquidez imediata e o calendário de vencimentos | `liquidity_get` |
| Estresse | Efeito de cada cenário ativo: perda total e da carteira, e as posições que mais pesam. Cenário sem percentuais aparece como vazio, com o pedido para a IA | `stress_test_run` |
| Histórico | Volatilidade, maior queda, pior mês e meses negativos, ou "histórico insuficiente" | `risk_history_get` |

O modo discreto esconde os valores e deixa os percentuais. Ativos com cadastro incompleto, como título sem emissor, aparecem num único aviso no alto da tela, com o pedido para a IA completar.

### Fluxo de caixa (`/cashflow`) · fase 3

- Receita e despesa totais por mês, taxa de poupança, aporte líquido e renda passiva.
- Formulário para registrar ou corrigir um mês (`cashflow_record`).

Capacidade: `cashflow_get`.

### Metas e projeções (`/goals`) · fase 6

- Metas, com progresso, data projetada em cada cenário de premissas, aporte necessário e folga ou atraso.
- Gráfico de projeção em SVG próprio, uma linha por cenário, com as premissas à vista.
- Com a variabilidade por classe na política, a faixa entre os percentis 10 e 90 da simulação por sorteio e a proporção de simulações que alcança cada meta.
- A tabela **Premissas usadas** mostra cada premissa, o valor e a origem: chamada, política, calculada pela plataforma ou padrão.
- Sem premissas, a tela explica o que falta e sugere o pedido para a IA. Sem a variabilidade de alguma classe, mostra a projeção sem a simulação e diz o que falta.

Capacidades: `goal_list`, `projection_run`.

### Impostos (`/tax`) · fase 7

- **Cabeçalho:** seletor de mês e de ano, guardados no endereço (`?month=AAAA-MM&year=AAAA`), o conjunto de regras usado com a data da conferência, e o aviso fixo.
- **Mês:** apuração por categoria, com vendas, resultado, isenção, prejuízo compensado, base, alíquota e imposto. Abaixo, o IRRF registrado e o esperado, e as operações do mês.
- **DARFs:** período, código, valor, acumulado, pago, vencimento e situação. Um DARF vencido aparece destacado.
- **Prejuízos a compensar:** o saldo de cada categoria no fim do mês escolhido.
- **Ano:** os blocos da declaração, cada um numa seção que abre e fecha.
- "A conferir" aparece junto da categoria, do item ou do bloco afetado, com o texto do motivo.
- O modo discreto esconde os valores e deixa alíquotas, datas e situações.
- Antes de 2024-01 não há conjunto de regras: a tela diz desde quando a apuração é feita.
- Registrar um pagamento ou um saldo inicial de prejuízo é feito pela IA (`tax_payment_record`, `tax_carryforward_set`); a tela sugere o pedido.
- Aviso fixo: a apuração é um apoio, e não substitui a conferência do usuário ou de um contador.

Capacidades: `tax_month_get`, `tax_darf_list`, `tax_year_get`.

### Relatórios (`/reports`) · fase 3

- **Relatórios** gravados pela IA: fechamentos de mês, revisões de risco, resumos. Lidos na tela, em texto formatado.
- **Diário de decisões:** cada decisão com contexto, recomendação, o que foi decidido, o motivo e a data de revisão.

Capacidades: `report_list`, `report_get`, `decision_list`.

### Alertas (`/alerts`) · fase 5

A resposta a "o que merece atenção".

- Abas **Abertos** (`open` e `seen`) e **Histórico** (`dismissed` e `resolved`), com filtros por severidade e tipo guardados no endereço. A plataforma ordena por severidade e depois por data. Quando há outra página, **Carregar mais** acrescenta os próximos alertas da mesma aba e mantém os filtros.
- Cada alerta mostra severidade, tipo, título, texto, desde quando existe e o link para a tela do assunto:

  | Assunto | Tela |
  |---|---|
  | Classe | Alocação |
  | Conta | Contas; no detalhe da conta, para `wallet_mismatch` |
  | Lote de importação | Importações, no detalhe do lote, para `batch_review` |
  | Ativo ou posição | Posições, no detalhe do ativo |
  | Mês | Fluxo de caixa; Impostos, no mês do DARF, para `darf_due` |
  | Emissor, instituição ou carteira | Risco |
  | Rotina ou sistema | Sistema |
  | Conexão, para `connection_attention` | Sistema, no bloco Conexões, com a conta ligada no texto |

- `connection_attention` (fase 9) aparece como "Atenção à conexão", com o motivo ao lado: "Autorização perto de vencer", "Conexão com erro no Meu Pluggy", "Dados parados no Meu Pluggy" ou "Segredo da Pluggy perto de vencer".
- Os valores em moeda de `data` aparecem à parte do texto, e o modo discreto os esconde.
- Botões **Marcar como visto** e **Dispensar** (`alert_ack`), com motivo opcional, gravado na auditoria. A confirmação diz o efeito: um alerta visto sai do sino e continua na lista; um dispensado sai da lista de abertos e volta se a condição piorar.

Capacidades: `alert_list`, `alert_ack`.

### Auditoria (`/audit`) · fase 1

A resposta a "o que mudou, e quem mudou".

- Linha do tempo das escritas, com filtro por autor, capacidade e período.
- **Detalhe:** entrada, efeito, antes e depois, e o motivo, quando houver.
- Botão **Desfazer** (`audit_undo`), com confirmação e motivo.

É a tela que sustenta a confiança em deixar a IA escrever: tudo o que ela fez está aqui.

### Sistema (`/system`) · fase 1

| Bloco | Conteúdo |
|---|---|
| Qualidade dos dados | A lista completa de pendências |
| Fontes de mercado | Situação e consumo do orçamento de cada fonte e, a partir da fase 8, de cada provedor das conexões |
| Rotinas | Agenda, última e próxima execução, resultado, tentativas, erro e o selo **Falhando desde**; botão **Executar agora** (`routine_run`), que mostra o resumo ao terminar (fase 5) |
| Backups | Último backup, cópia fora da máquina, último teste de restauração |
| Clientes | Tokens existentes, com perfil e último uso. Criar e revogar é pela linha de comando |
| Conexões | Uma linha por conexão, com o conteúdo de `connection_list`: configurada ou não, redes e provedores, permissões da chave da Coinbase com a data da verificação, confirmação automática ligada ou desligada, última execução. Uma conexão configurada sem conta aparece com "Provedor configurado, sem carteira cadastrada" ou "Chave guardada, sem conta marcada com sync". Configurar é pela linha de comando e pela IA; a tela mostra o comando (fase 8). O Open Finance tem um bloco próprio (fase 9): a credencial, a data do cadastro e a idade do segredo, que vale 180 dias, o resultado da conferência de pagamento com a data, e uma linha por conta ligada, com a situação do item, a última atualização, o vencimento da autorização, o resultado da última leitura, a confirmação automática e os alertas abertos. A conta aparece pelo nome, porque `connection_list` não traz a instituição. Abaixo, "Investimentos sem ativo" lista, por conta, os investimentos que a rotina não achou no catálogo, com o nome, a classe, o vencimento, o emissor e o código, e pede para ligá-los pela conversa com a IA ([fase 9, seção 2.12](../roadmap/especificacoes/fase-9-open-finance.md#212-investimentos-sem-ativo)); sem nenhum, o bloco não aparece. O identificador do item e o do investimento nunca aparecem |
| Sessão e versões | Plataforma, FerrousDB, esquema e sessão ativa. Tamanho do arquivo principal em MB e caminho absoluto com **Copiar caminho**. O modo discreto oculta o caminho e o botão. Dados ausentes aparecem como indisponíveis |

## Gráficos

| Gráfico | Tipo | Tela |
|---|---|---|
| Evolução do patrimônio | Linha | Visão geral |
| Composição por classe | Barras horizontais | Visão geral |
| Atual e alvo | Barras horizontais com marca do alvo e faixa da banda | Alocação |
| Rentabilidade e referências | Linhas | Rentabilidade |
| Decomposição da variação | Cascata | Rentabilidade |
| Proventos por mês | Barras empilhadas | Visão geral e Proventos |
| Liquidez por prazo | Barras horizontais | Visão geral |
| Projeção | Uma linha por cenário de premissas, com a faixa entre os percentis 10 e 90 da simulação | Metas |
| Exposição | Barras | Risco |

Todo gráfico tem a tabela equivalente, acessível por um botão.

## Telas por fase

| Fase | Telas |
|---|---|
| 1 | Visão geral, Posições, Contas, Lançamentos, Auditoria, Sistema |
| 2 | Importações |
| 3 | Alocação, Fluxo de caixa, Relatórios |
| 4 | Rentabilidade, Proventos |
| 5 | Alertas, rotinas em Sistema |
| 6 | Risco, Metas |
| 7 | Impostos |
| 8 | Conferência na rede em Contas, Conexões em Sistema |
| 9 | Conferência com a instituição em Contas, Open Finance em Conexões |

A fase 0 não tem dashboard. A plataforma é usada só pela IA até a fase 1.

## Fora do escopo

- Painéis configuráveis pelo usuário.
- Edição da política de alocação na tela.
- Versão para celular. A tela se ajusta a larguras menores, sem ser desenhada para elas.
- Painéis exibidos dentro do cliente de IA. A possibilidade está em [roadmap/futuro-produto.md](../roadmap/futuro-produto.md).
