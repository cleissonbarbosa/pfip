# Integrações: visão geral

Este documento mostra todo dado que entra na plataforma e todo dado que sai dela, por onde e em que fase.

## Princípios

1. **Arquivos e leitura por IA primeiro.** O usuário exporta um arquivo ou entrega um documento; um importador ou a IA o transforma em lançamentos. Nenhuma conexão permanente a contas na primeira versão ([ADR 0009](../adr/0009-entrada-por-arquivos-e-ia.md)).
2. **Fontes gratuitas primeiro.** Dados de mercado vêm de fontes públicas ou de planos gratuitos ([ADR 0013](../adr/0013-fontes-gratuitas-primeiro.md)).
3. **Tudo passa por conferência.** Nada vindo de fora entra no registro sem validação.
4. **Sai o mínimo.** Uma consulta externa leva o código do ativo e a data. Nunca a quantidade, o valor ou a identidade do usuário. A exceção são as conexões das fases 8 e 9, que levam o endereço público da carteira, a credencial do próprio usuário e, no Open Finance, os identificadores dos itens e dos investimentos, e só isso ([O que sai](#o-que-sai)).
5. **Fonte trocável.** Cada fonte externa fica atrás de uma interface. Trocar de fornecedor não muda o restante do sistema.
6. **Falha isolada.** Uma fonte fora do ar não impede as outras nem o uso da plataforma: o dado fica velho, com aviso.

## O que entra

### Dados do usuário

| Dado | Origem | Caminho | Fase |
|---|---|---|---|
| Posições e operações de bolsa e renda fixa | Área do Investidor da B3 | Importador de planilha | 2 |
| Operações de cripto em bancos brasileiros | Relatórios e informes dos bancos | Leitura pela IA | 2 |
| Operações na Coinbase | Arquivo CSV | Importador | 2 |
| Operações e saldos na Coinbase | API, com chave só de leitura | Rotina `coinbase_sync` e importador `coinbase_api`, num lote em conferência | 8 |
| Operações na conta global | Documentos do banco | Leitura pela IA | 2 |
| Saldo de contas de negociação ativa, do FGTS e da previdência | Extratos em PDF | Leitura pela IA | 2 |
| Saldos da carteira de autocustódia | Blockchain, pelo endereço público | Rotina `wallet_sync`. Só conferência: não cria lançamento | 8 |
| Imóveis, veículos, saldos em conta | O usuário | Informado em conversa | 0 |
| Receita e despesa do mês | O usuário | Informado em conversa | 3 |
| Movimentações e posições dos investimentos, saldos em conta, por Open Finance | Meu Pluggy, pela API | Rotina `pluggy_sync` e importador `pluggy_api`: as movimentações num lote em conferência, as posições conferidas com o registro, o saldo em conta e o valor da renda fixa e da previdência como valores declarados ([fase 9](../roadmap/especificacoes/fase-9-open-finance.md)) | 9 |

Antes da fase 2, tudo isso pode ser registrado pela IA diretamente, com `entry_record` e `valuation_record`. A fase 2 acrescenta a área de conferência e os importadores.

### Dados de mercado

| Dado | Fonte | Custo | Fase |
|---|---|---|---|
| CDI, Selic, IPCA, IGP-M | Banco Central | Gratuito, sem chave | 1 |
| Dólar (PTAX) | Banco Central | Gratuito, sem chave | 1 |
| Preços do Tesouro Direto | Tesouro Transparente | Gratuito, sem chave | 1 |
| Cotas de fundos | CVM | Gratuito, sem chave | 1 |
| Cotações de ações, FIIs, ETFs e BDRs | brapi | Plano gratuito, com limite mensal | 1 |
| Cotações de criptoativos | CoinGecko | Plano gratuito, com chave | 1 |
| Cotações de ativos no exterior | A definir entre as opções gratuitas | Plano gratuito | 1 |
| Proventos e eventos societários | Extrato de movimentação da B3 | — | 2 |

O detalhe de cada fonte, com endereços e limites, está em [dados-de-mercado.md](dados-de-mercado.md).

## O que sai

| Destino | O que é enviado | Quando |
|---|---|---|
| Fontes de cotação | Código do ativo e período | Rotina de atualização |
| Alchemy, ou o nó configurado para a rede | Endereço público da carteira e a rede. Associa o endereço ao IP | Rotina `wallet_sync` e `wallet_balance_get` com `refresh`, a partir da fase 8 |
| mempool.space | Endereço de Bitcoin da carteira. Associa o endereço ao IP | Idem |
| Coinbase | Chamadas assinadas com a chave do próprio usuário, para os dados da própria conta | Rotina `coinbase_sync` e `wallet_balance_get` com `refresh`, a partir da fase 8 |
| Pluggy | O identificador e o segredo do cliente, na autenticação, e os identificadores dos itens e dos investimentos, nas leituras | `pfip connect pluggy` e rotina `pluggy_sync`, a partir da fase 9. `wallet_balance_get` com `refresh` não chama a Pluggy |
| Telegram | Texto do alerta, no nível de detalhe escolhido | Quando há alerta |
| Fornecedor do modelo de IA | O que a IA ler das ferramentas | Durante uma conversa. Enviado pelo cliente de IA, não pela plataforma |

Não há outro tráfego de saída. A plataforma não envia telemetria, não verifica atualizações sozinha e não chama modelos de IA.

**Sobre o endereço da carteira:** consultar o saldo de um endereço revela ao provedor que alguém se interessa por aquele endereço, a partir daquele IP. O endereço já é público na blockchain; a associação com o usuário é que é nova. Esse risco é aceito na fase 8 e está registrado em [arquitetura/seguranca.md](../arquitetura/seguranca.md#riscos-aceitos).

**Sobre o Meu Pluggy:** a Pluggy guarda a senha do banco das conexões feitas fora do Open Finance. Essa guarda é escolha do usuário, feita no Meu Pluggy, fora da plataforma, e está registrada em [arquitetura/seguranca.md](../arquitetura/seguranca.md#riscos-aceitos).

**O que não fica registrado:** o registro de execução das conexões não leva endereço, nome da chave, identificador do cliente ou do item, segredo, chave de API, quantidade, saldo, valor, nome de investimento nem identificador de transação. Uma mensagem de erro de provedor, inclusive a `providerMessage` da Pluggy, é reescrita antes de chegar a uma resposta ou a um registro. Ver [fase 8, seção 2.12](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#212-o-que-sai-da-máquina-e-o-que-fica-registrado) e [fase 9, seção 2.10](../roadmap/especificacoes/fase-9-open-finance.md#210-o-que-sai-da-máquina-e-o-que-fica-registrado).

## Caminhos de entrada

```mermaid
flowchart TD
    subgraph Origens
        A["Planilha da B3, CSV da Coinbase"]
        B["PDF, imagem, informe"]
        C["Conversa com o usuário"]
        D["Fontes de mercado"]
        E["API da Coinbase, pela rotina"]
        G["API do Meu Pluggy, pela rotina"]
    end
    A --> I["Importador"]
    E --> I
    G --> I
    B --> L["Leitura pela IA"]
    I --> S["Lote em conferência"]
    L --> S
    S --> V{"Validação"}
    V -- "aprovado" --> R[("Registro")]
    V -- "problema" --> S
    C --> R
    D --> P[("Cotações, câmbio, índices")]
```

Há três caminhos para dados do usuário:

| Caminho | Quando | Conferência |
|---|---|---|
| **Importador** | O arquivo tem formato estruturado e conhecido, ou uma rotina de conexão traz os dados | Lote em conferência |
| **Leitura pela IA** | PDF, imagem, ou formato sem importador | Lote em conferência |
| **Direto** | Poucos lançamentos informados em conversa | Validação do lançamento |

O lote em conferência é descrito em [importacao.md](importacao.md).

## Importadores previstos

| Importador | Arquivo | Produz | Fase |
|---|---|---|---|
| `b3_position` | Planilha de posição da Área do Investidor | Posições iniciais e conferência de posição | 2 |
| `b3_movement` | Planilha de movimentação | Proventos, eventos societários, transferências | 2 |
| `b3_trades` | Planilha de negociação | Compras e vendas | 2 |
| `coinbase_csv` | Histórico de transações | Compras, vendas, trocas, recompensas, transferências | 2 |
| `coinbase_api` | Documento `connection_data` gravado pela rotina `coinbase_sync` | O mesmo do `coinbase_csv`, mais as posições declaradas | 8 |
| `pluggy_api` | Documento `connection_data` gravado pela rotina `pluggy_sync` | Compras, vendas, resgates, juros, amortizações, impostos retidos e transferências dos investimentos, posições declaradas e ativos novos | 9 |

Um importador novo só é escrito quando o formato é estável e o volume justifica. Para o resto, a leitura pela IA cobre.

**Por que PDF não tem importador.** A extração de texto de PDF em Rust recupera o texto, mas a reconstrução de tabelas é heurística e quebra a cada mudança de layout do banco. Um modelo de IA lê esses documentos com mais robustez, e a conferência do lote protege contra erro de leitura.

## Segredos por integração

| Integração | Segredo | Fase |
|---|---|---|
| Banco Central, Tesouro, CVM | Nenhum | 1 |
| brapi | Chave de API | 1 |
| CoinGecko | Chave de API | 1 |
| Cotações do exterior | Chave de API, conforme a fonte | 1 |
| Telegram | Token do bot e identificador da conversa | 5 |
| Alchemy (redes EVM e Solana) | Chave de API, no segredo `alchemy`. Um nó configurado sem chave dispensa o segredo naquela rede | 8 |
| mempool.space (Bitcoin) | Nenhum | 8 |
| Coinbase | Chave de API só de leitura, em duas partes: `coinbase_key_name` e `coinbase_private_key`. Guardada só por `pfip connect coinbase`, depois de conferidas as permissões | 8 |
| Meu Pluggy (Open Finance) | `pluggy_client_id` e `pluggy_client_secret`, de uma aplicação sem iniciação de pagamento habilitada. Guardados só por `pfip connect pluggy`, depois de autenticar. O segredo vale 180 dias | 9 |

Todos ficam no armazenamento de segredos do sistema, nunca no repositório nem no banco. Ver [arquitetura/seguranca.md](../arquitetura/seguranca.md).

## Conexões automáticas (fases 8 e 9)

Entram por último, quando o restante já funciona com arquivos, por três motivos: exigem guardar credenciais, dependem de serviços que mudam, e o ganho só aparece depois que o modelo de dados está provado.

Especificações: [fase-8-conexoes-automaticas.md](../roadmap/especificacoes/fase-8-conexoes-automaticas.md) e [fase-9-open-finance.md](../roadmap/especificacoes/fase-9-open-finance.md). O código das conexões fica no crate `pfip-connect` ([backend.md](../arquitetura/backend.md)).

| Conexão | O que traz | Condição | Situação |
|---|---|---|---|
| Blockchain | Saldos por endereço, conferidos com as posições pela rotina `wallet_sync`. Diferença abre o alerta `wallet_mismatch` | Só o endereço público, e só os tokens com contrato cadastrado | Construída |
| Coinbase | Operações, num lote criado pela rotina `coinbase_sync`, e saldos, conferidos como os da carteira | Chave com permissão só de leitura, conferida no cadastro e a cada sincronização | Construída |
| Open Finance, pelo Meu Pluggy | Movimentações dos investimentos, num lote criado pela rotina `pluggy_sync`; posições, conferidas como as da carteira; saldo em conta e valor da renda fixa e da previdência, gravados como valores declarados | Credencial de uma aplicação sem iniciação de pagamento habilitada, o que a pessoa confirma por escrito com a Pluggy ([ADR 0019](../adr/0019-open-finance-pelo-meu-pluggy.md)). Cada conta liga a um item em `external_refs.pluggy` | Construída na fase 9 ([contas-e-instituicoes.md](../dominio/contas-e-instituicoes.md#open-finance-pelo-meu-pluggy)) |

As três conexões são só de leitura: não movimentam dinheiro, não assinam transação, não enviam ordem e não chamam operação de pagamento ([ADR 0008](../adr/0008-ia-escreve-sem-movimentar-dinheiro.md)). A situação de cada conexão aparece em `connection_list` e no bloco Conexões de Sistema.

Mesmo com conexão automática, um lançamento só entra por um lote em conferência. O que muda é quem cria o lote: uma rotina, em vez de uma pessoa entregando um arquivo. O lote em conferência abre o alerta `batch_review`. A leitura da carteira não cria lançamento: só confere. Os valores declarados do Open Finance também não são lançamentos: são escritas auditadas da rotina, que `audit_undo` desfaz. No Open Finance, o que só a pessoa resolve fora da plataforma, como a autorização perto de vencer, abre o alerta `connection_attention` ([ia/rotinas.md](../ia/rotinas.md#regras)).

**Confirmação automática.** O lote das rotinas `coinbase_sync` e `pluggy_sync` é confirmado sozinho só quando a conta tem `external_refs.coinbase.auto_commit = true` ou `external_refs.pluggy.auto_commit = true` e a validação passa sem nenhum bloqueio e sem nenhum aviso além de linhas ignoradas por regra (`skipped_line`), que não gravam nada. O padrão é desligado. A confirmação usa o mesmo caminho de `import_batch_commit`, com ponto de restauração, auditoria e desfazer por `audit_undo`. Lote criado pela IA nunca é confirmado sozinho. Ver [fase 8, seção 2.11](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#211-confirmação-automática) e [fase 9, seção 2.9](../roadmap/especificacoes/fase-9-open-finance.md#29-confirmação-automática).
