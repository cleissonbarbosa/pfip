# Especificação — Fase 8: Conexões automáticas

**Situação:** aprovada pelo usuário em 2026-12-10, com todas as propostas da [seção 4](#4-decisões-pedidas-ao-usuário). Construída em 2026-12-10, com a avaliação pendente: evidências em [fase-8-conexoes-automaticas.tdd.md](fase-8-conexoes-automaticas.tdd.md). As decisões tomadas durante a implementação estão na [seção 2.15](#215-decisões-da-implementação). Corrigida em 2026-12-10, depois dos primeiros testes com a API da Coinbase, com as decisões da [seção 2.16](#216-correções-dos-primeiros-testes).  
**Roteiro:** [fases.md](../fases.md#fase-8-conexões-automáticas)  
**Leia antes:** [integracoes/visao-geral.md](../../integracoes/visao-geral.md), [integracoes/dados-de-mercado.md](../../integracoes/dados-de-mercado.md#saldos-em-blockchain-fase-8), [integracoes/importacao.md](../../integracoes/importacao.md), [dominio/contas-e-instituicoes.md](../../dominio/contas-e-instituicoes.md), [dominio/lancamentos.md](../../dominio/lancamentos.md), [arquitetura/seguranca.md](../../arquitetura/seguranca.md), [ia/rotinas.md](../../ia/rotinas.md)

> As fases 0 a 7 estão construídas, com a avaliação pendente. A regra de [fases.md](../fases.md) pede os critérios de saída da fase anterior antes de começar a seguinte. A fase 8 começa assim por pedido do usuário, em 2026-12-10, e a avaliação das anteriores continua pendente.

> **Só leitura.** Nenhuma conexão desta fase movimenta dinheiro, assina transação ou envia ordem. A carteira é lida pelo endereço público. A chave da Coinbase precisa ter só a permissão de leitura, e uma chave com mais permissões é recusada ([ADR 0008](../../adr/0008-ia-escreve-sem-movimentar-dinheiro.md)).

> **Fatos externos verificados em 2026-12-10**, nas fontes citadas em cada seção. O que só se achou em fonte secundária, ou não se achou, está dito, e a [seção 4](#pontos-sem-confirmação) diz como a fase trata cada caso.

---

## 1. Objetivo e escopo

Ao final da fase 8, o saldo da carteira de autocustódia é lido da rede todos os dias e conferido com as posições. Uma diferença vira alerta. As operações da Coinbase chegam sozinhas, por uma rotina, num lote em conferência, sem que a pessoa exporte o CSV.

O roteiro lista três conexões independentes. Esta fase constrói duas:

| Conexão | Nesta fase |
|---|---|
| Blockchain | Construída: leitura de saldos, rotina `wallet_sync`, ferramenta `wallet_balance_get`, alerta `wallet_mismatch` |
| Coinbase | Construída: leitura por chave só de leitura, rotina `coinbase_sync`, importador `coinbase_api` |
| Open Finance | Só a avaliação, sem código (seção 2.14) |

### Componentes novos

1. **Crate `pfip-connect`**, novo ([ADR 0018](../../adr/0018-conexoes-so-de-leitura-em-crate-proprio.md)). Os clientes das conexões ficam separados das fontes de mercado porque enviam dados que identificam o usuário: o endereço da carteira e a chave da conta. `pfip-market` envia só o código do ativo.
   - `chain`: leitores de saldo por família de rede, atrás da porta `ChainReader`: `evm`, `bitcoin` e `solana` (seção 2.3).
   - `coinbase`: cliente da API, com a assinatura de cada chamada, a verificação das permissões da chave, as contas e as transações (seções 2.8 e 2.9).
   - Sem `f64`/`f32`, com as mesmas regras do `clippy` de `pfip-domain`.
2. **Importador `coinbase_api`** (`pfip-ingest`): transforma o JSON lido da API em lançamentos e posições declaradas, com as regras do `coinbase_csv` (seção 2.10).
3. **Domínio (`pfip-domain`):**
   - `wallet.rs`: a conferência entre o saldo lido e a posição (seção 2.4), código puro.
   - `alert.rs`: tipos de alerta `wallet_mismatch` e `batch_review`.
   - `position.rs`: a taxa de rede paga no próprio ativo reduz a quantidade (seção 2.5).
4. **Imposto (`pfip-tax`):** o motivo de revisão `crypto_fee_in_kind` (seção 2.5).
5. **Migração `migrations/0010_phase8_connections.sql`** (`CURRENT_SCHEMA_VERSION = 10`):
   - Tabela `wallet_reading`, de origem, como as cotações (seção 2.15).
   - Tipo `connection_data` no `CHECK` de `document.kind`, com o índice único de `sha256` recriado (FDB-18).
   - Tipos `wallet_mismatch` e `batch_review` no `CHECK` de `alert.kind`, com o índice único parcial recriado (FDB-18).
   - Rotinas `wallet_sync` e `coinbase_sync`.
   - Exportação lógica com 43 tabelas.
6. **2 ferramentas MCP novas (total: 83), no grupo novo `connections`** de [servidor-mcp.md](../../ia/servidor-mcp.md#grupos-de-ferramentas):
   - `wallet_balance_get` (leitura), já no catálogo.
   - `connection_list` (leitura), que não estava no catálogo (seção 4).
7. **Rotinas `wallet_sync` e `coinbase_sync`** (`pfip-scheduler`).
8. **Linha de comando:** `pfip connect coinbase`, que verifica as permissões antes de guardar a chave; `pfip connect status`; o segredo `alchemy` em `pfip secret set` (seção 3.3).
9. **API HTTP (`pfip-http`):** as 2 leituras em `POST /api/v1/call/*` (55 no total), com 2 fixtures novos (44 no total). Área SSE `connections`.
10. **Dashboard (`web/`):** bloco **Conferência na rede** no detalhe de uma conta conectada, em Contas; bloco **Conexões** em Sistema. Sem tela nova; o menu continua com 16 itens.
11. **Carteira de demonstração:** uma carteira com endereços fictícios e uma leitura gravada com uma diferença, e uma conta da Coinbase com um lote criado pela rotina a partir de um JSON sintético (seção 5).

### Fora do escopo

- Código de Open Finance. A fase entrega só a avaliação (seção 2.14).
- Transformar transações da rede em lançamentos. A natureza de uma transferência não está na blockchain; a IA registra as entradas e saídas com a pessoa ([dados-de-mercado.md](../../integracoes/dados-de-mercado.md#saldos-em-blockchain-fase-8)).
- Descobrir tokens não cadastrados. Só os ativos com contrato cadastrado na rede são lidos. Isso deixa de fora, de propósito, os tokens enviados sem pedido, comuns em carteiras públicas. Com JSON-RPC padrão, descobrir tokens nem é possível; exige um serviço de indexação ([Etherscan](https://docs.etherscan.io/api-reference/endpoint/addresstokenbalance) cobra por isso).
- DeFi, staking em contrato, pools de liquidez e NFTs ([01-visao.md](../../01-visao.md)).
- Chave pública estendida de Bitcoin (`xpub`) e derivação de endereços. Só os endereços cadastrados são lidos (seção 4).
- As carteiras de autocustódia que a Coinbase mostra junto das contas dela. A leitura não as pede (seção 2.9).
- Escrever qualquer coisa na Coinbase.
- Mais de uma chave da Coinbase por ambiente.
- Confirmação automática de lote criado pela IA. Ela vale só para lote criado por rotina de conexão (seção 2.11).
- Cotação a partir da rede. O preço continua vindo do CoinGecko.

---

## 2. Regras

### 2.1 Cadastro da carteira

O endereço público fica em `account.external_refs.wallet`, campo que [banco-de-dados.md](../../arquitetura/banco-de-dados.md) já reserva para isso. A conta é do tipo `crypto_wallet`, no modo `ledger`.

```json
{
  "wallet": {
    "addresses": [
      { "network": "ethereum", "address": "0x0000000000000000000000000000000000000001" },
      { "network": "arbitrum", "address": "0x0000000000000000000000000000000000000001" },
      { "network": "bitcoin",  "address": "bc1q..." },
      { "network": "solana",   "address": "..." }
    ]
  }
}
```

- **Redes aceitas**, lista fechada: `ethereum`, `arbitrum`, `optimism`, `base`, `polygon`, `bnb`, `bitcoin` e `solana`. Uma rede fora da lista é recusada com `validation_failed`, e `field` aponta o item. Uma rede nova entra com o leitor e o teste dela.
- **Validação do endereço**, em `account_upsert`:
  - redes EVM: `0x` seguido de 40 dígitos hexadecimais. Com letras maiúsculas e minúsculas misturadas, confere o dígito de controle (EIP-55);
  - Bitcoin: endereço Bech32 ou Bech32m (`bc1…`) com o dígito de controle conferido, ou Base58Check (`1…`, `3…`);
  - Solana: Base58 que decodifica em 32 bytes.
- O mesmo endereço EVM serve várias redes, e cada rede é um item.
- Um endereço repetido na mesma rede é recusado.
- O endereço é guardado como foi informado. A comparação entre endereços EVM ignora maiúsculas.
- Uma rede pode ter mais de um endereço. Na carteira de Bitcoin, isso cobre o endereço de troco, se a carteira usar um (seção 4).

### 2.2 Cadastro dos ativos

O contrato de cada token por rede fica em `asset.identifiers.chains`, que [classes-de-ativos.md](../../dominio/classes-de-ativos.md) já prevê ("contrato e rede"). Um mesmo ativo pode estar em várias redes:

```json
{ "chains": { "ethereum": "native", "arbitrum": "native", "optimism": "native", "base": "native" } }
```

```json
{ "chains": { "ethereum": "0x00000000000000000000000000000000000000aa", "polygon": "0x00000000000000000000000000000000000000bb" } }
```

- `native` marca a moeda própria da rede: ETH no Ethereum e nas camadas 2 que usam ETH, BNB na BNB Chain, POL na Polygon, BTC no Bitcoin, SOL na Solana.
- Nas redes EVM, o contrato segue a validação de endereço da seção 2.1. Na Solana, o contrato é o endereço do *mint*, em Base58.
- Uma rede só aceita um `native` entre todos os ativos ativos. Um segundo é recusado com `conflict`.
- O mesmo contrato na mesma rede não pode estar em dois ativos ativos (`conflict`).
- Vale para os tipos `crypto` e `stablecoin`. Nos outros tipos, `chains` é recusado com `not_supported`.

A posição continua por conta e ativo, sem separar a rede. O ETH na Ethereum e o ETH na Arbitrum somam na mesma posição. Levar ETH de uma rede para outra dentro da mesma carteira não é lançamento; só a taxa de rede é (seção 2.5).

### 2.3 Leitura

Para cada conta de carteira ativa e cada endereço cadastrado, a leitura pega:

- o saldo da moeda nativa da rede, quando algum ativo ativo marca a rede como `native`;
- o saldo de cada token com contrato cadastrado naquela rede, em qualquer ativo ativo, tenha ou não posição na conta. Assim, um token cadastrado que chegou sem lançamento aparece como diferença.

| Família | Redes | Como lê | Provedor padrão |
|---|---|---|---|
| EVM | `ethereum`, `arbitrum`, `optimism`, `base`, `polygon`, `bnb` | JSON-RPC padrão: `eth_getBalance` para a moeda nativa; `eth_call` em `balanceOf(address)` e em `decimals()` do contrato para cada token | Alchemy |
| Solana | `solana` | JSON-RPC da Solana: `getBalance` para SOL; `getTokenAccountsByOwner` com `jsonParsed`, uma vez para o programa de tokens e outra para o Token-2022 | Alchemy |
| Bitcoin | `bitcoin` | REST: `GET /api/address/{endereço}`; saldo = `chain_stats.funded_txo_sum − chain_stats.spent_txo_sum`, só o confirmado | mempool.space |

**Provedores**, verificados em 2026-12-10:

| Provedor | Plano gratuito | Custo por chamada | Segredo |
|---|---|---|---|
| [Alchemy](https://www.alchemy.com/pricing) | 30 milhões de unidades de cálculo (CU) por mês, 300 CU por segundo, "todas as redes principais" | `eth_getBalance` 20 CU, `eth_call` 26 CU ([tabela](https://www.alchemy.com/docs/reference/compute-unit-costs)) | `alchemy` |
| [mempool.space](https://mempool.space/docs/api/rest) | Sem chave. Não publica limite; o excesso recebe HTTP 429 e pode ser bloqueado | Uma chamada por endereço | Nenhum |

- **Por que não o Etherscan**, que o documento de dados de mercado citava: o plano gratuito deixou de cobrir Base, BNB Chain e Optimism ([redes cobertas](https://docs.etherscan.io/supported-chains)); a Arbitrum divide uma cota só entre todos os usuários gratuitos e fica indisponível quando ela acaba ([mudanças](https://docs.etherscan.io/changelog/)).
- **Fonte trocável.** Os leitores falam o protocolo padrão de cada família, e não uma API própria do provedor. A configuração pode trocar a URL de qualquer rede por outra (seção 3.3), por exemplo um nó público como o [PublicNode](https://www.publicnode.com/) ou o [RPC público da Solana](https://github.com/solana-foundation/solana-com/blob/main/apps/docs/content/docs/en/references/clusters.mdx) (100 pedidos a cada 10 segundos por IP, "não indicado para produção"). URL com chave nunca vai para a configuração: a do Alchemy é montada a partir do segredo, na hora da chamada.
- **A conferir na implementação:** se cada uma das sete redes do Alchemy está no plano gratuito, uma a uma, com uma chamada real. A que não estiver usa uma URL configurada sem chave.

**Valor exato.** A rede devolve um inteiro na menor unidade (wei, satoshi, lamport). O leitor converte o texto em decimal com a escala dos decimais do token, sem passar por ponto flutuante: 9 para SOL, 8 para BTC, `decimals()` do contrato nas redes EVM e o valor do próprio *mint* na Solana. Um inteiro que não cabe em `rust_decimal` (mais de 28 dígitos significativos) volta como `out_of_range` para aquele token, sem derrubar os outros.

**Momento.** Cada leitura grava a data e a hora da consulta e, quando o provedor informa, o número do bloco ou do *slot*.

**Falha isolada.** Uma rede que falha não impede as outras. O ativo afetado fica `unreadable` naquela rede, e o restante segue.

### 2.4 Conferência

Para cada conta e ativo, a conferência compara:

- **na rede:** a soma das quantidades lidas em todas as redes daquela conta;
- **no registro:** a quantidade da posição calculada pelos lançamentos até a data da leitura, inclusive.

| Situação | Quando |
|---|---|
| `match` | As duas quantidades são iguais, dentro da tolerância |
| `mismatch` | As duas são diferentes de zero e diferem além da tolerância |
| `not_in_ledger` | Há saldo na rede e não há posição |
| `not_on_chain` | Há posição e a rede devolveu zero |
| `unreadable` | Alguma rede do ativo não foi lida. Não há conclusão |
| `not_tracked` | Há posição, mas o ativo não tem `chains` para nenhuma rede cadastrada na conta |

- A diferença é `na rede − no registro`, em texto decimal.
- A tolerância é relativa à quantidade no registro e vem da configuração da rotina, `{"tolerance": "0"}`. O padrão é comparação exata (seção 4).
- A conferência é código puro em `pfip-domain`, sem acesso à rede nem ao banco, testada com casos montados à mão.

### 2.5 Taxa de rede paga no próprio ativo

Toda transação enviada da carteira consome a moeda nativa da rede (o "gás"). Hoje, `fees` é um valor em dinheiro e não muda a quantidade. Sem uma forma de registrar a taxa em quantidade, o saldo nativo diverge a cada transação, e a conferência mantém um alerta aberto para sempre.

**Regra**, aprovada em 2026-12-10: o lançamento `fee` passa a aceitar `asset` e `quantity`, com o efeito:

- reduz a quantidade do ativo na conta;
- reduz o custo total na mesma proporção, e o preço médio não muda;
- não é venda: não tem valor de venda, não gera resultado e não entra na apuração de imposto;
- `net_amount` é zero, e `gross_amount` é o valor de mercado da quantidade na data, só para informação.

O tratamento de imposto da taxa paga em criptoativo não foi conferido em fonte primária. Entra como questão em aberto (Q-82). Enquanto ela não for resolvida, o mês com `fee` em quantidade sai "a conferir", com o motivo `crypto_fee_in_kind`, pelo mecanismo da [fase 7](fase-7-impostos.md#211-cobertura-e-a-conferir).

**Alternativa descartada:** sem mudar o domínio, a pessoa registra a taxa acumulada com `adjustment` de tempos em tempos, e a tolerância da seção 2.4 absorve a diferença entre um ajuste e outro. Cada `adjustment` aparece na qualidade dos dados.

### 2.6 Alerta `wallet_mismatch`

| Campo | Valor |
|---|---|
| `group_key` | `wallet_mismatch:{account_id}:{asset_id}` |
| `severity` | `attention` |
| `subject` | A conta, com o ativo no título |
| `title` | "Saldo de {símbolo} na {conta} diferente do registro" |
| `data` | `chain_quantity`, `ledger_quantity`, `difference`, `status`, `read_at`, `source` (`wallet_sync` ou `coinbase_sync`) |

- Abre nas situações `mismatch`, `not_in_ledger` e `not_on_chain`.
- Fecha (`resolved`) quando uma leitura posterior dá `match`.
- `unreadable` não abre nem fecha: o alerta aberto continua como está.
- O corpo do alerta não leva quantidade. Os números ficam em `data`, e o modo discreto os esconde, como nos outros alertas.
- Serve às duas conexões: a carteira e os saldos da Coinbase (seção 2.9).

### 2.7 Rotina `wallet_sync`

| Item | Valor |
|---|---|
| Agenda padrão | `daily 20:10` |
| Dependências | Nenhuma |
| Configuração | `{"tolerance": "0"}` |
| Autor das escritas | `system:wallet_sync` |

1. Lista as contas `crypto_wallet` ativas com `external_refs.wallet.addresses`. Sem nenhuma, termina como `skipped`, com o motivo.
2. Lê os saldos (seção 2.3), respeitando o orçamento de cada provedor.
3. Grava as leituras bem-sucedidas em `wallet_reading`.
4. Faz a conferência (seção 2.4) e abre, mantém ou fecha os alertas (seção 2.6), na mesma transação da gravação.
5. O resumo da execução diz quantas contas, redes e ativos foram lidos, quantos ficaram `unreadable` e quantos alertas abriram e fecharam. Sem endereço, quantidade ou valor.

A falha de todas as redes de todas as contas é erro da rotina, com novas tentativas e, se continuar, o alerta `routine_failed`. A falha de parte delas é sucesso parcial, e o resumo lista as redes.

### 2.8 Chave da Coinbase

Verificado em 2026-12-10 na documentação da Coinbase Developer Platform (CDP):

- **Tipo de chave:** chave de API da CDP, com as permissões *View*, *Trade* e *Transfer* e lista opcional de IPs ([permissões](https://docs.cdp.coinbase.com/coinbase-app/advanced-trade-apis/rest-scopes)).
- **Algoritmo:** a página de autenticação da API do aplicativo diz que chaves Ed25519 **não** são aceitas e exige ES256 ([autenticação](https://docs.cdp.coinbase.com/coinbase-app/authentication-authorization/api-key-authentication)); a visão geral da CDP diz que as chamadas diretas aceitam os dois. A plataforma aceita só **ECDSA com ES256**: chave P-256 em PEM, no formato SEC 1 que a Coinbase entrega.
- **Assinatura:** um JWT por chamada, válido por 2 minutos ([JWT](https://docs.cdp.coinbase.com/get-started/authentication/jwt-authentication)). Cabeçalho `alg = ES256`, `kid` = nome da chave, `nonce` aleatório, `typ = JWT`. Declarações `iss = "cdp"`, `sub` = nome da chave, `nbf` = agora, `exp` = agora + 120 s, `uri` = `"GET api.coinbase.com/{caminho}"`.
- **Permissões da chave:** `GET /api/v3/brokerage/key_permissions` devolve `can_view`, `can_trade` e `can_transfer` ([referência](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/data-api/get-api-key-permissions)).

**Regras:**

- **Cadastro:** `pfip connect coinbase` lê o nome da chave e a chave privada da entrada padrão, com a chave privada sem eco. Antes de guardar, chama `key_permissions`.
  - `can_view = true`, `can_trade = false` e `can_transfer = false`: guarda as duas partes no armazenamento de segredos do sistema, em `coinbase_key_name` e `coinbase_private_key`, e mostra as permissões confirmadas.
  - Qualquer outra combinação: **recusa** e não guarda nada. A mensagem explica como criar uma chave só com *View*.
  - Chave que não é ECDSA P-256, ou falha ao consultar as permissões: recusa e não guarda. Sem a verificação, a chave não entra.
- **A cada sincronização** as permissões são consultadas de novo. Uma chave que ganhou permissão de negociar ou de transferir para a rotina com erro, sem ler mais nada, e a mensagem pede uma chave nova.
- A chave privada nunca aparece em registro de execução, mensagem de erro, resposta de ferramenta ou `Debug`. O tipo que a guarda oculta o valor, como os outros segredos ([seguranca.md](../../arquitetura/seguranca.md#segredos-nos-testes)).
- `pfip connect coinbase --remove` apaga as duas entradas.

### 2.9 Rotina `coinbase_sync`

| Item | Valor |
|---|---|
| Agenda padrão | `daily 20:05` |
| Dependências | Nenhuma |
| Configuração | `{"overlap_days": 7}` |
| Autor das escritas | `system:coinbase_sync` |

**Conta de destino.** A conta da plataforma com `external_refs.coinbase.sync = true`. Nenhuma: `skipped`. Mais de uma: erro, porque há uma chave só por ambiente.

```json
{ "coinbase": { "sync": true, "auto_commit": false } }
```

**API usada**, verificada em 2026-12-10:

| Chamada | Uso | Fonte |
|---|---|---|
| `GET /v2/accounts` | Uma conta da Coinbase por moeda, com o saldo. Lê os tipos `wallet`, `fiat` e `vault`. Não passa `fetch_all`, que incluiria as carteiras de autocustódia e contaria duas vezes o que `wallet_sync` lê | [contas](https://docs.cdp.coinbase.com/coinbase-app/track-apis/accounts) |
| `GET /v2/accounts/{id}/transactions` | As transações de cada conta, com `amount` e `native_amount` | [transações](https://docs.cdp.coinbase.com/coinbase-app/track-apis/transactions) |

- Paginação por cursor, `limit = 100`, seguindo `next_uri` até vir nulo ([paginação](https://docs.cdp.coinbase.com/coinbase-app/api-architecture/pagination)).
- Limite de 10.000 chamadas por hora por chave ([limites](https://docs.cdp.coinbase.com/coinbase-app/api-architecture/rate-limiting)). Uma sincronização diária usa poucas dezenas.
- Nenhum aviso de desativação das duas chamadas foi encontrado.

**Passos:**

1. Sem a chave: `skipped`, com o motivo.
2. Confere as permissões (seção 2.8).
3. Calcula o início da leitura: a data do lançamento mais recente da conta vindo de `coinbase_csv` ou de `coinbase_api`, menos `overlap_days`. Sem nenhum, lê o histórico inteiro.
4. Lê as contas da Coinbase e as transações desde o início calculado. Como as transações vêm da mais nova para a mais antiga, a leitura de cada conta para na primeira página que passa do início.
5. Tira as transações cujo identificador já está em `external_id` de um lançamento ativo da conta, de uma linha de lote vivo ou de uma linha de lote da rotina descartado, considerando os sufixos `:sell` e `:buy` das trocas, e as que já vieram, com situação final, num documento `connection_data` anterior da conta (seção 2.15).
6. **Sem transação nova:** não cria documento nem lote. Só faz a conferência de saldos (passo 9).
7. **Com transação nova:** se todas forem ignoradas por regra (seção 2.10), grava só o documento, sem lote. Nos outros casos, grava um documento `connection_data` (`application/json`, nome `coinbase-AAAA-MM-DD.json`) com as transações novas e os saldos lidos; roda o importador `coinbase_api`; cria o lote com `created_by = system:coinbase_sync`; valida.
8. **Confirmação:** com `auto_commit = true` e a validação sem bloqueio e sem aviso, confirma o lote (seção 2.11). Nos outros casos, o lote fica em conferência e abre o alerta `batch_review`.
9. **Saldos:** compara o saldo de cada moeda lido da Coinbase com a posição da conta, pelas regras da seção 2.4, e grava as leituras em `wallet_reading` com `network = coinbase`. Com lote em conferência, a comparação usa a posição como ficaria depois do lote, a mesma conta da "posição esperada" da tela de conferência. Diferença abre `wallet_mismatch` com `source = coinbase_sync`.

**Alerta `batch_review`:**

| Campo | Valor |
|---|---|
| `group_key` | `batch_review:{batch_id}` |
| `severity` | `info`, ou `attention` quando a validação tem bloqueio |
| `title` | "Lote da Coinbase aguardando conferência" |
| `data` | `batch_id`, `entries`, `blocks`, `warnings` |

Fecha quando o lote é confirmado ou descartado.

### 2.10 Importador `coinbase_api`

Entrada: o documento `connection_data` do passo 7. Saída: lançamentos e posições declaradas, como qualquer importador. O importador não faz chamada de rede; lê só o documento e é testado com JSON sintético.

**Formato do documento.** O cliente da Coinbase grava, e o importador lê, um JSON com os objetos da API como vieram, sem alteração:

```json
{
  "format": "pfip.coinbase_api.v1",
  "read_at": "2026-12-10T23:05:00Z",
  "accounts": [ { "id": "…", "type": "wallet", "currency": { "code": "ETH" }, "balance": { "amount": "1.5", "currency": "ETH" } } ],
  "transactions": [ { "account_id": "…", "transaction": { "id": "…", "type": "buy", "created_at": "…", "amount": { "amount": "0.5", "currency": "ETH" }, "native_amount": { "amount": "5000.00", "currency": "BRL" } } } ]
}
```

- `accounts` traz cada conta lida em `GET /v2/accounts`; `transactions`, cada transação nova com o identificador da conta da Coinbase em que apareceu.
- Um `format` diferente é recusado pelo importador, com a mensagem de formato desconhecido.

A API tem 29 tipos de transação ([transações](https://docs.cdp.coinbase.com/coinbase-app/track-apis/transactions)). A tabela diz o que acontece com cada grupo:

| Tipo na API | Lançamento |
|---|---|
| `buy` | `buy`, como no CSV |
| `sell` | `sell`, como no CSV |
| `advanced_trade_fill` | `buy` quando `amount` é positivo, `sell` quando é negativo |
| `trade` | Troca entre criptoativos: as duas pernas, uma em cada conta da Coinbase, são pareadas pelo identificador da troca e viram `sell` + `buy` ligados, com `external_id` terminado em `:sell` e `:buy`. Valor de mercado pela Q-56, com `native_amount` no lugar do `Subtotal` |
| `earn_payout`, `interest` e `incentives_rewards_payout` | `reward`: criptoativo recebido na conta, que aumenta a quantidade. Numa conta em moeda, linha não interpretada, porque `reward` é sempre em ativo |
| `send` com `amount` negativo | `transfer_out`, com aviso para identificar o destino, como no CSV |
| `send` com `amount` positivo e `receive` | `transfer_in`, com aviso para identificar a origem, como no CSV |
| `fiat_deposit` e `fiat_withdrawal` | `deposit` e `withdrawal` |
| `staking_transfer` e `unstaking_transfer` | Nenhum lançamento: a linha sai como ignorada, com o motivo. Mover para o staking dentro da Coinbase não muda a posição da conta. A conferência de saldos do passo 9 mostra se a hipótese falhar |
| `tx` e os demais | Linha não interpretada, com o tipo no motivo. A IA ou a pessoa decide |

- **Data:** a parte da data de `created_at`, em UTC, sem conversão de fuso. É a mesma regra do CSV, e por isso o `fingerprint` coincide.
- **Identificador:** `external_id` é o `id` da transação.
- **Valores:** a quantidade vem de `amount`, sem sinal. O valor em moeda vem de `native_amount`, na moeda que ele informa. Em dólar, recebe a PTAX da data, como no CSV. A PTAX de uma data mais antiga que a janela padrão de `price_refresh` vem por `price_refresh` com `fx_from` (seção 2.16).
- **Ativo novo:** um código que não está no catálogo vira ativo novo do lote, `crypto` ou `stablecoin`. O identificador da CoinGecko vem da tabela de códigos conhecidos de [dados-de-mercado.md](../../integracoes/dados-de-mercado.md#criptoativos-coingecko). Fora dela, o lote recebe o aviso `missing_coingecko_id` (seção 2.16).
- **Posições declaradas:** o saldo de cada conta da Coinbase vira uma posição declarada do lote, com a data da leitura. A tela de conferência já compara a posição esperada com a declarada.
- **Duplicata com o CSV:** a validação do lote procura duplicatas por `fingerprint` e por `external_id` ([importacao.md](../../integracoes/importacao.md)). Se o `id` da API for o mesmo da coluna `ID` do CSV, `external_id` pega a duplicata. Se não for, o `fingerprint` só a pega quando a linha do CSV não tem taxa, porque a API não separa a taxa do valor (seção 2.15). Um teste cobre os dois casos (seção 5).

### 2.11 Confirmação automática

- Vale só para lote criado por `coinbase_sync`, na conta com `external_refs.coinbase.auto_commit = true`. O padrão é `false`.
- Exige a validação sem nenhum bloqueio e sem nenhum aviso além de linhas ignoradas por regra (`skipped_line`), que não gravam nada. Um aviso, como o de transferência sem a outra conta, ou uma linha não interpretada, deixa o lote em conferência.
- A confirmação usa o mesmo caminho de `import_batch_commit`: ponto de restauração, auditoria com o autor `system:coinbase_sync` e desfazer por `audit_undo`.
- Ligar ou desligar é uma alteração da conta por `account_upsert`, auditada e reversível. O perfil `unattended` não altera contas.
- Um agente sem supervisão pode disparar `coinbase_sync` por `routine_run`, como qualquer rotina determinística. Com `auto_commit = false`, o efeito é só criar o lote.

### 2.12 O que sai da máquina e o que fica registrado

| Destino | O que recebe |
|---|---|
| Alchemy, ou o nó configurado | O endereço público e a rede. Associa o endereço ao IP |
| mempool.space | O endereço de Bitcoin. Associa o endereço ao IP |
| Coinbase | As chamadas assinadas com a chave do próprio usuário, para os dados da própria conta |

- O registro de execução não leva endereço, nome da chave, quantidade, saldo nem identificador de transação. Leva o nome da rotina, a rede, o provedor, a duração e o tipo de erro.
- Uma mensagem de erro de provedor é reescrita antes de chegar a uma resposta ou a um registro, para não repetir o endereço nem a chave que vieram na URL ou no corpo.
- [visao-geral.md](../../integracoes/visao-geral.md#o-que-sai) e [seguranca.md](../../arquitetura/seguranca.md#o-que-sai-da-máquina) ganham as linhas da Coinbase e de cada provedor.

### 2.13 Orçamento de chamadas

- As chamadas de cada provedor contam no mesmo registro de consumo das fontes de mercado, com o nome do provedor, e aparecem em Sistema → Fontes de mercado.
- Alchemy conta em CU. Uma carteira com seis redes EVM e dez tokens gasta, por execução, 6 × 20 CU de saldo nativo mais 10 × 2 × 26 CU de tokens: 640 CU. Com a Solana, perto de 700 CU por dia, ou 21 mil CU por mês: menos de 0,1% do plano gratuito. O teto mensal da rotina é 25% do plano, e passar dele deixa o resto `unreadable` até o mês seguinte.
- mempool.space não publica limite. A rotina faz uma chamada por endereço de Bitcoin por dia e respeita o `Retry-After` de uma resposta 429.

### 2.14 Open Finance: avaliação

O roteiro só admite um conector de Open Finance se a cobertura de investimentos se confirmar. A fase 8 entrega a avaliação, e não código.

**O que se achou em 2026-12-10:**

| Ponto | Situação |
|---|---|
| Conector | **Meu Pluggy**, gratuito e "só para uso pessoal", até 5 conexões, dados atualizados a cada 24 horas, sem atualização manual. A autorização no banco vale um ano ([guia](https://docs.pluggy.ai/en/docs/guides/meu-pluggy-personal-use.md)) |
| Acesso por API | Uma aplicação no painel da Pluggy dá identificador e segredo; `POST /auth` devolve a chave das chamadas. O identificador de cada conexão é copiado à mão, porque a listagem de conexões não existe no Meu Pluggy |
| Cobertura dos conectores de Open Finance da Pluggy | Contas, cartões, investimentos e transações de investimento marcados como disponíveis para os maiores bancos e corretoras, numa página sem data ([cobertura](https://docs.pluggy.ai/en/docs/open-finance/institutions-coverage.md)) |
| Tipos de investimento vistos | CDB, LCI, LCA, Tesouro, fundos e ações, com variação por instituição. Não ter sido visto não quer dizer que não é coberto ([investimentos](https://docs.pluggy.ai/en/docs/open-finance/investments.md), atualizada em 2026-11-30) |
| Criptoativos | Nenhuma página cobre. Cripto em bancos continua pelos documentos da fase 2 |
| Não confirmado | Se o Meu Pluggy usa os mesmos conectores, e se entrega as transações de investimento |
| Alternativa gratuita | Nenhuma achada. Belvo e Klavi não têm plano pessoal gratuito |

Quem tem mais de 5 instituições cobriria só parte delas com o conector.

**O que o usuário faz na avaliação:**

1. Cria a conta no Meu Pluggy, fora da plataforma, e conecta as instituições que mais dão trabalho de atualizar, até cinco.
2. Para cada uma, anota o que aparece: saldos, renda fixa, fundos, ações e o histórico de movimentações dos investimentos.
3. Compara com o que a plataforma já tem dessas instituições.

**Resultado:** registrado em [contas-e-instituicoes.md](../../dominio/contas-e-instituicoes.md#open-finance-como-alternativa-futura), com a data. A Q-57 sai de [questoes-em-aberto.md](../questoes-em-aberto.md). Se a cobertura justificar, o conector vira uma fase própria, com especificação e ADR. Se não, a decisão de não adotar fica registrada, com o motivo. Nenhum dado das instituições entra no repositório.

**Avaliação feita em 2026-12-10.** Com conexões reais, vieram saldos, renda fixa, fundos, ações e o histórico das movimentações dos investimentos. O conector foi adotado e vira a [fase 9](../fases.md#fase-9-open-finance).

### 2.15 Decisões da implementação

Tomadas em 2026-12-10, ao começar a implementação, para fechar pontos que as seções acima deixavam abertos.

| Ponto | Decisão |
|---|---|
| Natureza de `wallet_reading` | Dado de origem, na mesma família de `price`: uma observação externa, que não se recalcula a partir dos lançamentos. Linhas não são apagadas. Corrige a classificação de "derivada" da proposta |
| Orçamento | `market_usage.calls` guarda a unidade do orçamento de cada provedor: CU para o Alchemy, chamadas para os outros. Custos conferidos em 2026-12-10: `eth_getBalance` 20, `eth_call` 26, `eth_blockNumber` 10, `getBalance` e `getTokenAccountsByOwner` da Solana 10 cada. A unidade é cobrada antes da chamada, mesmo que ela falhe. Teto mensal: 7.500.000 CU para o Alchemy (25% do plano), 3.000 chamadas para o mempool.space e 3.000 para cada nó configurado. Os tetos ficam no código, como os das fontes de mercado |
| Conta da Coinbase | `external_refs.coinbase` só é aceito em conta `crypto_exchange` |
| Falha em `coinbase_sync` | Qualquer chamada à Coinbase que falha é erro da rotina, sem documento e sem lote. A próxima execução refaz a leitura, e `overlap_days` cobre o intervalo |
| Assunto do `batch_review` | `subject` do tipo `import_batch`, com o identificador do lote e o rótulo "Lote {id}" |
| Autor do lote de rotina | `created_by = system:coinbase_sync`, o mesmo autor da auditoria |
| Decisão de arquitetura | Registrada na [ADR 0018](../../adr/0018-conexoes-so-de-leitura-em-crate-proprio.md) |
| Transações já vistas | O passo 5 também tira as transações que vieram, com situação final, num documento `connection_data` anterior da conta. Sem isso, as linhas ignoradas e as não interpretadas, que não ganham `external_id`, voltariam todo dia dentro de `overlap_days`. Uma transação pendente continua voltando até ter situação final |
| Só linhas ignoradas | Se todas as transações novas forem ignoradas por regra, a rotina grava o documento, para lembrá-las, e não cria lote |
| Confirmação automática e linhas ignoradas | `skipped_line` não impede a confirmação automática, porque não grava nada. Linha não interpretada, os outros avisos e qualquer bloqueio impedem |
| Contas em moeda da Coinbase | Não viram posição declarada: saldo em conta é valor declarado, e não sai dos lançamentos ([modelo.md](../../dominio/modelo.md)). O lado em moeda de uma compra, venda ou execução é linha ignorada. Contas `dex_wallet` ficam de fora, porque são autocustódia |
| Saldos somados | As contas `wallet` e `vault` da mesma moeda somam numa posição declarada só |
| Posição declarada zero | Descartada quando o ativo não está no catálogo nem no lote, para uma conta vazia da Coinbase não criar ativo |
| Taxa nas operações da API | `fees` vazio: a transação da API não separa a taxa. Bruto e líquido são o valor absoluto de `native_amount`, e o preço unitário é valor ÷ quantidade, arredondado a 8 casas pela regra do arredondamento bancário |
| Troca com uma perna em moeda | As duas pernas viram linhas não interpretadas. A seção 2.10 trata só de troca entre criptoativos |
| Valor numérico | Valor que vem como número JSON, e não como texto, é recusado, porque pode ter passado por ponto flutuante |
| Datas | `created_at` e `read_at` lidos como RFC 3339 e levados à data em UTC. Com `Z`, é a regra do CSV |
| Situações | `pending` e `waiting_*` são ignoradas como "ainda não concluída"; `canceled`, `failed` e `expired`, com o próprio motivo |
| Escala da leitura | O saldo mantém a escala do token (1 ETH é `1.000000000000000000`). Zeros à direita só caem quando é preciso para caber em `rust_decimal` |
| Alcance de uma falha | Falha do provedor (transporte, situação HTTP fora de 2xx, 429, orçamento, resposta ilegível) marca os ativos ainda não lidos daquela consulta; os já lidos ficam. Erro numa chamada só (resposta JSON-RPC com erro, resultado inválido) marca só aquele ativo, como `malformed`. Endereço ou contrato inválido não é enviado e sai `malformed` |
| Resposta 429 | Não há nova tentativa nem espera na mesma execução; o ativo fica `rate_limited`, e a próxima execução lê de novo |
| Ordem | As redes são lidas uma depois da outra. Redirecionamento desligado, limite de 15 segundos por chamada |
| Solana | Situação `finalized` nas duas chamadas. O SOL leva o *slot* de `getBalance`; os tokens, o maior *slot* das duas chamadas de programa. Conta de token sem *mint* legível marca todos os tokens pedidos daquele endereço |
| Bitcoin | Só a rede principal: prefixo `tb` e outras versões de Base58 são recusados. Sem `block_ref`, para não gastar uma chamada. Um nó configurado para o Bitcoin precisa falar a API do Esplora |
| Comparação de endereços | Bech32 sem distinção de maiúsculas, como define o BIP-173; Base58, exata; EVM, sem distinção de maiúsculas |
| Chave da Coinbase | O nome e o PEM são aparados, e `\n` escrito por extenso é aceito, para o PEM copiado do JSON da Coinbase. Só P-256, em SEC 1 ou PKCS#8. O texto do PEM é apagado da memória depois de lido |
| Cliente da Coinbase | URL base sem caminho, usuário ou consulta. `next_uri` só é seguido se começar por `/v2/`, e uma página repetida ou mais de 5.000 páginas dão `Malformed`. Respostas 401 e 403 são `Unauthorized` |
| URL com credencial | A recusa na partida (seção 3.3) fica na leitura da configuração, em `pfip-cli` |
| Validação da taxa em quantidade | `asset` e `quantity` vêm juntos; `net_amount` é zero; `unit_price` e `gross_amount` são só informação e, quando vêm os dois, precisam concordar. Taxa maior que a posição dá `insufficient_position`. Uma taxa sem ativo segue a regra de antes |
| Ordem da conferência | Primeiro `not_tracked`; depois `unreadable`, que vale mesmo com o registro em zero; ativo com as duas quantidades zero sai da lista; depois `not_in_ledger` e `not_on_chain`; o resto é `match` quando a diferença não passa da tolerância, inclusive no limite. Ativo acompanhado sem leitura conta como zero. A saída traz também `unreadable_networks` |
| Ciclo do `wallet_mismatch` | `match`, e o ativo que saiu da lista por ficar zero dos dois lados, fecham o alerta; `unreadable` e `not_tracked` o mantêm. O alerta é a conta como assunto |
| `crypto_fee_in_kind` | Um motivo por período, que lista os lançamentos e aponta a Q-82 |
| Migração `0010` | Pede a reconstrução das tabelas derivadas, porque uma taxa já registrada pode mudar posição e apuração. O `UNIQUE` de `document.sha256` é restrição de coluna, e não índice: a FDB-18 não o afeta, e o teste da migração confere |
| Execução sem conexão | A rotina sem conta ou sem chave termina com situação `ok` e `{"skipped": true, "reason": …}` no resumo, porque `routine_run.status` não tem "pulada" |
| Códigos de erro das rotinas | Falha que se resolve tentando de novo (429, 5xx e transporte da Coinbase; `wallet_sync` com todas as leituras falhando) é `internal`, e entra nas novas tentativas. Chave que não é só de leitura, 401, resposta malformada e todas as redes sem provedor são `not_supported`. Mais de uma conta com `coinbase.sync = true` é `validation_failed` |
| Uso do orçamento | Gravado em `market_usage` pelo nome do provedor, no mês de São Paulo, mesmo quando todas as leituras falham. Os nós configurados dividem o orçamento `rpc`. O consumo de `wallet_balance_get` com `refresh = true` não é gravado, porque leitura não escreve |
| Uma leitura por rede | Por conta, ativo e rede, uma linha por execução: os endereços da mesma rede somam, com o maior `block_ref`. Se um endereço da rede falhar para o ativo, a rede não grava linha, para uma soma parcial não passar pelo saldo inteiro |
| Data da posição comparada | `wallet_sync` usa a data civil de São Paulo da leitura; `coinbase_sync`, a data em UTC, a mesma do importador. Só entram ativos `crypto` e `stablecoin` com posição diferente de zero |
| Moedas da Coinbase | O saldo casa com o ativo `crypto` ou `stablecoin` ativo de menor identificador cujo símbolo é o código da moeda, sem distinção de maiúsculas. Moeda sem ativo só é contada no resumo. Ativo do registro que a Coinbase não lista sai `not_tracked` |
| Conferência com lote em revisão | Usa a quantidade esperada do lote vivo mais recente da rotina na conta, e o registro na falta dele. `wallet_balance_get` com leituras gravadas compara só com o registro |
| Transação já conhecida e já vista | Conhecida: `external_id` de lançamento ativo, de linha de lote vivo da conta ou de linha de lote da rotina que a pessoa descartou, sem os sufixos. Descartar é decisão da pessoa, e a transação não volta; para trazê-la, desfaz-se o descarte. Vista: veio com situação final num documento anterior da conta. O filtro de "vista" vale só para transação que não gera lançamento (ignorada ou não interpretada), decidido por uma leitura de teste com o importador. Transação que gera lançamento só é tirada se for conhecida, e assim uma importação que falhou depois de gravar o documento é refeita na execução seguinte |
| Janela de leitura | A data mais recente vem dos lançamentos confirmados de lotes `coinbase_csv` e `coinbase_api` da conta, menos `overlap_days` |
| Confirmação automática | Só com o lote validado, nenhum bloqueio e todo aviso do lote e das linhas igual a `skipped_line`. `document_register`, `import_run` e `import_batch_commit` rodam como `system:coinbase_sync`, com um motivo fixo em português na confirmação |
| Fechamento do `batch_review` | `import_batch_commit` e `import_batch_discard` fecham o alerta na mesma transação. Desfazer o descarte o reabre; desfazer a confirmação, não |
| Permissões da chave | Conferidas em toda execução e guardadas na configuração `coinbase_key_permissions` (`can_view`, `can_trade`, `can_transfer`, `checked_at`), sem entrada na auditoria. Chave que não é só de leitura para a rotina antes de qualquer outra chamada |
| Erros do cadastro | Tipo de conta ou de ativo errado: `not_supported`, no campo `external_refs.wallet`, `external_refs.coinbase` ou `identifiers.chains`. Formato: `validation_failed`, no item (`…addresses[1].address`). Duplicidade entre ativos ativos: `conflict`, em `identifiers.chains.<rede>`. A mensagem nunca repete o endereço |
| Saída de `wallet_balance_get` | `read_at` em UTC, com `Z`. A leitura gravada perde os zeros à direita; a leitura ao vivo mantém a escala do token. Campos a mais: `refreshed`, `suggestion`, `name`, `unreadable_networks` e `message` no item ilegível. Conta conectada é `crypto_wallet` ativa com endereço, ou conta ativa com `coinbase.sync = true`; outra conta dá `validation_failed` |
| Saída de `connection_list` | A carteira está configurada quando toda rede cadastrada tem provedor. Uma conexão sem conta ligada aparece uma vez, com `account_id: null`, quando há algo configurado para ela: na Coinbase, a chave guardada; na carteira, a chave do Alchemy ou uma URL em `[connections.rpc]`. A carteira sem conta traz todas as redes aceitas, com o provedor de cada uma, e está configurada quando todas têm provedor. Sem nada configurado e sem conta, a conexão não aparece (seção 2.16). `open_alerts` conta os alertas abertos, vistos e dispensados; `batch_review` é contado para a plataforma inteira. `last_run` é a última execução da rotina |
| Carteira sem provedor | Sem provedor para nenhuma rede de nenhuma carteira, `wallet_sync` termina pulada, como `coinbase_sync` sem chave, com o motivo e o comando para configurar. Com parte das redes sem provedor, essas redes saem `unreadable` com `not_configured`, e a execução é `ok` |
| Mesma base na tela e na rotina | `wallet_balance_get` com leituras gravadas compara a conta da Coinbase com a mesma base que `coinbase_sync` usou: o lote vivo da rotina, quando há, e o registro na falta dele. A tela não mostra diferença que a rotina não alertou |
| Entrada da chave da Coinbase | `pfip connect coinbase` exige o banco criado antes de ler a chave. Pela entrada padrão: a primeira linha não vazia é o nome; depois, o PEM até a linha `-----END`, ou numa linha só com `\n` por extenso. Uma chave cuja primeira linha não começa por `-----BEGIN`, como o segredo Ed25519 em base64 que a Coinbase cria por padrão, é só essa linha: a leitura não espera uma linha `-----END` que não vem, e a chave é recusada depois, com a mensagem que pede ECDSA. No terminal, o eco fica desligado durante a chave privada; o nome aparece. Ordem: confere as permissões, grava a configuração `coinbase_key_permissions`, guarda o nome e a chave; se a segunda gravação falha, o nome é apagado. Na recusa, nada é gravado, nem a configuração |
| Segredos da Coinbase | `coinbase_key_name` e `coinbase_private_key` são nomes internos: `pfip secret set` os recusa e aponta `pfip connect coinbase`. `--remove` apaga os dois e mantém a última verificação de permissões |
| Chave guardada inutilizável | O serviço parte com a conexão da Coinbase desligada e registra o fato, sem detalhe |
| Segredos e reinício | O serviço lê os segredos ao partir. A linha de comando avisa que é preciso reiniciá-lo quando ele está ligado |
| URL de teste da Coinbase | `PFIP_COINBASE_BASE_URL`, ou a opção oculta `--base-url`, só aceita endereço local. Vale para `serve`, `routine run` e `connect` |
| Recusa de URL em `[connections.rpc]` | Validada ao ler a configuração, por qualquer comando. Recusa esquema diferente de `http` e `https`, usuário e senha, consulta, fragmento, trecho depois de `v2` ou `v3`, e trecho que parece chave: 20 ou mais caracteres hexadecimais ou Base58, ou 32 ou mais letras e dígitos misturados. A mensagem diz a rede, sem a URL |
| Erro no arquivo de configuração | Mostra linha, coluna e a mensagem do leitor, sem o texto da linha, com os valores entre aspas trocados por `…` |
| `pfip doctor` | Ganha o nível `INFO`, que não conta como aviso nem falha: conexão não configurada é informação. Aviso é só metade da chave da Coinbase guardada ou permissão além de leitura |
| Eventos | A tabela `wallet_reading` corresponde à área `connections`. O lote da rotina é anunciado pela área do lote ao ser criado |
| `pfip routine run` | Também liga as conexões, como `serve` |
| Rótulos do dashboard | Situações: "Confere", "Diverge", "Só na rede", "Só no registro", "Sem leitura", "Não acompanhado". Alertas: `wallet_mismatch` "Saldo diferente na rede", `batch_review` "Lote em conferência". Rotinas: `wallet_sync` "Conferência da carteira na rede", `coinbase_sync` "Sincronização da Coinbase" |
| Bloco de conferência | A tela pede `wallet_balance_get` sem conta e mostra o bloco só para as contas que voltam, sem repetir a regra de conta conectada. Na Coinbase, o aviso do **Ler agora** é "Consulta a Coinbase com a chave só de leitura". A leitura ao vivo fica no lugar da gravada até **Ver a leitura gravada**; o evento `connections` recarrega só a gravada |
| Lotes da rotina no dashboard | Vêm de `import_batch_list` da conta, com `created_by = system:coinbase_sync`. `import_batch_list` não filtra pelo autor, e um lote da rotina mais antigo que os 50 primeiros da conta não aparece no bloco; aparece em Importações |
| Conexões em Sistema | Cada conexão não configurada mostra o comando que a configura. Chave com permissão de negociar ou de transferir aparece como crítica |
| A confirmar com chamada real | Os nomes das redes nas URLs do Alchemy (`eth-mainnet`, `arb-mainnet`, `opt-mainnet`, `base-mainnet`, `polygon-mainnet`, `bnb-mainnet`, `solana-mainnet`) e a cobertura do plano gratuito, na avaliação |

### 2.16 Correções dos primeiros testes

Os primeiros testes com a API da Coinbase, em 2026-12-10, mostraram quatro lacunas. As correções abaixo foram decididas no mesmo dia.

| Lacuna | O que acontecia | Correção |
|---|---|---|
| Tipos de transação sem mapeamento | `interest` e `incentives_rewards_payout`, que creditam criptoativo na conta, saíam como linha não interpretada | Viram `reward`, como `earn_payout` (seção 2.10). Numa conta em moeda, continuam linha não interpretada |
| Ativo novo sem cotação | O ativo novo proposto pelo importador vinha com `identifiers` vazio. Sem `identifiers.coingecko_id`, a cotação não tem o que pedir, e a posição confirmada ficava sem valor no patrimônio | O importador preenche `coingecko_id` pela tabela de códigos conhecidos de [dados-de-mercado.md](../../integracoes/dados-de-mercado.md#criptoativos-coingecko). Um ativo novo `crypto` ou `stablecoin` que continua sem ele, de qualquer importador ou da IA, gera o aviso `missing_coingecko_id` no lote. O aviso impede a confirmação automática (seção 2.11) e some quando a IA envia o ativo em `new_assets`, com o identificador |
| PTAX de datas antigas | `price_refresh` só buscava a PTAX dos 10 dias até `as_of`. Um lote com lançamentos em dólar mais antigos ficava com bloqueios `missing_fx_rate`, e nenhuma ferramenta trazia o intervalo que faltava | `price_refresh` aceita `fx_from`, a data inicial da PTAX. Num lançamento em dólar, a única moeda cuja PTAX a plataforma busca, o bloqueio `missing_fx_rate` diz a chamada, com `fx_from` 7 dias antes da linha, para cobrir o dia útil anterior. A validação do lote continua sem rede |
| Carteira escondida em `connection_list` | Com a chave do Alchemy guardada e nenhuma conta `crypto_wallet`, a carteira não aparecia; a chave da Coinbase sem conta aparecia com `account_id: null` | A carteira passa a se comportar como a Coinbase: sem conta, aparece com `account_id: null` quando há algo configurado para ela (seção 2.15, linha "Saída de `connection_list`") |

- **Tabela de códigos conhecidos.** Uma lista fechada de códigos que, na Coinbase, não deixam dúvida sobre o ativo. Os identificadores foram conferidos na CoinGecko em 2026-12-10. Um código novo entra na tabela com a conferência e a data, nunca por dedução. A tabela só vale para ativo novo de lote: um ativo já no catálogo não muda.
- **`fx_from`.** Opcional, no formato `AAAA-MM-DD`, não posterior a `as_of`. Só amplia a janela da PTAX: com `fx_from`, a coleta vai do menor entre `fx_from` e `as_of − 10 dias` até `as_of`. Exige a PTAX na coleta: com `include_fx = false`, é recusado com `validation_failed`. Com `only_crypto`, `fx_from` liga a PTAX. Não muda cotações nem índices.
- **Por que não a validação buscando a PTAX.** A validação do lote roda dentro das escritas e é só local. Buscar a PTAX nela poria chamada de rede dentro de `import_run`, `import_batch_add_entries` e da confirmação.

---

## 3. Contratos

### 3.1 SQL

```sql
-- wallet_reading: origin data, like price. Rows are never deleted.
CREATE TABLE wallet_reading (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES account(id),
    asset_id INTEGER NOT NULL REFERENCES asset(id),
    network TEXT NOT NULL,
    source TEXT NOT NULL CHECK (source IN ('wallet_sync', 'coinbase_sync')),
    provider TEXT NOT NULL,
    quantity TEXT NOT NULL,
    quantity_approx REAL AS (CAST(quantity AS REAL)) STORED,
    block_ref TEXT,
    read_at TEXT NOT NULL
);

CREATE INDEX idx_wallet_reading_account_asset
    ON wallet_reading (account_id, asset_id, read_at);

ALTER TABLE document
    MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN (
        'position_statement', 'trade_statement', 'movement_statement',
        'income_report', 'tax_report', 'balance_statement', 'other',
        'connection_data'
    ));
-- FERROUSDB(FDB-18): MODIFY COLUMN clears the unique flag. Recreate it.

ALTER TABLE alert
    MODIFY COLUMN kind TEXT NOT NULL CHECK (kind IN (
        'allocation_drift', 'stale_valuation', 'missing_price', 'maturity',
        'month_close', 'routine_failed', 'integrity',
        'concentration_limit', 'fgc_limit', 'reserve_shortfall', 'sharp_drop',
        'darf_due', 'wallet_mismatch', 'batch_review'
    ));
-- FERROUSDB(FDB-18): recreate idx_alert_live_group.

INSERT INTO routine (name, schedule, enabled, config) VALUES
    ('coinbase_sync', 'daily 20:05', true, '{"overlap_days":7}'),
    ('wallet_sync',   'daily 20:10', true, '{"tolerance":"0"}');
```

- `wallet_reading` não guarda o endereço. A conta e a rede bastam para saber de onde veio a leitura.
- A tabela é de origem, como `price`: guarda o que a rede ou a Coinbase informou, e não se recalcula a partir dos lançamentos. Linhas não são apagadas. O histórico serve para diagnóstico, e não para cálculo.
- A recriação de cada índice afetado pela FDB-18 segue o padrão da migração `0009`. O teste da migração confere que os índices únicos continuam únicos.
- Pela taxa em quantidade (seção 2.5), `ledger_entry` não muda: `fee` já tem `asset_id` e `quantity` como colunas, e a mudança é na validação e no reprocessamento.

### 3.2 Ferramentas

**`wallet_balance_get`** · leitura · grupo `connections`

| Entrada | Tipo | Nota |
|---|---|---|
| `account_id` | inteiro, opcional | Sem ele, todas as contas com conexão |
| `refresh` | booleano, padrão `false` | `false`: a última leitura gravada. `true`: lê agora, sem gravar e sem mexer em alerta |

Saída, por conta (números fictícios):

```json
{
  "accounts": [
    {
      "account_id": 12,
      "account_name": "Carteira própria",
      "source": "wallet_sync",
      "read_at": "2026-12-10T23:10:03Z",
      "assets": [
        {
          "asset_id": 40,
          "symbol": "ETH",
          "chain_quantity": "1.250000000000000000",
          "ledger_quantity": "1.249100000000000000",
          "difference": "0.000900000000000000",
          "status": "mismatch",
          "networks": [
            { "network": "ethereum", "quantity": "1.000000000000000000", "block_ref": "21000000" },
            { "network": "arbitrum", "quantity": "0.250000000000000000", "block_ref": "280000000" }
          ]
        }
      ],
      "unreadable": []
    }
  ]
}
```

- O endereço não sai na resposta. A rede basta para a IA explicar a diferença.
- Sem leitura gravada e com `refresh = false`, a conta volta com `read_at = null` e a sugestão de rodar `wallet_sync`.
- Sem provedor configurado para uma rede e com `refresh = true`, a rede entra em `unreadable` com o motivo `not_configured`.
- `refresh = true` na conta da Coinbase lê as contas da Coinbase, sem as transações.

**`connection_list`** · leitura · grupo `connections`

Sem entrada. Devolve, para cada conexão:

| Campo | Conteúdo |
|---|---|
| `kind` | `wallet` ou `coinbase` |
| `account_id`, `account_name` | A conta ligada. Nulos na conexão configurada sem conta (seção 2.15) |
| `configured` | Se o segredo necessário existe. Só a presença, nunca o valor |
| `networks` | Para `wallet`: as redes cadastradas e o provedor de cada uma. Sem conta, todas as redes aceitas |
| `permissions` | Para `coinbase`: as permissões confirmadas na última verificação e a data |
| `auto_commit` | Para `coinbase` |
| `last_run` | Data, situação e resumo da última execução da rotina |
| `open_alerts` | Quantos `wallet_mismatch` e `batch_review` estão abertos |

Nenhum código de erro novo. A falta de configuração aparece na saída, e não como erro, porque a pergunta "está configurado?" é legítima.

**`account_upsert` e `asset_upsert`** passam a validar `external_refs.wallet`, `external_refs.coinbase` e `identifiers.chains` pelas seções 2.1, 2.2 e 2.9.

### 3.3 Linha de comando e configuração

| Comando | O que faz |
|---|---|
| `pfip connect coinbase` | Lê o nome e a chave privada da entrada padrão, verifica as permissões e guarda só se forem de leitura (seção 2.8) |
| `pfip connect coinbase --remove` | Apaga a chave |
| `pfip connect status [--json]` | O mesmo conteúdo de `connection_list`, para o terminal |
| `pfip secret set alchemy` | Guarda a chave do Alchemy |

Configuração, no arquivo TOML de [operacao.md](../../arquitetura/operacao.md), para trocar o nó de uma rede por uma URL sem chave:

```toml
[connections.rpc]
bnb = "https://bsc-rpc.publicnode.com"
```

Uma URL com credencial na configuração é recusada na partida. O `pfip doctor` passa a dizer, para cada conexão, se está configurada, sem mostrar segredo.

### 3.4 HTTP e eventos

- `POST /api/v1/call/wallet_balance_get` e `POST /api/v1/call/connection_list`, com o perfil do dashboard. `wallet_balance_get` pelo dashboard aceita `refresh = true`: é leitura, e o botão avisa que a consulta sai da máquina.
- Área SSE `connections`, emitida quando `wallet_reading` muda ou um lote de conexão é criado.
- Fixtures novos: `wallet_balance_get.json` e `connection_list.json`. `routine_list.json` e `alert_list.json` são regerados.

### 3.5 Dashboard

**Contas → detalhe de uma conta conectada: bloco Conferência na rede.**

- Tabela por ativo: na rede, no registro, diferença e situação, com a data da leitura.
- Cada linha abre as quantidades por rede.
- Botão **Ler agora** (`wallet_balance_get` com `refresh = true`), com o aviso "Consulta o provedor com o endereço da carteira". O resultado aparece sem ser gravado, e o texto diz que a próxima execução da rotina grava.
- Situação `mismatch`: a tela sugere o pedido para a IA, "Explique a diferença de ETH na Carteira própria".
- O modo discreto esconde as quantidades.
- Na conta da Coinbase, o mesmo bloco, com `source = coinbase_sync`, e a lista dos lotes criados pela rotina.

**Sistema: bloco Conexões.** Uma linha por conexão, com o conteúdo de `connection_list`: configurada ou não, redes e provedores, permissões da chave da Coinbase com a data da verificação, confirmação automática ligada ou desligada, última execução. Configurar é pela linha de comando e pela IA; a tela mostra o comando.

**Importações:** o lote criado por rotina mostra "Criado pela rotina coinbase_sync" no cabeçalho. Nada mais muda.

**Alertas:** `wallet_mismatch` leva ao detalhe da conta; `batch_review`, à tela do lote.

### 3.6 Prompts

- `onboarding`: o passo da carteira de autocustódia passa a pedir o endereço público por rede e a cadastrar os contratos dos tokens.
- `monthly_close`: passa a conferir os alertas `wallet_mismatch` e `batch_review` abertos antes do relatório.

---

## 4. Decisões pedidas ao usuário

### Já decididas em 2026-12-10

| Item | Decisão |
|---|---|
| Escopo | Blockchain e Coinbase com código. Open Finance só como avaliação escrita |
| Redes | Ethereum, camadas 2 EVM, BNB Chain, Bitcoin e Solana |
| Confirmação automática | Desligada por padrão, ligável por conta, só para lote de rotina sem bloqueio e sem aviso |

### Desenho

| Item | Proposta |
|---|---|
| Começar a fase 8 | Com a avaliação das fases 0 a 7 pendente, como nas fases 6 e 7 |
| Crate novo | `pfip-connect`, separado de `pfip-market`, porque envia dados que identificam o usuário (seção 1) |
| Provedores (Q-58) | Alchemy para as redes EVM e a Solana, pelo protocolo padrão; mempool.space para o Bitcoin; URL trocável por rede (seção 2.3). Resolve a Q-58 |
| Taxa de rede | `fee` com ativo e quantidade, que reduz a posição sem gerar resultado, e o mês sai "a conferir" até a Q-82 (seção 2.5). Alternativa: `adjustment` e tolerância |
| Tolerância | Comparação exata. A configuração da rotina permite uma tolerância relativa |
| Ferramenta nova | `connection_list`, que não estava no catálogo. Sem ela, o bloco Conexões do dashboard não teria ferramenta MCP correspondente |
| Alerta novo | `batch_review`, que não estava na lista. Sem ele, um lote de rotina em conferência só apareceria em `overview_get` |
| Tokens lidos | Só os cadastrados com contrato na rede. Sem descoberta de tokens |
| Bitcoin | Só os endereços cadastrados, sem `xpub` |
| Leitura ao vivo | `wallet_balance_get` com `refresh = true` lê sem gravar. Quem grava e mexe em alerta é só a rotina |
| Histórico das leituras | `wallet_reading` guarda todas as leituras, como dado de origem (seção 2.15) |
| Staking dentro da Coinbase | `staking_transfer` e `unstaking_transfer` sem lançamento (seção 2.10) |

### Pontos sem confirmação

| Ponto | O que se achou | Como a fase trata |
|---|---|---|
| Endereço de troco no Bitcoin | Nem toda carteira documenta se usa um endereço só ou troca o endereço de troco | Cada endereço é cadastrado. Na avaliação, confere-se se o saldo lido bate com o da carteira. Se ela trocar de endereço, a leitura por `xpub` vira uma decisão nova |
| Ed25519 na Coinbase | As duas páginas oficiais se contradizem | Só ECDSA com ES256 |
| Tipo das recompensas de staking na Coinbase | Nenhum tipo documentado. `earn_payout` é o mais próximo. Os testes com a API, em 2026-12-10, mostraram também `interest` e `incentives_rewards_payout` creditando criptoativo | `earn_payout`, `interest` e `incentives_rewards_payout` viram `reward` (seção 2.16). Outro tipo vira linha não interpretada, e a IA resolve |
| `id` da API igual ao `ID` do CSV | Não documentado | A duplicata é pega também pelo `fingerprint` (seção 2.10) |
| Remoção de campos na página de transações da Coinbase | A página fala em campos removidos "em 7 de fevereiro", sem o ano | O importador falha com linha não interpretada, e não em silêncio, se um campo usado sumir |
| Redes do Alchemy no plano gratuito | O plano diz "todas as redes principais", sem lista | Conferido rede a rede na implementação (seção 2.3) |
| Perda do Etherscan gratuito em Base, BNB e Optimism | A lista oficial confirma; a data, perto de novembro de 2025, só em fonte secundária | Não muda a proposta |

### Questão nova

| Id | Questão | Quando |
|---|---|---|
| Q-82 | Taxa de rede paga em criptoativo: se é alienação para o imposto, e com que custo | Antes de a fase 8 sair da avaliação, se a taxa em quantidade for aprovada |

---

## 5. Critérios de pronto

- **Casos conferidos à mão antes do código:**
  - conversão do inteiro da rede para decimal com 18, 9, 8 e 6 casas, incluindo zero, um wei e o maior valor que cabe; um valor acima disso dá `out_of_range`;
  - saldo de Bitcoin com entradas e saídas confirmadas;
  - conferência com `match`, `mismatch`, `not_in_ledger`, `not_on_chain`, `unreadable` e `not_tracked`; soma de ETH em três redes; tolerância zero e diferente de zero;
  - posição na data da leitura, com lançamento no mesmo dia e no dia seguinte;
  - taxa de rede em quantidade: quantidade e custo total depois de uma taxa, preço médio igual, sem resultado, e o mês "a conferir";
  - validação de endereço EVM com e sem EIP-55, Bech32, Bech32m e Base58Check válidos e com o dígito errado, Solana com 31 e 32 bytes.
- **Propriedades:**
  - a conferência é a mesma em qualquer ordem das leituras;
  - a soma por rede é igual à quantidade na rede;
  - a conversão do inteiro da rede, ida e volta, preserva o valor.
- **Leitores** (`pfip-connect`), contra servidor HTTP local, com respostas sintéticas: saldo nativo e de token em cada família, incluindo os dois programas de tokens da Solana; rede fora do ar; resposta 429 com `Retry-After`; resposta malformada; endereço e chave que não aparecem em mensagem de erro.
- **Coinbase:**
  - JWT conferido com um par de chaves P-256 gerado no teste: cabeçalho, declarações, `uri` e validade de 120 segundos;
  - chave só de leitura aceita; com permissão de negociar ou de transferir, recusada sem gravar; Ed25519 recusada; falha na verificação recusa;
  - chave que ganhou permissão para a rotina;
  - paginação por `next_uri` e parada na página que passa do início;
  - importador `coinbase_api` com cada linha da tabela da seção 2.10, troca pareada com a Q-56, tipo desconhecido e posições declaradas;
  - mesma operação vinda do CSV e da API: duplicata pega por `external_id` e, sem ele, pelo `fingerprint`;
  - `overlap_days` não duplica lançamento.
- **Correções dos primeiros testes (seção 2.16):**
  - `interest` e `incentives_rewards_payout` em criptoativo viram `reward`; numa conta em moeda, linha não interpretada;
  - ativo novo de código conhecido sai com `identifiers.coingecko_id`; o desconhecido gera `missing_coingecko_id`, que impede a confirmação automática e some com o identificador enviado em `new_assets`;
  - `price_refresh` com `fx_from` pede a PTAX desde essa data; `fx_from` depois de `as_of` ou com `include_fx = false` é recusado; o bloqueio `missing_fx_rate` traz a chamada;
  - `connection_list` com a chave do Alchemy e sem conta `crypto_wallet` mostra a carteira com `account_id: null`; sem chave nem nó, não a mostra.
- **Rotinas:** `wallet_sync` e `coinbase_sync` sem conexão (`skipped`), com sucesso, falha parcial e falha total; alerta aberto, mantido em `unreadable` e fechado; `batch_review` aberto e fechado ao confirmar e ao descartar; confirmação automática com validação limpa e recusada com um aviso; desfazer a confirmação automática.
- **Capacidades:** contrato, perfil e ausência de segredo e de endereço na saída das 2 ferramentas; validação de `external_refs` e `identifiers.chains` em `account_upsert` e `asset_upsert`.
- **Contratos:** catálogo MCP (83) no retrato, OpenAPI e fixtures (44) atualizados, fixtures decodificados no frontend.
- **Migração `0010`:** índices únicos de `document.sha256` e de `alert` preservados (FDB-18); exportação lógica com 43 tabelas.
- **Carteira de demonstração:** carteira com um endereço fictício em duas redes (Ethereum e Arbitrum), ETH nas duas, um token e uma leitura gravada com uma diferença; conta da Coinbase com um lote da rotina em conferência. As leituras e o lote saem das rotinas de verdade, sobre fontes sintéticas. Os fixtures anteriores são regerados.
- **Verificações:** `cargo fmt`, `clippy -D warnings` com a regra de ponto flutuante ativa em `pfip-connect`, testes do workspace e do frontend, `cargo audit` e `check-docs` limpos; cobertura de linhas acima de 80%. Nenhum teste chama a rede de verdade.
- **Documentos atualizados:**
  - [visao-geral.md](../../integracoes/visao-geral.md), [dados-de-mercado.md](../../integracoes/dados-de-mercado.md) e [importacao.md](../../integracoes/importacao.md);
  - [contas-e-instituicoes.md](../../dominio/contas-e-instituicoes.md), [lancamentos.md](../../dominio/lancamentos.md) e [classes-de-ativos.md](../../dominio/classes-de-ativos.md);
  - [seguranca.md](../../arquitetura/seguranca.md), [backend.md](../../arquitetura/backend.md), [banco-de-dados.md](../../arquitetura/banco-de-dados.md), [api-http.md](../../arquitetura/api-http.md) e [operacao.md](../../arquitetura/operacao.md);
  - [ferramentas.md](../../ia/ferramentas.md), [servidor-mcp.md](../../ia/servidor-mcp.md), [rotinas.md](../../ia/rotinas.md) e [fluxos-de-trabalho.md](../../ia/fluxos-de-trabalho.md);
  - [dashboard.md](../../interface/dashboard.md), o glossário e as [questões em aberto](../questoes-em-aberto.md): Q-58 resolvida; Q-82 nova.
- **Critérios de saída de [fases.md](../fases.md),** demonstrados pelo usuário com o banco real:
  1. o saldo de uma carteira foi conferido automaticamente com as posições;
  2. um lote foi criado por rotina a partir de uma conexão.
