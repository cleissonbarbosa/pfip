# Arquitetura: visão geral

A plataforma é um **monólito modular**: um único programa, que roda na máquina do usuário, com módulos de fronteiras claras ([ADR 0002](../adr/0002-monolito-modular.md)).

## Em uma página

```mermaid
flowchart TB
    subgraph Clientes
        CC["Claude Code e outros agentes"]
        CD["Claude Desktop"]
        AG["Agente agendado"]
        NAV["Navegador"]
    end

    CD -- "stdio" --> PONTE["pfip mcp (ponte)"]

    subgraph Servico["pfip serve (um processo)"]
        MCP["pfip-mcp"]
        HTTP["pfip-http"]
        SCHED["pfip-scheduler"]
        APP["pfip-app: capacidades"]
        DOM["pfip-domain: regras e cálculos"]
        TAX["pfip-tax"]
        ING["pfip-ingest"]
        MKT["pfip-market"]
        CON["pfip-connect"]
        NOT["pfip-notify"]
        STORE["pfip-store"]
    end

    CC -- "HTTP /mcp" --> MCP
    AG -- "HTTP /mcp" --> MCP
    PONTE -- "HTTP /mcp" --> MCP
    NAV -- "HTTP /api/v1" --> HTTP

    MCP --> APP
    HTTP --> APP
    SCHED --> APP
    APP --> DOM
    APP --> TAX
    APP --> ING
    APP --> MKT
    APP --> CON
    APP --> NOT
    APP --> STORE
    STORE --> DB[("pfip.ferrous")]
    MKT -- "HTTPS" --> FONTES["Fontes de mercado"]
    CON -- "HTTPS, só leitura" --> CONEX["Blockchains, Coinbase e Pluggy"]
    NOT -- "HTTPS" --> TG["Telegram"]
```

- **Um processo** (`pfip serve`) é dono do banco, do agendador e da trilha de auditoria.
- **Três portas de entrada** chegam às mesmas capacidades: o MCP (IA), a API HTTP (dashboard) e o agendador (rotinas).
- **Um arquivo de banco**, do FerrousDB, guarda tudo, inclusive os documentos originais.
- **Nenhum modelo de IA** é chamado pela plataforma. A IA é sempre um cliente.

## Camadas

```mermaid
flowchart LR
    A["Adaptadores de entrada: mcp, http, scheduler, cli"] --> B["Aplicação: capacidades"]
    B --> C["Domínio: regras e cálculos"]
    B --> D["Adaptadores de saída: store, market, connect, ingest, notify"]
    D --> C
```

| Camada | Crates | Regra |
|---|---|---|
| Domínio | `pfip-domain`, `pfip-tax` | Código puro: sem banco, sem rede, sem relógio, sem assincronia. Recebe dados, devolve dados |
| Aplicação | `pfip-app` | Define as capacidades e as interfaces de que precisa (portas). Orquestra domínio e adaptadores. Controla transação, auditoria e idempotência |
| Adaptadores de saída | `pfip-store`, `pfip-market`, `pfip-connect`, `pfip-ingest`, `pfip-notify` | Implementam as portas. Único lugar com SQL, HTTP de saída e leitura de arquivo |
| Adaptadores de entrada | `pfip-mcp`, `pfip-http`, `pfip-scheduler`, `pfip-cli` | Traduzem protocolo em chamada de capacidade. Sem regra de negócio |

**Regra de dependência.** O domínio não depende de ninguém. A aplicação depende do domínio. Adaptadores dependem da aplicação e do domínio, nunca uns dos outros. O compilador garante: cada camada é um crate, e a dependência proibida não está no `Cargo.toml`.

## A capacidade como unidade

Uma **capacidade** (`capability`) é uma operação com nome, entrada, saída e nível de escrita. É o que a plataforma sabe fazer.

- Toda capacidade é definida uma vez, em `pfip-app`.
- O servidor MCP percorre o registro de capacidades e publica uma ferramenta para cada uma.
- A API HTTP publica uma rota para as capacidades marcadas para o dashboard.
- O agendador chama capacidades pelo nome.

Um teste falha quando existe capacidade sem ferramenta MCP. É assim que o [princípio 1](../02-principios.md) é mantido pelo código, e não pela disciplina.

O detalhe está em [backend.md](backend.md).

## O caminho de uma escrita

O exemplo é a IA registrando uma compra com `entry_record`.

```mermaid
sequenceDiagram
    participant IA as Cliente de IA
    participant M as pfip-mcp
    participant A as pfip-app
    participant D as pfip-domain
    participant S as pfip-store
    participant H as pfip-http

    IA->>M: tools/call entry_record
    M->>M: valida token e identifica o autor
    M->>A: capacidade entry_record
    A->>S: inicia transação
    A->>S: lê conta, ativo e posição atual
    A->>D: valida o lançamento
    D-->>A: aceito, com efeitos
    A->>S: grava lançamento
    A->>D: reprocessa posição e custo a partir da data
    A->>S: grava derivados e trilha de auditoria
    A->>S: confirma transação
    S-->>H: alteração capturada
    H-->>H: evento para o dashboard
    A-->>M: resultado e efeitos
    M-->>IA: saída estruturada
```

Pontos fixos, em toda escrita:

1. **Uma transação.** Origem, derivados e auditoria são gravados juntos ou não são.
2. **Validação pelo domínio**, antes de gravar.
3. **Derivados reprocessados** na mesma transação, a partir da data mais antiga afetada.
4. **Auditoria** com autor, entrada, efeito e motivo.
5. **Evento** para o dashboard, gerado pela captura de alterações do banco.

Com `dry_run`, os passos são os mesmos, e a transação é desfeita no final. A resposta mostra o efeito que haveria.

## O caminho de uma leitura

Uma leitura como `networth_get`:

1. lê posições, cotações e valores declarados numa conexão de leitura;
2. calcula no domínio;
3. monta o bloco `quality`, com a idade de cada dado e o que falta;
4. devolve.

Leituras não bloqueiam escritas nem são bloqueadas por elas, porque o FerrousDB mantém versões dos dados.

## Dados derivados

Posições, custos, retratos e apurações são tabelas derivadas. Três mecanismos as mantêm corretas:

| Mecanismo | Quando |
|---|---|
| Reprocessamento incremental | Em toda escrita, a partir da data mais antiga afetada, na mesma transação |
| Retrato diário | Rotina `daily_snapshot`, depois da atualização de cotações |
| Reconstrução total | `pfip doctor --rebuild`, e na rotina `integrity_check`, que compara o gravado com o recalculado |

Um lançamento com data antiga obriga a refazer os retratos daquela data em diante. É aceitável: são poucos milhares de linhas por ano. O orçamento de tempo está em [qualidade.md](qualidade.md).

## Estrutura do repositório

```
pfip/
├── AGENTS.md                 instruções para agentes de código
├── CLAUDE.md                 importa AGENTS.md
├── README.md
├── Cargo.toml                workspace
├── rust-toolchain.toml       versão fixa do Rust
├── crates/
│   ├── pfip-domain/          entidades, lançamentos, posições, cálculos, alocação, risco, projeções
│   ├── pfip-tax/             regras de imposto com vigência e apuração
│   ├── pfip-app/             capacidades, portas, auditoria, idempotência
│   ├── pfip-store/           FerrousDB: esquema, migrações, consultas
│   ├── pfip-ingest/          importadores e lote em conferência
│   ├── pfip-market/          fontes de cotação, câmbio e índices
│   ├── pfip-connect/         conexões só de leitura: blockchain, Coinbase e Meu Pluggy
│   ├── pfip-notify/          Telegram
│   ├── pfip-scheduler/       rotinas agendadas
│   ├── pfip-mcp/             servidor MCP
│   ├── pfip-http/            API do dashboard, eventos, arquivos estáticos
│   └── pfip-cli/             binário pfip
├── web/                      dashboard em Gleam e Lustre
├── migrations/               esquema do banco, em SQL numerado
├── fixtures/                 dados fictícios para teste e demonstração
└── docs/                     esta documentação
```

Nada disso existe ainda. A estrutura é criada na fase 0.

## Decisões de forma

| Decisão | Motivo | Onde |
|---|---|---|
| Um processo só | Um escritor, um agendador, um ponto de auditoria. Menos estados possíveis | [ADR 0002](../adr/0002-monolito-modular.md) |
| Banco embutido | Sem servidor para instalar e manter. O arquivo é o backup | [ADR 0004](../adr/0004-ferrousdb-como-banco.md) |
| stdio como ponte | O Claude Desktop só inicia servidores locais por stdio, e o banco deve ter um dono | [ia/servidor-mcp.md](../ia/servidor-mcp.md) |
| Dashboard como aplicação de página única | O backend é Rust; os recursos de servidor do Lustre não se aplicam | [frontend.md](frontend.md) |
| Domínio puro | Cálculo financeiro precisa ser testável sem banco nem rede | [qualidade.md](qualidade.md) |
| IA fora do processo | A plataforma não depende de fornecedor de modelo | [ADR 0011](../adr/0011-rotinas-com-ia-por-agente-externo.md) |

## Tamanho esperado

A plataforma atende uma pessoa. As ordens de grandeza que orientam o desenho:

| Item | Ordem de grandeza |
|---|---|
| Contas | Dezenas |
| Ativos com posição | Até poucas centenas |
| Lançamentos por ano | Centenas a poucos milhares |
| Cotações por ano | Dezenas de milhares |
| Linhas de retrato por ano | Dezenas de milhares |
| Documentos | Centenas, de até 20 MB |
| Chamadas simultâneas | Poucas |

Nada aqui pede cache distribuído, fila, particionamento ou réplica. Quando uma solução parecer exigir isso, ela está errada para este sistema ([princípio 9](../02-principios.md)).

## Documentos desta seção

| Documento | Conteúdo |
|---|---|
| [backend.md](backend.md) | Crates, capacidades, erros, concorrência, bibliotecas |
| [frontend.md](frontend.md) | Dashboard em Gleam e Lustre |
| [banco-de-dados.md](banco-de-dados.md) | Esquema físico e migrações |
| [ferrousdb.md](ferrousdb.md) | Como o FerrousDB é usado e como evolui junto |
| [api-http.md](api-http.md) | API do dashboard |
| [seguranca.md](seguranca.md) | Ameaças, controles e segredos |
| [qualidade.md](qualidade.md) | Testes e critérios de pronto |
| [operacao.md](operacao.md) | Instalação, configuração, backup e atualização |
