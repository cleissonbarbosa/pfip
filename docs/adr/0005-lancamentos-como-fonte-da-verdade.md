# ADR 0005: Lançamentos são a fonte da verdade; o resto é derivado

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

Uma plataforma de patrimônio pode guardar o **estado** (tenho 100 cotas, custo médio de 10,00) ou os **fatos** que levaram a ele (comprei 60 a 9,00; comprei 40 a 11,50).

Guardar só o estado é mais simples, e impede o que mais importa: apurar imposto, calcular rentabilidade, explicar de onde veio um número e corrigir um erro antigo sem refazer tudo à mão.

O usuário, por outro lado, não quer reconstruir anos de histórico antes de começar a usar.

## Decisão

1. **O lançamento é o dado de origem.** Posições, custo, preço médio, retratos e apurações são calculados a partir dos lançamentos e podem ser apagados e refeitos.
2. **Lançamento não é apagado.** Correção é anular, com motivo e autor, e registrar o certo.
3. **O histórico é opcional no início.** Um lançamento de **posição inicial** declara quantidade e preço médio numa data. Quando o histórico real é importado e confere, ele substitui a posição inicial.
4. **Cada conta guarda desde quando seu histórico é completo**, e os cálculos avisam quando um período pedido começa antes disso.
5. **Onde não há operações a registrar, vale o valor declarado.** Contas de saldo, imóveis, veículos e dinheiro em conta são acompanhados por valores declarados em datas, que também são dados de origem.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Guardar só posições atuais, atualizadas a cada extrato | Sem base para imposto e rentabilidade; sem rastreabilidade |
| Exigir histórico completo antes de usar | Adia o primeiro uso por semanas, e muitas contas não têm histórico acessível |
| Contabilidade de partidas dobradas completa | Exigiria registrar todo movimento de dinheiro. O usuário escolheu fluxo de caixa resumido. O saldo em conta é declarado, e não calculado |
| Fonte de eventos genérica, com todo o sistema reconstruído de um fluxo de eventos | Complexidade sem ganho aqui. Só as tabelas de domínio precisam ser reproduzíveis |

## Consequências

- Todo número pode ser rastreado até lançamentos e documentos.
- Uma mudança de regra de cálculo se aplica ao passado por reprocessamento.
- Um lançamento com data antiga obriga a reprocessar dali em diante. O custo é aceitável no volume esperado.
- O sistema precisa lidar com dado incompleto de forma explícita: posição sem valor, histórico parcial, valor vencido.
- A rotina de integridade compara derivados gravados com derivados recalculados, e qualquer diferença é um defeito.

## Quando rever

Não há condição prevista. Esta decisão é a base do modelo.

## Detalhe

[dominio/modelo.md](../dominio/modelo.md), [dominio/lancamentos.md](../dominio/lancamentos.md).
