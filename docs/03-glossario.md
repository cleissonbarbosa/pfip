# Glossário

Cada conceito tem um nome em português, usado na documentação e na conversa, e um nome em inglês, usado no código. Use sempre o mesmo par.

## Termos da plataforma

| Português | No código | Definição |
|---|---|---|
| Arquivo do banco | `database_file` | Arquivo principal em uso, identificado pelo caminho absoluto (`path`) e pelo tamanho em megabytes decimais (`size_mb`, 1 MB = 1.000.000 bytes) |
| Instituição | `institution` | Onde uma conta existe: banco, corretora, exchange, carteira própria, órgão público, seguradora |
| Conta | `account` | Um lugar, dentro de uma instituição, onde há ativos ou saldo. É a unidade de importação e de conferência |
| Modo de acompanhamento | `tracking_mode` | Como uma conta é mantida: `ledger` (operação por operação) ou `balance` (saldo periódico) |
| Jurisdição | `jurisdiction` | Onde a custódia da conta fica para fins de imposto: `br` ou `foreign` |
| Conta encerrada | `closed` (`account.status`) | Conta que não está mais em uso. Fica fora do patrimônio total, da carteira investível e da quebra por conta; os lançamentos dela continuam no registro |
| Ativo | `asset` | Algo que se pode possuir e avaliar: uma ação, um título, uma moeda, um imóvel |
| Tipo de ativo | `asset_kind` | Categoria fixa do sistema que define como o ativo é avaliado e tributado. Ex.: `stock_br`, `fii`, `crypto` |
| Classe de alocação | `allocation_class` | Agrupamento definido pelo usuário sobre o qual a política fixa alvos. Ex.: "Renda fixa", "Exterior" |
| Lançamento | `ledger_entry` | Registro de um fato que altera uma posição ou gera renda: compra, venda, provento, transferência |
| Posição inicial | `opening_position` | Lançamento que declara quantidade e preço médio de um ativo na data em que a conta passou a ser acompanhada |
| Posição | `position` | Quantidade de um ativo numa conta, derivada dos lançamentos |
| Custo | `holding` | Preço médio e custo total de um ativo, considerando todas as contas de uma mesma jurisdição |
| Lote de renda fixa | `lot` | Uma compra individual de renda fixa, com taxa, vencimento e data próprios. Nos documentos de importação, "lote" sozinho é o lote de importação |
| Valor declarado | `valuation` | Valor de uma posição numa data, informado pelo usuário ou lido de extrato. Serve para o que não tem cotação: saldo de conta, FGTS, previdência, imóvel, veículo |
| Cotação | `price` | Preço de um ativo numa data, com a fonte |
| Retrato | `portfolio_snapshot` | Fotografia do patrimônio numa data, por conta e por classe. Alimenta históricos e rentabilidade |
| Patrimônio total | `net_worth` | Soma de tudo, em reais: ativos financeiros, imóveis, veículos, previdência, FGTS |
| Carteira investível | `investable_portfolio` | Parte do patrimônio sobre a qual a política de alocação vale. Exclui bens de uso, FGTS e reservas marcadas |
| Variação do patrimônio | `net_worth_change` | Diferença do patrimônio total entre a data de referência e um retrato anterior, com aportes e resultado juntos. Não é rentabilidade |
| Fronteira da rentabilidade | (performance boundary) | Posições que entram na conta da rentabilidade: tudo nos retratos menos saldo em conta, imóveis e veículos |
| Fluxo do dia | `daily_flow` | Dinheiro ou ativo que entra na fronteira ou sai dela num dia: compras, vendas, renda em dinheiro, aberturas e transferências |
| Referência | `benchmark` | Medida externa com que a rentabilidade é comparada: CDI, IPCA, IPCA mais taxa, Ibovespa, dólar, ações dos EUA em reais |
| Rentabilidade real | `real_return` | Rentabilidade descontada a inflação do período, medida pelo IPCA |
| Decomposição da variação | `networth_change` | Separação da variação do patrimônio entre aportes, resultado, câmbio, reavaliação de bens e caixa |
| Política de investimentos | `allocation_policy` | Documento versionado do usuário: alvos por classe, bandas, regras de aporte e premissas |
| Alvo | `target` | Percentual desejado de uma classe na carteira investível |
| Banda | `band` | Tolerância em torno do alvo antes de o desvio virar alerta |
| Desvio | `drift` | Diferença entre a participação atual de uma classe e o seu alvo |
| Aporte | `contribution` | Dinheiro novo que entra na carteira |
| Meta | `goal` | Um valor a atingir até uma data, sobre o patrimônio total, a carteira investível ou uma classe |
| Premissa | `assumptions` | Número escolhido pelo usuário que a projeção usa: retorno real esperado por classe, inflação, aporte, taxa de retirada |
| Projeção | `projection` | Evolução do patrimônio mês a mês, mantidas as premissas. Não é previsão |
| Simulação por sorteio | `simulation` | Projeção repetida com retornos sorteados a partir da média e da variabilidade de cada classe, com semente, que devolve a faixa de resultados |
| Independência financeira | `financial_independence` | Meta cujo valor é a despesa anual recorrente dividida pela taxa de retirada |
| Exposição | `exposure` | Distribuição do patrimônio segundo uma dimensão: classe, moeda, país, instituição, emissor, indexador, liquidez |
| Moeda de exposição | `exposure_currency` | A moeda da qual o valor de um ativo depende, que pode diferir da moeda em que ele é cotado |
| Emissor | `issuer` | Quem deve o título ou quem emitiu o ativo. Grupo do emissor (`issuer_group`) é o conglomerado, usado no FGC |
| Indexador | `indexer` | O que o rendimento acompanha: pós-fixado, inflação, prefixado, câmbio, renda variável, cripto, bens |
| Faixa de liquidez | `liquidity` | Em quanto tempo uma posição vira dinheiro: `immediate`, `days`, `month`, `at_maturity`, `restricted`, `illiquid` |
| Reserva | `reserve` | Valor que o usuário quer ter com liquidez imediata, definido na política em reais ou em meses de despesa |
| Índice de concentração | `concentration_index` | Soma dos quadrados das participações das posições: perto de zero, carteira pulverizada; perto de 1, concentrada |
| Teto de risco | `risk_limits` | Limite da política para a participação de um ativo, emissor ou instituição, para a reserva e para a queda da carteira |
| Cenário de estresse | `stress_scenario` | Nome e conjunto de choques aplicados ao patrimônio de hoje. É hipótese do usuário, não probabilidade |
| Choque | `shock` | Variação aplicada a um fator de risco num cenário de estresse: bolsa, fundos imobiliários, exterior, dólar, cripto, imóveis, juros |
| Fluxo mensal | `cashflow_month` | Receita total e despesa total de um mês |
| Documento | `document` | Arquivo original guardado: extrato, nota de corretagem, informe, imagem |
| Lote de importação | `import_batch` | Conjunto de lançamentos propostos a partir de um documento, aguardando conferência |
| Área de conferência | (staging) | Estado em que um lote de importação fica antes de ser confirmado no registro. Um lote nesse estado é um "lote em conferência" |
| Posição declarada | `import_declared_position` | A posição final que um documento informa, usada para conferir o lote |
| Importador | `importer` | Código que lê um formato de arquivo conhecido e produz um lote |
| Mapeamento de instituições | `institution_map` | Associação entre o nome de uma instituição num extrato e a conta onde as linhas dela entram. Gravado ao confirmar um lote e reaproveitado nas importações seguintes |
| Mapa de trocas de ativo | `asset_change_map` | Associação entre um ativo novo, numa data, e o ativo de origem de uma mudança de código, fusão ou incorporação. Gravado ao confirmar um lote e reaproveitado nas importações seguintes |
| Resposta a bloqueio | `answers` | Informação que o usuário dá para um lançamento proposto que o arquivo não completou: o valor de uma subscrição, o tipo de um reembolso, a origem de uma troca de ativo |
| Confirmação conjunta | `companion_batch_ids` | Confirmação de vários lotes de importação numa só operação, validados juntos em ordem de data e desfeitos juntos |
| Classe incerta | `kind_uncertain` | Marca de um ativo novo cuja classe o importador deduziu só pelo código, sem nome que a confirme |
| Identificador da CoinGecko | `coingecko_id` | Código da CoinGecko que identifica um criptoativo na consulta de preço, em `identifiers` do ativo. O símbolo não basta, porque há símbolos repetidos. Sem ele, o ativo fica sem cotação |
| Conexão | `connection` | Leitura automática, só de leitura, de dados do usuário num serviço externo: a carteira de autocustódia pela rede, a Coinbase pela API e as instituições do Open Finance pelo Meu Pluggy. Nunca movimenta dinheiro |
| Item | `item` | Uma instituição conectada no Meu Pluggy. A conta da plataforma liga a um item pelo identificador dele, em `external_refs.pluggy.item_id`. Fase 9 |
| Autorização | `consent` | Permissão que o titular dá no banco para o Meu Pluggy ler os dados pelo Open Finance. Vence a cada ano e é renovada pela pessoa no Meu Pluggy |
| Conferência de pagamento | `pluggy_payment_check` | Verificação, no cadastro da credencial do Meu Pluggy e a cada execução de `pluggy_sync`, de que a aplicação não pode iniciar pagamento: `payments_not_allowed`, `no_check` ou `payments_allowed`. Sem consulta só de leitura na API, dá `no_check`, e vale a confirmação por escrito da Pluggy |
| Atenção da conexão | `connection_attention` | Alerta do que só a pessoa resolve fora da plataforma, no Meu Pluggy ou com `pfip connect pluggy`: autorização perto de vencer, item com erro, dados parados ou segredo perto de vencer |
| Mapa de investimentos | `import.pluggy_investment_map` | Associação entre um investimento do Open Finance e o ativo do catálogo. Gravado ao confirmar um lote ou por `pluggy_investment_link`, e reaproveitado nas leituras seguintes |
| Investimento sem ativo | `unresolved investment` | Investimento que a instituição mostra pelo Open Finance e que nenhum ativo do catálogo resolve. Aparece em `connection_list` até ser ligado a um ativo; enquanto isso, os ativos da mesma classe na conta ficam sem leitura (`unresolved_investment`). Fase 9 |
| Rede | `network` | Blockchain onde um endereço tem saldo. Lista fechada: `ethereum`, `arbitrum`, `optimism`, `base`, `polygon`, `bnb`, `bitcoin` e `solana` |
| Leitura de saldo | `wallet_reading` | Quantidade de um ativo lida numa rede, na Coinbase ou numa instituição do Open Finance, para uma conta, com a data e a hora da leitura. Dado de origem, como as cotações |
| Conferência na rede | (wallet reconciliation) | Comparação da quantidade lida na rede com a posição calculada pelos lançamentos na data da leitura. Uma diferença abre o alerta `wallet_mismatch` |
| Taxa de rede | `fee` com quantidade | Custo de uma transação na blockchain, pago na moeda da rede. Reduz a quantidade e o custo total do ativo, sem gerar resultado |
| Confirmação automática | `auto_commit` | Confirmação, sem conferência da pessoa, de um lote criado por rotina de conexão com validação limpa. Ligada por conta, desligada por padrão |
| Capacidade | `capability` | Um caso de uso da plataforma. Cada uma tem uma ferramenta MCP e, se necessário, uma rota HTTP |
| Ferramenta | `tool` | A forma como uma capacidade aparece para a IA no MCP |
| Rotina | `routine` | Tarefa agendada: atualizar cotações, tirar o retrato do dia, verificar desvio |
| Execução de rotina | `routine_run` | Uma execução de uma rotina: início, fim, resultado, tentativas e um resumo só com contagens |
| Alerta | `alert` | Aviso gerado por uma rotina ou verificação, com severidade e estado |
| Severidade | `severity` | Quanto um alerta pede atenção: `info` (informação), `attention` (atenção) ou `urgent` (urgente) |
| Situação do alerta | `alert_status` | `open` (aberto), `seen` (visto), `dismissed` (dispensado) ou `resolved` (resolvido). Os três primeiros são alertas vivos; o resolvido é final |
| Chave de agrupamento | `group_key` | Identifica a condição de um alerta, como `allocation_drift:class:7`. Há no máximo um alerta vivo por chave |
| Notificação | `notification` | Aviso na fila de envio por um canal externo, hoje o Telegram. Guarda só referências, nunca o texto |
| Despacho | `NotificationDispatcher` | Etapa do agendador que envia as notificações pendentes, a cada minuto |
| Canal de notificação | `Notifier` | Interface pela qual o despacho envia uma mensagem. O Telegram é a única implementação |
| Nível de detalhe | `detail` | Quanto uma mensagem do Telegram revela: `minimal`, `percent_only` ou `full` |
| Horário de silêncio | `quiet_hours` | Período em que só alertas `urgent` saem na hora; os demais esperam e saem num resumo |
| Relatório | `report` | Texto gravado sobre um período ou tema, escrito pela IA ou pelo sistema |
| Diário de decisões | `decision` | Registro do que foi recomendado, do que o usuário decidiu e por quê |
| Trilha de auditoria | `audit_log` | Registro de toda escrita: quem, quando, qual capacidade, o que mudou |
| Ponto de restauração | `restore_point` | Cópia do banco num instante, para a qual se pode voltar inteiro |
| Cenário | `scenario` | Cópia isolada do banco, aberta ao lado do principal, para testar hipóteses sem alterar os dados reais. Nunca é incorporada ao principal |
| Apuração | `tax_assessment` | Cálculo do imposto de um período para uma categoria |
| Conjunto de regras | `TaxRuleSet`, `FgcRuleSet` | Alíquotas, limites e códigos válidos entre duas datas, de imposto ou da garantia do FGC |
| Categoria de apuração | `TaxCategory` | Unidade com alíquota e saldo de prejuízo próprios: `exchange_common`, `day_trade`, `fii_fiagro`, `crypto` ou `foreign` |
| Prejuízo a compensar | `loss_balance` | Saldo de prejuízo de uma categoria, que abate ganhos futuros da mesma categoria |
| Saldo inicial de prejuízo | `tax_carryforward` | Prejuízo de antes do histórico registrado, informado pela pessoa para uma categoria e um período |
| Pagamento de DARF | `tax_payment` | Pagamento de imposto registrado pela pessoa, que casa com o DARF pelo período e pelo tributo |
| A conferir | `needs_review`, `review_reasons` | Marca de um resultado de imposto que depende de regra não confirmada ou de dado incompleto, com o motivo |
| Dado de origem | (source data) | O que foi informado ou coletado e nunca é recalculado: lançamentos, valores declarados, cotações, documentos |
| Dado derivado | (derived data) | O que é calculado dos dados de origem e pode ser apagado e refeito: posições, custos, retratos, apurações |
| Bloco de qualidade | `quality` | Parte de toda resposta de leitura que diz a idade dos dados e o que falta |
| Nível de escrita | `level` | Classificação de uma capacidade: leitura (`Read`), reversível (`Reversible`) ou sensível (`Sensitive`) |
| Perfil de token | `profile` | O que um cliente pode fazer: `full`, `unattended` ou `read_only` |
| Autor | `actor` | Quem fez uma escrita: o nome do token do cliente, `dashboard`, `cli` ou `system:<rotina>` |
| Fase | (phase) | Etapa de construção da plataforma, com escopo e critérios de saída |
| Carteira de demonstração | (demo data) | Conjunto fictício e fixo de dados, usado em testes e no desenvolvimento |
| Modo discreto | `discreet_mode` | Preferência visual que oculta valores absolutos e preserva percentuais durante a visualização do dashboard |
| Painel de detalhe | `detail_panel` | Região complementar que mostra o contexto, o estado e a origem do item selecionado |

## Termos do mercado brasileiro

| Termo | Significado |
|---|---|
| B3 | A bolsa brasileira. Também é a depositária central dos ativos negociados e de boa parte da renda fixa |
| Área do Investidor | Portal da B3 onde a pessoa física vê e exporta posições e movimentações de todas as corretoras |
| Liquidação | Entrega dos ativos e do dinheiro de um negócio, alguns dias depois do pregão. Na planilha de movimentação da B3 aparece como "Transferência - Liquidação" |
| Arquivo de cotações históricas | O arquivo anual `COTAHIST.AAAA.TXT` da B3, com as cotações de todos os papéis de um ano. Baixado pelo usuário e lido por `price_history_import` |
| Rendimento sobre o custo | Renda de 12 meses de um ativo dividida pelo custo total dele (*yield on cost*) |
| Ação | Fração do capital de uma empresa, negociada na B3 |
| FII | Fundo de investimento imobiliário, com cotas negociadas na B3 |
| Fiagro | Fundo de investimento nas cadeias do agronegócio, com tratamento semelhante ao do FII |
| ETF | Fundo de índice com cotas negociadas em bolsa |
| BDR | Recibo negociado na B3 que representa um ativo emitido no exterior |
| REIT | Equivalente estrangeiro do FII, negociado em bolsas de fora |
| Tesouro Direto | Programa de venda de títulos públicos federais a pessoas físicas |
| CDB | Certificado de depósito bancário: título de renda fixa emitido por banco |
| LCI, LCA | Letras de crédito imobiliário e do agronegócio, isentas de IR para pessoa física |
| CRI, CRA | Certificados de recebíveis imobiliários e do agronegócio, isentos de IR para pessoa física |
| Debênture incentivada | Título de dívida de empresa para infraestrutura, isento de IR para pessoa física |
| FGC | Fundo Garantidor de Créditos, que cobre depósitos e alguns títulos bancários até um limite por instituição |
| CDI | Taxa de referência da renda fixa pós-fixada |
| Selic | Taxa básica de juros da economia |
| IPCA | Índice oficial de inflação ao consumidor |
| IGP-M | Índice de inflação usado em contratos e em alguns títulos |
| Ibovespa | Principal índice de ações da B3 |
| PTAX | Taxa de câmbio de referência do Banco Central, usada para converter valores em moeda estrangeira |
| Provento | Renda paga por um ativo: dividendo, JCP, rendimento de FII, juros |
| JCP | Juros sobre capital próprio: provento de ação com imposto retido na fonte |
| Aluguel de ações | Empréstimo de ações pela B3 a outro investidor, que paga uma remuneração ao dono. O dono continua dono, e os proventos pagos no período chegam a ele como reembolso. No código, a remuneração é `lending_fee` |
| Desdobramento, grupamento | Divisão de cada ação em várias, ou junção de várias em uma. A quantidade muda e o custo total não |
| Leilão de fração | Venda das frações de ação que sobram de um desdobramento, grupamento, bonificação ou troca de ativo. O dono recebe o valor apurado |
| Direito de subscrição | Direito de comprar ações ou cotas novas de uma emissão, na proporção do que se tem. Pode ser exercido, cedido ou deixado vencer |
| Recibo de subscrição | Comprovante da subscrição exercida. Vira a ação ou a cota quando a emissão termina |
| Preço médio | Custo médio de aquisição de um ativo, base para calcular ganho na venda |
| Marcação a mercado | Avaliar um título pelo preço pelo qual seria vendido hoje |
| Marcação na curva | Avaliar um título pelo valor investido mais os juros contratados acumulados |
| Swing trade | Operação comum: compra e venda em dias diferentes |
| Day trade | Compra e venda do mesmo ativo no mesmo dia |
| Come-cotas | Antecipação semestral de imposto em fundos de investimento, em maio e novembro |
| Nota de corretagem | Documento que a corretora emite para cada dia de negociação |
| Informe de rendimentos | Documento anual de cada instituição com saldos e rendimentos, usado na declaração |
| DARF | Guia de recolhimento de tributos federais |
| GCAP | Programa da Receita para apurar ganho de capital |
| DIRPF | Declaração anual de imposto de renda da pessoa física |
| IRRF | Imposto de renda retido na fonte |
| IOF | Imposto sobre operações financeiras |
| PGBL, VGBL | Os dois tipos de plano de previdência privada, com regras de imposto diferentes |
| FGTS | Fundo de garantia do tempo de serviço: saldo vinculado ao trabalhador, com saque restrito |
| Stablecoin | Criptoativo cujo valor acompanha uma moeda, em geral o dólar |
| Autocustódia | Guardar criptoativos em carteira própria, sem instituição intermediária |
| Open Finance | Sistema regulado de compartilhamento de dados financeiros entre instituições, com consentimento |
| Meu Pluggy | Aplicação pessoal e gratuita da Pluggy que reúne, pelo Open Finance, as instituições conectadas pelo próprio titular. A plataforma a lê pela rotina `pluggy_sync` |

## Termos técnicos

| Termo | Significado |
|---|---|
| Bandeja do sistema | Área do ambiente gráfico que mantém o ícone do aplicativo acessível com a janela oculta |
| MCP | Model Context Protocol: padrão aberto pelo qual um cliente de IA usa ferramentas, recursos e prompts de um servidor |
| Recurso MCP | Conteúdo que o servidor oferece para leitura, identificado por um endereço |
| Prompt MCP | Roteiro pronto que o servidor oferece para um fluxo recorrente |
| stdio | Transporte MCP em que o cliente inicia o servidor como subprocesso e conversa por entrada e saída padrão |
| Streamable HTTP | Transporte MCP sobre HTTP |
| FerrousDB | Banco SQL embutido, escrito em Rust pelo autor do PFIP, usado como armazenamento |
| WAL | Registro de escrita antecipada: arquivo ao lado do banco que garante durabilidade |
| Ramificação (branch) | Cópia isolada do banco mantida pelo FerrousDB, que compartilha as páginas não alteradas |
| Captura de alterações (CDC) | Fluxo, publicado pelo FerrousDB, das linhas alteradas por cada transação confirmada |
| Coluna de apoio (`_approx`) | Coluna `REAL` gerada a partir de um decimal em texto, usada só para ordenar, filtrar e explorar |
| Exportação lógica | Cópia dos dados em texto, tabela por tabela, que não depende do formato de arquivo do banco |
| Ponte de stdio | O comando `pfip mcp`, que liga um cliente de IA por stdio ao serviço por HTTP, sem abrir o banco |
| Plugin do Claude Code | Pacote que o Claude Code instala a partir de um marketplace. O do PFIP fica em `plugins/pfip/` e registra o servidor MCP, pedindo o token como opção sensível |
| Plugin do Codex | Pacote que o Codex instala a partir de um marketplace. O do PFIP fica em `plugins/pfip-codex/` e usa a ponte de stdio com um token próprio |
| SSE | Eventos enviados pelo servidor: fluxo HTTP pelo qual o dashboard é avisado de mudanças |
| JSON-RPC | Protocolo de chamada remota em JSON. É a forma padrão de consultar um nó de blockchain nas redes EVM e na Solana |
| JWT | JSON Web Token: credencial curta e assinada. A plataforma assina um por chamada à Coinbase, válido por 2 minutos |
| Unidade de cálculo (CU) | Medida de consumo do Alchemy. Cada chamada custa um número fixo de unidades, e o plano gratuito dá uma cota mensal |
| Elemento personalizado | Componente de página definido em JavaScript. Usado para isolar a biblioteca de gráficos |
| Token de design | Valor nomeado e reutilizável para cor, tipografia, espaçamento ou outra propriedade visual. Em inglês, `design_token` |
| Vidro (Liquid Glass) | Material translúcido da camada de navegação e controles do PFIP, que flutua sobre o conteúdo. Em inglês, `glass` |
| Véu | Camada que escurece e desfoca a página atrás de um diálogo ou da barra lateral sobreposta. Em inglês, `scrim` |
| Movimento reduzido | Preferência do sistema, exposta ao navegador como `prefers-reduced-motion`, que pede animação sem deslocamento. Em inglês, `reduced_motion` |
| TWR | Rentabilidade ponderada pelo tempo: mede o desempenho dos ativos, sem o efeito dos aportes |
| MWR | Rentabilidade ponderada pelo dinheiro: mede o resultado efetivo do investidor, com o efeito dos aportes |
| ADR | Registro de decisão de arquitetura |
