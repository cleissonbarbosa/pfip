# Relatório de Evidências TDD — Fase 5: Rotinas e avisos (PFIP)

**Data:** 2026-12-08  
**Especificação:** [fase-5-rotinas-e-avisos.md](fase-5-rotinas-e-avisos.md)  
**Branch ativa:** `main`  
**Runners:** Cargo / Rust (`rustc 1.100.0`, edition `2024`, MSRV `1.89`; cobertura `cargo +nightly llvm-cov`) + Gleam `1.19.2` (alvo JavaScript sobre Node `v20.19.6`, bundle `bun 1.2.21`).

---

## 1. Entregas da Fase 5

As entregas estão na árvore de trabalho, sobre o commit de conclusão da Fase 4. O registro no controle de versão espera o pedido do usuário.

| Estágio | Resumo | Evidência |
|---|---|---|
| `pfip-domain` | `alert.rs`: tipos, severidade, chave de agrupamento, `reconcile` (criar, atualizar, subir severidade, reabrir dispensado que piorou, resolver), as condições das quatro rotinas, falha de rotina e de integridade, modelos de mensagem nos três níveis de detalhe, resumo com corte em 4096 caracteres, horário de silêncio e intervalo crescente das novas tentativas | `cargo test -p pfip-domain`: **118/118** (29 novos, conferidos à mão) |
| Migração `0006` | Tabelas `alert` e `notification` (36 no total), índice único parcial de um alerta vivo por `group_key`, as quatro rotinas novas com `config`; exportação lógica das duas tabelas | `cargo test -p pfip-store`: **61/61** |
| `pfip-notify` (crate novo) | `TelegramNotifier`: `sendMessage` em texto simples, `getMe` sem enviar nada, corte em 4096 caracteres, `429` com e sem `retry_after`, recusas, falhas de transporte, sem seguir redirecionamento; erros e `Debug` nunca mostram o token nem a conversa | `cargo test -p pfip-notify`: **25/25**, contra servidor HTTP local |
| `pfip-app` | 4 capacidades novas (61 no total): `alert_list`, `routine_list` (leitura), `alert_ack`, `routine_run` (escrita); as quatro rotinas de alerta, a reconciliação depois de cada execução e a fila de notificações | `cargo test -p pfip-app`: **79/79** |
| `pfip-scheduler` | Agenda `monthly D HH:MM`, as quatro rotinas com dependências, `RoutineRunnerPort` ligado ao executor, despacho das notificações a cada minuto, com ritmo de uma mensagem por segundo | `cargo test -p pfip-scheduler`: **19/19** |
| `pfip-mcp` | Catálogo de 61 ferramentas no retrato `insta`; descrições em português dos enums novos | `cargo test -p pfip-mcp`: **21/21** |
| `pfip-http` | 4 capacidades novas (43 no total), área SSE `alerts`, OpenAPI 3.1 atualizado, 4 fixtures novos (32 no total) | `cargo test -p pfip-http`: **25/25** |
| `pfip-cli` | `pfip notify test`, `pfip routine list` e `pfip routine run`, segredos `telegram_bot_token` e `telegram_chat_id`, `[notify.telegram]` validado na partida | `cargo test -p pfip-cli`: **28/28** |
| `web/` | Menu com 13 itens, Alertas entre Relatórios e Auditoria; sino na barra superior; tela **Alertas** com abas, filtros no endereço, links por assunto e diálogo de marcar como visto ou dispensar; bloco **Alertas** na Visão geral; bloco **Rotinas** em Sistema com **Executar agora** | `gleam test`: **112/112** |

---

## 2. Tabela de Garantias Verificadas (543 Testes)

| # | O que é garantido | Suíte | Tipo | Resultado | Comando |
|---|---|---|---|---|---|
| 1 | Fase 5: a tabela de `reconcile` linha a linha; reconciliar duas vezes não muda nada e um resolvido nunca volta (propriedades); banda exata não alerta e um centavo fora alerta; vencimento no dia 30 e no 31; fechamento lista o que falta; `percent_only` e `minimal` nunca levam moeda; resumo ordenado por severidade e cortado com "e mais N"; silêncio segura `attention` e libera `urgent`; novas tentativas em 1, 2, 4, ... até 60 minutos, desistência depois de 24 horas | `pfip-domain` (`phase5_alerts` e as suítes anteriores) | unit + property | **PASS (118/118)** | `cargo test -p pfip-domain` |
| 2 | 4 importadores determinísticos, extração de texto e `IngestImporterAdapter` | `pfip-ingest` | unit + integration | **PASS (24/24)** | `cargo test -p pfip-ingest` |
| 3 | 61 capacidades, 43 por HTTP; cada rotina de alerta contra um banco em memória; pessoa que grava relatório não gera aviso, token `unattended` gera; backup com duas falhas seguidas é `urgent` e o sucesso resolve; integridade gera `integrity:database`; `alert_ack` auditado e desfeito por `audit_undo`; contagens com `total` | `pfip-app` (`phase5_capabilities_tdd` e as anteriores) | integration | **PASS (79/79)** | `cargo test -p pfip-app` |
| 4 | Migração `0006` do zero e no upgrade; um alerta vivo por chave; fila de notificações; exportação lógica | `pfip-store` (`phase5_store_integration` e as anteriores) | integration | **PASS (61/61)** | `cargo test -p pfip-store` |
| 5 | 7 provedores de mercado, orçamento mensal e isolamento de falhas | `pfip-market` | unit + mock HTTP | **PASS (31/31)** | `cargo test -p pfip-market` |
| 6 | Cliente do Telegram contra servidor local, sem segredo em erro, `Debug` ou registro | `pfip-notify` (`telegram`, `logging`) | integration | **PASS (25/25)** | `cargo test -p pfip-notify` |
| 7 | Agenda mensal com o último dia de meses curtos; nomes e dependências iguais aos da aplicação; executor das rotinas de alerta com falhas e integridade; `routine_run` pelo executor ligado; despacho desabilitado pula tudo, então habilitar depois não envia nada antigo; uma linha vira mensagem própria e várias viram um resumo, com ritmo de 1 por segundo; silêncio; `min_severity`, alerta resolvido e dispensado pulados; `429` respeita `retry_after` e falha de transporte desiste depois de um dia, sem o texto cru do serviço | `pfip-scheduler` (`phase5_scheduler_tdd`, `scheduler_tdd`) | integration | **PASS (19/19)** | `cargo test -p pfip-scheduler` |
| 8 | Princípio 1 (61 capacidades == 61 ferramentas MCP == fases 0 a 5 de `docs/ia/ferramentas.md`), retrato `insta` do catálogo da fase 5 | `pfip-mcp` | compliance + E2E | **PASS (21/21)** | `cargo test -p pfip-mcp` |
| 9 | API HTTP com as 4 capacidades novas, área `alerts` para a tabela `alert` e nenhuma para `notification`, OpenAPI com 43 capacidades, 32 fixtures de contrato | `pfip-http` | integration + E2E | **PASS (25/25)** | `cargo test -p pfip-http` |
| 10 | `[notify.telegram]` lido e recusado com mensagem clara; segredos do Telegram com nomes conhecidos; `notify test` confere o token antes de enviar; `routine list` e `routine run` pelas capacidades | `pfip-cli` (`cli_units::phase5` e as anteriores) | E2E + unit | **PASS (28/28)** | `cargo test -p pfip-cli` |
| 11 | Rota `/alerts` com aba e filtros; menu com 13 itens na ordem; sino com cor da maior severidade e número escrito, vindo do `total` da plataforma; decodificação dos 32 fixtures; simulações da tela Alertas (ordem, links, modo discreto, diálogo, erro, sucesso, 401), dos filtros e do SSE, do bloco na Visão geral e do bloco Rotinas com **Executar agora** | `web/` (`gleam test`) | unit + contract + UI sim | **PASS (112/112)** | `cd web && gleam test` |

Total: **431** testes Rust + **112** testes Gleam = **543**.

---

## 3. Conferência à mão dos fixtures da Fase 5

Cenário sintético de `contract_fixtures_match_live_http_api`. Carteira investível de 21.689,50.

| Alerta | Cálculo | Resultado |
|---|---|---|
| Exterior, acima da banda (10% a 20%) | 12.470,00 ÷ 21.689,50; 12.470,00 − 15% × 21.689,50 | **57,49%; R$ 9.216,58** acima do alvo |
| FIIs e Fiagros, acima da banda (10% a 20%) | 5.420,00 ÷ 21.689,50; 5.420,00 − 15% × 21.689,50 | **24,99%; R$ 2.166,58** |
| Ações Brasil, abaixo da banda (20% a 30%) | 3.799,50 ÷ 21.689,50; 3.799,50 − 25% × 21.689,50 | **17,52%; −R$ 1.622,88** |
| Renda fixa, abaixo da banda (40% a 50%) | 0,00 − 45% × 21.689,50 | **0,00%; −R$ 9.760,28** |
| Contagem | 1 falha de backup em duas execuções seguidas (`urgent`) + 4 desvios + 1 sem valor + 1 valor vencido (`attention`) | **1 urgente, 6 de atenção, total 7** |

Nos quatro desvios, título e texto trazem só percentuais; os valores em moeda ficam em `data`, como pede a especificação.

---

## 4. Ordem dos testes

- **Antes do código:** os casos de domínio da seção 5 da especificação (tabela de `reconcile`, fronteiras das quatro rotinas, modelos de mensagem, silêncio e novas tentativas), o cliente do Telegram contra o servidor local, e duas mudanças desta etapa final: o `total` em `AlertCounts` e os nomes em português do resumo de uma execução.
- **Depois do código, com o teste escrito logo em seguida:** parte do despacho no agendador (`dispatch.rs`, `scheduler.rs`), os comandos `notify` e `routine` da linha de comando e as telas do dashboard. Os testes cobrem o comportamento pedido, mas não nasceram antes dele.

---

## 5. Defeitos encontrados na conferência visual

Conferido no app real, num ambiente de demonstração isolado (`PFIP_HOME` próprio, porta 7351), com a carteira fictícia: as rotinas rodaram ao iniciar, criaram três alertas, e marcar como visto baixou o sino de 3 para 2.

1. **Cor do sino.** A regra de `.pfip-btn` vinha depois no CSS e apagava a cor da severidade. A regra do sino ficou mais específica.
2. **Espaço no alerta.** As margens padrão do título e do texto abriam um vão dentro do cartão. Foram zeradas.
3. **Resumo de execução em inglês.** **Executar agora** mostrava as chaves cruas (`as_of`, `evaluated`). Agora cada chave conhecida tem nome em português e as datas saem como `DD/MM/AAAA`; uma chave nova aparece como veio.
4. **Contagem do sino.** O sino precisava dos `open`, mas `alert_list` contava sempre `open` e `seen`. As contagens passaram a seguir as situações pedidas, sem os filtros de severidade e tipo, e ganharam `total`, para o frontend não somar.

---

## 6. Cobertura e Verificações Estáticas

- **`cargo +nightly llvm-cov --workspace --summary-only`:** **83,08% linhas** (`30.624 / 36.859`, meta `>= 80%` atingida) e **80,01% regiões** (`30.542 / 38.173`). Arquivos novos: `alert.rs` do domínio 90,82%, `alerts.rs` da aplicação 88,93%, `telegram.rs` 91,72%, `dispatch.rs` 79,89%, `routine.rs` da linha de comando 71,28% e `notify.rs` 63,64%. Os dois últimos ficam abaixo porque o caminho que lê o armazenamento de segredos do sistema não roda nos testes.
- **`cargo fmt --all -- --check` & `cd web && gleam format --check`:** **PASS**.
- **`cargo clippy --workspace --all-targets -- -D warnings`:** **PASS**.
- **Bundle estático (`web/priv/static/`):** `index.html` (346 B), `pfip.css` (56 KiB), `pfip_web.mjs` (522 KiB, `node --check` OK).
- **`cargo audit`:** **PASS** (0 vulnerabilidades em 380 dependências). Há 3 avisos de versão retirada (`serde`, `serde_core` e `serde_derive` 1.0.229), já presentes antes desta fase.
- **`make check-docs`:** **PASS** (`Links quebrados: 0 | Segredos/CPF: 0`).

---

## 7. FerrousDB na Fase 5

Nenhuma limitação nova. O índice único parcial com `WHERE status <> 'resolved'` funciona no `ferrous_db` 0.1.0, do zero e no upgrade.

---

## 8. Observações e pendências

- **Critérios de saída de [fases.md](../fases.md):** relatório mensal por agente agendado, alerta no Telegram no nível configurado, rotinas perdidas rodando depois de dias desligado e fechamento do mês em menos de 30 minutos. Precisam ser demonstrados pelo usuário com o banco real e o bot dele.
- **Q-23:** as opções do comando do Claude Code foram verificadas na documentação; falta testar se o prompt MCP funciona em `-p`.
- **Horários em UTC no dashboard (anterior a esta fase, corrigido em seguida).** `format_datetime` mostrava o instante UTC sem converter, e no bloco Rotinas a agenda dizia 08:00 enquanto a próxima execução aparecia como 11:00. A correção veio logo depois desta fase, em alteração própria: todo instante aparece no fuso `America/Sao_Paulo`, pelo `Intl.DateTimeFormat` do navegador, e o frontend passou a 115 testes.
- **Limites das rotinas sem ferramenta.** `horizon_days` e `reopen_step_pp` ficam em `routine.config`, no banco, mas nenhuma ferramenta os altera, e [operacao.md](../../arquitetura/operacao.md#configuração) diz que limites de alerta mudam por ferramenta. Hoje valem os padrões decididos.
- **Linha de comando e serviço em paralelo (anterior a esta fase).** [operacao.md](../../arquitetura/operacao.md#linha-de-comando) diz que a linha de comando não abre o banco em paralelo com o serviço, mas vários comandos o abrem direto. `pfip routine run` recusa quando o serviço está ligado, para não rodar ao lado do agendador.
- **Descrições em inglês no catálogo MCP (anterior a esta fase).** Enums de fases anteriores ainda levam ao esquema o comentário em inglês do código. Os da fase 5 têm descrição em português.
- **Q-80:** lista plana com 13 itens até a fase 5; a organização em grupos volta na fase 6.
