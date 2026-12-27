# Especificação — Fase 5: Rotinas e avisos

**Situação:** aprovada pelo usuário em 2026-12-08.  
**Roteiro:** [fases.md](../fases.md#fase-5-rotinas-e-avisos)  
**Leia antes:** [ia/rotinas.md](../../ia/rotinas.md), [integracoes/notificacoes.md](../../integracoes/notificacoes.md), [arquitetura/seguranca.md](../../arquitetura/seguranca.md), [interface/dashboard.md](../../interface/dashboard.md)

> As fases 0 a 4 estão construídas, com a avaliação pendente. A regra de [fases.md](../fases.md) pede os critérios de saída da fase anterior antes de começar a seguinte. A fase 5 começa assim por pedido do usuário, e a avaliação das anteriores continua pendente.

---

## 1. Objetivo e escopo

Ao final da Fase 5, a plataforma avisa o que merece atenção sem ser perguntada: dado velho, posição sem valor, classe fora da banda, título vencendo, mês por fechar e rotina falhando. O aviso aparece no dashboard e, para o que importa, no Telegram. Um agente externo agendado produz o relatório do mês sem a pessoa.

### Componentes novos

1. **Domínio (`pfip-domain`, sem `f64`/`f32`):**
   - `alert.rs`: tipos, severidade, chave de agrupamento e ciclo de vida. A função `reconcile` compara as condições verdadeiras agora com os alertas vivos e devolve as mudanças: criar, atualizar dados, subir a severidade, reabrir um dispensado que piorou e resolver o que deixou de valer.
   - Condições, uma função pura por rotina: `stale_conditions`, `drift_conditions`, `maturity_conditions` e `month_close_conditions`.
   - Modelos de mensagem por tipo de alerta e nível de detalhe (`minimal`, `percent_only`, `full`), em português, começando por "PFIP:".
2. **Migração `migrations/0006_phase5_alerts_notifications.sql`** (`CURRENT_SCHEMA_VERSION = 6`):
   - Tabela `alert`, com índice único parcial na chave de agrupamento dos alertas vivos.
   - Tabela `notification`: a fila de saída do Telegram.
   - Linhas novas em `routine` para as quatro rotinas, com os limites em `config`.
   - Exportação lógica com 36 tabelas.
3. **Rotinas determinísticas (`pfip-app`, `pfip-scheduler`):** `stale_data_check`, `drift_check`, `maturity_check` e `month_close_ready`. As rotinas existentes passam a gerar `routine_failed` quando terminam em erro, e `integrity_check` gera `integrity` quando encontra falha.
4. **Notificações (`pfip-notify`, crate novo):** implementação da porta `Notifier` para o Telegram, só de saída, com fila persistente, horário de silêncio, resumo depois de máquina desligada e tentativas com intervalo crescente.
5. **4 ferramentas MCP novas (total: 61), grupo `routines`:** `alert_list` (L), `alert_ack` (E), `routine_list` (L), `routine_run` (E). `overview_get` passa a contar os alertas abertos por severidade.
6. **API HTTP (`pfip-http`):** as 4 capacidades em `POST /api/v1/call/*` (43 no total). A área SSE `alerts` passa a vir da tabela `alert`; `routines` já existe.
7. **Linha de comando (`pfip-cli`):**
   - `pfip notify test`: valida o token com `getMe` e envia uma mensagem de teste.
   - `pfip routine list` e `pfip routine run <nome>`.
   - `pfip secret set` passa a aceitar `telegram_bot_token` e `telegram_chat_id`.
8. **Dashboard (`web/`):**
   - Tela **Alertas** (`/alerts`): abertos e histórico, por severidade e tipo, com ações de marcar como visto e dispensar.
   - Sino com a contagem na barra superior.
   - Prévia de alertas recentes no sino.
   - Em **Sistema**, rotinas com resultado e botão **Executar agora**.
9. **Rotinas com IA (documentação):** o comando verificado do Claude Code em modo não interativo e um exemplo de temporizador do systemd vão para [ia/rotinas.md](../../ia/rotinas.md). A plataforma não inicia o cliente de IA ([princípio 7](../../02-principios.md), [ADR 0011](../../adr/0011-rotinas-com-ia-por-agente-externo.md)). Ela só reage ao relatório gravado: fecha o alerta do mês e avisa no Telegram.

### Fora do escopo

- Alertas de risco (`concentration_limit`, `fgc_limit`, reserva, queda acentuada): Fase 6.
- `tax_month_assess`, `darf_due_reminder` e `darf_due`: Fase 7. `wallet_sync` e `wallet_mismatch`: Fase 8.
- Receber mensagens ou comandos pelo Telegram ([notificacoes.md](../../integracoes/notificacoes.md)).
- Outros canais (e-mail, notificação do sistema operacional).
- Resumo semanal e revisão de risco com IA: não há fluxo nem prompt para eles; entram quando o fluxo existir.
- Editar a agenda ou os limites das rotinas pelo dashboard ou por ferramenta. Ficam no banco (`routine.schedule`, `routine.config`), com os padrões da migração.

---

## 2. Regras

### 2.1 Alerta e ciclo de vida

Um alerta tem tipo (`kind`), severidade, assunto, título, texto, dados e situação, como em [rotinas.md](../../ia/rotinas.md#alertas).

- **Chave de agrupamento (`group_key`).** Identifica a condição: `allocation_drift:class:7`, `stale_valuation:account:3:asset:12`, `maturity:account:2:asset:9`, `month_close:2026-11`, `routine_failed:backup`. Há no máximo um alerta **vivo** (`open`, `seen` ou `dismissed`) por chave.
- **Título e texto sem valor em moeda.** Valores absolutos ficam só em `data` (texto decimal). O dashboard os formata e os esconde no modo discreto; o Telegram os usa só no nível `full`.
- **Dono do tipo.** Cada rotina reconcilia só os tipos que avalia. `drift_check` nunca resolve um alerta de vencimento.

`reconcile(condições_agora, alertas_vivos)`:

| Condição agora | Alerta vivo | Resultado | Notifica |
|---|---|---|---|
| Verdadeira | Nenhum | Cria `open` | Sim, se a severidade alcança `min_severity` |
| Verdadeira | `open` ou `seen`, mesma severidade | Atualiza `data` e o texto; mantém a situação | Não |
| Verdadeira | Qualquer, severidade maior | Sobe a severidade e volta a `open` | Sim |
| Verdadeira | `dismissed`, piorou além do degrau | Volta a `open` | Sim |
| Verdadeira | `dismissed`, sem piora | Mantém | Não |
| Falsa | Qualquer | `resolved`, com `resolved_at` | Não |

Um alerta resolvido não volta: se a condição reaparecer, nasce outro com a mesma chave.

**Piora** depende do tipo: em `allocation_drift`, o desvio absoluto em pontos percentuais passa o desvio registrado na dispensa mais o degrau (`reopen_step_pp`). Nos demais tipos, só a subida de severidade reabre.

### 2.2 Rotinas novas

| Rotina | Agenda padrão | Depende de | Tipos | Condição | Severidade |
|---|---|---|---|---|---|
| `stale_data_check` | `weekly sun 21:15` | — | `stale_valuation`, `missing_price` | Itens `stale` e `missing` de `data_quality_get`, por (conta, ativo), na data de hoje. Os prazos são os de [classes-de-ativos.md](../../dominio/classes-de-ativos.md) (Q-61) | `attention` |
| `drift_check` | `daily 20:20` | `daily_snapshot` | `allocation_drift` | Classe fora da banda da política ativa, pelo cálculo de `allocation_get`. Sem política ativa, não avalia nada e não resolve nada | `attention` |
| `maturity_check` | `weekly sun 21:30` | — | `maturity` | Posição com quantidade e `terms.maturity_date` até hoje + `horizon_days`. Título já vencido com posição aberta continua no alerta, com o texto "venceu; registre o resgate" | `attention` |
| `month_close_ready` | `monthly 1 08:00` | — | `month_close` | Sempre abre para o mês anterior, com a lista do que falta (abaixo). Resolve quando `report_create` grava um relatório `monthly_close` com `period` desse mês | `attention` |

`monthly 1 08:00` é uma forma nova da agenda: dia do mês e hora, em `America/Sao_Paulo`. Num mês sem o dia pedido (29 a 31), vale o último dia.

**O que falta no fechamento** (dados do alerta `month_close`, todos contados por código):

- fluxo de caixa do mês sem registro (`cashflow_month`);
- valores declarados vencidos e posições sem valor no último dia do mês;
- lotes de importação aguardando revisão;
- se já há relatório `monthly_close` do mês.

### 2.3 Falhas de rotina

- Uma execução que termina em erro, depois das tentativas, cria ou mantém `routine_failed:<rotina>`, `attention`. A próxima execução bem-sucedida o resolve.
- `backup` com erro em duas execuções seguidas sobe para `urgent`.
- `integrity_check` com `integrity_ok = false` cria `integrity:database`, `urgent`. A próxima verificação limpa o resolve.

### 2.4 Notificações

- **Fila.** Um alerta criado, reaberto ou com severidade aumentada gera uma linha `pending` em `notification`. O mesmo vale para um relatório gravado por token `unattended` (a conclusão de uma rotina com IA). O despacho decide o envio com a configuração: com o Telegram desabilitado, abaixo de `min_severity` (relatórios passam sempre) ou com o alerta já resolvido ou dispensado, a linha fica `skipped`. Assim, habilitar o Telegram não despeja avisos antigos.
- **Despacho.** Roda ao iniciar o serviço e a cada minuto, no laço do agendador:
  - No horário de silêncio, só `urgent` sai na hora; `attention` espera.
  - Uma linha pronta sai como mensagem própria. Duas ou mais saem num **único resumo**, o que cobre a máquina desligada por dias e o fim do horário de silêncio.
- **Nível de detalhe.** Vem da configuração (`detail`), fora do alcance da IA. O nível `percent_only` nunca contém valor em moeda; um teste verifica cada modelo.
- **Falha de envio.** Nova tentativa com intervalo crescente (1, 2, 4, ... minutos, até 60). Depois de 24 horas, a linha fica `failed`; o alerta continua na plataforma.
- **Limite do Telegram.** No máximo uma mensagem por segundo. Resposta `429` respeita `parameters.retry_after` quando vier.
- **Registro de execução.** Nunca contém o texto enviado, valores, o token ou o identificador da conversa.

### 2.5 Telegram

Verificado em 2026-12-08 em `https://core.telegram.org/bots/api` e `https://core.telegram.org/bots/faq`:

- Chamada: `POST https://api.telegram.org/bot<token>/sendMessage`, corpo JSON `{ "chat_id": ..., "text": ... }`, sem `parse_mode` (texto simples).
- `text` tem de 1 a 4096 caracteres. Um resumo maior é cortado, com "e mais N".
- Resposta: `{ ok, result }` ou `{ ok: false, error_code, description, parameters? }`.
- `getMe` testa o token sem enviar mensagem.
- Numa conversa, evitar mais de uma mensagem por segundo; acima disso vêm erros `429`.

Segredos `telegram_bot_token` e `telegram_chat_id` no armazenamento de segredos do sistema ([seguranca.md](../../arquitetura/seguranca.md)). Configuração em `config.toml`, como em [notificacoes.md](../../integracoes/notificacoes.md#configuração).

### 2.6 Rotina com IA

Verificado em 2026-12-08 na documentação do Claude Code (`code.claude.com/docs/en/headless`, `cli-reference`, `mcp`, `permissions`):

```bash
claude -p "/mcp__pfip__monthly_close 2026-11" \
  --mcp-config ~/.config/pfip/agente-mcp.json --strict-mcp-config \
  --allowedTools "mcp__pfip__*" --permission-mode dontAsk \
  --max-turns 40 --output-format json
```

- O arquivo `--mcp-config` aponta para `http://127.0.0.1:7341/mcp` com o cabeçalho `"Authorization": "Bearer ${PFIP_MCP_TOKEN}"`. A variável é expandida na execução, e o token não fica no arquivo.
- O temporizador lê o token `unattended` do armazenamento de segredos antes de chamar o cliente.
- **Não documentado:** a documentação não confirma o prompt MCP como comando em `-p`. A alternativa é pedir em texto para seguir o prompt `monthly_close`. O teste fica na avaliação (critério de saída 1), e Q-23 continua aberta até lá.

---

## 3. Contratos

### 3.1 SQL

```sql
CREATE TABLE alert (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN (
        'allocation_drift', 'stale_valuation', 'missing_price', 'maturity',
        'month_close', 'routine_failed', 'integrity'
    )),
    severity TEXT NOT NULL CHECK (severity IN ('info', 'attention', 'urgent')),
    group_key TEXT NOT NULL,
    subject_kind TEXT NOT NULL CHECK (subject_kind IN (
        'account', 'asset', 'position', 'class', 'month', 'routine', 'system'
    )),
    subject_ref TEXT NOT NULL,
    subject_label TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    data TEXT NOT NULL DEFAULT '{}',
    status TEXT NOT NULL CHECK (status IN ('open', 'seen', 'dismissed', 'resolved')),
    created_by TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    seen_at TEXT,
    dismissed_at TEXT,
    resolved_at TEXT
);
CREATE UNIQUE INDEX idx_alert_live_group ON alert (group_key) WHERE status <> 'resolved';
CREATE INDEX idx_alert_status_severity ON alert (status, severity);

CREATE TABLE notification (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    channel TEXT NOT NULL CHECK (channel IN ('telegram')),
    alert_id INTEGER REFERENCES alert(id),
    report_id INTEGER,
    severity TEXT NOT NULL CHECK (severity IN ('info', 'attention', 'urgent')),
    status TEXT NOT NULL CHECK (status IN ('pending', 'sent', 'failed', 'skipped')),
    attempts INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    next_attempt_at TEXT NOT NULL,
    sent_at TEXT,
    error TEXT
);
CREATE INDEX idx_notification_status_next ON notification (status, next_attempt_at);

INSERT INTO routine (name, schedule, enabled, config) VALUES
    ('stale_data_check', 'weekly sun 21:15', true, '{}'),
    ('drift_check', 'daily 20:20', true, '{"depends_on":["daily_snapshot"],"reopen_step_pp":"2"}'),
    ('maturity_check', 'weekly sun 21:30', true, '{"horizon_days":30}'),
    ('month_close_ready', 'monthly 1 08:00', true, '{}');
```

`notification.report_id` não tem chave estrangeira: desfazer `report_create` apaga o relatório, e o despacho então marca a linha `skipped`.

Se o FerrousDB recusar o índice parcial com `<>`, segue a regra de [AGENTS.md](../../../AGENTS.md#ferrousdb): issue, registro em [ferrousdb.md](../../arquitetura/ferrousdb.md) e contorno só em `pfip-store`.

### 3.2 Ferramentas

- **`alert_list`** (L, `routines`):
  - Entrada: `{ status?: ("open"|"seen"|"dismissed"|"resolved")[], severity?, kind?, recent_first?: boolean, limit?, cursor? }`. Padrão: `open` e `seen`.
  - Saída: `{ items: Alert[], counts: { urgent, attention, info, total }, page }`. As contagens são por severidade, dos alertas nas situações pedidas (padrão `open` e `seen`), sem os filtros de severidade e tipo. O sino pede só `open` e usa `recent_first: true` para ordenar por atualização decrescente antes de paginar. A ordem padrão continua por severidade e depois atualização.
  - `Alert`: `{ id, kind, severity, status, subject: { kind, ref, label }, title, body, data, created_at, updated_at, seen_at?, dismissed_at?, resolved_at? }`.
- **`alert_ack`** (E, `routines`): `{ alert_id, action: "seen"|"dismissed", reason? }`. Devolve o `Alert`. Auditado e desfeito por `audit_undo`, que devolve a situação anterior. Recusa um alerta `resolved`. Permitido ao perfil `unattended`.
- **`routine_list`** (L, `routines`): `{ items: [{ name, schedule, enabled, depends_on, last_run_at?, next_run_at?, last_status?, last_error?, last_summary, attempts?, failing_since? }] }`.
- **`routine_run`** (E, `routines`): `{ routine }`.
  - Executa agora, pelo mesmo executor do agendador, com a mesma exclusão mútua.
  - Devolve `{ routine, status: "ok"|"error"|"skipped", run_id?, attempts, summary, error? }`.
  - A chamada fica na auditoria. As escritas da rotina têm entradas próprias, com autor `system`. Desfazer a chamada não desfaz a execução.
  - Permitido ao perfil `unattended`.
- **`overview_get`**: `pending.alerts` passa a ser `{ urgent, attention, info, total }`. Compatível: o total continua em `pending.alerts_total`.

### 3.3 HTTP e eventos

- As 4 capacidades ficam liberadas na API, com fixtures novos (`alert_list`, `alert_ack`, `routine_list`, `routine_run`): 32 no total.
- A tabela `alert` dispara a área `alerts`. `notification` não dispara área.

### 3.4 Telas

- **Alertas (`/alerts`).**
  - Abas **Abertos** e **Histórico**, filtros por severidade e tipo, ordem por severidade e data.
  - Cada alerta mostra título, texto, assunto com link para a tela dele e idade. A tabela de destino:

    | Assunto | Tela |
    |---|---|
    | Classe | Alocação |
    | Conta | Contas |
    | Ativo ou posição | Posições |
    | Mês | Fluxo de caixa |
    | Rotina | Sistema |

  - **Carregar mais** usa `page.next_cursor` para continuar a lista da aba e dos filtros em uso.
  - Ações **Marcar como visto** e **Dispensar**, com motivo opcional.
  - Modo discreto esconde os valores de `data`.
- **Barra superior:** sino com a contagem de `open`, com a cor da maior severidade e o número escrito.
  Ao passar o mouse ou focar o sino, mostrar até cinco abertos mais recentes. Clique, toque ou Enter abre Alertas. A prévia substitui o antigo bloco da Visão geral.
- **Sistema, bloco Rotinas:**
  - Mostra agenda, última execução, resultado, tentativas e erro.
  - Selo **Falhando desde** quando for o caso.
  - Botão **Executar agora** (`routine_run`), que mostra o resumo ao terminar.

---

## 4. Decisões pedidas ao usuário

| Item | Proposta | Situação |
|---|---|---|
| Q-80: menu | Lista plana com 13 itens, **Alertas** entre Relatórios e Auditoria, como no esboço de [dashboard.md](../../interface/dashboard.md). Reavaliar na fase 6 | **Decidida** (2026-12-08) |
| Limites das rotinas | Vencimento: alerta 30 dias antes (`horizon_days`). Desvio dispensado reabre ao piorar 2 pontos percentuais (`reopen_step_pp`). Falha de rotina: `attention`; backup com duas falhas seguidas e integridade: `urgent`. Envio desiste depois de 24 horas | **Decidida** (2026-12-08): padrões ajustáveis em `routine.config` |
| Q-23: agente agendado | Comando verificado na seção 2.6; teste do prompt em `-p` na avaliação | Parcial |
| Q-61: prazos dos valores declarados | Os padrões atuais, a ajustar com o uso | Mantida |
| Grupo das ferramentas | `routines`, como em [servidor-mcp.md](../../ia/servidor-mcp.md) | Proposta |

---

## 5. Critérios de pronto

- Casos conferidos à mão antes do código:
  - a tabela de `reconcile`, linha a linha;
  - cada condição das quatro rotinas, com fronteiras: banda exata, vencimento no dia 30 e no 31, mês sem fluxo;
  - os modelos de mensagem nos três níveis, com `percent_only` sem valor em moeda;
  - o despacho: horário de silêncio, resumo depois de dias desligado e `429` com `retry_after`.
- Propriedades: reconciliar duas vezes com as mesmas condições não muda nada; um alerta resolvido nunca volta a viver.
- Ferramentas no retrato do catálogo MCP (61), OpenAPI e fixtures (32) atualizados, fixtures decodificados no frontend.
- Telegram testado contra um servidor HTTP de teste local. Nenhum teste fala com o Telegram de verdade.
- `cargo fmt`, `clippy -D warnings`, testes do workspace e do frontend, `cargo audit` e `check-docs` limpos; cobertura de linhas acima de 80%.
- Critérios de saída de [fases.md](../fases.md), demonstrados pelo usuário com o banco real:
  1. relatório mensal gerado por agente agendado, sem a pessoa;
  2. alerta no Telegram no nível configurado;
  3. rotinas perdidas rodando ao iniciar depois de dias desligado;
  4. fechamento do mês em menos de 30 minutos.
