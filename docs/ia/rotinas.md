# Rotinas

Uma rotina é uma tarefa que roda em horário definido, sem que ninguém peça. Há dois tipos, e a diferença entre eles é uma decisão de arquitetura ([ADR 0011](../adr/0011-rotinas-com-ia-por-agente-externo.md)):

- **Rotinas determinísticas** rodam dentro da plataforma, em código. Não usam modelo de IA.
- **Rotinas com IA** rodam num agente externo agendado, que se conecta à plataforma pelo mesmo MCP que qualquer outro cliente.

A plataforma, assim, nunca chama um modelo de linguagem, não guarda chave de fornecedor de IA e não fica presa a um fornecedor.

## Rotinas determinísticas

| Rotina | Agenda | O que faz | Fase |
|---|---|---|---|
| `price_refresh` | Dias úteis, depois do fechamento do mercado | Busca cotações, câmbio e índices nas fontes externas | 1 |
| `crypto_price_refresh` | Todos os dias | Busca cotações de criptoativos | 1 |
| `daily_snapshot` | Todos os dias, depois das cotações | Grava o retrato do patrimônio e preenche dias faltantes | 1 |
| `integrity_check` | Semanal | Verifica a integridade do banco e as invariantes do domínio | 1 |
| `backup` | Todos os dias | Copia o banco para a pasta de backups e remove cópias antigas | 1 |
| `stale_data_check` | Semanal | Gera alerta para valores declarados vencidos e posições sem cotação | 5 |
| `drift_check` | Todos os dias, depois do retrato | Gera alerta quando uma classe sai da banda ou volta para ela | 5 |
| `maturity_check` | Semanal | Gera alerta para títulos que vencem em breve | 5 |
| `month_close_ready` | Dia 1 de cada mês | Abre o alerta de fechamento do mês anterior, com a lista do que falta | 5 |
| `risk_check` | Todos os dias, depois das cotações | Gera alerta de concentração acima do teto da política, cobertos acima do FGC, reserva insuficiente e queda acentuada | 6 |
| `tax_month_assess` | Dia 5 de cada mês, às 08:00 (`monthly 5 08:00`) | Refaz as apurações de imposto e abre, eleva ou fecha os alertas de DARF | 7 |
| `darf_due_reminder` | Todos os dias, às 09:00 | Reconcilia os alertas de DARF, para a severidade subir perto do vencimento | 7 |
| `coinbase_sync` | Todos os dias, às 20:05 (`daily 20:05`) | Confere as permissões da chave, lê as transações novas e os saldos da Coinbase, cria um lote em conferência com o importador `coinbase_api` e confere os saldos com a posição da conta | 8 |
| `wallet_sync` | Todos os dias, às 20:10 (`daily 20:10`) | Lê o saldo das carteiras cadastradas em cada rede, grava as leituras e compara com as posições, abrindo ou fechando `wallet_mismatch` | 8 |
| `pluggy_sync` | Todos os dias, às 20:12 (`daily 20:12`), antes do retrato diário | Lê no Meu Pluggy o item de cada conta ligada: as movimentações novas dos investimentos viram um lote em conferência, com o importador `pluggy_api`; as posições são conferidas com o registro; o saldo em conta e o valor da renda fixa e da previdência viram valores declarados; e abre, mantém ou fecha `connection_attention` | 9 |

Horários e frequências são configuráveis. Os da tabela são o padrão.

**Rotinas de conexão (fase 8).** `coinbase_sync` e `wallet_sync` terminam com situação `ok` e `skipped: true` no resumo, com o motivo e o comando para configurar, quando não há conexão configurada: conta marcada, chave da Coinbase ou provedor para alguma rede das carteiras. Em `wallet_sync`, a falha de parte das redes é sucesso parcial, e a rede sem provedor sai `not_configured`; quando nada foi lido e alguma rede configurada falhou, é erro da rotina, com novas tentativas. No resumo de `coinbase_sync`, `in_review` é o identificador do lote deixado em conferência. A configuração de `wallet_sync` é `{"tolerance": "0"}`, comparação exata; a de `coinbase_sync` é `{"overlap_days": 7}`, os dias lidos de novo antes do último lançamento da Coinbase. O resumo da execução não leva endereço, quantidade nem valor. Os passos estão na [fase 8, seções 2.7 e 2.9](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#27-rotina-wallet_sync).

O lote criado por `coinbase_sync` ou `pluggy_sync` só é confirmado sozinho com `auto_commit = true` em `external_refs.coinbase` ou `external_refs.pluggy` da conta e a validação sem nenhum bloqueio e sem nenhum aviso além de linhas ignoradas por regra (`skipped_line`), que não gravam nada. Nos outros casos, fica em conferência, com o alerta `batch_review`. Um agente com o perfil `unattended` pode disparar a rotina por `routine_run`, mas não altera a conta: não liga a confirmação automática.

**Rotina do Open Finance (fase 9).** `pluggy_sync` segue o desenho de `coinbase_sync`. Os passos estão na [fase 9, seção 2.4](../roadmap/especificacoes/fase-9-open-finance.md#24-rotina-pluggy_sync), e as decisões da implementação, na [seção 2.11](../roadmap/especificacoes/fase-9-open-finance.md#211-decisões-da-implementação).

- **Sem trabalho:** termina `ok` com `skipped: true` e o motivo quando não há conta ativa, de modo `ledger`, com `external_refs.pluggy`, ou quando a credencial não está guardada.
- **Autenticação e conferência de pagamento:** antes de ler, autentica e grava o resultado da conferência em `pluggy_payment_check`. Falha na autenticação é erro da rotina, sem ler nada. Uma aplicação que pode iniciar pagamento também para a rotina com erro.
- **Configuração:** `{"overlap_days": 7, "stale_days": 3, "consent_warning_days": 30}`. A leitura das movimentações começa na data do lançamento mais recente da conta vindo de `pluggy_api`, menos `overlap_days`, e nunca antes de `since`. Sem nenhum, em `since`.
- **Data da leitura:** a data de São Paulo da última atualização do item no Meu Pluggy, e não a da execução. Posições e valores declarados valem nessa data.
- **Resultado por item:** `read`; `partial`, quando o Meu Pluggy atualizou só parte dos produtos; `waiting`, com o item em atualização ou numa situação desconhecida, lido na próxima; `attention`, com o item em erro no Meu Pluggy; `error` e `error_transient`, falha permanente ou que passa tentando de novo; `budget_exhausted`, com o teto mensal de 10.000 chamadas atingido. O estado de cada item fica na configuração `pluggy_items`, que `connection_list` e `pfip doctor` mostram.
- **Resultado da rotina:** `ok` com todos os itens em `read`; com algum lido e outros não, `ok` com `partial: true` no resumo; sem nenhum lido, erro. O erro tem novas tentativas quando algum item pode passar na próxima (`error_transient`, `waiting`, `partial`); quando todos pedem a pessoa, não tem.
- **Escritas:** o lote, as leituras, os valores declarados e os alertas têm o autor `system:pluggy_sync`. Cada valor declarado é uma escrita auditada, que `audit_undo` desfaz. Um valor igual na mesma conta, ativo e data não é gravado de novo.
- **Investimentos sem ativo:** a lista de cada conta fica em `pluggy_items`, e `connection_list` a mostra. Um ativo da conta de uma classe com investimento sem ativo fica `unresolved_investment`, sem alerta novo. Para cada ativo resolvido, a rotina completa e corrige o ISIN e os termos com os da instituição, por `asset_upsert`, com auditoria ([fase 9, seção 2.12](../roadmap/especificacoes/fase-9-open-finance.md#212-investimentos-sem-ativo)).
- **Precisão das quantidades:** com números de casas diferentes, a quantidade da instituição e a do registro casam se a diferença for menor que uma unidade da última casa do lado com menos casas, e nenhum dos dois for inteiro. Quando a instituição informa mais casas, a rotina propõe um `adjustment` só de quantidade, que fica em conferência; descartado, não volta enquanto a quantidade lida for a mesma ([fase 9, seção 2.14](../roadmap/especificacoes/fase-9-open-finance.md#214-precisão-das-quantidades)).
- **Resumo:** contagens por item, identificado pela posição na lista, e por situação, com `investments_without_asset`, `assets_updated`, `precision_adjustments` e `adjustment_batch_id`. Não leva identificador do item, valor, quantidade nem nome de investimento.


## Como o agendador funciona

O agendador vive dentro do serviço `pfip serve`.

- **A máquina pode estar desligada.** A plataforma é local, e o computador não fica ligado o tempo todo. Ao iniciar, o agendador verifica quais rotinas perderam a hora e as executa, uma vez cada, na ordem das dependências: as cotações e `pluggy_sync` antes do retrato diário. Rotinas como o retrato diário sabem preencher vários dias de uma vez.
- **Uma rotina não roda duas vezes ao mesmo tempo.** Uma execução que encontra outra em andamento é ignorada.
- **Ordem.** Rotinas que dependem de outra declaram isso: o retrato roda depois das cotações, a verificação de desvio depois do retrato.
- **Falha.** Uma rotina que falha registra o erro, tenta de novo com intervalo crescente até um limite, e gera alerta se continuar falhando. A falha de uma fonte externa não derruba as outras rotinas.
- **Registro.** Cada execução grava início, fim, resultado e um resumo do que fez (`routine_run`).
- **Execução manual.** Qualquer rotina pode ser disparada por `routine_run`: pela IA, pelo botão **Executar agora** em Sistema, no dashboard, ou por `pfip routine run <rotina>`. A execução manual usa o mesmo executor do agendador e a mesma regra de não rodar duas vezes ao mesmo tempo. Com o serviço ligado, a linha de comando recusa e indica o botão ou a ferramenta, porque as rotinas rodam no serviço.
- **Despacho de avisos.** O mesmo laço envia as notificações pendentes ao iniciar e a cada minuto. Ver [integracoes/notificacoes.md](../integracoes/notificacoes.md).

Toda escrita feita por uma rotina entra na trilha de auditoria com autor `system:<rotina>`, numa entrada por execução que mudou algo. A chamada de `routine_run` tem entrada própria; desfazê-la não desfaz a execução.

## Rotinas com IA

São os [fluxos de trabalho](fluxos-de-trabalho.md) executados sem a pessoa presente.

| Rotina | Agenda sugerida | O que faz |
|---|---|---|
| Relatório mensal | Dia 2 de cada mês | Executa o fechamento do mês até onde for possível sem a pessoa e grava o relatório. O que depender dela fica listado como pendência |
| Resumo semanal | Segunda-feira | Resume a semana: variação, alertas, vencimentos próximos |
| Revisão de risco | Trimestral | Executa a revisão de risco e grava o relatório |

### Como rodam

Um agendador do sistema operacional, como um temporizador do systemd ou o cron, inicia um cliente de IA em modo não interativo, com o prompt MCP do fluxo. O cliente se conecta a `http://127.0.0.1:7341/mcp` com um token próprio, executa o roteiro e grava o resultado com `report_create`. A plataforma nunca inicia o cliente: quem o inicia é o agendador do sistema.

Com o Claude Code, as opções abaixo foram verificadas em 2026-12-08 na documentação dele (`code.claude.com/docs/en/headless`, `cli-reference`, `mcp` e `permissions`):

```bash
claude -p "/mcp__pfip__monthly_close 2026-11" \
  --mcp-config ~/.config/pfip/agente-mcp.json --strict-mcp-config \
  --allowedTools "mcp__pfip__*" --permission-mode dontAsk \
  --max-turns 40 --output-format json
```

- O arquivo de `--mcp-config` aponta para `http://127.0.0.1:7341/mcp` com o cabeçalho `"Authorization": "Bearer ${PFIP_MCP_TOKEN}"`. A variável é expandida na execução, e o token não fica no arquivo.
- O agendador põe o token `unattended` em `PFIP_MCP_TOKEN` antes de chamar o cliente, lendo-o do armazenamento de segredos do sistema.
- `--strict-mcp-config` impede o cliente de carregar outros servidores MCP, e `--permission-mode dontAsk` com `--allowedTools` limita o agente às ferramentas da plataforma, sem pedir confirmação.
- **Não confirmado:** a documentação não diz se um prompt MCP funciona como comando em `-p`. A alternativa é pedir em texto para seguir o prompt `monthly_close`. O teste fica para a avaliação da fase 5 ([questão Q-23](../roadmap/questoes-em-aberto.md)).

Qualquer agente que fale MCP serve. A plataforma não sabe nem precisa saber qual modelo rodou: vê apenas um cliente com seu token.

### Limites de um agente sem a pessoa

O token usado por um agente agendado tem um perfil restrito, definido na criação (`pfip token create --name agendado --profile unattended`):

| Permitido | Bloqueado |
|---|---|
| Todas as leituras | Escritas sensíveis: anular lançamento, trocar política, descartar lote |
| Gravar relatórios | Confirmar lote de importação |
| Marcar alertas como vistos | Registrar lançamentos |
| Disparar rotinas determinísticas | Alterar contas, como ligar a confirmação automática |

Um agente sem supervisão lê e relata. Alterar dados da carteira fica para sessões em que a pessoa está presente. Disparar `coinbase_sync` ou `pluggy_sync` com `auto_commit` desligado só cria o lote em conferência. `pluggy_sync` grava também os valores declarados lidos da instituição, como faria no horário agendado.

## Alertas

Um alerta (`alert`) é o resultado visível de uma verificação.

| Campo | Significado |
|---|---|
| `kind` | Tipo: `allocation_drift`, `stale_valuation`, `missing_price`, `maturity`, `month_close`, `darf_due`, `concentration_limit`, `fgc_limit`, `reserve_shortfall`, `sharp_drop`, `routine_failed`, `integrity`, `wallet_mismatch`, `batch_review`, `connection_attention` |
| `severity` | `info`, `attention` ou `urgent` |
| `title`, `body` | Texto curto e detalhe |
| `subject` | A que se refere: uma conta, um ativo, uma posição, uma classe, um emissor, uma instituição, a carteira, um mês, uma rotina, um lote de importação (`import_batch`) ou o sistema. Leva `kind`, `ref` e `label` |
| `data` | Os números da condição, em texto decimal, separados do texto. Valores em moeda ficam só aqui, e o modo discreto os esconde |
| `status` | `open`, `seen`, `dismissed` ou `resolved` |
| `created_at`, `updated_at`, `seen_at`, `dismissed_at`, `resolved_at` | Datas |

O título e o texto não levam valores em moeda.

### Regras

- **Sem repetição.** Uma condição que continua verdadeira não gera alerta novo todo dia. O alerta fica aberto até a condição cessar ou o usuário o dispensar.
- **Resolução automática.** Quando a condição deixa de valer, a rotina fecha o alerta como `resolved`.
- **Dispensar não esconde para sempre.** Um alerta dispensado volta a abrir se a condição piorar: o desvio de alocação reabre ao piorar 2 pontos percentuais (`reopen_step_pp`), e qualquer alerta reabre se a severidade subir.
- **Um resolvido não volta.** Se a condição voltar a valer depois de resolvida, nasce um alerta novo.
- **Severidade.** `urgent` é reservado ao que tem prazo ou risco de perda: DARF vencendo, falha de integridade, falha repetida de backup (duas execuções seguidas). A falha de outra rotina é `attention`.
- **DARF.** `darf_due` abre para cada DARF a pagar com saldo, com assunto `month` (o período) e chave `darf_due:<tributo>:<período>`. É `attention` e passa a `urgent` a 7 dias corridos do vencimento ou depois dele (`urgent_days`). Fecha como `resolved` quando o DARF é pago. Registrar ou desfazer um pagamento e informar ou desfazer um saldo de prejuízo reconciliam o alerta na mesma transação, como `system:darf_due_reminder`.
- **Saldo na rede.** `wallet_mismatch` abre quando a quantidade lida difere da posição (`mismatch`), há saldo sem posição (`not_in_ledger`) ou posição sem saldo (`not_on_chain`), com assunto na conta e chave `wallet_mismatch:<conta>:<ativo>`. É `attention`. Fecha como `resolved` numa leitura posterior que dá `match`; uma leitura `unreadable` não abre nem fecha. `data` traz as quantidades, a diferença, a situação, a data da leitura e a origem (`wallet_sync`, `coinbase_sync` ou `pluggy_sync`). Ver [fase 8, seção 2.6](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#26-alerta-wallet_mismatch).
- **Lote de rotina.** `batch_review` abre quando uma rotina de conexão deixa um lote em conferência, com chave `batch_review:<lote>`. O de `pluggy_sync` tem o título "Lote do Open Finance aguardando conferência". É `info`, ou `attention` quando a validação tem bloqueio. Fecha quando o lote é confirmado ou descartado, na mesma transação. Desfazer o descarte reabre o alerta; desfazer a confirmação, não.
- **Conexão do Open Finance.** `connection_attention` avisa do que só a pessoa resolve fora da plataforma, no Meu Pluggy ou com `pfip connect pluggy`. É aberto, mantido e fechado pela rotina `pluggy_sync`. A chave é `connection_attention:<conta>:<motivo>`, com assunto na conta, ou `connection_attention:pluggy:secret_expiring`, com assunto `system` e `ref` `pluggy`. `data` traz `reason`, `item_status`, `error_code`, `consent_expires_at`, `last_updated_at` e `days`. O texto não leva identificador do item nem valor. Um item que não pôde ser lido mantém os alertas como estão. Ver [fase 9, seção 2.8](../roadmap/especificacoes/fase-9-open-finance.md#28-alerta-connection_attention).

  | `reason` | Abre quando | Severidade | Fecha quando |
  |---|---|---|---|
  | `consent_expiring` | A autorização no banco vence em até `consent_warning_days` dias (30) | `attention`; `urgent` com 7 dias ou menos, ou vencida | O vencimento passa para além do prazo |
  | `item_error` | O item está em `LOGIN_ERROR`, `OUTDATED` ou `WAITING_USER_INPUT`. O texto traz o código do erro | `attention` | O item sai dessas situações |
  | `stale_item` | A última atualização do item passou de `stale_days` dias (3) | `attention` | Uma leitura mais nova |
  | `secret_expiring` | 165 dias depois do cadastro da credencial | `attention`; `urgent` com 175 | A primeira execução da rotina depois de um cadastro novo |
- **Limites.** O vencimento avisa 30 dias antes (`horizon_days`). Os limites ficam na configuração de cada rotina (`routine.config`); os números aqui são o padrão.
- **Vistos e dispensados.** `alert_ack` marca um alerta como visto ou o dispensa, com motivo opcional, e entra na auditoria; `audit_undo` devolve a situação anterior. Um alerta resolvido não aceita a ação.

### Onde aparecem

| Canal | O que mostra |
|---|---|
| Dashboard | A tela **Alertas**, com abas de abertos e histórico; o sino da barra superior, com a contagem dos `open` e uma prévia dos cinco mais recentes |
| `alert_list` | Os alertas, com a contagem por severidade das situações pedidas |
| `overview_get` | A contagem por severidade. A IA os menciona no início da conversa |
| Telegram | Alertas `attention` e `urgent`, e a conclusão de rotinas com IA. Ver [integracoes/notificacoes.md](../integracoes/notificacoes.md) |

## Evolução

A partir da fase 5, cada fase acrescenta suas rotinas, como mostra a coluna de fase. Antes dela, as rotinas da fase 1 já rodam, porque cotações, retratos e backup são base para todo o resto.
