# ADR 0030 — Ensaio limitado com Claude

**Situação** — Substituída pela [ADR 0032](0032-remocao-da-estrategia-cripto.md) em 2026-12-19.

**Aceita em 2026-12-14.** A pessoa aprovou uma nova simulação indicativa com Claude Sonnet 5.5 e crédito máximo de US$ 5. Complementa as ADRs [0028](0028-agente-workers-ai.md) e [0029](0029-supervisao-local-agente.md) somente para este experimento da fase 11.1.

## Decisão

Comparar em paralelo, sem substituir a conta Workers Free nem misturar os pareceres na mesma execução. Marcar o ensaio no início com opção explícita, confirmação e motivo. O cliente automático gratuito ignora o ensaio. Só o processo externo com opção específica e identificador fixo recebe a chave do cofre local e consulta a API da Anthropic. O servidor permanece sem chave ou inferência. Não há troca automática de provedor, ordens, autorização real ou credenciais de movimentação.

A reserva transacional anterior à chamada usa o histórico de eventos da simulação, sem renovação diária, devolução por falha ou por desfazer. Um cliente só pode gastar se iniciado localmente para a execução autorizada. Interromper o ensaio com crypto_run_stop ou parar seu processo local. Não reativar automaticamente após esgotar a cota. Não é permitido iniciar o modo pago pela seleção automática do agente.

## Consequências

As duas execuções podem divergir em posição, tempo de coleta, latência e amostra. Avaliar no período comum. Comparar também os erros de interpretação. Uma diferença de resultado por si só não isola o efeito do modelo. O custo reservado limita tentativas e não representa a fatura do provedor.
