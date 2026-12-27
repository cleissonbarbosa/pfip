# Relatório de Evidências TDD — Fase 9: Open Finance (PFIP)

**Data:** 2026-12-10  
**Especificação:** [fase-9-open-finance.md](fase-9-open-finance.md)  
**Decisão de arquitetura:** [ADR 0019](../../adr/0019-open-finance-pelo-meu-pluggy.md)  
**Branch ativa:** `main`  
**Runners:** Cargo / Rust (`rustc 1.100.0`, edition `2024`, MSRV `1.89`; cobertura `cargo +nightly llvm-cov`) + Gleam `1.19.2` (alvo JavaScript sobre Node `v20.19.6`).

---

## 1. Entregas da Fase 9

A condição da [seção 2.1 da especificação](fase-9-open-finance.md#21-credencial), a confirmação por escrito da Pluggy sobre a iniciação de pagamento, foi cumprida antes da construção.

| Estágio | Resumo | Evidência |
|---|---|---|
| `pfip-connect` | Módulo `pluggy`: credencial que esconde os dois valores, cliente com `POST /auth` como único POST, renovação da chave de API aos 100 minutos e numa resposta 401, item, contas `BANK` por página, investimentos e movimentações por cursor, números lidos pelo próprio texto, 429 com até 3 novas tentativas, erros sem identificador, segredo nem mensagem da Pluggy; `check` sem consulta de pagamento (`no_check`); o adaptador da porta de conexões. `#![deny(clippy::float_arithmetic)]` | `cargo test -p pfip-connect`: **143/143** |
| `pfip-domain` | `quote_json_numbers`, que troca cada número JSON pelo seu texto; alerta `connection_attention` com os quatro motivos e os prazos; título do `batch_review` pela rotina | `cargo test -p pfip-domain`: **255/255** |
| Migração `0011` | Rotina `pluggy_sync`, alerta `connection_attention` com o índice de grupos vivos recriado (FDB-18), origem `pluggy` em `wallet_reading` | `cargo test -p pfip-store`: **86/86** |
| `pfip-ingest` | Importador `pluggy_api` (`pfip.pluggy_api.v1`): tabela de classes, tabela de movimentações, `expenses` em custos e imposto retido, valor que manda sobre quantidade vezes preço, posições declaradas na data da leitura, ativos novos com identificadores e termos, resolução pelo mapa de investimentos, identificador e termos da renda fixa | `cargo test -p pfip-ingest`: **105/105** |
| `pfip-app` | Validação de `external_refs.pluggy`; a rotina `run_pluggy_sync`, com lote, confirmação automática, conferência de posição, valores declarados e alertas; `connection_list` com a conexão `pluggy`; `wallet_balance_get` com as contas ligadas a um item; os investimentos sem ativo, `pluggy_investment_link` e os dados da instituição nos ativos (seção 9) | `cargo test -p pfip-app`: **187/187** |
| `pfip-scheduler` | `pluggy_sync` (`daily 20:12`) na agenda e no despacho, antes de `daily_snapshot` também na recuperação de rotinas atrasadas, 15 rotinas | `cargo test -p pfip-scheduler`: **19/19** |
| `pfip-mcp` | Catálogo de 84 ferramentas no retrato `insta`; `onboarding` com o passo do Open Finance e o da ligação dos investimentos sem ativo; `monthly_close` com `connection_attention` e os lotes de `pluggy_sync` | `cargo test -p pfip-mcp`: **27/27** |
| `pfip-http` | OpenAPI; fixtures `connection_list.json`, `wallet_balance_get.json`, `alert_list.json` e `routine_list.json` regerados com uma corretora ligada a um item fictício | `cargo test -p pfip-http`: **26/26** |
| `pfip-cli` | `pfip connect pluggy [--remove]`, `PFIP_PLUGGY_BASE_URL` só para endereço local, recusa dos nomes da Pluggy em `secret set`, linhas novas em `connect status` e no `doctor`; semente de demonstração com a rotina | `cargo test -p pfip-cli`: **49/49** em rede isolada (seção 5) |
| Carteira de demonstração | A Corretora Serra ligada a um item fictício. A rotina de verdade roda sobre respostas sintéticas e deixa um lote em conferência, a SOLR4 em `match` e o alerta `consent_expiring` | `pfip dev seed` num `PFIP_HOME` isolado (seção 6) |
| `web/` | Bloco **Conferência com a instituição** no detalhe da conta, sem **Ler agora**; bloco do Open Finance em Sistema → Conexões, com os investimentos sem ativo; origem "Rotina do Open Finance" nas Importações; `connection_attention` com o motivo em Alertas, com link para Conexões | `gleam test`: **175/175** |

Os outros crates não mudaram: `pfip-tax` **75/75**, `pfip-market` **32/32**, `pfip-notify` **25/25**.

Total Rust: **1.029** de **1.029** passando em rede isolada. Na rede da máquina, com o serviço do usuário no ar, os testes de restauração da fase 7 falham (seção 5, defeito 5).

---

## 2. Tabela de Garantias Verificadas

| # | O que é garantido | Suíte | Tipo | Resultado | Comando |
|---|---|---|---|---|---|
| 1 | Autenticação com sucesso, com chaves recusadas, cliente desativado, segredo vencido e IP fora da lista; a chave de API enviada, reaproveitada e renovada; só `POST /auth` sai como POST; `check` autentica e não chama pagamento; cada situação de item devolvida como veio; item 404; contas por página, sem `totalPages` e com páginas demais; investimentos e movimentações por cursor, com `dateFrom`, cursor repetido e cursor que não é consulta; identificador com caractere fora da regra não enviado; números com o texto original, inclusive grande demais para decimal; corpo malformado; 429 com espera e desistência; 5xx; servidor fora do ar; nenhum erro com identificador, segredo ou mensagem do servidor; adaptador sem credencial e com 429 | `pfip-connect` (`pluggy_client` e unidades) | unit + integration | **PASS (143/143)** | `cargo test -p pfip-connect` |
| 2 | Conversão do texto do número; prazos de `consent_expiring`, `stale_item`, `item_error` e `secret_expiring` no limite; todos os motivos juntos; abrir, manter e fechar; título do `batch_review` pela rotina | `pfip-domain` (`json_number`, `phase9_connection_alerts`) | unit | **PASS (255/255)** | `cargo test -p pfip-domain` |
| 3 | Migração `0011` a partir da versão 10, com os valores novos recusados antes e aceitos depois e os índices de `alert` e `wallet_reading` iguais (FDB-18); leituras da instituição e alertas `connection_attention` pelo banco | `pfip-store` (`phase9_store_integration`) | integration | **PASS (86/86)** | `cargo test -p pfip-store` |
| 4 | Cada linha da tabela de classes e os subtipos desconhecidos; cada célula da tabela de movimentações; transferência; `expenses`; valor que manda; líquido; número JSON e texto com a mesma importação; campo fora do decimal; data do lançamento e data da leitura perto da meia-noite; linhas não interpretadas; posições; registro do formato; adaptador com o mapa de investimentos, por identificador e por termos, e com ativo novo | `pfip-ingest` (`pluggy_api`, `importers_tdd`) | unit + integration | **PASS (105/105)** | `cargo test -p pfip-ingest` |
| 5 | Rotina pulada sem conta ou sem credencial; credencial com pagamento barrada antes de ler; autenticação que falha; lote em conferência com a posição em `match` depois dele; confirmação automática e `audit_undo` de um valor; ativo novo que deixa o lote em conferência; lote descartado que não volta; início com `overlap_days` e nunca antes de `since`; ativo que sumiu da instituição (`not_on_chain`); item com erro e recuperação; autorização vencendo e dados parados, com o item lido; item atualizando, parcial e, sozinho, erro passageiro; item parcial que lê só os produtos atualizados; item ausente; `account_upsert` que valida o item sem repeti-lo; contagem do lote só na linha da própria conexão; previdência sem ISIN ligada ao plano da conta pelo nome ou, sobrando um de cada lado, um ao outro, sem adivinhar entre dois; investimento sem ativo listado e ligado, com a conferência `unresolved_investment` até a ligação e o alerta `not_on_chain` fechado depois dela; ISIN e termos completados e corrigidos pela instituição, com o campo em que dois investimentos discordam mantido; recusas de `pluggy_investment_link` e `audit_undo` do mapa (seção 9) | `pfip-app` (`phase9_pluggy_sync_tdd` e unidades de `pluggy`) | unit + integration | **PASS (187/187)** | `cargo test -p pfip-app` |
| 6 | Agenda com 15 rotinas e o despacho de `pluggy_sync` | `pfip-scheduler` | integration | **PASS (19/19)** | `cargo test -p pfip-scheduler` |
| 7 | Princípio 1 (84 capacidades == 84 ferramentas MCP), retrato `insta` do catálogo, prompts | `pfip-mcp` | compliance + E2E | **PASS (27/27)** | `cargo test -p pfip-mcp` |
| 8 | OpenAPI e 44 fixtures, com a conexão `pluggy` sem o identificador do item; `connection_list` com as três conexões | `pfip-http` | integration + E2E | **PASS (26/26)** | `cargo test -p pfip-http` |
| 9 | `pfip connect pluggy` contra um servidor local: credencial lida de duas linhas, sem esperar mais; guardada depois da autenticação e da conferência, e removida com `--remove`; recusas por chave, segredo vencido, erro do servidor, URL remota e banco ausente, sem gravar nada; `secret set` recusa os nomes; semente da demonstração com o lote do Open Finance, a leitura em `match` e o alerta | `pfip-cli` (`cli_units`, `cli_integration`) | integration + E2E | **PASS (49/49)** | `cargo test -p pfip-cli` |
| 10 | Decodificação dos fixtures com a conexão `pluggy`, o motivo do alerta e os campos que faltam em respostas antigas; bloco do Open Finance em Sistema; conferência com a instituição sem **Ler agora**; origem da rotina nas Importações; rótulos e link do alerta; investimentos sem ativo decodificados e listados em Conexões, sem o identificador, e o rótulo de `unresolved_investment` | `web/` (`api_decoding_test`, `pages_simulation_test`) | unit + simulação | **PASS (175/175)** | `cd web && gleam test` |

**Nenhum teste chama a rede de verdade.** A suíte inteira rodou num espaço de rede isolado (`unshare -rn`), só com o endereço local, onde uma chamada a um servidor externo falha. Passaram todos.

---

## 3. Conferência à mão

| Caso | Cálculo | Resultado |
|---|---|---|
| Número com expoente | `1e-7` e `1.5E+3`, convertidos pelo texto | **0,0000001** e **1500** |
| `expenses` numa venda | Custos 1 + 2 + … + 10 = 55; imposto 20 + 0,5 = 20,5; `iofProvision` 99 fica de fora; 1.000 − 55 − 20,5 | `fees` **55**, imposto retido **20,5**, líquido **924,5** |
| Valor que manda | 0,33 × 14.000,12 = 4.620,0396, 4.620,04 em centavos, contra `amount` 4.620,05; preço 4.620,05 ÷ 0,33 em 10 casas, arredondamento bancário | Bruto **4.620,05**, preço **14.000,1515151515** |
| Data da leitura perto da meia-noite | `lastUpdatedAt` 2026-12-10T02:59:59Z, UTC−3 | **2026-12-09** em São Paulo |
| Vencimento da autorização | `consentExpiresAt` 2026-12-15T00:00Z é 2026-12-14 em São Paulo; execução em 2026-12-10 | **4 dias**, `consent_expiring` **urgente** (7 dias ou menos) |
| Início da leitura | Último lançamento da rotina em 2026-12-09, `overlap_days` 7 | Movimentações desde **2026-12-02**; nunca antes de `since` |
| Prazos do segredo | Cadastro há 165 e 175 dias | **Atenção** e **urgente** |
| Carteira de demonstração | SOLR4: 60 no registro + 10 da compra do lote em conferência, contra 70 na instituição | **70** contra **70**, `match` |

---

## 4. Ordem dos testes

- **Com o código, em cada módulo:** a conversão do texto do número, a tabela de classes, a de movimentações, as datas e os prazos dos alertas, como testes de unidade dos casos da seção 5 da especificação; o cliente, contra um servidor HTTP local com respostas sintéticas; o importador, com uma linha ou célula das tabelas por caso.
- **A rotina** foi coberta pelo arquivo `phase9_pluggy_sync_tdd.rs`, sobre uma porta de conexões falsa. Os primeiros vermelhos foram de expectativa: o vencimento da autorização esperado em UTC, e não em São Paulo, e a duplicata com a B3 testada com custos zero preenchidos, quando o importador deixa `fees` vazio para o `fingerprint` bater com a linha da B3. Os dois foram corrigidos no teste, porque o código seguia a especificação.
- **Na verificação:** a asserção da contagem de lotes por conexão foi escrita depois do defeito 1 da seção 5. O teste da previdência (defeito 3) foi escrito antes da correção e falhou com o valor ausente.

---

## 5. Defeitos encontrados na verificação

1. **Lotes contados na conexão errada.** Em `connection_list`, a linha do Open Finance contava também o lote da Coinbase em conferência, e a da Coinbase contaria os do Open Finance. Apareceu ao regerar o fixture com as três conexões. Agora cada `batch_review` vivo é atribuído pelo autor do lote e, no Open Finance, pela conta do documento. Há teste.
2. **Carteira de demonstração sem o Open Finance.** A semente só rodava as rotinas da fase 8. Passou a rodar `pluggy_sync` sobre um Meu Pluggy sintético, com o item em datas relativas ao dia da semente.
3. **Valor da previdência quase nunca gravado.** A previdência só achava o ativo pelo mapa de investimentos ou pelo ISIN. O mapa nunca a recebe, porque as movimentações dela ficam fora do lote, e plano de previdência raramente tem ISIN. Assim, a regra "o ativo já está na conta" da seção 2.7 não se cumpria. Apareceu na revisão dos documentos contra o código. Agora o plano é achado entre os de previdência com valor declarado na conta, pelo nome e, sobrando um de cada lado, um ao outro. Há teste, inclusive o caso de dois planos sem nome igual, em que nada é ligado.
4. **Divergências entre a especificação e o código.** A revisão dos documentos achou regras que o código detalha além do texto aprovado: o saldo só em BRL e não negativo, o fechamento de `item_error` e de `secret_expiring`, a lista fechada de custos de `expenses`, as configurações gravadas no primeiro uso. Ficaram registradas na [seção 2.11 da especificação](fase-9-open-finance.md#211-decisões-da-implementação).
5. **Testes de restauração presos ao serviço.** Com um serviço PFIP no ar em `127.0.0.1:7341`, os testes de restauração falham, como na [fase 8](fase-8-conexoes-automaticas.tdd.md#5-defeitos-encontrados-na-verificação). Na rede da máquina, 3 de `cli_integration` falharam, e o Cargo parou antes dos outros binários. Em rede isolada passam todos. **Corrigido em 2026-12-26:** os comandos reconhecem o serviço pelo bloqueio no próprio diretório, e não mais por quem responde na porta. Ver [Um serviço por diretório](../../arquitetura/operacao.md#um-serviço-por-diretório).

---

## 6. Cobertura e Verificações Estáticas

- **`cargo +nightly llvm-cov --workspace --summary-only --ignore-run-fail`**, em rede isolada: **85,10% linhas** (`49.179 / 57.790`, meta `>= 80%` atingida), **82,03% regiões** e **81,00% funções**.
  - **Arquivos novos ou alterados:**
    - `pfip-connect`: `pluggy/error.rs` 100%; `pluggy/credentials.rs` 96,15%; `pluggy/client.rs` 90,82%.
    - Domínio: `json_number.rs` 97,60%; `alert.rs` 93,38%.
    - Aplicação: `capabilities/connections.rs` 94,14%; `pluggy_sync.rs` 89,78%; `pluggy.rs` 87,40%.
    - Outros: `importers/pluggy_api.rs` 97,07%; `seed.rs` 80,72%; `commands/doctor.rs` 76,05%; `commands/connect.rs` 74,72%.
  - Medida antes da correção do defeito 3, que acrescentou uma função coberta pelo teste novo.
  - O limite da medição descrito na fase 8 continua: o código coberto só por testes de unidade (`#[cfg(test)]`) pode aparecer descoberto.
- **`cargo fmt --all -- --check` e `cd web && gleam format --check src test`:** **PASS**.
- **`cargo clippy --workspace --all-targets -- -D warnings`:** **PASS**. `pfip-connect` e `pfip-domain` negam aritmética de ponto flutuante.
- **`cargo audit`:** **PASS** (0 vulnerabilidades em 410 dependências). Os 3 avisos de versão retirada (`serde`, `serde_core` e `serde_derive` 1.0.229) já existiam antes desta fase.
- **`make web-build`:** **PASS** (bundle de 0,69 MB, `node --check` sem erro).
- **Conferência no navegador:** o serviço rodou com a carteira de demonstração num `PFIP_HOME` isolado, na porta 7393.
  - **Sistema → Conexões:** o bloco "Open Finance (Meu Pluggy)" mostrou a credencial "Não configurada" com o comando, a conferência de pagamento "Sem consulta que confira" e a linha da Corretora Serra: item "Atualizado", execução "Sucesso", última atualização uma hora antes, autorização vencendo em 20 dias, leitura "Lido", um lote em conferência e uma atenção à conexão. O identificador do item não apareceu.
  - **Corretora Serra (conta 3):** o bloco "Conferência com a instituição" mostrou SOLR4 com 70 na instituição e 70 no registro, "Confere", sem **Ler agora**, com o texto que leva a Sistema.
  - **Alertas:** "Atenção à conexão" com o motivo "Autorização perto de vencer", a conta ligada e o link "Abrir Conexões em Sistema"; o lote "Lote do Open Finance aguardando conferência".
  - **Console:** sem erros.

---

## 7. FerrousDB na Fase 9

Nenhuma limitação nova.

- **FDB-18:** a migração `0011` muda as listas de rotinas, de `alert.kind` e de `wallet_reading.source` e recria o índice único `idx_alert_live_group` logo depois, pelo contorno já registrado ([#9](https://github.com/cleissonbarbosa/FerrousDB/issues/9)). O teste da migração compara os índices antes e depois.

---

## 8. Observações e pendências

- **Critérios de saída de [fases.md](../fases.md):** um lote criado pela rotina a partir de uma instituição conectada e confirmado, e as posições de uma instituição conectada conferidas com o registro, sem diferença. Precisam ser demonstrados pelo usuário com o banco real, depois de `pfip connect pluggy` e de ligar as contas aos itens.
- **A confirmar na primeira leitura real** ([seção 4 da especificação](fase-9-open-finance.md#pontos-sem-confirmação)): as chamadas `v2` nos itens do Meu Pluggy, a unidade de `quantity` na renda fixa, `date` contra `tradeDate` comparado com a B3, e se as caixinhas aparecem como investimento.
- **Conferência de pagamento.** Não há consulta só de leitura na API, e o resultado é sempre `no_check`. Vale a confirmação por escrito, registrada nos riscos aceitos de [seguranca.md](../../arquitetura/seguranca.md#riscos-aceitos).
- **Instituição no dashboard.** A linha de cada conta ligada mostra o nome da conta, porque `connection_list` não traz a instituição ([seção 2.11 da especificação](fase-9-open-finance.md#211-decisões-da-implementação)).
- **Agenda de `pluggy_sync`.** A proposta marcava `pluggy_sync` para 20:15, a mesma hora de `daily_snapshot`, e a ordem do agendador rodava o retrato primeiro: o valor declarado da instituição só entraria no retrato do dia seguinte. O usuário mudou a agenda para 20:12 em 2026-12-10, e `pluggy_sync` passou a vir antes do retrato também na ordem da recuperação de rotinas atrasadas.

---

## 9. Correção de 2026-12-10: investimentos sem ativo

Os primeiros testes com a API mostraram alertas `not_on_chain` falsos para renda fixa importada da posição da B3. Esses ativos entram sem vencimento, emissor nem ISIN, e nenhum investimento da instituição os resolvia. Sem movimentação nova, não há lote, e o mapa de investimentos fica vazio. A correção segue a regra de que os dados do Open Finance valem mais que os da importação da B3. Ela está na [seção 2.12 da especificação](fase-9-open-finance.md#212-investimentos-sem-ativo).

| Parte | O que mudou |
|---|---|
| Lista | `pluggy_sync` guarda em `pluggy_items` os investimentos sem ativo de cada conta, sem quantidade nem valor, e `connection_list` os mostra |
| Ligação | Ferramenta nova, `pluggy_investment_link` (E, fase 9, grupo `connections`, sem rota HTTP): grava o mapa sem lote, auditada e desfeita por `audit_undo` |
| Conferência | Um ativo de uma classe com investimento sem ativo fica `unresolved_investment`, e não `not_on_chain`. O alerta aberto antes fica como está até a leitura seguinte à ligação |
| Dados do ativo | Para cada ativo resolvido, a rotina completa e corrige o ISIN e os termos com os da instituição, por `asset_upsert` com auditoria. O resumo ganha `assets_updated` |
| Dashboard | "Investimentos sem ativo" em Sistema → Conexões e o rótulo do motivo novo |

- **Testes primeiro.** Os cinco testes novos de `phase9_pluggy_sync_tdd.rs` foram escritos antes do código. O primeiro vermelho foi de compilação, sem a ferramenta e os campos novos.
- **Contagens.** O catálogo passou de 83 para 84 ferramentas, e as contagens dos testes de capacidades e do MCP acompanharam. O teste do catálogo contra [ferramentas.md](../../ia/ferramentas.md) passou a ler as linhas até a fase 9.
- **Teste instável.** `tracing_logs_never_leak_financial_values` falhou uma vez na suíte inteira e passou em cinco execuções sem a correção e em seis com ela. O assinante de registros dele é global, e a falha não depende desta mudança.
- **Dados reais.** Os testes e os documentos usam só investimentos, ISIN e CNPJ fictícios.
- **Cobertura depois da correção**, `cargo +nightly llvm-cov --workspace --summary-only --ignore-run-fail` em rede isolada: **85,19% linhas** (`49.495 / 58.097`), **82,13% regiões** e **81,12% funções**. Arquivos alterados, em linhas: `capabilities/connections.rs` 95,11%; `pluggy_sync.rs` 91,81%; `pluggy.rs` 88,36%.
- **Verificações estáticas:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `gleam format --check`, `make web-build` e `make check-docs` (0 links quebrados) passaram.

## 11. Correção de 2026-12-10: precisão das quantidades

Os primeiros testes com a API deixaram em `mismatch` ativos cuja única diferença era o número de casas decimais. É o caso de um título que vem da posição da B3 com 2 casas e que a instituição informa com 8, ou de uma quantidade arredondada ou cortada pela instituição. Os alertas ficavam abertos para sempre, e a renda fixa bancária ficava sem valor declarado. A correção é a regra da [seção 2.14 da especificação](fase-9-open-finance.md#214-precisão-das-quantidades), com o Open Finance prevalecendo sobre a B3. O número 10 fica com a correção do importador, feita em paralelo.

| Parte | O que mudou |
|---|---|
| Domínio | `precision_match`, `institution_is_finer` e `reconcile_with`, com `QuantityComparison`. `reconcile` continua exata, para a fase 8 |
| Conferência | `AccountReading::reconcile` usa a precisão só para `pluggy_sync`. `wallet_sync` e `coinbase_sync` seguem exatas |
| Validação de lote | A posição declarada de um lote `pluggy_api` casa também pela precisão, sem `position_mismatch` por arredondamento |
| Rotina | Passo 10: com a instituição mais precisa, um `adjustment` só de quantidade, no lote da rotina em conferência ou num lote só de ajustes, com a posição declarada. O resumo do item ganha `precision_adjustments` e `adjustment_batch_id` |
| Autor do lote | `import_batch_create` chamado por uma rotina grava `created_by = system:<rotina>`, como `import_run`. Assim o filtro de lotes descartados da seção 2.4 reconhece o lote de ajustes |

- **Testes primeiro.** Os 13 casos de `crates/pfip-domain/tests/phase9_precision.rs` e os 5 de `crates/pfip-app/tests/phase9_precision_tdd.rs` foram escritos antes do código. O primeiro vermelho foi de compilação no domínio, sem as funções, e de asserção na rotina, sem `precision_adjustments`.
- **Arquivo de teste novo.** Os testes da rotina ficam fora de `phase9_pluggy_sync_tdd.rs`, que a correção do importador também altera.
- **Dados reais.** Os testes e os documentos usam só quantidades, ISIN e CNPJ fictícios.
- **Contratos.** Nenhuma ferramenta mudou de entrada ou saída. Os fixtures `connection_list.json` e `routine_list.json` ganharam os dois campos novos do resumo, regenerados com `PFIP_UPDATE_FIXTURES=1`, e o frontend os decodifica (176 testes do Gleam passaram).
- **Suíte.** `cargo test --workspace --no-fail-fast`: 1.054 testes passaram, incluindo os 22 de `phase9_pluggy_sync_tdd.rs` e os 17 de `phase8_wallet.rs`, sem mudança. Quatro testes de cópia de segurança e restauração da CLI falharam porque o serviço PFIP estava em execução na mesma máquina, na porta padrão, e a restauração offline se recusa a rodar. A falha não depende desta mudança.
- **Verificações estáticas:** `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` e `make check-docs` (0 links quebrados) passaram.
