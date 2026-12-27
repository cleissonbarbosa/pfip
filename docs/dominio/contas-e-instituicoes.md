# Contas e instituições

Este documento descreve os tipos de conta que a plataforma acompanha e o caminho pelo qual os dados de cada um entram.

É o mapa de partida para o cadastro inicial, e é genérico de propósito: nenhuma lista daqui é a das contas de alguém. Quais instituições uma pessoa usa é dado pessoal e fica só no banco dela ([seguranca.md](../arquitetura/seguranca.md#o-repositório)).

As informações sobre o que as instituições permitem exportar vêm de pesquisa feita em 2026-12-07, em boa parte sobre páginas de ajuda, sem teste nos aplicativos. Confirme cada uma no primeiro uso.

## Resumo

| Tipo de conta | Modo | Jurisdição | Caminho principal |
|---|---|---|---|
| Banco ou corretora no Brasil: bolsa e renda fixa | `ledger` | `br` | Planilha da Área do Investidor da B3, ou Open Finance |
| Banco ou corretora no Brasil: criptoativos | `ledger` | `br` | Leitura pela IA |
| Conta de pagamento com saldo que rende | `ledger` | `br` | Leitura pela IA |
| Conta de investimentos no exterior | `ledger` | `foreign` | Leitura pela IA |
| Coinbase | `ledger` | `foreign` | API só de leitura, pela rotina `coinbase_sync`; arquivo CSV |
| Conta de negociação ativa, acompanhada por saldo | `balance` | Conforme a instituição | Leitura pela IA do extrato |
| Carteira de autocustódia | `ledger` | `br` | Lançamentos pela IA; saldo conferido na rede pela rotina `wallet_sync` |
| FGTS | `balance` | `br` | Leitura pela IA do extrato |
| Previdência | `balance` | `br` | Leitura pela IA do extrato |
| Bens próprios | `ledger` | `br` | Informado pelo usuário |

Uma instituição pode ter mais de uma conta. Cada linha é uma conta separada, porque cada uma tem documento, modo ou regime de imposto próprios.

Desde a fase 9, uma conta de investimentos em modo `ledger` de uma instituição conectada no Meu Pluggy pode ser ligada a ela. As movimentações, as posições e os saldos passam a vir pela rotina `pluggy_sync`, e a planilha de Negociação da B3 dessa conta deixa de ser importada ([abaixo](#open-finance-pelo-meu-pluggy)).

## Por que separar a cripto dos bancos

Vários bancos e contas de pagamento negociam criptoativos dentro do mesmo aplicativo da conta de investimentos, mas:

- A cripto **não aparece** na Área do Investidor da B3, que só cobre o que está depositado na B3.
- Os documentos são outros: um relatório de cripto ou o informe de rendimentos, não a nota de corretagem.

Por isso cada banco tem uma conta de investimentos e uma conta de cripto.

## A Área do Investidor da B3

É o caminho principal para bancos e corretoras brasileiros. O portal consolida, numa só exportação, o que está em todos eles:

| Característica | Situação |
|---|---|
| Formato | Planilha Excel ou PDF, em cada tela |
| Telas | Posição, movimentação e negociação |
| Ativos | Ações, ETFs, FIIs, BDRs, Tesouro Direto, CDB, LCI e LCA |
| Histórico | A partir de novembro de 2019 |
| Não cobre | "Caixinhas" e contas remuneradas |
| Provavelmente não cobre | Fundos abertos, previdência, cripto e exterior (não confirmado) |
| API | Só para instituições licenciadas; nada para pessoa física |

**Consequência para o cadastro:** uma única planilha traz dados de várias contas. O importador separa as linhas pela instituição indicada em cada uma e as distribui entre as contas correspondentes. Ver [integracoes/importacao.md](../integracoes/importacao.md).

## Tipo por tipo

### Banco ou corretora no Brasil

- **Bolsa e renda fixa:** pela Área do Investidor. Algumas instituições também enviam as notas de negociação pelo aplicativo, com limite de período por pedido.
- **Criptoativos:** o informe de rendimentos anual costuma ser o único documento garantido, com quantidades, custo e preço médio. Nem toda instituição exporta as operações.
- **Reservas e "caixinhas":** não aparecem na Área do Investidor. Se houver saldo relevante, entram como `cash` com valor declarado.
- **A confirmar em cada instituição:** se há exportação de operações de cripto, e em que formato.

### Conta de pagamento com saldo que rende

- **Investimentos:** o dinheiro em conta rende automaticamente, o que o aproxima de um saldo declarado. Havendo títulos, entram como lançamentos.
- **Criptoativos:** quando existe, o relatório para o imposto de renda serve de fonte.
- **A confirmar em cada instituição:** o período máximo de cada extrato e se há exportação em planilha.

### Conta de investimentos no exterior

- **Conta:** `foreign`, com ações, ETFs e saldo em dólar. Vale também para a conta global oferecida por um banco brasileiro, quando a custódia é de uma corretora estrangeira.
- **Documentos:** confirmações de operação e extratos em PDF, lidos pela IA.

### Coinbase

- **Arquivo:** histórico de transações e extratos em CSV ou PDF. O importador `coinbase_csv` continua valendo.
- **API (fase 8):** a rotina `coinbase_sync` lê as contas e as transações uma vez por dia e cria um lote em conferência, sem que a pessoa exporte o CSV. Regras em [fase 8, seções 2.8 a 2.11](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#28-chave-da-coinbase).
  - **Chave:** chave de API da Coinbase Developer Platform (CDP) só com a permissão *View*. A plataforma aceita só ECDSA com ES256 (chave P-256); chave Ed25519 é recusada.
  - **Cadastro:** `pfip connect coinbase` lê o nome e a chave privada, consulta as permissões e só guarda se forem de leitura. Uma chave com permissão de negociar ou de transferir é recusada, sem gravar nada. Ver [operacao.md](../arquitetura/operacao.md).
  - **A cada sincronização** as permissões são consultadas de novo. Uma chave que ganhou permissão para a rotina com erro.
  - **Conta de destino:** a conta com `external_refs.coinbase.sync = true`. Uma só por ambiente, porque há uma chave só.

    ```json
    { "coinbase": { "sync": true, "auto_commit": false } }
    ```

  - **Confirmação automática:** `auto_commit` é desligado por padrão. Ligado, o lote da rotina é confirmado sozinho só com a validação sem bloqueio e sem aviso, salvo linhas ignoradas por regra.
  - **Saldos:** o saldo de cada moeda lido da Coinbase é conferido com a posição da conta, como na carteira. Diferença abre o alerta `wallet_mismatch`.
- **Jurisdição `foreign`:** é uma instituição estrangeira, e o regime de imposto dos ativos ali é o do exterior.

### Conta de negociação ativa

- **Modo `balance`:** para uma conta usada em negociação frequente, registrar cada operação não traz ganho e dá muito trabalho.
- **Documentos:** histórico de negociação e extratos da conta, em geral em PDF.
- **Como fica:** o valor da conta é declarado periodicamente. Depósitos e retiradas entram como lançamentos, e o resultado do período é a variação do valor menos os depósitos líquidos.
- **Classe de alocação:** o usuário define a qual classe o saldo pertence, já que a conta pode conter ativos variados.

### Carteira de autocustódia

- **Uso:** guarda tokens. DeFi e NFTs ficam fora do escopo.
- **Conta:** do tipo `crypto_wallet`, no modo `ledger`.
- **Saldo:** lido diretamente da blockchain pelo endereço público, sem senha nem chave privada. A rotina `wallet_sync` lê todo dia e confere com a posição calculada pelos lançamentos. Diferença abre o alerta `wallet_mismatch`. Ver [fase 8, seções 2.1 a 2.7](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#21-cadastro-da-carteira).
- **Endereços:** em `external_refs.wallet.addresses`, um item por rede e endereço:

  ```json
  { "wallet": { "addresses": [
      { "network": "ethereum", "address": "0x0000000000000000000000000000000000000001" },
      { "network": "arbitrum", "address": "0x0000000000000000000000000000000000000001" }
  ] } }
  ```

  - **Redes**, lista fechada: `ethereum`, `arbitrum`, `optimism`, `base`, `polygon`, `bnb`, `bitcoin` e `solana`. Outra rede é recusada com `validation_failed`.
  - O endereço é validado pelo formato da rede, com o dígito de controle: EIP-55 nas redes EVM, Bech32, Bech32m ou Base58Check no Bitcoin, Base58 de 32 bytes na Solana.
  - O mesmo endereço EVM serve várias redes, e cada rede é um item. Endereço repetido na mesma rede é recusado.
  - Uma rede pode ter mais de um endereço. No Bitcoin, isso cobre um endereço de troco. Nem toda carteira documenta se troca o endereço de troco: confira se o saldo lido bate com o dela.
- **Tokens:** só os ativos com contrato cadastrado em `identifiers.chains` são lidos ([classes-de-ativos.md](classes-de-ativos.md#criptoativos)). Tokens enviados sem pedido ficam de fora.
- **Lançamentos:** entradas e saídas são registradas pela IA a partir do histórico da carteira. A natureza de uma transferência não está na blockchain, e a leitura não cria lançamento. A taxa de rede entra como `fee` com quantidade ([lancamentos.md](lancamentos.md#custos-e-impostos)).
- **Jurisdição `br`:** para o imposto, a autocustódia segue a residência do titular.
- **Segurança:** a plataforma só conhece o endereço público. Chave privada e frase de recuperação nunca são pedidas nem guardadas. O endereço sai da máquina para o provedor de leitura da rede ([integracoes/visao-geral.md](../integracoes/visao-geral.md#o-que-sai)).

### FGTS

- **Documento:** extrato em PDF pelo aplicativo do FGTS. Sem API.
- **Como fica:** valor declarado, atualizado algumas vezes por ano.

### Previdência

- **Documento:** extrato da seguradora e informe anual. Não foi encontrada fonte central.
- **Como fica:** valor declarado por plano. Contribuições entram como depósitos.
- **A informar pelo usuário:** seguradora, tipo de plano (PGBL ou VGBL) e regime de tributação.

### Bens próprios

- Conta única, na instituição `self`, com um ativo por imóvel e por veículo.
- Cada bem tem uma posição inicial, com data e custo de aquisição, e valores declarados quando o usuário atualiza a estimativa.

<a id="open-finance-como-alternativa-futura"></a>

## Open Finance pelo Meu Pluggy

Desde a fase 9, a plataforma lê pelo Open Finance as instituições que o usuário conectou no Meu Pluggy, a aplicação pessoal e gratuita da Pluggy ([ADR 0019](../adr/0019-open-finance-pelo-meu-pluggy.md), [especificação da fase 9](../roadmap/especificacoes/fase-9-open-finance.md)). A pessoa deixa de baixar extrato dessas instituições.

- **O que entra**, pela rotina `pluggy_sync`, uma vez por dia:
  - as movimentações dos investimentos, num lote em conferência ([integracoes/importacao.md](../integracoes/importacao.md#open-finance-pelo-meu-pluggy));
  - as posições, conferidas com o registro, como as da carteira. Diferença abre o alerta `wallet_mismatch`;
  - o saldo das contas correntes e de poupança, e o valor que a instituição mostra para a renda fixa e a previdência, como valores declarados.
- **O que não entra:** cartão de crédito, transações da conta corrente, COE e derivativos. Os proventos de ações e FIIs continuam pela planilha de Movimentação da B3, porque a API não tem tipo de movimentação para eles.
- **Só leitura:** a credencial é de uma aplicação sem iniciação de pagamento habilitada, o que cada pessoa confirma por escrito com a Pluggy. A plataforma nunca chama uma operação de pagamento ([seguranca.md](../arquitetura/seguranca.md#credencial-do-meu-pluggy-fase-9)).
- **Item:** cada instituição conectada no Meu Pluggy é um item. A conta da plataforma, em modo `ledger`, liga a um item por `account_upsert`, em `external_refs.pluggy`:

  ```json
  { "pluggy": { "item_id": "7c4f0b6e-0000-4000-8000-000000000001", "since": "2026-12-10", "auto_commit": false } }
  ```

  | Campo | Regra |
  |---|---|
  | `item_id` | UUID, copiado do painel da Pluggy. Um item liga a uma conta só. Fora do formato, ou já usado em outra conta, é recusado com `validation_failed`, e a mensagem não repete o identificador. Numa conta que não é `ledger`, `not_supported` |
  | `since` | Data a partir da qual as movimentações entram. O padrão é a data de São Paulo do cadastro. O histórico anterior continua vindo dos arquivos, e só a posição é conferida. Uma data anterior traz histórico |
  | `auto_commit` | Confirmação automática do lote da rotina, com as regras da [fase 8](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#211-confirmação-automática). O padrão é `false` |

- **Investimentos sem ativo:** a instituição pode mostrar um investimento que o catálogo não acha, como um título do Tesouro importado da posição da B3 sem vencimento. Ele aparece em `connection_list`, e a IA o liga ao ativo certo com `pluggy_investment_link`. Até lá, os ativos da mesma classe na conta ficam sem leitura, sem alerta ([fase 9, seção 2.12](../roadmap/especificacoes/fase-9-open-finance.md#212-investimentos-sem-ativo)).
- **A instituição prevalece:** os dados do Open Finance valem mais que os da importação da B3. Para cada ativo que um investimento resolve, a rotina completa e corrige o ISIN e os termos (emissor, CNPJ do emissor, vencimento, indexador e taxa) com os da instituição, numa escrita auditada. Decidido em 2026-12-10.
- **Renovações:** a autorização no banco vence a cada ano, e o segredo do cliente a cada 180 dias. A renovação é feita pela pessoa, fora da plataforma, e o alerta `connection_attention` avisa antes. Depois de renovar a autorização, o identificador do item pode mudar, e `item_id` precisa ser atualizado. O passo a passo está em [operacao.md](../arquitetura/operacao.md#open-finance-pelo-meu-pluggy).
- **Limite de 5 conexões:** é regra do Meu Pluggy, e pode mudar. A plataforma não o impõe.

### Avaliação (fase 8)

Antes da fase 9, o conector era só uma alternativa. Não entrou sem avaliação porque exige guardar credenciais de acesso e depende de um serviço de terceiro. A fase 8 entregou só a avaliação, sem código.

**O que se achou em 2026-12-10**, na documentação pública ([fase 8, seção 2.14](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#214-open-finance-avaliação)):

- O conector é o Meu Pluggy: gratuito, só para uso pessoal, até 5 conexões, dados atualizados a cada 24 horas. A autorização no banco vale um ano.
- A [cobertura publicada](https://docs.pluggy.ai/en/docs/open-finance/institutions-coverage.md) marca investimentos como disponíveis para os maiores bancos e corretoras, numa página sem data. Nenhuma página cobre criptoativos.
- Não se confirmou se o Meu Pluggy usa os mesmos conectores nem se entrega as transações de investimento.
- Quem tem mais de 5 instituições cobre só parte delas com o conector. As demais continuam pelos arquivos.

**Resultado, em 2026-12-10.** A avaliação foi feita fora da plataforma, com conexões reais. O Meu Pluggy entrega:

- os saldos em conta;
- a renda fixa: CDB, LCI, LCA e Tesouro;
- os fundos e as ações;
- o histórico de movimentações dos investimentos.

O conector foi adotado e virou a [fase 9](../roadmap/fases.md#fase-9-open-finance), com especificação e ADR próprias, aprovadas antes do código.

## Cadastro inicial

O primeiro uso da plataforma segue esta ordem, conduzida pela IA no fluxo de integração inicial descrito em [ia/fluxos-de-trabalho.md](../ia/fluxos-de-trabalho.md):

1. Perguntar quais instituições a pessoa usa e criar as contas de cada uma, com o modo e a jurisdição da tabela de resumo.
2. Importar a planilha de **posição** da Área do Investidor. Ela cria os ativos e as posições iniciais de bolsa e renda fixa.
3. Para cada conta de cripto e cada conta no exterior, a IA lê o documento mais recente e propõe as posições iniciais. Na carteira de autocustódia, cadastra também o endereço público de cada rede e os contratos dos tokens.
4. Se o usuário usa o Meu Pluggy: depois de `pfip connect pluggy`, ligar cada conta de investimentos ao item da instituição, em `external_refs.pluggy`.
5. Registrar os valores declarados das contas em modo `balance`, como FGTS e previdência, e os saldos em conta. O saldo das contas ligadas a um item vem da rotina `pluggy_sync`.
6. Cadastrar imóveis e veículos.
7. Conferir o patrimônio total com o usuário, conta por conta.
8. Definir as classes de alocação e a política.
