# Visão

## O problema

O patrimônio de uma pessoa física no Brasil fica espalhado. É comum ter contas em vários bancos, corretoras e exchanges, uma carteira de autocustódia e bens que não estão em instituição nenhuma, como imóveis e veículos. Cada lugar mostra a sua parte, em formato próprio, e vários deles não oferecem API nem exportação detalhada.

Disso decorrem três dificuldades:

1. **Não existe um número único.** Saber quanto se tem, em quê e onde exige abrir vários aplicativos e somar à mão.
2. **Decisões de alocação são tomadas sem base.** Para decidir onde colocar o aporte do mês é preciso conhecer a distribuição atual, o alvo e a distância entre os dois. Sem consolidação, essa conta raramente é feita.
3. **Manter os dados é trabalhoso.** Planilhas resolvem a consolidação, mas dependem de digitação constante e quebram em silêncio.

## O objetivo

Dar a uma pessoa a visão completa do seu patrimônio e o apoio para decidir alocação, com o objetivo de **fazer o patrimônio evoluir e de preservá-lo**.

A IA é quem opera a plataforma. Ela registra lançamentos, lê extratos, confere dados, calcula por meio das ferramentas e explica. A pessoa conversa, confere no dashboard e decide.

## Para quem

Um único usuário por instalação: o dono dos dados. O desenho supõe um investidor pessoa física, residente no Brasil, que já usa agentes de IA no dia a dia (Claude Code, Claude Desktop e outros clientes MCP).

A plataforma pode virar produto no futuro. Isso não muda nada do que se constrói agora; os pontos de extensão estão em [roadmap/futuro-produto.md](roadmap/futuro-produto.md).

## O que a plataforma faz

| Capacidade | Descrição |
|---|---|
| Consolidar | Reúne todas as contas e bens num patrimônio total, em reais, com a data de atualização de cada parte |
| Registrar | Guarda cada operação como lançamento, com o documento de origem |
| Importar | Lê planilhas exportadas e aceita lançamentos extraídos pela IA de PDFs e imagens, sempre com conferência |
| Avaliar | Atualiza cotações, câmbio e índices e calcula o valor de cada posição |
| Medir | Calcula rentabilidade, proventos e comparação com referências como CDI, IPCA e Ibovespa |
| Orientar a alocação | Compara a carteira com o alvo por classe, simula o aporte do mês e o rebalanceamento |
| Medir risco | Mostra exposição por classe, moeda, instituição, emissor e liquidez, e aplica cenários de estresse |
| Projetar | Simula a evolução do patrimônio e o caminho até metas |
| Apurar imposto | Calcula o imposto devido por categoria e apoia a declaração anual |
| Avisar | Roda rotinas agendadas e avisa na plataforma e pelo Telegram |
| Lembrar | Mantém relatórios e um diário de decisões, para revisar o que foi decidido e por quê |

## Escopo

### Dentro

- **Ativos financeiros:** renda variável brasileira (ações, FIIs, ETFs, BDRs), renda fixa brasileira (Tesouro Direto, CDB, LCI/LCA, CRI/CRA, debêntures, fundos), investimentos no exterior (ações, ETFs, REITs, saldo em dólar) e criptoativos.
- **Outros componentes do patrimônio:** imóveis, veículos, previdência privada (PGBL/VGBL) e FGTS.
- **Fluxo de caixa mensal resumido:** receita total e despesa total por mês, mais aportes, resgates e proventos.
- **IA com leitura e escrita:** a IA consulta tudo e altera dados da plataforma, com trilha de auditoria.

### Fora

| Item | Motivo |
|---|---|
| Movimentar dinheiro ou enviar ordens | A plataforma só registra e analisa. Ver [ADR 0008](adr/0008-ia-escreve-sem-movimentar-dinheiro.md) |
| Orçamento por categoria de gasto | Para as projeções, basta o total mensal |
| Dívidas, financiamentos e participações societárias | Fora do escopo atual. O modelo permite incluir depois |
| Base própria de fundamentos e notícias | A IA pesquisa na web quando precisa; a plataforma guarda só os dados do usuário e as cotações |
| DeFi, pools de liquidez, staking em contratos e NFTs | A leitura de uma carteira de autocustódia cobre só tokens parados |
| Registro operação por operação de contas de negociação ativa | Tratadas como contas de saldo e resultado |
| Conexões permanentes a contas na primeira versão | A entrada é por arquivo e por leitura da IA. Conexões entram na fase 8 |
| Multiusuário, autenticação de terceiros, aplicativo de celular | Fora até virar produto |

## Critérios de sucesso

A plataforma cumpre o objetivo quando:

1. O patrimônio total inclui todas as contas e bens, e cada parte mostra quando foi atualizada pela última vez.
2. O fechamento de um mês exige menos de 30 minutos de trabalho da pessoa.
3. As perguntas "quanto estou desviado do alvo?" e "para onde vai o aporte deste mês?" são respondidas pela IA usando apenas ferramentas, sem nenhuma conta feita pelo modelo.
4. Qualquer número exibido pode ser rastreado até os lançamentos e os documentos que o originaram.
5. Toda capacidade da plataforma tem uma ferramenta MCP correspondente.
6. A restauração de um backup foi executada com sucesso ao menos uma vez.

## O que a plataforma não é

- **Não é consultoria de investimentos.** Os números e simulações apoiam a decisão do próprio usuário, com base na política que ele mesmo definiu.
- **Não é contabilidade oficial.** O módulo de impostos ajuda a apurar e a conferir. O resultado deve ser validado antes de pagar um DARF ou entregar a declaração.
- **Não é corretora.** Nenhuma ordem sai dela.

## Restrições

- **Local primeiro.** Roda na máquina do usuário, com os dados em disco local. Ver [ADR 0010](adr/0010-local-primeiro.md).
- **Stack definida.** Backend em Rust, frontend em Gleam com Lustre, banco FerrousDB. Ver [ADR 0003](adr/0003-rust-e-gleam-lustre.md) e [ADR 0004](adr/0004-ferrousdb-como-banco.md).
- **Padrão aberto na camada de IA.** Só MCP, sem recursos exclusivos de um fornecedor de modelo.
- **Fontes gratuitas primeiro.** Ver [ADR 0013](adr/0013-fontes-gratuitas-primeiro.md).
- **Construído com IA.** O código será escrito com agentes de IA, o que motiva a escolha de linguagens com verificação forte em compilação e esta documentação detalhada.
