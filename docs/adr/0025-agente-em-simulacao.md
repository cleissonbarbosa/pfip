# ADR 0025 — Decisões de agente em simulação

**Situação** — Substituída pela [ADR 0032](0032-remocao-da-estrategia-cripto.md) em 2026-12-19. Aceita em 2026-12-13. Complementa o item 4 da [ADR 0011](0011-rotinas-com-ia-por-agente-externo.md) e preserva os controles da [ADR 0023](0023-excecao-cripto.md).

## Contexto

O agente agendado precisa fazer escolhas em uma carteira fictícia. O perfil atual permite relatar uma ideia, mas o simulador não a recebe. As fontes podem mostrar preço sem comprovar uma venda.

## Decisão

A pessoa inicia uma execução finita de simulação com a opção de agente. Permitir ao perfil `unattended` somente a escrita adicional `crypto_agent_decide` nessas execuções ativas. A escolha nunca altera parâmetros ou provas. Acompanhar a variação posterior do preço da hipótese em campo separado, mesmo em veto. A falta de prova impede a entrada. Não creditar ganho hipotético. O agente não pode autorizar, assinar nem transmitir.

## Alternativas e consequências

Entregar `full` a um agente periódico ampliaria suas permissões sobre a carteira. Interpretar texto de relatórios como instrução confundiria fontes e decisões. A ferramenta tipada permite registrar autor, tese, invalidação e veto. Sem cliente externo não surgem novas escolhas. O motor local mantém os controles de saída no papel. Reavaliar qualquer extensão a outros modos ou perfis em decisão própria.
