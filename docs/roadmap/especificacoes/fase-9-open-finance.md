# Especificação — Fase 9: Open Finance

**Situação:** aprovada pelo usuário em 2026-12-10, com todas as propostas da [seção 4](#4-decisões-pedidas-ao-usuário). A condição da [seção 2.1](#21-credencial), a confirmação por escrito da Pluggy sobre a iniciação de pagamento, foi cumprida antes da construção. Construída em 2026-12-10, com as [evidências](fase-9-open-finance.tdd.md); a avaliação com o banco real está pendente. Os primeiros testes com a API, em 2026-12-10, levaram à correção da [seção 2.12](#212-investimentos-sem-ativo).  
**Roteiro:** [fases.md](../fases.md#fase-9-open-finance)  
**Decisão de arquitetura:** [ADR 0019](../../adr/0019-open-finance-pelo-meu-pluggy.md), aceita junto com esta especificação  
**Leia antes:**
- [fase 8](fase-8-conexoes-automaticas.md), cujas peças esta fase reaproveita;
- [integracoes/importacao.md](../../integracoes/importacao.md);
- [dominio/classes-de-ativos.md](../../dominio/classes-de-ativos.md);
- [dominio/lancamentos.md](../../dominio/lancamentos.md);
- [dominio/contas-e-instituicoes.md](../../dominio/contas-e-instituicoes.md#open-finance-como-alternativa-futura);
- [arquitetura/seguranca.md](../../arquitetura/seguranca.md).

> As fases 0 a 8 estão construídas, com a avaliação pendente. A regra de [fases.md](../fases.md) pede os critérios de saída da fase anterior antes de começar a seguinte. O usuário decidiu em 2026-12-10 começar a fase 9 antes disso, como nas fases 6 a 8 ([seção 4](#4-decisões-pedidas-ao-usuário)).

> **Só leitura.** A plataforma lê contas, investimentos e movimentações. Ela nunca chama uma operação de pagamento. A Pluggy não oferece chave só de leitura, e por isso a [seção 2.1](#21-credencial) condiciona a fase à confirmação de que a aplicação não pode iniciar pagamento ([ADR 0008](../../adr/0008-ia-escreve-sem-movimentar-dinheiro.md)).

> **Fatos externos verificados em 2026-12-10**, na documentação pública da Pluggy citada em cada seção. A maior parte das páginas não tem data. O que não se achou está dito, e a [seção 4](#pontos-sem-confirmação) diz como a fase trata cada caso.

---

## 1. Objetivo e escopo

No fim da fase 9, a rotina `pluggy_sync` lê todos os dias as instituições conectadas no Meu Pluggy. Para cada conta da plataforma ligada a uma instituição, ela faz três coisas:
- as movimentações novas dos investimentos viram um lote em conferência;
- as posições lidas são conferidas com o registro;
- o saldo em conta e o valor que a instituição mostra para a renda fixa e a previdência viram valores declarados.

A pessoa deixa de baixar extrato dessas instituições.

A avaliação da fase 8 mostrou o que o Meu Pluggy cobre ([contas-e-instituicoes.md](../../dominio/contas-e-instituicoes.md#open-finance-como-alternativa-futura)): saldos, renda fixa, fundos, ações e o histórico das movimentações, com limite de 5 conexões.

### Componentes novos

1. **Módulo `pluggy` em `pfip-connect`.** É o cliente da API: autenticação, itens, contas, investimentos e movimentações dos investimentos (seção 2.3). Fica no crate das conexões porque envia dados que identificam o usuário ([ADR 0018](../../adr/0018-conexoes-so-de-leitura-em-crate-proprio.md)).
2. **Importador `pluggy_api` em `pfip-ingest`.** Transforma o documento gravado pela rotina em lançamentos propostos, posições declaradas e ativos novos (seção 2.5). Não faz chamada de rede.
3. **Rotina `pluggy_sync` em `pfip-app`.** Segue o desenho de `coinbase_sync` (seção 2.4).
4. **Alerta `connection_attention`**, novo. Avisa do que só a pessoa resolve fora da plataforma: autorização perto de vencer, item com erro, dado parado e segredo perto de vencer (seção 2.8).
5. **Linha de comando:** `pfip connect pluggy [--remove]`, e a linha da Pluggy em `pfip connect status` e em `pfip doctor` (seção 3.3).
6. **Reaproveitado da fase 8:**
   - a conferência de posição: `wallet_reading`, a regra de conferência, o alerta `wallet_mismatch` e a ferramenta `wallet_balance_get`, com a origem `pluggy` (seção 2.6);
   - o alerta `batch_review`, a confirmação automática por conta e o bloco Conexões.

### Fora do escopo

| Item | Motivo |
|---|---|
| Qualquer operação de pagamento, Pix, transferência ou boleto | Regra 6. O cliente não tem essas chamadas, nem para teste |
| Cartão de crédito (`type = CREDIT`) | Não é patrimônio investido. O roteiro trata receita e despesa por conversa ([fase 3](../fases.md#fase-3-alocação-e-aportes)) |
| Transações da conta corrente | Mesmo motivo. Só o saldo da conta entra |
| Criar ou renovar a conexão com o banco | Só pelo painel do Meu Pluggy. A API não lista nem atualiza esses itens ([Meu Pluggy](https://docs.pluggy.ai/en/docs/guides/meu-pluggy-personal-use)) |
| Atualização sob demanda | O item do Meu Pluggy não aceita atualização pela API ([item](https://docs.pluggy.ai/en/docs/connections/item)) |
| Webhooks | Exigem endereço público. A plataforma é local e lê uma vez por dia |
| COE, derivativos e opções | Não há tipo de ativo para eles ([classes-de-ativos.md](../../dominio/classes-de-ativos.md)). Viram linha não interpretada |
| Proventos de ações e FIIs | A API não tem tipo de movimentação para provento (seção 2.5). Continuam pela Movimentação da B3 |
| Outros agregadores | Belvo e Klavi não têm plano pessoal gratuito ([fase 8, seção 2.14](fase-8-conexoes-automaticas.md#214-open-finance-avaliação)) |

---

## 2. Regras

### 2.1 Credencial

**O que a Pluggy diz:**
- A chave de API dá acesso a todos os endpoints da API. Não existe chave com escopo nem só de leitura ([credenciais](https://docs.pluggy.ai/en/docs/security/credentials)).
- Os pagamentos usam a mesma credencial ([Smart Transfers](https://docs.pluggy.ai/en/docs/smart-transfers/creating-payment)), mas precisam ser habilitados para cada cliente, por contato comercial ([pagamentos](https://docs.pluggy.ai/en/docs/payments/overview)).
- Sem essa habilitação, a chamada de pagamento responde `403 PAYMENT_INITIATION_NOT_ALLOWED` ([pagamentos agendados](https://docs.pluggy.ai/en/docs/payments/scheduled-payments)).
- Todo pagamento exige ao menos uma aprovação do titular no banco. Depois de uma pré-autorização, porém, o Smart Transfers e o Pix Automático pagam sem nova aprovação ([Smart Transfers](https://docs.pluggy.ai/en/docs/smart-transfers/preauthorization), [Pix Automático](https://docs.pluggy.ai/en/docs/payments/pix-getting-started)).
- A documentação do Meu Pluggy não diz se a aplicação pessoal tem pagamentos habilitados.

**Condição da fase**, decidida pelo usuário em 2026-12-10:
- A construção só começa depois que a Pluggy confirmar por escrito que a aplicação usada não tem iniciação de pagamento habilitada. O canal é o suporte do Meu Pluggy, indicado no [guia](https://docs.pluggy.ai/en/docs/guides/meu-pluggy-personal-use).
- A condição foi cumprida antes da construção. O texto da mensagem não entra no repositório.
- A confirmação vale só para a aplicação de quem a pediu. Cada pessoa pede a sua antes de cadastrar a credencial ([operacao.md](../../arquitetura/operacao.md#open-finance-pelo-meu-pluggy)).

**Conferência a cada uso.** A implementação procura, na referência da API, uma consulta só de leitura dos pagamentos, como uma listagem, que responda `PAYMENT_INITIATION_NOT_ALLOWED` quando o produto não está habilitado.
- **Se existir,** o cadastro e cada execução da rotina fazem essa consulta. Qualquer resposta diferente da recusa barra a credencial: o cadastro não guarda nada, e a rotina termina com erro, sem ler.
- **Se não existir,** vale só a confirmação por escrito, e o risco fica registrado em [seguranca.md](../../arquitetura/seguranca.md#riscos-aceitos).
- Nas duas formas, a plataforma nunca chama uma operação que crie pagamento, nem para conferir.
- **Resultado da procura, em 2026-12-10:** a consulta não existe. As listagens de pedidos e intenções de pagamento, de destinatários, de clientes e de pré-autorizações do Smart Transfers documentam só a resposta `200`. A referência de erros liga `PAYMENT_INITIATION_NOT_ALLOWED` à criação de uma intenção de pagamento (`POST /payments/intents`), que a plataforma nunca chama. A conferência registra `no_check`, e vale a confirmação por escrito ([seção 2.11](#211-decisões-da-implementação)).

**Segredos:**
- `pluggy_client_id` e `pluggy_client_secret`, no armazenamento de segredos do sistema.
- Guardados só por `pfip connect pluggy`. `pfip secret set` recusa esses nomes, como recusa os da Coinbase.
- A chave de API que `POST /auth` devolve vale 2 horas ([autenticação](https://docs.pluggy.ai/en/docs/reference/authentication)). Fica só na memória, durante a execução.

**Validade do segredo:**
- O segredo do cliente vale 180 dias. Os gerados antes de 2026-11-24 vencem em 2027-11-24 ([credenciais](https://docs.pluggy.ai/en/docs/security/credentials)). A API não informa o vencimento.
- O cadastro grava a data em que foi feito, na configuração `pluggy_secret_registered_on`. Com 165 dias, abre o alerta `connection_attention`, motivo `secret_expiring`.
- `POST /auth` com `CLIENT_SECRET_EXPIRED` dá erro na rotina, com a dica de gerar outro segredo e rodar `pfip connect pluggy`.

**Lista de IPs permitidos.** A Pluggy aceita restringir a credencial a IPs ([credenciais](https://docs.pluggy.ai/en/docs/security/credentials)). A documentação da operação recomenda usar a lista quando o IP da máquina for fixo. A plataforma não exige.

### 2.2 Cadastro

**Fora da plataforma,** pelo [guia do Meu Pluggy](https://docs.pluggy.ai/en/docs/guides/meu-pluggy-personal-use):
1. conectar cada instituição no Meu Pluggy;
2. no painel da Pluggy, habilitar o conector MeuPluggy, em Personal, aba Direct Connectors;
3. em Applications, Demo, Connect Account, escolher MeuPluggy. Cada instituição vira um **item**;
4. copiar o identificador de cada item, e o identificador e o segredo do cliente.

A listagem de itens responde 403 no Meu Pluggy. Por isso a plataforma guarda o identificador de cada item.

**Na plataforma:**
1. `pfip connect pluggy` guarda a credencial (seção 3.3).
2. A pessoa pede à IA para ligar cada conta ao seu item, por `account_upsert`:

```json
{ "pluggy": { "item_id": "7c4f0b6e-0000-4000-8000-000000000001", "since": "2026-12-10", "auto_commit": false } }
```

| Campo | Regra |
|---|---|
| `item_id` | UUID. Um item liga a uma conta só. A conta é de modo `ledger` |
| `since` | Data a partir da qual as movimentações entram. O padrão é a data de São Paulo do cadastro. Antes dela, o histórico já veio pelos arquivos, e só a posição é conferida. A pessoa pode pôr uma data anterior para trazer histórico |
| `auto_commit` | Confirmação automática. O padrão é `false` (seção 2.9) |

- **Validação:** `item_id` fora do formato UUID, ou já usado em outra conta, dá `ValidationFailed` com o caminho do campo. A mensagem não repete o identificador.
- **Limite de 5 conexões:** é regra do Meu Pluggy e pode mudar, então a plataforma não o impõe. A documentação da operação o cita.
- **Renovação:** depois de renovar a autorização, o identificador do item pode mudar ([guia](https://docs.pluggy.ai/en/docs/guides/meu-pluggy-personal-use)). O alerta da seção 2.8 diz para atualizar `item_id` na conta.

### 2.3 Leitura

**API usada**, verificada em 2026-12-10:

| Chamada | Uso | Fonte |
|---|---|---|
| `POST /auth` | `clientId` e `clientSecret` dão `apiKey`, enviada no cabeçalho `X-API-KEY` | [autenticação](https://docs.pluggy.ai/en/reference/auth/auth-create) |
| `GET /items/{id}` | `status`, `executionStatus`, `statusDetail`, `lastUpdatedAt`, `consentExpiresAt`, `error` | [item](https://docs.pluggy.ai/en/reference/items/items-retrieve) |
| `GET /accounts?itemId=` com `type = BANK` | Saldo das contas correntes e de poupança | [contas](https://docs.pluggy.ai/en/reference/account/accounts-list) |
| `GET /v2/investments?itemId=` | Investimentos do item, por cursor `after`/`next` | [investimentos](https://docs.pluggy.ai/en/reference/investment/investments-list-by-cursor) |
| `GET /v2/investments/{id}/transactions` | Movimentações de cada investimento, com `dateFrom`, por cursor | [movimentações](https://docs.pluggy.ai/en/reference/investment/investment-transactions-list-by-cursor) |

- **Versões:** a fase usa as chamadas `v2` onde existem. A `GET /transactions` da v1 deixa de existir em 2026-12-31 para as aplicações antigas ([transações](https://docs.pluggy.ai/en/docs/products/transactions)), e a v2 é o caminho documentado. Que a v2 responde para os itens do Meu Pluggy só se confirma na primeira leitura real.
- **Números:** a API manda valores e quantidades como número JSON, declarado `double`, sem precisão definida ([contas](https://docs.pluggy.ai/en/reference/account/accounts-list)).
  - O cliente lê o texto do número como veio e o converte para decimal exato, sem passar por ponto flutuante.
  - Um número com expoente é convertido exatamente. Um valor que não cabe no decimal vira erro `out_of_range` daquele campo, e a linha vira não interpretada.
  - A leitura do texto do número é local ao cliente. O recurso `arbitrary_precision` do `serde_json` não é ligado no workspace, porque mudaria o comportamento de todos os crates.
- **Limites:** 360 chamadas por minuto, por IP e por endpoint. A resposta 429 traz `Retry-After` ([limites](https://docs.pluggy.ai/en/docs/reference/rate-limits)). A cota mensal do Open Finance, como 120 leituras de saldo de investimento por mês, não é atingida com uma leitura por dia ([cotas](https://docs.pluggy.ai/en/docs/open-finance/rate-limits)).
- **Consumo:** as chamadas contam no registro de consumo com o provedor `pluggy`, em chamadas. Uma execução faz 1 autenticação, mais, por item, 3 chamadas e uma por investimento: com 5 itens e 20 investimentos em cada, perto de 116. O teto mensal da rotina é 10.000 chamadas. Passar dele deixa os itens restantes sem leitura até o mês seguinte.

**Situação do item:**

| `status` | `executionStatus` | O que a rotina faz |
|---|---|---|
| `UPDATED` | `SUCCESS` | Lê tudo |
| `UPDATED` | `PARTIAL_SUCCESS` | Lê só os produtos com `statusDetail.<produto>.isUpdated = true` ([erros](https://docs.pluggy.ai/en/docs/connections/errors-validations)). O item fica `partial` |
| `UPDATING` | qualquer | Não lê. O item fica `partial` e é lido na próxima execução |
| `LOGIN_ERROR`, `OUTDATED`, `WAITING_USER_INPUT` | qualquer | Não lê. Abre `connection_attention`, motivo `item_error`, com o código de `error.code`. Isso inclui `USER_AUTHORIZATION_EXPIRED`, a autorização vencida ([guia](https://docs.pluggy.ai/en/docs/guides/meu-pluggy-personal-use)) |
| outro valor | qualquer | Não lê. Item `partial`, com o valor no resumo da execução |

**Data da leitura.** É a data de São Paulo de `lastUpdatedAt` do item, quando o Meu Pluggy atualizou os dados, e não a data em que a rotina rodou. Posições e valores declarados valem nessa data. A hora fica em `read_at`.

### 2.4 Rotina `pluggy_sync`

| Item | Valor |
|---|---|
| Agenda padrão | `daily 20:12`, antes do retrato diário (seção 4) |
| Dependências | Nenhuma |
| Configuração | `{"overlap_days": 7, "stale_days": 3, "consent_warning_days": 30}` |
| Autor das escritas | `system:pluggy_sync` |

**Passos:**

1. **Sem trabalho:** sem a credencial, ou sem conta com `external_refs.pluggy`, termina `skipped`, com o motivo.
2. **Autenticação e conferência:** autentica e faz a conferência de pagamento da seção 2.1, se ela existir. Falha nas duas é erro da rotina, sem ler nada.
3. **Itens:** para cada conta ligada, lê o item e aplica a tabela da seção 2.3.
4. **Início:** a data do lançamento mais recente da conta vindo de `pluggy_api`, menos `overlap_days`, e nunca antes de `since`. Sem nenhum, `since`.
5. **Leitura:** contas `BANK`, investimentos e as movimentações de cada investimento desde o início.
6. **Filtro de movimentações conhecidas:** tira as que já vieram, pela mesma regra de `coinbase_sync` ([fase 8, seção 2.9](fase-8-conexoes-automaticas.md#29-rotina-coinbase_sync)). Fica de fora o identificador que já está:
   - em `external_id` de um lançamento ativo da conta;
   - numa linha de lote vivo;
   - numa linha de lote da rotina descartado;
   - num documento `connection_data` anterior da conta, com situação final.
7. **Documento:** com movimentação nova, grava um documento `connection_data` por conta: `application/json`, nome `pluggy-AAAA-MM-DD.json`, com o item, as contas, os investimentos e as movimentações novas. Os objetos vão como vieram, e cada número fica com o texto original. Sem movimentação nova, o documento só é gravado para um ajuste de precisão (seção 2.14).
8. **Lote:** com movimentação nova, roda o importador `pluggy_api`, cria o lote com `created_by = system:pluggy_sync` e valida. Se todas as linhas forem deixadas de fora por regra, grava só o documento, como na fase 8.
9. **Confirmação:** com `auto_commit = true` e a validação sem bloqueio e sem aviso além de `skipped_line`, confirma o lote. Nos outros casos, o lote fica em conferência e abre `batch_review`, com o título "Lote do Open Finance aguardando conferência".
10. **Posições:** confere as posições (seção 2.6) e propõe os ajustes de precisão (seção 2.14).
11. **Valores:** grava os valores declarados (seção 2.7).
12. **Alertas de atenção:** abre, mantém ou fecha `connection_attention` (seção 2.8).

**Resultado:** `ok` com todos os itens lidos; `partial` com algum item sem leitura; `error` quando nenhum item foi lido ou a autenticação falhou. O resumo traz a contagem por item e por situação. Não traz identificador do item, valor nem quantidade.

### 2.5 Importador `pluggy_api`

Lê o documento da rotina e produz lançamentos propostos, posições declaradas e ativos novos. Um `format` diferente de `pfip.pluggy_api.v1` é recusado.

```json
{
  "format": "pfip.pluggy_api.v1",
  "read_at": "2026-12-10T23:15:00Z",
  "item": { "status": "UPDATED", "executionStatus": "SUCCESS", "lastUpdatedAt": "2026-12-10T09:12:00Z" },
  "accounts": [ { "id": "…", "type": "BANK", "subtype": "CHECKING_ACCOUNT", "balance": 1520.35, "currencyCode": "BRL" } ],
  "investments": [ { "id": "…", "type": "FIXED_INCOME", "subtype": "CDB", "code": "…", "issuer": "Banco Fictício S.A.", "quantity": 10, "amount": 10432.18, "dueDate": "2028-01-15T00:00:00Z", "rateType": "CDI", "rate": 110 } ],
  "transactions": [ { "investment_id": "…", "transaction": { "id": "…", "type": "BUY", "date": "2026-12-08T00:00:00Z", "quantity": 10, "value": 1000, "amount": 10000 } } ]
}
```

**Classe do ativo**, por `type` e `subtype` ([investimentos](https://docs.pluggy.ai/en/docs/products/investments)):

| `type` | `subtype` | `asset_kind` |
|---|---|---|
| `FIXED_INCOME` | `CDB`, `LC` | `bank_bond` |
| `FIXED_INCOME` | `LCI`, `LCA`, `CRI`, `CRA`, `LIG`, `LCD` | `exempt_bond` |
| `FIXED_INCOME` | `DEBENTURES`, `CORPORATE_DEBT` | `corporate_bond` |
| `FIXED_INCOME` | `TREASURY` | `treasury` |
| `MUTUAL_FUND` | todos | `fund` |
| `EQUITY` | `STOCK` | `stock_br` |
| `EQUITY` | `BDR` | `bdr` |
| `EQUITY` | `REAL_ESTATE_FUND` | `fii` |
| `ETF` | `ETF` | `etf_br` |
| `SECURITY` | `PGBL`, `VGBL`, `RETIREMENT` | `pension` |
| `COE`, `OTHER`, e `EQUITY` com `DERIVATIVES` ou `OPTION` | — | Linha não interpretada |
| `FIXED_INCOME` com `LF`, ou `subtype` desconhecido | — | Linha não interpretada, com o tipo no motivo. A lista de subtipos difere entre as páginas e é tratada como aberta |

**Ativo**, nesta ordem:
1. o mapa de investimentos, `import.pluggy_investment_map`, que guarda o ativo escolhido para cada `id` de investimento na confirmação de um lote, como o mapa de instituições;
2. um ativo do catálogo com o mesmo identificador:
   - `code` para ações, FIIs, ETFs e BDRs (o código de negociação);
   - `code` para fundos (o CNPJ);
   - `isin`, quando o catálogo tem;
   - nome e vencimento para o Tesouro;
3. para a renda fixa bancária, um único ativo com o mesmo `issuerCNPJ`, indexador, taxa e vencimento;
4. senão, um ativo novo no lote, com o aviso `uncertain_asset_kind` quando a classe veio só do subtipo.

Sem movimentação nova não há lote, e o investimento que nenhuma dessas regras resolve fica sem ativo. A [seção 2.12](#212-investimentos-sem-ativo) diz como ele aparece, como a pessoa o liga a um ativo e como os dados da instituição completam o catálogo.

**Movimentação**, por `type` da movimentação ([movimentações](https://docs.pluggy.ai/en/docs/products/investment-transactions)):

| `type` | Renda fixa | Fundo | Ação, FII, ETF, BDR | Previdência |
|---|---|---|---|---|
| `BUY` | `buy` | `buy` | `buy` | Linha deixada de fora (`skipped_line`): a previdência é acompanhada pelo valor |
| `SELL` | `redemption` | `redemption` | `sell` | Idem |
| `INTEREST` | `interest` | Não interpretada | Não interpretada: pode ser dividendo, JCP ou rendimento, e a IA resolve com a descrição | Idem |
| `AMORTIZATION` | `amortization` | `amortization` | `amortization` | Idem |
| `TAX` | `tax_withheld` | `come_cotas` com quantidade; sem ela, `tax_withheld` | `tax_withheld` | Idem |
| `TRANSFER` | `transfer_in` com `CREDIT`, `transfer_out` com `DEBIT`, com o aviso para identificar a outra conta, como na Coinbase | Idem | Idem | Idem |
| outro | Não interpretada | Não interpretada | Não interpretada | Não interpretada |

- **Data:** a data de `date`, que a documentação chama de realização. `tradeDate` aparece como liquidação. A comparação com a B3 na avaliação confirma a leitura (seção 4).
- **Valores:**
  - A quantidade vem de `quantity` e o preço unitário de `value`.
  - O valor bruto vem de `amount`, e o líquido de `netAmount`.
  - Os custos de `expenses` entram como custos da operação, e `incomeTax` e `iof` entram como imposto retido da operação.
  - Quando a quantidade vezes o preço não dá o valor bruto, vale o valor, como na B3.
- **Identificador:** `external_id` é o `id` da movimentação. A documentação não diz se esse `id` se mantém entre atualizações, e por isso a duplicata também é pega pelo `fingerprint`.
- **Duplicata com os arquivos:** a mesma operação vinda da planilha da B3 e da API é pega pelo `fingerprint` quando data, ativo, quantidade e valor bruto coincidem. Depois de ligar a conta, a documentação recomenda parar de importar a Negociação da B3 dessa conta. A Movimentação continua, por causa dos proventos.
- **Posições declaradas:** para cada investimento com `status = ACTIVE`, a quantidade em `quantity`, na data da leitura. A previdência não tem posição declarada, só valor (seção 2.7).

### 2.6 Conferência de posição

A conferência reaproveita a da carteira ([fase 8, seção 2.4](fase-8-conexoes-automaticas.md#24-conferência)):
- **Leituras:** gravadas em `wallet_reading`, com `network = pluggy`.
- **Comparação:** cada quantidade lida é comparada com a posição da conta na data da leitura. Com lote em conferência, a posição usada é a esperada depois do lote. Quando a instituição e o registro têm números de casas diferentes, vale a [seção 2.14](#214-precisão-das-quantidades).
- **Situações:** as mesmas seis, de `match` a `not_tracked`.
- **Diferença:** abre `wallet_mismatch`, com `source = pluggy_sync`.
- **Consulta:** `wallet_balance_get` aceita as contas ligadas a um item.
- **Sem leitura:** um ativo da conta que não aparece em nenhum investimento do item fica `not_on_chain`, com o rótulo "Não aparece na instituição". A exceção é o ativo de uma classe que tem investimento sem ativo no item: ele fica `unreadable`, com o motivo `unresolved_investment` ([seção 2.12](#212-investimentos-sem-ativo)).
- **Fora da conferência:** a previdência, que só tem valor, e os ativos com classe não interpretada ficam `not_tracked`.

### 2.7 Valores declarados

O valor que a instituição mostra é o valor do extrato. Pela [ordem de preferência](../../dominio/classes-de-ativos.md#ordem-de-preferência), o valor declarado na data vale mais que a curva. A rotina grava valores declarados na data da leitura, com a origem `pluggy_sync`:

| O quê | Valor | Condição |
|---|---|---|
| Saldo em conta (`cash`, BRL) | Soma de `balance` das contas `BANK` do item | Sempre |
| Renda fixa bancária, isenta e de crédito | `amount`, o valor bruto | Posição em `match` |
| Previdência (`pension`) | `amount` | O ativo já está na conta |

- `automaticallyInvestedBalance` não é somado ao saldo, como pede a [documentação](https://docs.pluggy.ai/en/docs/products/accounts) para parte dos bancos. O que a instituição aplica sozinha aparece como investimento.
- Fundos, ações, FIIs, ETFs e Tesouro não recebem valor declarado, porque a cota e a cotação vêm das fontes de mercado.
- **Auditoria:** cada valor gravado é uma escrita auditada, com o autor `system:pluggy_sync`, que `audit_undo` desfaz. Um valor da mesma conta, ativo e data é substituído, e não duplicado.

### 2.8 Alerta `connection_attention`

| Campo | Valor |
|---|---|
| `group_key` | `connection_attention:{account_id}:{reason}`, ou `connection_attention:pluggy:secret_expiring` |
| `subject` | A conta, ou a conexão no caso do segredo |
| `data` | `reason`, `item_status`, `error_code`, `consent_expires_at`, `last_updated_at`, `days` |

| `reason` | Quando abre | Severidade | O que a pessoa faz | Fecha quando |
|---|---|---|---|---|
| `consent_expiring` | `consentExpiresAt` em até `consent_warning_days` dias | `attention`; `urgent` com 7 dias ou menos | Renova a autorização no Meu Pluggy e, se o item mudar, atualiza `item_id` | O vencimento passa para além do prazo |
| `item_error` | O item está em `LOGIN_ERROR`, `OUTDATED` ou `WAITING_USER_INPUT` | `attention` | Resolve no Meu Pluggy. O texto traz o código do erro | O item volta a `UPDATED` |
| `stale_item` | `lastUpdatedAt` com mais de `stale_days` dias | `attention` | Confere a conexão no Meu Pluggy | Uma leitura mais nova |
| `secret_expiring` | 165 dias depois do cadastro da credencial | `attention`; `urgent` com 175 dias | Gera outro segredo e roda `pfip connect pluggy` | Um cadastro novo |

O texto do alerta é em português e não traz identificador do item nem valor.

### 2.9 Confirmação automática

Valem as regras da [fase 8, seção 2.11](fase-8-conexoes-automaticas.md#211-confirmação-automática), com `external_refs.pluggy.auto_commit`:
- desligada por padrão;
- ligada conta a conta, por `account_upsert`;
- só para o lote da rotina, sem bloqueio e sem aviso além de `skipped_line`.

O aviso de ativo novo (`uncertain_asset_kind`) e o de transferência deixam o lote em conferência.

### 2.10 O que sai da máquina e o que fica registrado

| Destino | O que recebe |
|---|---|
| Pluggy | O identificador e o segredo do cliente, na autenticação, e os identificadores dos itens e dos investimentos, nas leituras |

- **O que a Pluggy guarda:** o Meu Pluggy guarda as credenciais de banco das conexões feitas fora do Open Finance ([privacidade do Meu Pluggy](https://meu.pluggy.ai/legal/privacidade)). Essa guarda é escolha do usuário, feita no Meu Pluggy, fora da plataforma. Fica registrada em [seguranca.md](../../arquitetura/seguranca.md#riscos-aceitos).
- **O que não vai para o registro de execução:** identificador do cliente ou do item, segredo, chave de API, valor, quantidade e nome de investimento. O registro leva o nome da rotina, a situação de cada item por posição, a duração e o tipo de erro.
- **Mensagens de erro:** uma mensagem de erro da Pluggy, inclusive `providerMessage`, é reescrita antes de chegar a uma resposta ou a um registro.

### 2.11 Decisões da implementação

Tomadas em 2026-12-10, durante a implementação, para fechar pontos que as seções acima deixavam abertos.

| Ponto | Decisão |
|---|---|
| Conferência de pagamento | Sem consulta só de leitura (seção 2.1). O cliente autentica e responde `no_check`. Os valores possíveis são `payments_not_allowed`, `no_check` e `payments_allowed`; o cadastro recusa o último. O resultado e a data ficam na configuração `pluggy_payment_check`, mostrada por `connection_list`, `pfip connect status` e `pfip doctor` |
| Estado dos itens | A configuração `pluggy_items` guarda, por conta ligada, o que a rotina viu do item na última execução: `status`, `executionStatus`, código do erro, `lastUpdatedAt`, vencimento da autorização, resultado e hora. É metadado operacional, sem auditoria, e não leva o identificador do item. `connection_list` e `pfip doctor` leem dela, sem chamar a Pluggy |
| Resultado por item | `read` (inclusive `PARTIAL_SUCCESS` com os três produtos atualizados); `partial` (`PARTIAL_SUCCESS` lido em parte, ou sem `statusDetail`, quando nada é lido); `waiting` (`UPDATING` ou situação desconhecida, a ler na próxima: corrige o `partial` da tabela da seção 2.3); `attention` (`LOGIN_ERROR`, `OUTDATED`, `WAITING_USER_INPUT`); `error` e `error_transient` (falha permanente ou que passa tentando de novo); `budget_exhausted` (teto mensal atingido). A rotina é `ok` com todos os itens em `read`, e `partial` com algum lido. Sem nenhum lido, é erro: `internal` quando algum item pode passar na próxima tentativa (`error_transient`, `waiting`, `partial`), senão `not_supported` |
| Mapa de investimentos | Guardado em `import.pluggy_investment_map`. O importador recebe o mapa junto com o de instituições, com chaves `pluggy_investment:<id do investimento>`, e a linha leva `source_ref = pluggy_investment:<id>`. A confirmação do lote grava o ativo escolhido para cada chave |
| Ativo novo | Ações, FIIs, ETFs e BDRs pelo código de negociação. Os outros, pela referência `PLUGGY:<id do investimento>`, só dentro do lote (`ref_only`), porque não há código público. A renda fixa bancária leva emissor, indexador, taxa e vencimento nos termos |
| Saldo em conta | Valor declarado num ativo `cash` em BRL ativo, o `BRL` primeiro. Se não existir, a rotina cria o ativo `BRL`, com auditoria, antes de gravar o valor. Soma só as contas `BANK` em BRL com saldo legível. Não grava nada sem conta `BANK`, com o produto de contas não atualizado ou com total negativo. Isso detalha o "sempre" da seção 2.7 |
| Valor negativo | O valor bruto negativo de renda fixa ou previdência não é gravado |
| Previdência | Não tem movimentação no lote, e por isso nunca entra no mapa de investimentos. O ativo vem do mapa, do ISIN ou, senão, de um plano de previdência ativo com valor declarado na conta: primeiro o de mesmo nome, sem acento nem caixa; depois, sobrando um investimento e um plano, um ao outro. Fora disso, o investimento fica sem ativo, e nada é adivinhado. O valor é gravado quando o ativo tem posição ou valor declarado na conta |
| Termos da renda fixa | O passo 3 da resolução do ativo (seção 2.5) vale para a renda fixa bancária, a isenta e a de crédito, e precisa de indexador conhecido |
| Origem do valor declarado | `statement`, a origem do valor de extrato. O autor `system:pluggy_sync` e a nota dizem que veio do Open Finance. Um valor igual na mesma conta, ativo e data não é gravado de novo |
| `expenses` | `iofProvision` é ignorado: é provisão, e não imposto retido. Os 10 campos de custo documentados somam em `fees`; `incomeTax` e `iof`, em `tax_withheld`. Outro campo com valor diferente de zero deixa a movimentação não interpretada. Custos que somam zero deixam `fees` vazio, como a linha da B3, para o `fingerprint` bater |
| Paginação | Contas por `page` e `totalPages`; investimentos e movimentações pelo cursor `next`, que é uma *query string* seguida no mesmo caminho. Página repetida, cursor com mais de 4.096 caracteres ou mais de 1.000 páginas dão resposta malformada |
| Resposta 429 | Até 3 novas tentativas, esperando `Retry-After`, no máximo 30 segundos; sem o cabeçalho, 1 segundo. Esgotadas, o item fica `error_transient` |
| Chave de API | Renovada com 100 minutos, antes das 2 horas de validade |
| Números | Toda resposta passa por `quote_json_numbers`, de `pfip-domain`, que o cliente e o importador usam: cada número vira texto JSON com o texto original, antes do `serde_json`. O documento `connection_data` guarda os números assim, e não como no exemplo da seção 2.5; o importador aceita as duas formas |
| Fechamento de `item_error` | O alerta fecha quando o item sai de `LOGIN_ERROR`, `OUTDATED` e `WAITING_USER_INPUT`, inclusive para `UPDATING`, e não só ao voltar a `UPDATED` (seção 2.8) |
| Fechamento de `secret_expiring` | `pfip connect pluggy` grava a data do cadastro novo, e o alerta fecha na execução seguinte da rotina, que precisa de conta ligada e de autenticação aceita |
| Configurações da migração | As configurações da seção 3.1 são gravadas no primeiro uso, e não pela migração `0011`. A migração muda as listas de rotinas, de `alert.kind` e de `wallet_reading.source`; `wallet_reading.network` não tem lista |
| URL da API | `PFIP_PLUGGY_BASE_URL` e `--base-url` só aceitam endereço local, como a Coinbase |
| Item ausente | Resposta 404 do item é `error`, com a dica de conferir `item_id` |
| Instituição no dashboard | A linha de cada conta ligada mostra o nome da conta, com link, e não o da instituição: `connection_list` não traz a instituição, e o nome da conta costuma trazê-la |
| Demonstração | A carteira de demonstração liga a Corretora Serra a um item fictício. A rotina de verdade roda sobre respostas sintéticas, sem rede, e deixa um lote em conferência, uma leitura em `match` e o alerta `consent_expiring` |

### 2.12 Investimentos sem ativo

Decidida em 2026-12-10, depois dos primeiros testes com a API.

**O problema.** Os títulos do Tesouro e os CDBs que vieram da posição da B3 estão no catálogo sem vencimento, emissor, indexador nem taxa. As regras da seção 2.5 não os acham:
- o Tesouro precisa de nome e vencimento;
- a renda fixa bancária precisa de emissor, indexador, taxa e vencimento.

Sem movimentação nova não há lote, e por isso o mapa de investimentos também não é gravado. A conferência lia zero para esses ativos e abria `wallet_mismatch` com "Não aparece na instituição", sem a instituição dizer isso.

**Regra:** os dados do Open Finance valem mais que os da importação da B3.

| Regra | Como funciona |
|---|---|
| Lista | A rotina guarda em `pluggy_items`, por conta, os investimentos ativos que ficaram sem ativo: `investment_id`, `name`, `kind` (a classe da tabela da seção 2.5) e, quando a instituição traz, `code`, `isin`, `maturity_date`, `issuer` e `issuer_cnpj`. Sem quantidade nem valor. A lista é refeita a cada leitura dos investimentos, e `connection_list` a mostra em `pluggy.item.unresolved_investments`. Não vai para o resumo da execução nem para o registro de execução (seção 2.10) |
| Ligação | A ferramenta nova `pluggy_investment_link` grava no mapa de investimentos o ativo de cada investimento, sem lote. Recebe de 1 a 200 pares `investment_id` → `asset_id`. O `investment_id` é um UUID, e o ativo precisa existir e estar ativo. Um investimento repetido na mesma chamada é recusado. Uma ligação nova troca a anterior. A chamada é auditada, e `audit_undo` volta o mapa ao que era, como na confirmação de lote. A próxima leitura usa a ligação; para não esperar, `routine_run` com `pluggy_sync` |
| Conferência | Um ativo da conta que nenhum investimento do item resolve, de uma classe que tem investimento sem ativo no item, fica `unreadable` com o motivo novo `unresolved_investment`, em vez de `not_on_chain`. Como em toda leitura `unreadable`, o alerta vivo do ativo fica como está; ele fecha quando o ativo, já ligado, ler `match` |
| Dados do ativo | Para cada ativo resolvido, a rotina compara o catálogo com os dados da instituição, nos mesmos campos de um ativo novo (seção 2.5): `identifiers.isin`; `identifiers.cnpj` nos fundos; `terms.issuer`, `terms.issuer_cnpj` e `terms.maturity_date` na renda fixa e no Tesouro; e `terms.indexer` e `terms.rate` na renda fixa. O campo que falta ou difere passa a ser o da instituição, por `asset_upsert` com o autor `system:pluggy_sync`, auditado e desfeito por `audit_undo`. Desfeito, o campo volta na leitura seguinte, porque a instituição prevalece. Quando dois investimentos do mesmo ativo trazem valores diferentes num campo, o campo fica como está. Nome, código, classe e o resto do ativo não mudam |
| Resumo | O resumo de cada item ganha `assets_updated`, o número de ativos cujos dados mudaram. `investments_without_asset` continua sendo o tamanho da lista |

### 2.14 Precisão das quantidades

Aprovada em 2026-12-10, depois dos primeiros testes com a API. O número 2.13 fica com a correção do importador, feita em paralelo.

**O problema.** Cada instituição informa a quantidade com o próprio número de casas decimais. O registro guarda as casas de onde o lançamento veio. Por exemplo:
- a posição da B3 traz o Tesouro com 2 casas, e o Open Finance pode informar o mesmo título com 8;
- a posição de um fundo ou CDB pode vir com menos casas que as movimentações do próprio Open Finance;
- uma instituição pode arredondar a última casa, e outra, cortar.

A comparação exata da seção 2.6 deixa esses ativos em `mismatch` a cada leitura, com o alerta aberto para sempre. Sem `match`, a renda fixa bancária também não recebe o valor declarado da seção 2.7 e fica sem valor.

**Regra:** os dados do Open Finance valem mais que os da importação da B3 (seção 2.12).

| Regra | Como funciona |
|---|---|
| Casas | O número de casas de uma quantidade é o do texto decimal sem zeros à direita. O número JSON já chega sem eles: `12.50` vira `12.5`, com uma casa |
| Comparação | Quando a instituição e o registro têm números de casas diferentes e nenhum dos dois é inteiro, as quantidades casam se a diferença, em valor absoluto, for menor que uma unidade da última casa do lado com menos casas. Isso aceita tanto o arredondamento quanto o corte. Nos outros casos vale a comparação da seção 2.6 |
| Quantidade inteira | Se um dos lados é inteiro, a comparação é exata. Na instituição, ação e cota de FII são inteiras, e uma fração no registro é um fato a explicar, como uma fração vendida em leilão |
| Situação | O ativo que casa por esta regra fica `match`. A leitura guarda as duas quantidades e a diferença, como hoje, e o alerta vivo fecha |
| Valor declarado | A renda fixa bancária em `match` por esta regra recebe o valor declarado da seção 2.7 |
| Instituição com mais casas | A quantidade da instituição prevalece. A rotina propõe um `adjustment` só de quantidade, com a diferença, o custo inalterado, a data da leitura e a observação "Quantidade ajustada à precisão informada pelo Open Finance". O `external_id` do ajuste é `precision:<id do ativo>:<quantidade lida>`, e o filtro do passo 6 da seção 2.4 vale para ele: um ajuste descartado não volta enquanto a quantidade lida for a mesma. Como todo `adjustment`, cada ajuste aparece na verificação de qualidade dos dados |
| Lote do ajuste | O ajuste vai para o lote da rotina em conferência para a conta, o mais recente, que é o que a comparação usou. Sem lote em conferência, a rotina cria um lote só com os ajustes, sobre o documento da leitura, com a posição declarada de cada ativo ajustado. Sem movimentação nova, o documento da leitura é gravado sem movimentações. O aviso `adjustment_present` deixa o lote em conferência, mesmo com a confirmação automática da seção 2.9 |
| Resumo | O resumo do item ganha `precision_adjustments`, o número de ajustes propostos, e `adjustment_batch_id`, o lote que os recebeu |
| Registro com mais casas | O registro fica como está. A quantidade dele veio das movimentações ou da pessoa, e a da instituição é a mesma, arredondada ou cortada |
| Lote do importador | A conferência das posições declaradas de um lote do importador `pluggy_api` (seção 2.5) usa a mesma comparação. A posição que casa por esta regra não gera `position_mismatch` |
| Fora da regra | As conferências da fase 8, de carteiras e da Coinbase, não mudam, porque a rede informa a quantidade exata. Os lotes dos outros importadores também não |

**Casos conferidos à mão**, com quantidades fictícias:

| Instituição | Registro | Casas | Resultado |
|---|---|---|---|
| `10.5` | `10.49601` | 1 e 5 | `match`: a diferença de 0,00399 é menor que 0,1 |
| `250.1234` | `250.12346789` | 4 e 8 | `match`, por corte |
| `3.12345678` | `3.12` | 8 e 2 | `match`, com um `adjustment` de `0.00345678` |
| `10.5` | `10.38` | 1 e 2 | `mismatch`: a diferença de 0,12 não é menor que 0,1 |
| `5.25` | `5.24` | 2 e 2 | `mismatch`: com o mesmo número de casas, a comparação é exata |
| `81` | `81.4` | 0 e 1 | `mismatch`: com um lado inteiro, a comparação é exata |

**Alternativa:** a tolerância relativa da fase 8, ligada na configuração da rotina. Ela não pede código novo, mas aceita qualquer diferença até o limite, inclusive uma diferença real em posição grande, e não faz a quantidade da instituição prevalecer.

---

## 3. Contratos

### 3.1 Banco de dados

A migração `0011`:
- acrescenta a rotina `pluggy_sync`;
- acrescenta o alerta `connection_attention` à lista de tipos, recriando o índice de grupos vivos como na `0010` (FDB-18);
- acrescenta `pluggy` às origens aceitas em `wallet_reading`;
- acrescenta as configurações `pluggy_secret_registered_on` e `import.pluggy_investment_map`.

Nenhuma tabela nova. Os valores declarados usam a tabela de valores que `valuation_record` já usa.

### 3.2 Ferramentas

Uma ferramenta nova, `pluggy_investment_link`, da correção da seção 2.12. O catálogo passa de 83 para 84.

| Ferramenta | Mudança |
|---|---|
| `pluggy_investment_link` | Nova, no grupo `connections`, nível reversível: liga investimentos do Open Finance a ativos do catálogo, no mapa de investimentos (seção 2.12). Não tem rota HTTP: o dashboard não a usa |
| `account_upsert` | Aceita `external_refs.pluggy`, com a validação da seção 2.2 |
| `connection_list` | Ganha a conexão `pluggy`: credencial guardada, data do cadastro, resultado da conferência de pagamento e, por conta ligada, a situação do item, `last_updated_at`, `consent_expires_at`, os investimentos sem ativo (seção 2.12) e a última execução. Sem segredo e sem identificador do item |
| `wallet_balance_get` | Aceita as contas ligadas a um item, com `network = pluggy`, e o motivo `unresolved_investment` (seção 2.12). A descrição passa a falar de instituição, além de rede |
| `routine_list`, `routine_run` | Ganham `pluggy_sync` |
| `alert_list` | Ganha `connection_attention` |
| `import_batch_*` | Leem os lotes de `system:pluggy_sync` como os de `coinbase_sync` |

### 3.3 Linha de comando e configuração

| Comando | O que faz |
|---|---|
| `pfip connect pluggy` | Lê da entrada padrão o identificador do cliente, na primeira linha não vazia e visível, e o segredo, numa linha, sem eco. Exige o banco criado. Autentica, faz a conferência de pagamento da seção 2.1, se existir, e só então guarda os dois segredos e a data do cadastro. Na recusa, nada é gravado. Com o serviço ligado, avisa que a credencial vale depois de reiniciá-lo |
| `pfip connect pluggy --remove` | Apaga os dois segredos. A data do cadastro fica registrada |
| `pfip connect status [--json]` | Ganha a linha da Pluggy |
| `pfip doctor` | Ganha a linha da Pluggy: credencial guardada, idade do segredo e situação de cada item na última execução |

- `PFIP_PLUGGY_BASE_URL` troca a URL da API só para endereço local, como `PFIP_COINBASE_BASE_URL`. Os testes usam essa troca.
- A leitura da entrada padrão segue a correção da fase 8 (defeito 9): uma linha sem marcador termina no Enter.

### 3.4 HTTP e eventos

- As rotas das ferramentas acima não mudam de forma.
- A área de eventos `connections` recebe as mudanças da rotina, como na fase 8.

### 3.5 Dashboard

- **Sistema → Conexões:**
  - a linha da Pluggy, com a credencial, a idade do segredo e o resultado da conferência de pagamento;
  - uma linha por conta ligada, com o nome da instituição, a situação do item, a última atualização e o vencimento da autorização;
  - na linha da conta, os investimentos sem ativo, com nome, classe e vencimento, e a dica de ligá-los pela conversa com a IA (seção 2.12).
- **Detalhe da conta:** o bloco de conferência aparece para a conta ligada, com o título "Conferência com a instituição". O botão **Ler agora** não aparece, porque o item não se atualiza sob demanda. O motivo `unresolved_investment` tem rótulo próprio.
- **Importações:** a origem "Rotina do Open Finance".
- **Alertas:**
  - os rótulos de `connection_attention` e de cada motivo;
  - o link para Sistema → Conexões.

### 3.6 Prompts

- **`onboarding`:** ganha o passo de ligar as contas aos itens, depois de `pfip connect pluggy`, e, depois da primeira leitura, o de ligar os investimentos sem ativo com `pluggy_investment_link` (seção 2.12).
- **`monthly_close`:** cita os lotes do Open Finance em conferência.

---

## 4. Decisões pedidas ao usuário

### Já decididas em 2026-12-10

| Item | Decisão |
|---|---|
| Conector | Meu Pluggy, numa fase própria, depois da avaliação da fase 8 |
| Credencial | A construção só começa com a confirmação por escrito da Pluggy de que a aplicação não tem iniciação de pagamento habilitada (seção 2.1) |

### Desenho

Aprovado pelo usuário em 2026-12-10, como proposto.

| Item | Decisão |
|---|---|
| Começar a fase 9 | Depois da confirmação da Pluggy, com a avaliação das fases 0 a 8 pendente, como nas fases 6 a 8 |
| Dados lidos | Investimentos, as movimentações deles e o saldo das contas `BANK`. Sem cartão e sem transações da conta corrente |
| Conta e item | Um item por conta da plataforma, em `external_refs.pluggy.item_id` |
| Data de início | `since`, por padrão a data do cadastro. O histórico anterior continua vindo dos arquivos |
| Conferência de posição | Reaproveita `wallet_reading`, a conferência, `wallet_mismatch` e `wallet_balance_get`, com `network = pluggy`. Alternativa: tabela e ferramenta próprias |
| Valores declarados | A rotina grava o saldo em conta e o valor bruto da renda fixa e da previdência (seção 2.7). Alternativa: só mostrar a diferença para a curva, sem gravar |
| Mapa de investimentos | O ativo escolhido para cada investimento na confirmação é lembrado, como o mapa de instituições |
| Alerta novo | `connection_attention`, com os quatro motivos da seção 2.8 |
| Confirmação automática | Desligada por padrão, ligável por conta, com as regras da fase 8 |
| Agenda | `daily 20:12`, depois das rotinas da fase 8 e antes de `daily_snapshot`, às 20:15. Proposta como `daily 20:15`; o usuário mudou para 20:12 em 2026-12-10, na verificação, para o valor declarado da instituição entrar no retrato do mesmo dia. Na recuperação de rotinas atrasadas, `pluggy_sync` também roda antes do retrato |
| Proventos de ações e FIIs | Continuam pela Movimentação da B3. `INTEREST` em ação vira linha não interpretada |
| Investimentos sem ativo | Decidido em 2026-12-10, depois dos primeiros testes com a API: a lista, a ferramenta `pluggy_investment_link`, o motivo `unresolved_investment` e os dados da instituição prevalecendo sobre os do catálogo, porque o Open Finance vem direto da instituição e é mais completo que a importação da B3 (seção 2.12) |
| Precisão das quantidades | Aprovada em 2026-12-10: casar pela precisão do lado com menos casas, e a quantidade da instituição prevalecer por `adjustment` quando ela tem mais casas (seção 2.14). Alternativa: a tolerância relativa da fase 8 |

### Pontos sem confirmação

| Ponto | O que se achou | Como a fase trata |
|---|---|---|
| Pagamento habilitado na aplicação do Meu Pluggy | A documentação não diz | Condição da fase (seção 2.1) |
| Consulta só de leitura que revele o pagamento habilitado | Procurada em 2026-12-10 e não encontrada (seção 2.1) | Vale a confirmação por escrito. A conferência registra `no_check` |
| `id` de investimento e de movimentação estável entre atualizações | Não documentado. O das transações da conta corrente é estável | Duplicata também pelo `fingerprint`; o filtro de movimentações conhecidas da seção 2.4 |
| `date` e `tradeDate` | A documentação chama `date` de realização e `tradeDate` de liquidação | A data do lançamento é `date`. Na avaliação, o usuário compara uma operação com a da B3 |
| Unidade de `quantity` na renda fixa | Não documentada | A primeira leitura real compara com a quantidade vinda da B3. Se a unidade for outra, a renda fixa passa a `not_tracked` na conferência até uma decisão nova |
| `purchaseDate` | Uma página diz que não existe data de compra; a referência lista o campo | Não é usado |
| Chamadas `v2` nos itens do Meu Pluggy | Documentadas para a API em geral | Conferido na primeira leitura real. Se não responderem, a v1 equivalente de investimentos, que não está marcada para sair |
| Caixinhas e aplicação automática | `automaticallyInvestedBalance` tem regra diferente por banco | Só `balance` vira saldo. O usuário confere na avaliação se as caixinhas aparecem como investimento |
| `USER_AUTHORIZATION_EXPIRED` | O guia cita o código; a lista de situações não | O alerta vem de `status = LOGIN_ERROR`, qualquer que seja o código |
| Identificador do item depois de renovar | Pode mudar | O alerta pede para atualizar `item_id` |

---

## 5. Critérios de pronto

- **Casos conferidos à mão antes do código:**
  - conversão do texto do número JSON para decimal: `0.1`, `-212.45`, `1520.35`, `100`, `1e-7`, `1.5E+3`, e um valor que não cabe, que dá `out_of_range`;
  - classe de cada linha da tabela de `type` e `subtype`, e os subtipos desconhecidos;
  - lançamento de cada célula da tabela de movimentações, incluindo `expenses` e o valor que manda sobre quantidade vezes preço;
  - data da leitura a partir de `lastUpdatedAt` perto da meia-noite de São Paulo;
  - início da leitura com e sem lançamento anterior, com `since` e `overlap_days`;
  - prazos de `consent_expiring`, `stale_item` e `secret_expiring` no limite;
  - os casos de precisão da seção 2.14.
- **Cliente** (`pfip-connect`), contra servidor HTTP local com respostas sintéticas:
  - autenticação com sucesso, com `CLIENT_KEYS_UNAUTHORIZED` e com `CLIENT_SECRET_EXPIRED`;
  - conferência de pagamento recusada e aceita, se a consulta existir;
  - cada situação de item da seção 2.3;
  - paginação por cursor;
  - resposta 429 com `Retry-After`;
  - resposta malformada;
  - nenhum segredo nem identificador em mensagem de erro.
- **Rotina:**
  - sem conexão (`skipped`), com sucesso, parcial e com erro;
  - lote criado, confirmado sozinho e deixado em conferência;
  - lote descartado que não volta;
  - movimentação já conhecida;
  - conferência com lote em conferência;
  - valores declarados gravados só nas condições da seção 2.7 e desfeitos por `audit_undo`;
  - alertas abertos, mantidos e fechados;
  - investimento sem ativo na lista, sem quantidade nem valor, e o ativo da mesma classe em `unresolved_investment`, sem alerta novo;
  - ligação por `pluggy_investment_link` usada na leitura seguinte, com o ativo em `match` e o alerta fechado;
  - dados do ativo completados e corrigidos pela instituição, desfeitos por `audit_undo`, e o campo mantido quando dois investimentos discordam;
  - `match` por precisão com o alerta fechado e o valor declarado gravado; o `adjustment` proposto quando a instituição tem mais casas, que não volta depois de descartado; nenhum ajuste quando o registro tem mais casas; posição declarada de lote `pluggy_api` sem `position_mismatch` por arredondamento; conferências da fase 8 ainda exatas.
- **Ligação:** validação de `pluggy_investment_link` (UUID, ativo inexistente ou inativo, investimento repetido, lista vazia), `dry_run` e `audit_undo`.
- **Duplicatas:** a mesma compra vinda da planilha da B3 e da API, pega pelo `fingerprint`.
- **Capacidades:** validação de `external_refs.pluggy`; ausência de segredo e de identificador do item na saída de `connection_list`; contrato e perfil das ferramentas alteradas.
- **Contratos:** retrato do catálogo MCP, OpenAPI e fixtures atualizados, e fixtures decodificados no frontend.
- **Carteira de demonstração:** uma conta ligada a um item fictício, com um lote da rotina em conferência e um alerta `consent_expiring`. Os dados saem da rotina de verdade, sobre um servidor sintético.
- **Verificações:**
  - `cargo fmt`, `clippy -D warnings` com a regra de ponto flutuante ativa em `pfip-connect`;
  - testes do workspace e do frontend;
  - `cargo audit` e `check-docs` limpos;
  - cobertura de linhas acima de 80%;
  - nenhum teste chama a rede de verdade.
- **Documentos atualizados:**
  - [visao-geral.md](../../integracoes/visao-geral.md) e [importacao.md](../../integracoes/importacao.md);
  - [contas-e-instituicoes.md](../../dominio/contas-e-instituicoes.md);
  - [seguranca.md](../../arquitetura/seguranca.md), [backend.md](../../arquitetura/backend.md), [banco-de-dados.md](../../arquitetura/banco-de-dados.md) e [operacao.md](../../arquitetura/operacao.md);
  - [ferramentas.md](../../ia/ferramentas.md), [rotinas.md](../../ia/rotinas.md) e [fluxos-de-trabalho.md](../../ia/fluxos-de-trabalho.md);
  - [dashboard.md](../../interface/dashboard.md) e o glossário.
- **Critérios de saída de [fases.md](../fases.md),** demonstrados pelo usuário com o banco real:
  1. um lote foi criado pela rotina a partir de uma instituição conectada e confirmado;
  2. as posições de uma instituição conectada foram conferidas com o registro, sem diferença.
