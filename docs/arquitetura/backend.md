# Backend

O backend é um workspace Rust com um crate por módulo. Este documento fixa o papel de cada crate, o formato de uma capacidade e as regras de implementação.

Os trechos de código são **ilustrativos**: mostram a forma pretendida, não uma API final. Confira a documentação de cada biblioteca na versão fixada antes de escrever.

## Ferramentas e versões

| Item | Escolha |
|---|---|
| Linguagem | Rust, edição 2024 |
| Versão mínima | 1.89, exigida pelo FerrousDB. Fixada em `rust-toolchain.toml` |
| Execução assíncrona | tokio |
| Formatação e análise | `cargo fmt`, `cargo clippy` com avisos tratados como erro |

Bibliotecas principais, com a versão verificada em **2026-12-07**:

| Biblioteca | Versão | Uso |
|---|---|---|
| `ferrous_db` | 0.1.0, fixada exatamente | Banco de dados |
| `rmcp` | 3.12.1, fixada exatamente | Servidor MCP |
| `axum` | 0.8 | HTTP |
| `rust_decimal` | 1.43 | Decimais exatos |
| `jiff` | 1.1 | Datas, fusos e dias úteis |
| `serde`, `serde_json` | 1 | Serialização |
| `schemars` | 1 | Esquema das ferramentas MCP |
| `utoipa` | 6.0 | Descrição OpenAPI |
| `calamine` | 0.40 | Leitura de planilhas |
| `csv` | 1.4 | Leitura de CSV |
| `reqwest` | A fixar na fase 1 | HTTP de saída |
| `clap` | A fixar na fase 0 | Linha de comando |
| `tracing` | A fixar na fase 0 | Registro de execução |
| `thiserror` | A fixar na fase 0 | Tipos de erro |
| `keyring` | A fixar na fase 0 | Armazenamento de segredos do sistema |
| `p256` | 0.14.0, verificada em 2026-12-10 | Assinatura ES256 das chamadas à Coinbase (`pfip-connect`) |
| `bech32` | 0.12.0, verificada em 2026-12-10 | Validação de endereço Bitcoin (`pfip-connect`) |
| `bs58` | 0.5.1, verificada em 2026-12-10 | Validação de endereço Bitcoin e Solana (`pfip-connect`) |
| `sha3` | 0.12.0, verificada em 2026-12-10 | Keccak-256 do dígito de controle EIP-55 (`pfip-connect`) |

`rmcp` e `ferrous_db` mudam rápido. São fixadas em versão exata, e atualizar qualquer uma é uma tarefa própria, com leitura do registro de mudanças.

**Bibliotecas que não entram:** ORM, `sqlx`, `diesel` (o banco é o FerrousDB, com SQL escrito à mão em `pfip-store`); `f64` para dinheiro; bibliotecas de extração de tabelas de PDF.

## Crates

### `pfip-domain`

O modelo e os cálculos. Código puro.

| Módulo | Conteúdo |
|---|---|
| `money` | `Money`, `Quantity`, `Rate`, `Currency`, arredondamento |
| `calendar` | Dias úteis e feriados, a partir de uma lista recebida |
| `asset`, `account` | Entidades e seus tipos |
| `ledger` | Tipos de lançamento, validação, efeito de cada tipo |
| `position` | Reprocessamento: lançamentos em posições, custos e lotes |
| `valuation` | Os quatro métodos de avaliação |
| `performance` | Retratos, rentabilidade, proventos |
| `allocation` | Política, desvio, simulação de aporte e de rebalanceamento |
| `risk` | Exposição, concentração, liquidez, cenários de estresse |
| `projection` | Projeções e metas |
| `quality` | Idade dos dados e bloco `quality` |
| `wallet` | Conferência entre o saldo lido na rede e a posição (fase 8) |
| `json_number` | Leitura de um número JSON pelo próprio texto e conversão em decimal exato, sem ponto flutuante: `quote_json_numbers` põe cada número entre aspas, com o texto original, antes do `serde_json` (fase 9) |

Regras do crate:

- sem dependência de tokio, banco, rede ou sistema de arquivos;
- a data de hoje chega como parâmetro, nunca é lida do relógio;
- aritmética de ponto flutuante é proibida por configuração do `clippy`. A exceção, isolada num módulo, é a rentabilidade ponderada pelo dinheiro, que exige método numérico iterativo;
- toda função pública de cálculo tem teste com caso conferido à mão.

### `pfip-tax`

Regras de imposto e apuração. Código puro, com as mesmas regras de `pfip-domain`.

- `TaxRuleSet` (`rules.rs`): conjuntos de regras com data de início e fim, escritos como dados no código, com a fonte legal citada em comentário, a data da conferência e os itens não confirmados.
- Apuração mensal por categoria (`monthly.rs`), DARFs (`darf.rs`), proventos e retenções (`income.rs`), exterior (`foreign.rs`), estimativa de venda (`estimate.rs`) e blocos da declaração (`annual.rs`).
- Recebe os lançamentos, as posições reprocessadas por `pfip-domain` e os registros de pagamento e de saldo inicial num `TaxContext`, e devolve os números prontos. Não conhece o banco.
- O casamento do day trade fica em `pfip-domain`, no reprocessamento das posições, para posição e apuração usarem o mesmo custo.

Fica em crate separado porque muda por motivo diferente (a lei) e em ritmo diferente do restante do domínio.

### `pfip-app`

As capacidades e o que elas exigem do mundo.

| Módulo | Conteúdo |
|---|---|
| `capability` | Definição e registro de capacidades |
| `ports` | Interfaces: `Store`, `MarketData`, `Importer`, `Notifier`, `Clock`, `Secrets` e, nas fases 8 e 9, as das conexões |
| `pluggy`, `pluggy_sync` | Open Finance (fase 9): as regras puras de `external_refs.pluggy`, da situação do item, da data da leitura e do ativo de cada investimento; e a rotina `pluggy_sync`, com o estado dos itens e a conferência de pagamento guardados na configuração |
| `context` | Autor, perfil do token, relógio, opções comuns |
| `audit` | Gravação da trilha e desfazer |
| `idempotency` | Tratamento de `idempotency_key` |
| `capabilities/*` | Uma capacidade por arquivo, agrupadas como no catálogo de ferramentas |
| `routines/*` | As rotinas determinísticas, que são capacidades internas |
| `error` | `AppError` e os códigos de erro |

### `pfip-store`

Único crate que conhece o FerrousDB.

- Implementa a porta `Store`.
- Contém as consultas SQL, a conversão entre linhas e tipos do domínio, e o executor de migrações.
- Roda o banco numa thread própria, descrita em [Concorrência](#concorrência).
- Expõe a conexão restrita usada por `sql_query`.

O esquema está em [banco-de-dados.md](banco-de-dados.md), e o uso do FerrousDB, em [ferrousdb.md](ferrousdb.md).

### `pfip-ingest`

Importadores determinísticos e a lógica do lote em conferência. Ver [integracoes/importacao.md](../integracoes/importacao.md).

### `pfip-market`

Um cliente por fonte de dados, todos atrás da porta `MarketData`, com controle de orçamento de chamadas. Ver [integracoes/dados-de-mercado.md](../integracoes/dados-de-mercado.md).

### `pfip-connect`

Os clientes das conexões automáticas das fases 8 e 9, só de leitura. Ver [integracoes/visao-geral.md](../integracoes/visao-geral.md#conexões-automáticas-fases-8-e-9) e as especificações da [fase 8](../roadmap/especificacoes/fase-8-conexoes-automaticas.md) e da [fase 9](../roadmap/especificacoes/fase-9-open-finance.md).

| Módulo | Conteúdo |
|---|---|
| `chain` | Leitores de saldo por família de rede, atrás da porta `ChainReader`: `evm`, `bitcoin` e `solana`. Falam o protocolo padrão de cada família (JSON-RPC nas redes EVM e na Solana, REST no Bitcoin), e não uma API própria do provedor, para a URL de cada rede poder ser trocada |
| `coinbase` | Cliente da API da Coinbase: o JWT de cada chamada, a consulta das permissões da chave, as contas e as transações |
| `network`, `address`, `units` | A lista fechada de redes, a validação de endereço e de contrato, e a conversão do inteiro da rede em decimal exato |
| `pluggy` | Cliente da API do Meu Pluggy (fase 9): a autenticação, com a chave de API renovada aos 100 minutos; o item; as contas, por página; os investimentos e as movimentações, pelo cursor `next`; até 3 novas tentativas na resposta 429, esperando `Retry-After`. Não tem chamada de pagamento. A conferência de pagamento só autentica e responde `no_check` |

- **Por que separado de `pfip-market`:** as conexões enviam dados que identificam o usuário: o endereço da carteira, a chave da conta e a credencial e os itens do Meu Pluggy. `pfip-market` envia só o código do ativo. Separados, o que sai da máquina com identidade fica num crate só, com regras próprias de registro de execução e de mensagem de erro.
- Sem `f32` ou `f64`, com as mesmas regras do `clippy` de `pfip-domain`.
- Endereço, chave, identificador do item, quantidade e URL do provedor não aparecem em erro, registro de execução nem `Debug`. Uma mensagem de erro do provedor é reescrita antes de sair do crate.
- Toda resposta da Pluggy passa por `quote_json_numbers` antes do `serde_json`, e cada número é lido pelo texto que veio. O recurso `arbitrary_precision` do `serde_json` não é ligado no workspace, porque mudaria o comportamento de todos os crates.
- As chamadas contam no mesmo registro de consumo das fontes de mercado, com o nome do provedor.
- Como os demais adaptadores, é ligado às capacidades e às rotinas pelas portas de `pfip-app`; `pfip-cli` monta as peças. Não grava nada: a gravação das leituras e dos lotes passa pela porta `Store`.

### `pfip-notify`

Implementações da porta `Notifier`. Na primeira versão, Telegram. Ver [integracoes/notificacoes.md](../integracoes/notificacoes.md).

### `pfip-scheduler`

Agendador próprio, sobre tokio: uma tabela de rotinas com a próxima execução, um laço que acorda no horário e a recuperação das execuções perdidas enquanto a máquina esteve desligada.

A opção por agendador próprio vem de dois fatos: o conjunto de rotinas é pequeno e fixo, e a recuperação de execuções perdidas é requisito. Uma biblioteca de tarefas em segundo plano é a alternativa, caso o agendador próprio cresça além de poucas centenas de linhas.

### `pfip-mcp`

O servidor MCP. Percorre o registro de capacidades e publica ferramentas, recursos e prompts, usando `rmcp`. Converte `AppError` no formato de erro das ferramentas. Ver [ia/servidor-mcp.md](../ia/servidor-mcp.md).

### `pfip-http`

A API do dashboard, o fluxo de eventos, o envio de arquivos e os arquivos estáticos da aplicação web, embutidos no binário. Ver [api-http.md](api-http.md).

### `pfip-cli`

O binário `pfip`. Monta as peças e oferece os comandos de operação. Ver [operacao.md](operacao.md).

## Capacidade

Uma capacidade junta, num lugar só, tudo o que as portas de entrada precisam saber.

```rust
// Ilustrativo.
pub struct NetworthGet;

impl Capability for NetworthGet {
    const NAME: &'static str = "networth_get";
    const TITLE: &'static str = "Patrimônio atual";
    const LEVEL: Level = Level::Read;
    const TOOLSET: Toolset = Toolset::Core;
    const PHASE: u8 = 1;
    const HTTP: bool = true;

    type Input = NetworthGetInput;
    type Output = NetworthGetOutput;

    async fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, AppError> {
        // lê pela porta Store, calcula em pfip-domain, monta a qualidade
    }
}
```

| Parte | Regra |
|---|---|
| Nome | `objeto_ação`, igual ao da ferramenta MCP e ao da rota HTTP |
| Título e descrição | Em português, com os termos do glossário. A descrição é escrita para um modelo: quando usar, o que devolve, o que não faz |
| Nível | `Read`, `Reversible` ou `Sensitive`. Define as anotações MCP e a exigência de `confirm` e `reason` |
| Entrada e saída | Estruturas com `serde`, `schemars` e `utoipa`. Cada campo tem descrição |
| Fase | A fase do roteiro em que a capacidade passa a existir |

O nível decide o comportamento comum, sem código repetido em cada capacidade:

| Nível | Transação | Auditoria | `dry_run` | `confirm` e `reason` | Perfil `unattended` |
|---|---|---|---|---|---|
| `Read` | Leitura | Não | — | — | Permitido |
| `Reversible` | Escrita | Sim | Aceito | — | Só as capacidades listadas em [seguranca.md](seguranca.md) |
| `Sensitive` | Escrita | Sim | Aceito | Exigidos | Bloqueado |

### Contexto

Toda capacidade recebe um contexto (`Ctx`) com:

| Campo | Conteúdo |
|---|---|
| `actor` | Nome do token, `dashboard`, ou `system` com o nome da rotina |
| `profile` | Perfil do token |
| `clock` | Relógio. Em teste, fixo |
| `store` | Acesso ao banco, já dentro da transação da chamada |
| `options` | `dry_run`, `idempotency_key`, `as_of`, `scenario` |

### Acrescentar uma capacidade

1. Descrever no catálogo de [ia/ferramentas.md](../ia/ferramentas.md).
2. Criar o arquivo em `pfip-app/src/capabilities/`.
3. Registrar.
4. Escrever os testes: regra, contrato de entrada e saída, auditoria.
5. O teste de cobertura confirma que a ferramenta MCP existe.

## Erros

Um tipo, `AppError`, com os códigos do contrato das ferramentas:

`validation_failed`, `not_found`, `duplicate`, `insufficient_position`, `conflict`, `confirmation_required`, `stale_data`, `assumptions_missing`, `limit_exceeded`, `not_supported`, `internal`.

- Cada erro tem mensagem para leitura, em português, e detalhes estruturados.
- Erros do domínio são convertidos em `AppError` na camada de aplicação.
- Erros do FerrousDB chegam com diagnóstico estruturado. `pfip-store` os registra por inteiro e os converte em `internal`, sem repassar SQL nem nomes de tabela ao cliente. A exceção é `sql_query`, que devolve o diagnóstico do banco, porque ali o SQL é do próprio cliente.
- `panic` não é mecanismo de erro. `unwrap` e `expect` ficam restritos a testes e a invariantes comprovados, com comentário.

## Dinheiro, quantidades e datas

| Tipo | Representação |
|---|---|
| `Money` | `Decimal` mais moeda. Somar moedas diferentes não compila |
| `Quantity` | `Decimal`, até 18 casas, para criptoativos |
| `Rate` | `Decimal`, para taxas, percentuais e câmbio |
| Data civil | `jiff::civil::Date`, sem fuso |
| Instante | UTC |

- Na serialização, todo decimal vira texto.
- O fuso de referência é `America/Sao_Paulo`: "hoje" e "fim do mês" são calculados nele.
- Arredondamento só acontece na borda: ao gravar um valor em dinheiro e ao exibir. As regras estão em [dominio/calculos.md](../dominio/calculos.md).

Ver [ADR 0007](../adr/0007-dinheiro-como-texto-decimal.md).

## Concorrência

O FerrousDB tem API síncrona. O serviço é assíncrono. A ligação é uma thread dedicada ao banco.

```mermaid
flowchart LR
    T["Tarefas tokio: capacidades"] -- "pedidos, por canal" --> W["Thread de escrita: uma conexão"]
    T -- "pedidos, por canal" --> R["Threads de leitura: poucas conexões"]
    W --> DB[("pfip.ferrous")]
    R --> DB
```

- **Uma conexão de escrita**, numa thread. Escritas entram numa fila e rodam uma de cada vez, cada uma em sua transação.
- **Poucas conexões de leitura**, cada uma em sua thread. Leem versões consistentes dos dados, sem esperar a escrita.
- **Chamadas externas nunca acontecem dentro de uma transação.** A rotina de cotações busca primeiro e grava depois.

A fila única de escrita elimina conflito entre transações. Para um usuário, a vazão de uma escrita por vez sobra.

A API assíncrona do FerrousDB é avaliada na fase 0. Se servir, substitui as threads próprias. Ver [ferrousdb.md](ferrousdb.md).

## Idempotência

Toda capacidade de escrita aceita `idempotency_key`. A chave e o resultado da primeira execução ficam gravados por 7 dias. Uma repetição com a mesma chave devolve o mesmo resultado, sem executar de novo.

Isso protege contra o caso comum de um cliente de IA repetir uma chamada depois de um erro de transporte.

## Registro de execução

- `tracing`, com saída estruturada em arquivo, com rotação.
- Cada chamada de capacidade gera um registro com nome, autor, duração e resultado.
- **Valores, quantidades e conteúdo de documentos não entram no registro**, em nenhum nível. O registro serve para diagnosticar o programa; os dados estão no banco e na trilha de auditoria.

## Configuração

Um arquivo TOML, lido na partida, descrito em [operacao.md](operacao.md). Segredos nunca ficam nele.

Alterar a configuração exige reiniciar o serviço. Recarregar em tempo de execução não compensa a complexidade.
