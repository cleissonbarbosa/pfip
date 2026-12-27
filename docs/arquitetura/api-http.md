# API HTTP

A API HTTP existe para o dashboard. A interface da IA é o MCP, descrito em [ia/servidor-mcp.md](../ia/servidor-mcp.md). As duas chamam as mesmas capacidades, definidas uma única vez no backend.

## Endereços

O serviço `pfip serve` escuta em `http://127.0.0.1:7341`.

| Caminho | Uso |
|---|---|
| `/` | Dashboard: arquivos estáticos da aplicação web |
| `/mcp` | Servidor MCP |
| `/api/v1/call/{capacidade}` | Chamada de uma capacidade pelo dashboard |
| `/api/v1/events` | Fluxo de eventos para atualização ao vivo |
| `/api/v1/documents` | Envio de arquivo |
| `/api/v1/documents/{id}/content` | Download do arquivo original |
| `/api/v1/session` | Dados da sessão atual |
| `/api/v1/openapi.json` | Descrição da API, gerada do código |
| `/login`, `/logout` | Entrada e saída do dashboard |
| `/healthz` | Verificação de vida, sem autenticação e sem dados |

## Uma rota por capacidade

Cada capacidade liberada para o dashboard responde em `POST /api/v1/call/{nome}`, com o **mesmo nome, a mesma entrada e a mesma saída** da ferramenta MCP correspondente.

```
POST /api/v1/call/networth_get
Content-Type: application/json

{ "group_by": "class" }
```

**Por que não rotas no estilo REST.** Haveria dois desenhos para manter em sincronia, o das ferramentas e o dos recursos HTTP, com as mesmas estruturas descritas duas vezes. Com uma rota por capacidade, a estrutura de entrada e de saída é escrita uma vez em Rust, e dela saem o esquema da ferramenta MCP e a descrição OpenAPI. Para um sistema de um usuário, em que quase todo o código é escrito com ajuda de IA, uma forma só reduz o erro mais comum: duas descrições da mesma coisa que divergem.

Todas as chamadas usam `POST`, inclusive leituras. Cache HTTP não importa num serviço local.

### O que o dashboard pode chamar

Cada capacidade declara se é exposta por HTTP. O dashboard é quase todo de leitura:

| Grupo | Capacidades |
|---|---|
| Leitura | Todas as de nível leitura, exceto `sql_query` |
| Ações da pessoa | `alert_ack`, `import_run`, `import_batch_commit`, `import_batch_discard`, `valuation_record`, `cashflow_record`, `routine_run`, `audit_undo` |

O dashboard não registra nem edita lançamentos. Isso é feito pela IA, em conversa, ou por importação. A decisão está em [interface/dashboard.md](../interface/dashboard.md).

Em Sistema, o cartão **Sessão e versões** usa `POST /api/v1/call/schema_get` com `database_file_only: true` para ler o tamanho e o caminho do arquivo atual.

As leituras da fase 8, do grupo `connections`, entram pela regra das leituras:

| Rota | Uso no dashboard |
|---|---|
| `POST /api/v1/call/wallet_balance_get` | Bloco Conferência na rede, em Contas. Aceita `refresh = true`: é leitura, lê o provedor sem gravar nem mexer em alerta, e o botão avisa que a consulta sai da máquina |
| `POST /api/v1/call/connection_list` | Bloco Conexões, em Sistema |

Com elas, são 55 rotas de chamada. Os fixtures de contrato em `fixtures/api/` passam a 44, com `wallet_balance_get.json` e `connection_list.json`. Ver [fase 8, seção 3.4](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#34-http-e-eventos).

A fase 9 não acrescenta rota: as duas rotas passam a trazer também as contas ligadas a um item do Meu Pluggy. Os fixtures `connection_list.json`, `wallet_balance_get.json`, `alert_list.json` e `routine_list.json` ganham exemplos do Open Finance, e continuam 44. Ver [fase 9, seção 3.4](../roadmap/especificacoes/fase-9-open-finance.md#34-http-e-eventos).

As ações sensíveis pedem confirmação na tela, com o motivo, e ficam na trilha de auditoria com o autor `dashboard`.

## Formato

Igual ao das ferramentas MCP:

- JSON, nomes de campo em `snake_case`;
- dinheiro como `{ "amount": "1234.56", "currency": "BRL" }`, com o valor em texto;
- percentuais em campos terminados em `_pct`, em texto;
- datas como `AAAA-MM-DD`, instantes em UTC no formato ISO 8601;
- bloco `quality` nas respostas de leitura;
- paginação por `limit` e `cursor`.

### Erros

```json
{
  "error": {
    "code": "insufficient_position",
    "message": "Venda de 10 unidades, mas a posição é de 8.",
    "details": { "asset": "ABCD3", "available": "8" }
  }
}
```

| Código | Status HTTP |
|---|---|
| `validation_failed` | 422 |
| `not_found` | 404 |
| `duplicate`, `conflict` | 409 |
| `insufficient_position` | 422 |
| `confirmation_required` | 428 |
| `stale_data` | 200, com o aviso no bloco `quality` |
| `assumptions_missing` | 422 |
| `limit_exceeded` | 429 |
| `not_supported` | 501 |
| `internal` | 500 |
| Sem sessão válida | 401 |
| Origem ou host recusado | 403 |

As mensagens são em português, porque aparecem na tela.

## Autenticação do dashboard

1. `pfip open` gera um código de uso único, válido por um minuto, e abre o navegador em `/login?code=…`.
2. O serviço troca o código por um cookie de sessão e redireciona para `/`, sem o código no endereço.
3. O cookie é `HttpOnly` e `SameSite=Strict`, e vale por 30 dias de inatividade, configurável.
4. `/logout` encerra a sessão. As sessões do dashboard aparecem em `pfip token list` sob o nome reservado `dashboard`, e `pfip token revoke --name dashboard` encerra todas.

Não há senha. Quem consegue rodar `pfip open` já tem acesso à máquina e ao arquivo do banco.

### Proteções

| Proteção | Contra o quê |
|---|---|
| Escuta só em `127.0.0.1` | Acesso pela rede |
| Validação do cabeçalho `Host` | Ataque de religação de DNS, em que um site externo passa a apontar para o endereço local |
| Validação do cabeçalho `Origin` em toda chamada que não seja `GET` | Páginas de outros sites chamando o serviço local |
| Cookie `SameSite=Strict` | Envio do cookie em pedidos iniciados por outros sites |
| Cabeçalho próprio obrigatório nas chamadas da API | Formulários simples de outros sites |
| Política de segurança de conteúdo restritiva | Execução de script não previsto na página |

O detalhe está em [seguranca.md](seguranca.md).

## Eventos ao vivo

`GET /api/v1/events` abre um fluxo de eventos enviados pelo servidor (SSE). O dashboard o usa para se atualizar quando a IA ou uma rotina altera algo.

```
event: changed
data: {"areas":["entries","positions","networth"],"actor":"claude-code","at":"2026-12-07T14:03:11Z"}
```

| Área | Muda quando |
|---|---|
| `entries` | Lançamento criado, alterado ou anulado |
| `positions` | Posições ou custos reprocessados |
| `networth` | Retrato do dia refeito |
| `prices` | Cotações atualizadas |
| `imports` | Lote criado, alterado, confirmado ou descartado |
| `alerts` | Alerta criado, atualizado, visto, dispensado ou resolvido (tabela `alert`) |
| `policy` | Política, classes de alocação ou fluxo de caixa alterados |
| `goals` | Meta criada ou alterada (tabela `goal`) |
| `risk` | Cenário de estresse criado ou alterado (tabela `stress_scenario`). Mudanças nos ajustes de risco de um ativo chegam por `positions` |
| `reports` | Relatório ou decisão gravados |
| `routines` | Rotina executada |
| `tax` | Pagamento de DARF, saldo inicial de prejuízo ou apuração gravados ou desfeitos (tabelas `tax_payment`, `tax_carryforward` e `tax_assessment`) |
| `connections` | Leitura de saldo gravada por `wallet_sync`, `coinbase_sync` ou `pluggy_sync` (tabela `wallet_reading`). O lote criado por `coinbase_sync` ou `pluggy_sync` é anunciado primeiro pela área do lote, ao ser criado, e `connections` vem na mesma execução, quando a rotina grava as leituras. Os valores declarados de `pluggy_sync` chegam por `positions` e `networth`, e os alertas `connection_attention`, por `alerts`. O estado dos itens, guardado na configuração, não gera área. A leitura de `wallet_balance_get` com `refresh` não grava e não gera evento |

O evento diz **o que mudou**, não traz os dados. A tela aberta refaz as chamadas das áreas que mostra.

A fila de notificações (`notification`) não gera área: o envio pelo Telegram não muda nada que uma tela mostre.

A origem dos eventos é a captura de alterações do FerrousDB: cada transação confirmada informa as tabelas alteradas, e uma tabela de correspondência traduz tabelas em áreas. Assim, qualquer escrita gera evento, venha de onde vier. Ver [ferrousdb.md](ferrousdb.md).

Eventos de uma mesma transação são agrupados, e há um sinal de vida a cada 30 segundos. Ao reconectar, o dashboard recarrega a tela inteira, sem tentar recuperar eventos perdidos.

## Envio de arquivos

`POST /api/v1/documents` recebe um arquivo e o registra como documento, com o mesmo efeito de `document_register`. Limite de 20 MB.

Depois do envio, a tela oferece o importador, quando algum reconhece o arquivo, ou orienta a pedir a leitura à IA, informando o identificador do documento.

## Tipos compartilhados com o frontend

As estruturas de entrada e de saída são anotadas em Rust para gerar `openapi.json`. Desse arquivo saem os tipos e decodificadores em Gleam. O processo e a alternativa, caso a geração não funcione bem, estão em [frontend.md](frontend.md).

Um teste compara o `openapi.json` gerado com o que está gravado no repositório. Mudança de contrato aparece na revisão.

## Versão

O prefixo `/api/v1` só muda numa quebra de contrato. Como o dashboard é servido pelo mesmo binário que a API, os dois sempre têm a mesma versão, e não há necessidade de manter versões antigas.
