# ADR 0008: A IA lê e escreve na plataforma, e nunca movimenta dinheiro

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

Há três níveis possíveis de poder para a IA:

1. **Só leitura.** Segura, e deixa todo o trabalho de registro com a pessoa.
2. **Leitura e escrita na plataforma.** A IA registra lançamentos, importa extratos e grava relatórios. Um erro afeta os dados da plataforma.
3. **Execução no mundo real.** A IA envia ordens, transfere, resgata. Um erro afeta o patrimônio.

O usuário escolheu o nível 2. O valor da plataforma depende de a IA assumir o trabalho de manter os dados em dia.

Modelos erram e podem ser manipulados por texto escondido em documentos. Um desenho responsável presume que isso vai acontecer.

## Decisão

1. **A IA lê e escreve nos dados da plataforma.**
2. **A plataforma nunca movimenta dinheiro nem envia ordens.** Ela não guarda credencial capaz disso. Conexões com instituições, quando existirem, são só de leitura.
3. **A escrita tem três níveis:**

| Nível | Exemplos | Exigência |
|---|---|---|
| Leitura | Consultas, simulações | Nenhuma |
| Reversível | Registrar lançamento, gravar relatório, criar lote | Auditoria; aceita simulação |
| Sensível | Anular lançamento, trocar a política, descartar lote, desfazer operação | Auditoria; `confirm` e `reason` obrigatórios |

4. **Toda escrita é auditada**, com autor, entrada, efeito e motivo.
5. **Toda escrita pode ser desfeita**, por operação, e o banco inteiro pode voltar a um ponto de restauração.
6. **Nada é apagado.** Lançamentos, documentos e a trilha de auditoria não têm ferramenta de exclusão.
7. **Agentes sem supervisão têm perfil restrito**: leem, gravam relatórios e marcam alertas.
8. **A pessoa decide.** A IA analisa, simula e recomenda. Uma decisão de investimento é registrada depois que a pessoa a toma, e é executada pela pessoa, na instituição.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Só leitura | A manutenção dos dados ficaria manual, e a plataforma seria abandonada |
| Confirmação da pessoa a cada escrita | Tornaria a importação de um extrato uma sequência de cliques. A proteção vem da auditoria e do desfazer, e não do atrito |
| Execução de ordens com confirmação | Risco financeiro direto, exigência regulatória e guarda de credenciais de operação. Fora do escopo de forma permanente |

## Consequências

- O pior caso de um erro ou de uma manipulação é dado errado na plataforma, visível na auditoria e reversível.
- A trilha de auditoria e o desfazer são parte da fundação, entregues na fase 0.
- Importações passam por um lote em conferência, que é o ponto de revisão humana onde ele mais importa.
- A plataforma organiza e calcula. Ela não é consultoria de investimentos, e isso é dito ao usuário.

## Quando rever

O item 2 não tem condição de revisão. Movimentar dinheiro mudaria a natureza do sistema e exigiria uma decisão nova, com análise de segurança e de regulação.

## Detalhe

[ia/estrategia.md](../ia/estrategia.md), [arquitetura/seguranca.md](../arquitetura/seguranca.md).
