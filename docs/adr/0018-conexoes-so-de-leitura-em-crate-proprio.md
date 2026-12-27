# ADR 0018 — Conexões automáticas só de leitura, num crate próprio

- **Situação** — Aceita
- **Data** — 2026-12-10

## Contexto

A fase 8 lê a carteira de autocustódia pela rede e a Coinbase pela API. Até aqui, o que saía da máquina era o código de um ativo, para as fontes de cotação, e o texto de um alerta, para o Telegram ([ADR 0010](0010-local-primeiro.md)). As conexões mandam para fora dados que identificam o usuário: o endereço público da carteira, ao provedor de blockchain, e chamadas assinadas com a chave da própria conta, à Coinbase. A [ADR 0008](0008-ia-escreve-sem-movimentar-dinheiro.md) proíbe guardar credencial capaz de movimentar dinheiro, e a [ADR 0009](0009-entrada-por-arquivos-e-ia.md) manda todo dado externo passar pela conferência.

## Decisão

1. **Crate próprio.** Os clientes das conexões ficam em `pfip-connect`, separado de `pfip-market`. `pfip-market` manda só códigos de ativo; `pfip-connect` manda dados que identificam o usuário. A separação deixa o que sai da máquina visível num lugar só. Como os outros adaptadores, `pfip-connect` implementa portas de `pfip-app`, e `pfip-cli` monta as peças.
2. **Só leitura, conferida.** A chave da Coinbase é aceita só com a permissão de leitura, conferida no cadastro e a cada uso. A carteira é lida pelo endereço público. Nenhuma conexão assina transação.
3. **Conferência.** O saldo lido é comparado com a posição, e a diferença vira alerta. As operações lidas viram um lote em conferência, criado por rotina. A confirmação sem a pessoa existe só por escolha explícita, conta a conta, e só para lote sem bloqueio e sem aviso.
4. **Protocolos padrão.** Os leitores da rede falam o protocolo padrão de cada família (JSON-RPC das redes EVM e da Solana, REST do Esplora para o Bitcoin), e o provedor se troca pela configuração.
5. **O que sai.** O endereço vai ao provedor de blockchain, e as chamadas assinadas vão à Coinbase. Nada mais. O registro de execução não leva endereço, chave nem saldo. Este registro amplia a lista do item 4 da ADR 0010.

## Alternativas consideradas

| Alternativa | Consequência |
|---|---|
| Clientes das conexões em `pfip-market` | Mistura no mesmo lugar o que revela só o ativo e o que revela o usuário |
| API própria de um explorador de blocos (Etherscan) | Plano gratuito sem Base, BNB Chain e Optimism desde 2025, e dependência de um formato próprio |
| Transformar as transações da rede em lançamentos | A natureza de uma transferência não está na blockchain. Lançamentos errados, com aparência de exatos |
| Agregador de Open Finance nesta fase | Credencial de terceiro, limite de cinco conexões e sem criptoativos. Fica como avaliação |

## Consequências

- O que sai da máquina fica restrito a dois módulos de um crate.
- Toda conexão nova precisa de uma porta em `pfip-app`, de testes sem rede e de uma linha em [seguranca.md](../arquitetura/seguranca.md#o-que-sai-da-máquina).
- O provedor de blockchain passa a associar o endereço ao IP da máquina. Risco aceito em [seguranca.md](../arquitetura/seguranca.md#riscos-aceitos).

## Quando rever

Se uma conexão precisar de credencial que permita mais que leitura, se um provedor só oferecer formato próprio, ou se o Open Finance passar a cobrir criptoativos.

## Detalhe

[Especificação da fase 8](../roadmap/especificacoes/fase-8-conexoes-automaticas.md), [integrações](../integracoes/visao-geral.md) e [segurança](../arquitetura/seguranca.md).
