# Servidor MCP

O servidor MCP é a porta principal da plataforma. Este documento define transportes, autenticação e as convenções que toda ferramenta segue. O catálogo de ferramentas está em [ferramentas.md](ferramentas.md).

## Protocolo

| Item | Definição |
|---|---|
| Nome do servidor | `pfip` |
| Revisão do protocolo | 2026-07-28, com compatibilidade com as revisões anteriores que o SDK mantém |
| SDK | `rmcp`, o SDK oficial em Rust. Ver [arquitetura/backend.md](../arquitetura/backend.md) |
| Recursos do protocolo usados | Ferramentas, recursos e prompts |
| Não usados | Sampling, roots e logging (descontinuados no protocolo); tarefas longas e elicitação (reavaliados quando houver necessidade) |

A revisão 2026-07-28 é sem estado: não há sessão nem negociação inicial, e cada chamada carrega a versão do protocolo (e os cabeçalhos SEP-2243 `Mcp-Method` / `Mcp-Name` no HTTP). O servidor não guarda nada entre chamadas além do que está no banco. Verificado na fase 0 com `rmcp = 3.12.1`: modo sem estado (`NeverSessionManager`), `output_schema`, `structured_content` e anotações são suportados nativamente, e todas as respostas padrão de leitura da fase 0 ficam abaixo de 64 KiB.

## Transportes

Um único processo, o serviço `pfip serve`, é dono do banco de dados. Os dois transportes chegam a ele.

```mermaid
flowchart LR
    CC["Claude Code e outros agentes"] -- "HTTP" --> D
    CD["Claude Desktop e Codex"] -- "stdio" --> B["pfip mcp (ponte)"]
    B -- "HTTP" --> D["pfip serve"]
    D --> DB[("pfip.ferrous")]
```

| Transporte | Endereço | Para quem |
|---|---|---|
| Streamable HTTP | `http://127.0.0.1:7341/mcp` | Claude Code, agentes agendados e qualquer cliente que fale HTTP |
| stdio | comando `pfip mcp` | Claude Desktop, Codex pelo plugin e outros clientes que iniciam servidores locais como subprocesso |

O comando `pfip mcp` é uma **ponte**: lê da entrada padrão, repassa ao serviço por HTTP e devolve a resposta. Não abre o banco. Se o serviço não estiver rodando, termina com uma mensagem dizendo como iniciá-lo.

A ponte existe para que haja um só processo escrevendo no banco, um só agendador e um só ponto de auditoria. O FerrousDB admite mais de um processo sobre o mesmo arquivo, e dispensar a ponte é uma possibilidade registrada em [roadmap/questoes-em-aberto.md](../roadmap/questoes-em-aberto.md).

## Autenticação

O serviço escuta só em `127.0.0.1`. Mesmo assim, exige um token, porque outros programas da máquina e páginas abertas no navegador conseguem alcançar esse endereço.

- **Um token por cliente.** `pfip token create --name claude-code` gera um token e o associa a um nome. Esse nome é o autor que aparece na trilha de auditoria.
- **No HTTP:** cabeçalho `Authorization: Bearer <token>`.
- **No stdio:** a ponte lê o token de um arquivo local com permissão restrita ao usuário.
- **Perfil.** Cada token tem um perfil, definido na criação com `--profile`: `full` (o padrão), `unattended` (para agentes agendados: lê, grava relatórios, marca alertas e dispara rotinas) ou `read_only`. Uma ferramenta fora do perfil é recusada antes de executar. A tabela completa está em [arquitetura/seguranca.md](../arquitetura/seguranca.md).
- **Revogação:** `pfip token revoke --name <nome>`.
- **Verificações adicionais no HTTP:** os cabeçalhos `Origin` e `Host` são validados, para bloquear páginas da web que tentem chamar o serviço local.

OAuth não é usado. Ele passa a ser necessário quando o servidor for exposto fora da máquina, o que está descrito em [roadmap/futuro-produto.md](../roadmap/futuro-produto.md).

## Configuração nos clientes

`pfip mcp-config <cliente>` imprime o trecho de configuração pronto para copiar e não altera nenhum arquivo.

Claude Code, pelo plugin do repositório, que é a forma recomendada. Na raiz do repositório:

```bash
make plugin-install
```

O comando faz tudo e pode ser repetido:

1. Adiciona o repositório como o marketplace `pfip` (`.claude-plugin/marketplace.json`).
2. Instala o plugin `pfip@pfip`, que fica em `plugins/pfip/` e registra o servidor por Streamable HTTP.
3. Cria um token de perfil `full` chamado `claude-code` e o guarda nas opções do plugin, junto com a porta lida de `pfip mcp-config`. O token não aparece na tela nem vai para arquivo. Se o nome já existir, inclusive num token revogado, o token novo recebe o próximo nome livre, como `claude-code-2`. Se o plugin já tiver um token, ele é mantido.
4. Confere a conexão com `claude mcp list`.

Variáveis: `PLUGIN_TOKEN_NAME=<nome>` escolhe o nome do token; `PLUGIN_NEW_TOKEN=1` troca o token já guardado; `PFIP_HOME` aponta para um ambiente separado, como em qualquer comando `pfip`. As sessões já abertas do Claude Code carregam o plugin depois de reiniciadas.

O plugin tem duas opções:

- **Token do PFIP** (`token`): opção sensível. O Claude Code guarda o valor no seu armazenamento de credenciais, fora do `settings.json` e dos arquivos do plugin. No Linux, esse armazenamento é o arquivo `~/.claude/.credentials.json`, com permissão `0600`.
- **Porta do serviço** (`port`): a mesma de `[server] port` no `config.toml`. O padrão é `7341`.

Sem o `make`, numa sessão do Claude Code: `/plugin marketplace add <caminho do repositório>`, `/plugin install pfip@pfip`, e o token criado com `pfip token create --name claude-code` informado quando o plugin pedir. Para trocar o token assim, use `/plugin configure pfip@pfip`. `claude plugin install`, no terminal, não pede as opções. Com o plugin, o servidor aparece em `/mcp` como `plugin:pfip:pfip`, e as ferramentas como `mcp__plugin_pfip_pfip__<ferramenta>`. Verificado em 08/12/2026, com o Claude Code 2.1.335. [Opções de plugin](https://code.claude.com/docs/en/plugins/manifest-reference.md#user-configuration)

Claude Code, sem o plugin:

```bash
claude mcp add --transport http pfip http://127.0.0.1:7341/mcp --header "Authorization: Bearer <token>"
```

Claude Desktop usa a ponte de stdio. Com o serviço iniciado, crie o token uma vez e peça ao PFIP o trecho de configuração. A opção `--write-bridge` grava o token em `bridge.token` e substitui o conteúdo anterior desse arquivo.

```bash
pfip token create --name claude-desktop --write-bridge
pfip mcp-config claude-desktop
```

No arquivo de configuração de servidores locais, acrescente a entrada `pfip` a `mcpServers`. Se o aplicativo não encontrar o executável, use o caminho absoluto dele em `command`.

```json
{
  "mcpServers": {
    "pfip": { "command": "pfip", "args": ["mcp"] }
  }
}
```

Para conectar o Codex no Linux ou macOS, execute o instalador na raiz do repositório.

```bash
make plugin-install PLUGIN_CLIENT=codex
```

O comando adiciona o marketplace local `pfip-local`, instala `pfip@pfip-local` e verifica a conexão com o serviço pela ponte de stdio. O plugin contém apenas a integração MCP. As skills de negociação foram removidas pela [ADR 0032](../adr/0032-remocao-da-estrategia-cripto.md).

O instalador requer Make, `codex` e Python 3.9 ou posterior no `PATH`, com o módulo Unix `fcntl`. Por padrão compila o executável `pfip` com Cargo. Para usar um executável já compilado com suporte a `pfip mcp --token-file`, passe `PFIP=/caminho/do/pfip`.

O instalador guarda um token de perfil `full` com permissão `0600` em `pfip/credentials/` no diretório do Codex (`CODEX_HOME` ou `~/.codex`). O plugin recebe o caminho desse arquivo em `pfip mcp --token-file`. Cada ambiente do PFIP tem seu próprio arquivo, separado do `bridge.token` do Claude Desktop. `PFIP_HOME` seleciona o ambiente instalado. Uma nova instalação no mesmo diretório do Codex pode apontar o plugin para outro ambiente.

O nome inicial do token é `codex`. Se já estiver ocupado, o instalador usa o próximo nome livre, como `codex-2`. Ao repetir a instalação para o mesmo ambiente, o token guardado é reaproveitado. Use `PLUGIN_NEW_TOKEN=1` para substituí-lo e `PLUGIN_TOKEN_NAME=<nome>` para nomear o token novo. Tokens antigos continuam válidos até a revogação com `pfip token revoke --name <nome>`.

Se o serviço estiver parado, inicie-o com `make serve` no mesmo ambiente. Abra um novo chat do Codex depois da instalação. Se o aplicativo já estava aberto e o plugin ainda não aparecer, reinicie-o. Fluxo de instalação verificado em 2026-12-09 com o Codex CLI 0.149.1. [Empacotamento de plugins](https://developers.openai.com/plugins/build/plugins) e [instalação pela CLI](https://developers.openai.com/cookbook/examples/partners/harness_aware_plugin_evals/harness_aware_plugin_evals).

## Convenções das ferramentas

### Nomes

`objeto_ação`, em inglês e em minúsculas com sublinhado: `entry_record`, `networth_get`, `import_batch_commit`. O objeto vem primeiro para que as ferramentas de um mesmo assunto fiquem juntas em qualquer lista.

Verbos usados: `get` (um resultado), `list` (vários, com paginação), `search`, `record` (criar um fato), `upsert` (criar ou atualizar um cadastro), `update`, `void`, `simulate`, `run`, `commit`, `discard`.

### Anotações

Toda ferramenta declara as anotações do protocolo:

| Anotação | Uso |
|---|---|
| `title` | Nome legível, em português |
| `readOnlyHint` | Verdadeiro nas ferramentas de leitura e de simulação |
| `destructiveHint` | Verdadeiro nas escritas sensíveis |
| `idempotentHint` | Verdadeiro quando repetir a chamada não muda o resultado |
| `openWorldHint` | Verdadeiro só nas que chamam serviços externos, como `price_refresh` |

Clientes usam essas anotações para decidir quando pedir confirmação ao usuário e quando podem chamar ferramentas em paralelo.

### Entrada

O esquema de entrada é gerado dos tipos em Rust. Formatos fixos:

| Dado | Formato | Exemplo |
|---|---|---|
| Valor monetário, quantidade, taxa | Texto decimal, com ponto | `"1234.56"` |
| Moeda | Código de três letras | `"BRL"` |
| Data | `AAAA-MM-DD` | `"2026-12-07"` |
| Mês | `AAAA-MM` | `"2026-12"` |
| Identificador | Inteiro | `41` |
| Enumeração | Inglês, minúsculas | `"within_band"` |

Parâmetros comuns:

| Parâmetro | Em quais | Efeito |
|---|---|---|
| `dry_run` | Escritas | Valida e mostra o que mudaria, sem gravar |
| `idempotency_key` | Escritas | Repetição com a mesma chave devolve o resultado original |
| `confirm`, `reason` | Escritas sensíveis | Obrigatórios para executar. Sem `confirm`, a ferramenta devolve o erro `confirmation_required` com a descrição do efeito |
| `as_of` | Leituras de valor | Data de referência. Padrão: hoje |
| `limit`, `cursor` | Listas | Paginação. Padrão de 50 itens, máximo de 200 |
| `scenario` | Leituras e escritas, a partir da fase 6 | Opera sobre um cenário em vez dos dados reais |

### Saída

Cada ferramenta declara um esquema de saída. A resposta traz o resultado estruturado e, como manda o protocolo, o mesmo conteúdo em bloco de texto.

Formatos fixos:

```json
{
  "total": { "amount": "152340.18", "currency": "BRL" },
  "share_pct": "23.41",
  "quality": {
    "as_of": "2026-12-07",
    "oldest_data": "2026-12-04",
    "stale": [],
    "missing": [],
    "incomplete_history": []
  },
  "page": { "next_cursor": null }
}
```

- Um valor em moeda estrangeira traz também `amount_brl`.
- Campos de percentual terminam em `_pct` e já vêm em percentual.
- `quality` acompanha toda resposta que contém valor calculado. Ver [dominio/calculos.md](../dominio/calculos.md).
- Listas trazem `page`.

### Tamanho

Clientes limitam o tamanho da resposta de uma ferramenta. As respostas são desenhadas para ficar bem abaixo desse limite:

- listas são paginadas e resumidas por padrão; o parâmetro `detail` pede mais campos;
- séries longas são agregadas (por mês, por exemplo) salvo pedido em contrário;
- conteúdo grande, como o texto de um documento, é entregue como recurso, não como resposta de ferramenta.

### Erros

Um erro de execução vem com a marca de erro do protocolo e um corpo estruturado:

```json
{
  "code": "insufficient_position",
  "message": "A venda de 100 PETR4 em 2026-11-10 deixaria a posição negativa: havia 80.",
  "field": "quantity",
  "hint": "Verifique se falta uma compra anterior ou se a quantidade está correta.",
  "suggestions": []
}
```

| Código | Significado |
|---|---|
| `validation_failed` | Entrada inválida. `field` aponta o campo |
| `not_found` | O objeto referido não existe. `suggestions` traz os mais parecidos |
| `duplicate` | Já existe um registro igual |
| `insufficient_position` | A operação deixaria uma posição negativa |
| `conflict` | O dado mudou desde que foi lido, ou o estado não permite a operação |
| `confirmation_required` | Escrita sensível sem `confirm` |
| `stale_data` | O cálculo pedido depende de dado ausente e não pode ser feito |
| `assumptions_missing` | A projeção pede premissas que nem a política nem a chamada trazem. `field` aponta o grupo e `suggestions` lista o que falta, como os códigos das classes sem volatilidade |
| `rules_unavailable` | Não há conjunto de regras de imposto para o período pedido, anterior a 2024-01. A mensagem diz desde quando a apuração é feita |
| `limit_exceeded` | Passou de um teto de volume |
| `not_supported` | Combinação não tratada, como um tipo de lançamento num ativo que não o aceita |
| `internal` | Falha do servidor. Inclui um identificador para localizar no registro de eventos |

Erros vindos do banco preservam a dica que o FerrousDB fornece.

## Recursos

Conteúdo que o servidor oferece para leitura.

| Endereço | Conteúdo |
|---|---|
| `pfip://guide` | Guia de operação para agentes: como usar as ferramentas, a ordem dos fluxos, as regras de conduta |
| `pfip://policy/current` | A política de investimentos ativa, em texto e em forma estruturada |
| `pfip://glossary` | O glossário do domínio |
| `pfip://schema` | Tabelas e colunas disponíveis para a consulta SQL, com descrição |
| `pfip://reports/{id}` | Um relatório gravado |
| `pfip://documents/{id}/text` | O texto extraído de um documento guardado |

O guia de operação é o equivalente, para o agente que opera a plataforma, do que `AGENTS.md` é para o agente que escreve o código.

## Prompts

Roteiros prontos para os fluxos recorrentes. Cada um descreve os passos, as ferramentas a usar e o que apresentar ao usuário. Os fluxos estão em [fluxos-de-trabalho.md](fluxos-de-trabalho.md).

| Prompt | Argumentos | Fluxo |
|---|---|---|
| `onboarding` | — | Cadastro inicial |
| `import_statement` | `path`, `account` | Importar um documento |
| `monthly_close` | `month` | Fechamento do mês |
| `plan_contribution` | `amount` | Aporte do mês |
| `risk_review` | — | Revisão de risco |
| `tax_month` | `month` | Apuração mensal de imposto |
| `tax_year` | `year` | Preparação da declaração anual |
| `policy_review` | — | Revisão da política de investimentos |

## Grupos de ferramentas

O catálogo completo tem 84 ferramentas depois da fase 9: as 83 da fase 8 e `pluggy_investment_link`. Cada definição ocupa espaço no contexto do modelo. A configuração permite habilitar grupos:

| Grupo | Conteúdo |
|---|---|
| `core` | Contexto, cadastro, lançamentos, patrimônio, auditoria |
| `market` | Cotações, índices, câmbio |
| `import` | Documentos e lotes de importação |
| `allocation` | Política, alocação, simulações, fluxo de caixa, diário e relatórios |
| `routines` | Rotinas e alertas |
| `risk` | Exposição, concentração, estresse, metas, projeções, cenários |
| `tax` | Impostos |
| `connections` | Conferência na rede e situação das conexões: `wallet_balance_get` e `connection_list` (fase 8). Desde a fase 9, cobrem também o Open Finance, com `pluggy_investment_link` |

Por padrão todos os grupos já implementados ficam habilitados. Clientes que carregam ferramentas sob demanda dispensam o ajuste.

## Versionamento

- Acrescentar ferramenta, parâmetro opcional ou campo de saída é compatível.
- Remover ou mudar o significado de algo existente exige ferramenta nova, com outro nome. A antiga fica marcada como descontinuada por ao menos uma versão.
- Um teste compara a lista de ferramentas e seus esquemas com um retrato gravado, de modo que nenhuma mudança de contrato passa despercebida. Ver [arquitetura/qualidade.md](../arquitetura/qualidade.md).

## O servidor MCP do próprio FerrousDB

O FerrousDB traz um servidor MCP que expõe o banco diretamente, com SQL. Ele não deve ser apontado para o banco de produção com permissão de escrita: gravar por ele contorna as validações e a auditoria da plataforma.

Usos aceitos:

- em desenvolvimento, sobre bancos de teste;
- em modo somente leitura, para depuração.

Para análise livre no dia a dia, a ferramenta `sql_query` do próprio PFIP dá o mesmo poder de consulta, com o limite de leitura aplicado pelo banco.
