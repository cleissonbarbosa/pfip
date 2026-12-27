# ADR 0019 — Open Finance pelo Meu Pluggy, com credencial sem pagamento habilitado

- **Situação** — Aceita em 2026-12-10
- **Data** — 2026-12-10

## Contexto

A avaliação da fase 8 confirmou o que o Meu Pluggy entrega: saldos, renda fixa, fundos, ações e o histórico das movimentações, com limite de 5 conexões ([contas-e-instituicoes.md](../dominio/contas-e-instituicoes.md#open-finance-como-alternativa-futura)). É o único agregador com plano pessoal gratuito achado. A [ADR 0009](0009-entrada-por-arquivos-e-ia.md) previa rever a entrada só por arquivos quando surgisse acesso gratuito e confiável aos próprios dados por Open Finance.

A [ADR 0008](0008-ia-escreve-sem-movimentar-dinheiro.md) proíbe guardar credencial capaz de movimentar dinheiro. Na Coinbase, a fase 8 resolveu isso com uma chave só de leitura, conferida a cada uso. A Pluggy não tem chave só de leitura.

O que a documentação da Pluggy diz, verificado em 2026-12-10:
- **Acesso total:** a chave de API dá acesso a todos os endpoints ([credenciais](https://docs.pluggy.ai/en/docs/security/credentials)).
- **Pagamentos habilitados por cliente:** os pagamentos usam a mesma credencial, mas precisam ser habilitados para cada cliente, por contato comercial. Sem isso, respondem `PAYMENT_INITIATION_NOT_ALLOWED` ([pagamentos](https://docs.pluggy.ai/en/docs/payments/overview)).
- **Aprovação do titular:** todo pagamento exige ao menos uma aprovação do titular no banco. Depois de uma pré-autorização, alguns produtos pagam sem nova aprovação.
- **Meu Pluggy:** a documentação não diz se a aplicação do Meu Pluggy tem pagamentos habilitados.

## Decisão

1. **Conector.** A plataforma lê o Open Finance pela API do Meu Pluggy, num módulo de `pfip-connect`, como as conexões da fase 8 ([ADR 0018](0018-conexoes-so-de-leitura-em-crate-proprio.md)).
2. **Credencial sem pagamento habilitado.** A credencial da Pluggy só é aceita para uma aplicação sem iniciação de pagamento habilitada.
   - **Antes de construir:** a Pluggy confirma isso por escrito.
   - **A cada uso:** se a API tiver uma consulta só de leitura que revele a habilitação, o cadastro e a rotina a fazem, e qualquer resposta diferente da recusa barra a credencial.
   - **Leitura da regra 6:** uma credencial que, sozinha, não consegue iniciar pagamento atende a regra. Pagar exigiria a Pluggy habilitar o produto e o titular aprovar no banco. Nenhuma das duas coisas está ao alcance da plataforma.
3. **Só leitura.** O cliente tem apenas chamadas de leitura de itens, contas, investimentos e movimentações. Nenhuma chamada de pagamento, nem para teste.
4. **Conferência.** Como na fase 8, as movimentações viram um lote em conferência, criado por rotina. As posições lidas são conferidas com o registro. A confirmação sem a pessoa existe só por escolha explícita, conta a conta.
5. **O que sai.** Vão à Pluggy o identificador e o segredo do cliente e os identificadores dos itens e dos investimentos. O registro de execução não leva nenhum deles, nem valor. Este registro amplia a lista do item 4 da [ADR 0010](0010-local-primeiro.md).

## Alternativas consideradas

| Alternativa | Consequência |
|---|---|
| Aceitar a credencial sem a confirmação da Pluggy | Guardaria uma credencial que pode estar habilitada para pagar, contra a regra 6 |
| Belvo ou Klavi | Sem plano pessoal gratuito |
| Ler o site do banco com a senha do usuário | A senha do banco movimenta dinheiro. Proibido pela regra 6 |
| Continuar só com arquivos | Mantém o trabalho de baixar extrato de cada instituição, que a fase 8 quis reduzir |

## Consequências

- **Dependência de terceiro:** de um serviço gratuito, com limite de 5 conexões e regras que podem mudar sem aviso.
- **Renovações:** o segredo do cliente vence a cada 180 dias, e a autorização no banco a cada ano. A plataforma avisa antes, mas a renovação é feita pela pessoa, fora dela.
- **Guarda pela Pluggy:** o Meu Pluggy guarda a senha do banco nas conexões feitas fora do Open Finance. Essa guarda fica fora da plataforma e é escolha do usuário, e entra nos riscos aceitos de [seguranca.md](../arquitetura/seguranca.md#riscos-aceitos).
- **Números:** a API manda números JSON sem precisão definida, e o cliente precisa lê-los como texto para manter o decimal exato.

## Quando rever

- Se a Pluggy passar a oferecer chave só de leitura: ela substitui a confirmação.
- Se a aplicação ganhar pagamentos habilitados: a credencial sai.
- Se o Meu Pluggy mudar de termos, de limite ou deixar de ser gratuito.
- Se surgir outro agregador gratuito com chave só de leitura.

## Detalhe

[Especificação da fase 9](../roadmap/especificacoes/fase-9-open-finance.md), [integrações](../integracoes/visao-geral.md) e [segurança](../arquitetura/seguranca.md).
