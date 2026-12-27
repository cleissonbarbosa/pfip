# Relatório de Evidências TDD — Fase 8: Conexões automáticas (PFIP)

**Data:** 2026-12-10  
**Especificação:** [fase-8-conexoes-automaticas.md](fase-8-conexoes-automaticas.md)  
**Decisão de arquitetura:** [ADR 0018](../../adr/0018-conexoes-so-de-leitura-em-crate-proprio.md)  
**Branch ativa:** `main`  
**Runners:** Cargo / Rust (`rustc 1.100.0`, edition `2024`, MSRV `1.89`, conferida também com 1.92; cobertura `cargo +nightly llvm-cov`) + Gleam `1.19.2` (alvo JavaScript sobre Node `v20.19.6`).

---

## 1. Entregas da Fase 8

O escopo decidido com o usuário em 2026-12-10: blockchain e Coinbase com código, Open Finance só como avaliação escrita ([seção 2.14 da especificação](fase-8-conexoes-automaticas.md#214-open-finance-avaliação)).

| Estágio | Resumo | Evidência |
|---|---|---|
| `pfip-connect` (crate novo) | Leitores de saldo por família, atrás da porta `ChainReader`: EVM (`eth_getBalance`, `balanceOf`, `decimals`), Solana (`getBalance` e os dois programas de tokens) e Bitcoin (mempool.space); conversão exata de unidades, com `out_of_range` acima de `rust_decimal`; orçamento por provedor; cliente da Coinbase com JWT ES256, conferência de permissões e paginação; adaptador da porta de conexões de `pfip-app`. `#![deny(clippy::float_arithmetic)]` | `cargo test -p pfip-connect`: **92/92** |
| `pfip-domain` | Rede e validação de endereço (EIP-55, Bech32, Bech32m, Base58Check, Solana), `reconcile` com as seis situações, alertas `wallet_mismatch` e `batch_review`, assunto `import_batch`, taxa de rede em quantidade no reprocessamento | `cargo test -p pfip-domain`: **238/238** |
| `pfip-tax` | Motivo de revisão `crypto_fee_in_kind`, que aponta a Q-82 | `cargo test -p pfip-tax`: **75/75** |
| Migração `0010` | Tabela `wallet_reading`, de origem; `connection_data` em `document.kind`; os dois tipos de alerta e o assunto `import_batch`, com o índice único de `alert` recriado (FDB-18); rotinas `coinbase_sync` e `wallet_sync`; reconstrução dos derivados | `cargo test -p pfip-store`: **83/83** |
| `pfip-ingest` | Importador `coinbase_api` (`pfip.coinbase_api.v1`), com a troca pareada pela perna que sai (Q-56), posições declaradas e as mesmas chaves de duplicata do CSV | `cargo test -p pfip-ingest`: **78/78** |
| `pfip-app` | Porta `ConnectionPort`, preparação assíncrona das leituras, validação de `external_refs.wallet`, `external_refs.coinbase` e `identifiers.chains`, as rotinas `run_wallet_sync` e `run_coinbase_sync` e as capacidades `wallet_balance_get` e `connection_list` (83 no total, 55 por HTTP) | `cargo test -p pfip-app`: **150/150** |
| `pfip-scheduler` | `coinbase_sync` (`daily 20:05`) e `wallet_sync` (`daily 20:10`) | `cargo test -p pfip-scheduler`: **19/19** |
| `pfip-mcp` | Catálogo de 83 ferramentas no retrato `insta` da fase 8; `onboarding` pede o endereço por rede e os contratos; `monthly_close` confere `wallet_mismatch` e `batch_review` | `cargo test -p pfip-mcp`: **27/27** |
| `pfip-http` | As 2 leituras novas, OpenAPI, área SSE `connections`, fixtures `wallet_balance_get.json` e `connection_list.json` (44 no total), `alert_list.json` e `routine_list.json` regerados | `cargo test -p pfip-http`: **26/26** |
| `pfip-cli` | `pfip connect coinbase [--remove]`, `pfip connect status [--json]`, `pfip secret set alchemy`, `[connections.rpc]` com recusa de URL com credencial, linhas novas no `doctor`, conexões ligadas em `serve` e em `routine run` | `cargo test -p pfip-cli`: **45/45** em rede isolada (seção 5) |
| Carteira de demonstração | Carteira com um endereço fictício em Ethereum e Arbitrum, ETH nas duas e um token, com uma leitura que diverge; conta da Coinbase conectada com um lote da rotina em conferência. As leituras e o lote saem das rotinas de verdade, sobre fontes sintéticas | `pfip dev seed` num `PFIP_HOME` isolado (seção 6) |
| `web/` | Bloco **Conferência na rede** no detalhe da conta, com **Ler agora** e modo discreto; bloco **Conexões** em Sistema; origem da rotina nas Importações; os dois alertas em Alertas, com filtro e links; recarga pela área `connections`; menu com 16 itens | `gleam test`: **164/164** |

Total Rust: **890** de **890** passando em rede isolada. Na rede da máquina, com o serviço do usuário no ar, 4 testes de restauração falham (seção 5, defeito 8).

---

## 2. Tabela de Garantias Verificadas

| # | O que é garantido | Suíte | Tipo | Resultado | Comando |
|---|---|---|---|---|---|
| 1 | Conversão com 18, 9, 8 e 6 casas, zero, um wei, 2^96 − 1 e um acima (`out_of_range`), ida e volta (propriedade); JWT com cabeçalho, declarações, `uri` e validade de 120 segundos contra uma chave P-256 gerada no teste; chave Ed25519 e P-256 fora de SEC 1 ou PKCS#8 recusadas; saldo nativo e de token em cada família contra servidor local, os dois programas de tokens da Solana, Bitcoin pelas saídas confirmadas, rede fora do ar, 429 com `Retry-After` sem esperar, resposta malformada, orçamento esgotado; permissões só de leitura aceitas e com negociar ou transferir recusadas; paginação por `next_uri` e página repetida recusada; endereço e chave fora de mensagem, `Debug` e registro de execução | `pfip-connect` (`units`, `jwt`, `chain_readers`, `chain_privacy`, `coinbase_client`, `adapter`) | unit + property + integration | **PASS (92/92)** | `cargo test -p pfip-connect` |
| 2 | Endereço EVM com e sem EIP-55, Bech32 e Bech32m (vetores dos BIPs 173 e 350), Base58Check P2PKH e P2SH, dígito errado e rede de teste recusados, Solana com 31 e 32 bytes; conferência nas seis situações, ETH em três redes, tolerância zero e diferente de zero, soma que estoura; a conferência não depende da ordem das leituras e a soma por rede é a quantidade na rede (propriedades); ciclo do `wallet_mismatch` e do `batch_review`; taxa em quantidade com custo proporcional, preço médio igual, sem resultado, taxa maior que a posição recusada, taxa antiga em ação ignorada (propriedade) | `pfip-domain` (`chain::address`, `phase8_wallet`, `phase8_wallet_alerts`, `phase8_fee_in_kind`) | unit + property | **PASS (238/238)** | `cargo test -p pfip-domain` |
| 3 | Mês com taxa em quantidade "a conferir", no Brasil e no exterior, um motivo por período com todos os lançamentos, sem entrar em vendas nem resultado | `pfip-tax` (`phase8_fee_in_kind`) | unit | **PASS (75/75)** | `cargo test -p pfip-tax` |
| 4 | Migração `0010` com os índices de `document` e `alert` iguais antes e depois (FDB-18); `wallet_reading` gravada na transação de quem chama, quantidade negativa recusada, última leitura por conta, ativo e rede; exportação lógica das 43 tabelas | `pfip-store` (`phase8_store_integration` e as anteriores) | integration | **PASS (83/83)** | `cargo test -p pfip-store` |
| 5 | Cada linha da tabela da seção 2.10, troca pareada pela perna que sai, troca com perna em moeda, situações não concluídas, número JSON recusado, `created_at` com fuso, posições declaradas somando `wallet` e `vault`; a mesma compra pelo CSV e pela API pega por `external_id` e, sem ele, pelo `fingerprint` | `pfip-ingest` (`coinbase_api`, `importers_tdd`) | unit + integration | **PASS (78/78)** | `cargo test -p pfip-ingest` |
| 6 | 83 capacidades, 55 por HTTP, as duas leituras novas em todos os perfis; validação de endereço EVM, Bitcoin e Solana, da marca da Coinbase e de `identifiers.chains` no cadastro, com o campo do item e sem repetir o endereço; `wallet_sync` pulada sem carteira e sem provedor, com sucesso, falha parcial e falha total, uso do orçamento, posição na data da leitura em São Paulo, dois endereços na mesma rede; `wallet_mismatch` aberto, mantido em `unreadable` e fechado; `coinbase_sync` pulada, recusa da chave que negocia, erro sem documento, `batch_review` aberto e fechado ao confirmar e ao descartar, desfazer o descarte o reabre, confirmação automática com validação limpa, só com linhas ignoradas e recusada com um aviso, desfazer a confirmação automática, transação conhecida, vista, pendente que volta, importação que falhou refeita, lote descartado que não volta; `wallet_balance_get` gravado e ao vivo, com a mesma base da rotina, sem gravar e sem endereço; `connection_list` só com presença | `pfip-app` (`phase8_connections_tdd`, `phase8_coinbase_sync_tdd` e as anteriores) | integration | **PASS (150/150)** | `cargo test -p pfip-app` |
| 7 | Agenda com as duas rotinas novas e o despacho | `pfip-scheduler` | integration | **PASS (19/19)** | `cargo test -p pfip-scheduler` |
| 8 | Princípio 1 (83 capacidades == 83 ferramentas MCP == fases 0 a 8 de `docs/ia/ferramentas.md`), retrato `insta` da fase 8, prompts `onboarding` e `monthly_close` | `pfip-mcp` | compliance + E2E | **PASS (27/27)** | `cargo test -p pfip-mcp` |
| 9 | API com as 2 leituras, OpenAPI e 44 fixtures; `refresh` pelo dashboard não grava leitura nem alerta; `connection_list` sem endereço | `pfip-http` | integration + E2E | **PASS (26/26)** | `cargo test -p pfip-http` |
| 10 | `pfip connect coinbase` contra um servidor local: chave só de leitura guardada, com permissão de negociar recusada sem gravar nada; `--remove`; `connect status`; `secret set alchemy` e recusa dos nomes da Coinbase; `[connections.rpc]` aceita e recusada sem repetir a URL; erro de configuração sem o texto da linha; `doctor`; semente da demonstração com as leituras, o alerta e o lote da rotina | `pfip-cli` | E2E + unit | **PASS (45/45)** em rede isolada | `cargo test -p pfip-cli` |
| 11 | Importadores de cotação e Telegram, sem mudança nesta fase | `pfip-market`, `pfip-notify` | unit + integration | **PASS (32/32, 25/25)** | `cargo test -p <crate>` |
| 12 | Decodificação dos 44 fixtures, com os dois novos e os casos sem leitura, ilegível, chave sem conta e rede sem provedor; bloco de conferência com tabela, abertura por rede, pedido para a IA, modo discreto, **Ler agora** em andamento, ao vivo, de volta à gravada e com falha, recarga pelo SSE; lotes da rotina; bloco oculto sem conexão; Conexões em Sistema configurada, não configurada, vazia e com falha; rótulos, filtro e links dos alertas; cabeçalho do lote da rotina | `web/` (`api_decoding_test`, `pages_simulation_test` e os anteriores) | unit + contract + UI sim | **PASS (164/164)** | `cd web && gleam test` |

**Nenhum teste chama a rede de verdade.** A suíte inteira rodou num espaço de rede isolado (`unshare -rn`), só com o endereço local, onde uma chamada a um servidor externo falha. Passaram todos.

---

## 3. Conferência à mão

| Caso | Cálculo | Resultado |
|---|---|---|
| Um wei, 18 casas | 1 ÷ 10^18 | **0,000000000000000001** |
| Maior inteiro que cabe | 2^96 − 1 = 79.228.162.514.264.337.593.543.950.335, com 0 e 18 casas; um a mais | Aceito nas duas escalas; **`out_of_range`** acima |
| Bitcoin pelas saídas confirmadas | 250.000.000 − 100.000.000 satoshis; o que está no *mempool* não conta | **1,50000000** BTC |
| ETH em três redes contra 1,2491 no registro | 1 + 0,25 + 0,0005 = 1,2505; 1,2505 − 1,2491 | Diferença **0,0014**, `mismatch` com tolerância zero |
| Taxa de rede em quantidade | 2 ETH a 10.000,00; taxa de 0,01 ETH; custo 20.000,00 × 1,99 ÷ 2 | **1,99** ETH, custo **19.900,00**, preço médio **10.000,00**, sem resultado |
| Troca pareada da Coinbase | A perna que sai vale 15.500,00 e a que chega 15.400,00 (Q-56) | As duas linhas com **15.500,00** |
| Posição na data da leitura | Leitura às 01:30 UTC de 08/12, ainda 07/12 em São Paulo; 1,5 + 0,5 até 07/12; o lançamento de 1 em 08/12 fica de fora | Registro **2**, na rede 2, `match` |
| Carteira de demonstração | ETHD 0,8 + 0,0907345678 = 0,8907345678 na rede contra 0,8912345678 no registro | Diferença **−0,0005**, `wallet_mismatch` aberto; USDDEMO 200 contra 200, `match` |

---

## 4. Ordem dos testes

- **Antes do código:**
  - os casos de conversão de unidades e de endereço, com os vetores publicados dos BIPs 173 e 350 e do EIP-55;
  - a conferência, com as seis situações e as propriedades;
  - a taxa em quantidade, no reprocessamento e no imposto;
  - o JWT da Coinbase, contra uma chave gerada no teste.

  O primeiro vermelho foi de compilação: as funções ainda não existiam.
- **Junto com o código:**
  - os leitores e o cliente da Coinbase, contra servidores locais com respostas sintéticas;
  - o importador `coinbase_api`, com uma linha da tabela da seção 2.10 por teste;
  - as rotinas, com uma porta de conexões falsa.
- **Na verificação:** dois testes de `pfip-app` foram escritos depois do código, e passaram contra ele sem mudá-lo:
  - o cadastro de uma carteira com endereços Bitcoin e Solana, que só tinha teste dentro de `pfip-domain`;
  - a posição na data da leitura, com um lançamento no mesmo dia e outro no dia seguinte. Era um critério da seção 5 sem teste.

---

## 5. Defeitos encontrados na verificação

1. **Importação que falha depois de gravar o documento.** As transações do documento passavam por "já vistas" e não voltavam mais. Agora o filtro de "vista" vale só para transação que não gera lançamento. A que gera lançamento só é tirada pelo `external_id`, e a execução seguinte refaz a importação. Há teste.
2. **Lote descartado que voltava.** As transações de um lote da rotina descartado voltavam a cada execução, e, sem lançamento confirmado na conta, para sempre. Agora as linhas de lote descartado criado por `system:coinbase_sync` contam como conhecidas, e desfazer o descarte traz o lote de volta. Há teste, inclusive sem lançamento confirmado.
3. **Tela e rotina com bases diferentes.** Com um lote da rotina em conferência, a rotina comparava a Coinbase com a posição depois do lote, e a tela com o registro: a tela mostrava `not_in_ledger` sem alerta. Uma função só passou a dar a base às duas. O fixture `wallet_balance_get.json` foi regerado, e a descrição da ferramenta diz a base.
4. **`wallet_sync` falhando todo dia sem provedor.** Sem provedor para nenhuma rede, a rotina falhava com `not_supported` e abriria `routine_failed` diariamente. Agora termina pulada, como `coinbase_sync` sem chave, com o comando para configurar.
5. **Formato da configuração de permissões em dois lugares.** `pfip connect coinbase` e `coinbase_sync` gravavam `coinbase_key_permissions` cada um por si. Passou a haver um só escritor e um só leitor, em `pfip-app`.
6. **Erro do arquivo de configuração repetia a linha.** O erro de leitura do TOML mostrava o texto da linha, que podia conter uma chave colada por engano. Agora mostra linha, coluna e a mensagem, com os valores entre aspas trocados por `…`.
7. **Situação do lote sem rótulo no dashboard.** Na conferência no navegador, o resumo da rotina mostrava `Situação do lote: validated`. Passou a usar o rótulo da situação, com teste.
8. **Testes de restauração presos ao serviço.** Com um serviço PFIP no ar em `127.0.0.1:7341`, 4 testes de restauração falham: 3 em `cli_integration` e `restore_restore_point_backup_token_and_mcp_error_paths`. A restauração confere se o serviço está parado antes de olhar o arquivo, e os testes usam a porta padrão. É o defeito 6 da [fase 7](fase-7-impostos.tdd.md#5-defeitos-encontrados-na-verificação), sem mudança nesta fase. Em rede isolada, onde a porta fica livre, os 4 passam. **Corrigido em 2026-12-26:** os comandos reconhecem o serviço pelo bloqueio no próprio diretório, e não mais por quem responde na porta. Ver [Um serviço por diretório](../../arquitetura/operacao.md#um-serviço-por-diretório).
9. **Leitura da chave da Coinbase sem fim.** Num teste com a API, depois do commit da fase, `pfip connect coinbase` ficou esperando depois de a chave ser colada. A leitura só terminava numa linha `-----END` ou no fim da entrada, e uma chave que não é PEM, como o segredo Ed25519 em base64 que a Coinbase cria por padrão, nunca traz essa linha. Agora uma primeira linha que não começa por `-----BEGIN` é a chave inteira, que segue para a verificação e é recusada com a mensagem que pede ECDSA. O eco passou a ser desligado só durante a chave privada, e o nome aparece na tela. Teste em `the_key_is_read_from_stdin_in_both_pem_layouts`; conferido também num pseudoterminal, sem fechar a entrada.

---

## 6. Cobertura e Verificações Estáticas

- **`cargo +nightly llvm-cov --workspace --summary-only --ignore-run-fail`**, em rede isolada: **84,79% linhas** (`46.132 / 54.409`, meta `>= 80%` atingida), **81,72% regiões** e **80,10% funções**.
  - **Arquivos novos:**
    - `pfip-connect`: `coinbase/credentials.rs`, `coinbase/jwt.rs` e `coinbase/snapshot.rs` 100%; `chain/evm.rs` 93,33%; `chain/bitcoin.rs` 90,00%; `coinbase/client.rs` 89,05%; `units.rs` 86,96%; `chain/mod.rs` 84,81%; `chain/solana.rs` 81,08%; `chain/rpc.rs` 79,70%; `http.rs` 79,41%; `adapter.rs` 68,66%; `coinbase/error.rs` 64,29%.
    - Domínio: `wallet.rs` 89,68%; `chain/address.rs` 86,36%.
    - Aplicação: `connections.rs` 93,98%; `capabilities/connections.rs` 93,11%.
    - Outros: `importers/coinbase_api.rs` 93,28%; `commands/connect.rs` 74,53%.
- **Limite da medição.** Com a disposição dos binários de teste desta versão do Cargo, o `cargo-llvm-cov` 0.6.23 não encontra os executáveis dos testes de unidade de cada crate (`#[cfg(test)]`). Mede só o que os testes exercitam pela biblioteca compilada sem `cfg(test)`, e código coberto apenas por testes de unidade aparece descoberto. `chain/address.rs` aparecia com 65,91% antes do teste de cadastro Bitcoin e Solana em `pfip-app`, embora os 13 testes de unidade dele rodassem e passassem. `adapter.rs` e `coinbase/error.rs` estão no mesmo caso. O número total é um piso.
- **`cargo fmt --all -- --check` e `cd web && gleam format --check src test`:** **PASS**.
- **`cargo clippy --workspace --all-targets -- -D warnings`:** **PASS**. `pfip-connect` e `pfip-domain` negam aritmética de ponto flutuante.
- **`cargo audit`:** **PASS** (0 vulnerabilidades em 410 dependências). Os 3 avisos de versão retirada (`serde`, `serde_core` e `serde_derive` 1.0.229) já existiam antes desta fase.
- **`make check-docs`:** **PASS** (`Links quebrados: 0 | Segredos/CPF: 0`). A especificação descreve formatos de chave em palavras, porque o cabeçalho PEM literal dispara a verificação de segredos.
- **`make web-build`:** **PASS** (bundle de 0,68 MB, `node --check` sem erro).
- **Conferência no navegador:** o serviço rodou com a carteira de demonstração num `PFIP_HOME` isolado, na porta 7392, sem provedores de cotação.
  - **Carteira (conta 8):** o ETHD apareceu como "Diverge" e o USDDEMO como "Confere". O ETHD abriu Arbitrum e Ethereum com o bloco, e a tela sugeriu "Explique a diferença de ETHD na Carteira Autocustódia Demo Principal".
  - **Modo discreto:** escondeu as três colunas de quantidade.
  - **Ler agora:** sem chave de provedor, mostrou "Leitura feita agora, sem gravar", com cada rede em "Sem leitura" e o motivo.
  - **Coinbase (conta 7):** o bloco listou o lote da rotina.
  - **Importações:** o lote mostrou "Criado pela rotina coinbase_sync".
  - **Alertas:** os dois tipos novos levaram à conta e ao lote.
  - **Sistema:** o bloco Conexões mostrou as duas conexões como "Não configurada", com os comandos.
  - **Console:** sem erros.
  - **Não visto ao vivo:** o evento `connections`, porque sem provedor a rotina é pulada e não grava. O teste de simulação cobre a recarga.

---

## 7. FerrousDB na Fase 8

Nenhuma limitação nova.

- **FDB-18:** a migração `0010` muda `alert.kind` e `alert.subject_kind` com `MODIFY COLUMN` e recria o índice único `idx_alert_live_group` logo depois, pelo contorno já registrado ([#9](https://github.com/cleissonbarbosa/FerrousDB/issues/9)).
- **`UNIQUE` de coluna:** o de `document.sha256` é uma restrição de coluna, e não um índice. O `MODIFY COLUMN` não o afeta, e o teste da migração compara a lista de índices antes e depois.
- **Janela:** `ROW_NUMBER() OVER (PARTITION BY …)` numa subconsulta em `FROM` funciona e dá a última leitura por conta, ativo e rede.

---

## 8. Observações e pendências

- **Critérios de saída de [fases.md](../fases.md):** o saldo de uma carteira conferido automaticamente com as posições, e um lote criado por rotina a partir de uma conexão. Precisam ser demonstrados pelo usuário com o banco real, com uma chave do Alchemy (`pfip secret set alchemy`) e uma chave da Coinbase só de leitura (`pfip connect coinbase`).
- **A confirmar com chamada real:** os nomes das redes nas URLs do Alchemy e a cobertura do plano gratuito em cada rede (seção 2.15 da especificação).
- **Questão aberta:** Q-82, o tratamento da taxa de rede paga no próprio criptoativo. O mês sai "a conferir" até ela ser respondida.
- **Consumo de `refresh` fora do orçamento gravado.** A leitura ao vivo não escreve, e por isso não soma em `market_usage`. Cada clique em **Ler agora** gasta poucas unidades, longe do teto.
- **Lotes da rotina no bloco da conta.** `import_batch_list` não filtra pelo autor. Um lote da rotina mais antigo que os 50 primeiros da conta só aparece em Importações.
- **Grupos de ferramentas.** [servidor-mcp.md](../../ia/servidor-mcp.md#grupos-de-ferramentas) diz que a configuração permite habilitar grupos, e o grupo `connections` entrou na tabela. Nenhuma fase implementou essa configuração: hoje os grupos aparecem só como etiquetas no OpenAPI. A divergência é anterior a esta fase.
- **Rótulo de rotina.** Sistema mostra `risk_check` sem nome em português. A falta é anterior a esta fase.

---

## 9. Correções dos primeiros testes (2026-12-10)

Os primeiros testes com a API da Coinbase mostraram quatro lacunas. As decisões estão na [seção 2.16 da especificação](fase-8-conexoes-automaticas.md#216-correções-dos-primeiros-testes). Os documentos mudaram antes do código.

### 9.1 Testes novos

| Lacuna | Teste | O que prova |
|---|---|---|
| `interest` e `incentives_rewards_payout` | `pfip-ingest/tests/coinbase_api.rs::interest_and_incentives_payout_in_crypto_become_reward` | Os dois tipos viram `reward` em criptoativo e em stablecoin, com o preço do valor nativo. Numa conta em moeda, a linha fica não interpretada. |
| Ativo novo sem cotação | `coinbase_api.rs::adapter_fills_the_coingecko_id_of_known_codes_only` | Um código conhecido recebe o identificador (`btc` → `bitcoin`, `USDC` → `usd-coin`), e um desconhecido fica sem ele. |
| | `phase8_coinbase_sync_tdd.rs::new_asset_of_a_known_code_gets_the_coingecko_id_and_is_committed_automatically` | SOL entra com `solana`, sem aviso, e o lote é confirmado sozinho. |
| | `phase8_coinbase_sync_tdd.rs::new_asset_without_coingecko_id_warns_and_blocks_the_automatic_commit` | Código desconhecido gera `missing_coingecko_id`, que segura a confirmação automática. O aviso some quando `import_batch_add_entries` traz o identificador. |
| PTAX antiga | `phase8_coinbase_sync_tdd.rs::dollar_entry_without_ptax_is_blocked_with_the_price_refresh_call` | O bloqueio `missing_fx_rate` de uma linha em dólar pede `price_refresh` com `fx_from` sete dias antes. |
| | `phase8_fx_from_tdd.rs::fx_from_reaches_the_market_port_and_turns_the_ptax_on` | `fx_from` chega à porta de mercado e liga a PTAX mesmo com `only_crypto`. |
| | `phase8_fx_from_tdd.rs::fx_from_after_as_of_or_without_the_ptax_is_refused` | `fx_from` depois de `as_of`, ou com `include_fx` falso, dá `validation_failed` no campo `fx_from`. |
| | `phase8_fx_from_tdd.rs::fx_from_simulates_without_saving_saves_with_audit_and_respects_the_profile` | Os critérios de simulação, auditoria e perfil de [qualidade.md](../../arquitetura/qualidade.md) valem para a PTAX antiga. `dry_run` conta a taxa sem gravar e sem registro de auditoria. A execução grava a taxa de 2026-03-02 com registro de auditoria. O token `read_only` é recusado. |
| | `pfip-market/tests/market_clients.rs::market_refresh_adapter_asks_the_ptax_from_fx_from` | A consulta da PTAX começa em `fx_from`. Um `fx_from` mais recente que a janela padrão não a encurta. |
| `connection_list` | `phase8_connections_tdd.rs::connection_list_shows_the_configured_wallet_without_account` | Com provedor configurado e sem carteira cadastrada, a carteira aparece uma vez, com `account_id` nulo e as oito redes. Só com `mempool_space`, não aparece. |
| | `cli_units.rs::status_shows_the_wallet_configured_without_an_account` | `pfip connect status` diz que falta a conta `crypto_wallet`. |
| | `web/test/pages_simulation_test.gleam::phase8_system_connections_block_test` | O bloco Conexões mostra "Provedor configurado, sem carteira cadastrada". |

Três testes antigos mudaram de expectativa por causa da lacuna 4. São eles o de permissões em `phase8_coinbase_sync_tdd.rs`, que agora acha a Coinbase pelo tipo, o do `doctor` em `cli_units.rs` e o de `pfip connect status` em `cli_integration.rs`. O ambiente desses testes tem a chave do Alchemy, e a carteira sem conta passou a aparecer.

### 9.2 Conferência à mão

- **Preço da recompensa:** valor nativo dividido pela quantidade.
  - BTCD: 50,00 BRL / 0,0001 = 500.000.
  - USDDEMO: 14,50 BRL / 2,5 = 5,8.
  - SOLD: 0,30 USD / 0,002 = 150.
- **Dica da PTAX:** a linha é de 2026-03-02, e sete dias antes é 2026-02-23.
- **Janela da PTAX:** com `as_of` 2026-12-07, a janela padrão começa em 2026-11-27.
  - Com `fx_from` 2025-03-01, a consulta vai de 03-01-2025 a 12-07-2026.
  - Com um `fx_from` mais recente que 2026-11-27, continua em 11-27-2026.

### 9.3 Contratos regerados

- **Catálogo MCP** (`mcp_compliance__phase8_mcp_tool_catalog.snap`):
  - `price_refresh` ganhou o campo `fx_from` e a descrição nova.
  - `connection_list` mudou o texto de `account_id` e `networks`.
- **OpenAPI** (`http_api__openapi_spec_snapshot.snap`): os mesmos dois textos de `connection_list`.
- **Fixture `connection_list.json`:** regerado com `PFIP_UPDATE_FIXTURES=1`, sem diferença. A carteira de demonstração tem conta `crypto_wallet`, e por isso a entrada sem conta não aparece.

### 9.4 Verificações

- **`cargo test --workspace --no-fail-fast`:** **1031 passam e 4 falham**, já sobre o código da fase 9.
  - As 4 falhas são os testes de restauração do [defeito 8](#5-defeitos-encontrados-na-verificação), presos a um serviço PFIP em `127.0.0.1:7341`.
  - Numa rede isolada (`unshare -rn`), `cli_integration` (20) e `cli_units` (29) passam inteiros.
- **`cargo clippy --workspace --all-targets -- -D warnings`** e **`cargo fmt --all -- --check`:** **PASS**.
- **`cd web && gleam test`:** **PASS** (173 testes).
- **`make check-docs`:** **PASS** (`Links quebrados: 0 | Segredos/CPF: 0`).
- **Identificadores da CoinGecko:** os 19 códigos da tabela de [dados-de-mercado.md](../../integracoes/dados-de-mercado.md) foram conferidos na API pública em 2026-12-10.

### 9.5 Observação

`missing_fx_rate` só aparece quando não há nenhuma PTAX até a data da linha. A taxa vem da data exata, do dia útil anterior ou, por fim, da última PTAX antes da data, por mais antiga que seja. Uma linha em dólar com a PTAX de meses atrás não é bloqueada e não gera aviso. O comportamento é anterior a estas correções e não foi mudado.
