# ADR 0031 — Simulação indicativa por indicadores sem IA

**Situação** — Substituída pela [ADR 0032](0032-remocao-da-estrategia-cripto.md) em 2026-12-19.

**Aceita em 2026-12-14.** O pedido da pessoa de comparar decisões sem IA com as dos agentes amplia a [ADR 0026](0026-cotacoes-indicativas.md) na fase 11.

## Contexto

A referência mecânica avalia todas as cotações e pode negociar no próprio sinal quando a latência é zero. O agente escolhe uma ação por ciclo e depende de nova cotação. Os saldos de execuções iniciadas em horários diferentes também não medem a mesma janela.

## Decisão

Oferecer uma execução contínua própria por indicadores no reprodutor Rust, identificada por versão imutável. Usar a coleta existente e o mesmo contrato de simulação indicativa. Não registrar o motor como cliente externo nem lhe dar acesso a provedores, chaves ou sessões. Preservar a referência mecânica e os históricos. Permitir reproduzir a estratégia por indicadores sobre a amostra de cada agente, ignorando seus pareceres na carteira de comparação.

## Consequências

Cada execução tem saldo, pendências, diário e pausa próprios. Os filtros e a ordem das observações são reproduzíveis. A comparação com o agente inclui a latência efetiva do cliente e as oportunidades que ele deixou passar. A cobertura das cotações pode depender das posições que o coletor priorizou. Não concluir superioridade a partir de saldos sem marcação ou de períodos diferentes.
