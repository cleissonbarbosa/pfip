# ADR 0011: Rotinas com IA rodam num agente externo

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

O usuário quer proatividade: atualizações automáticas, alertas e relatórios periódicos, além do uso sob demanda.

Parte disso é mecânica: buscar cotações, gravar o retrato do dia, verificar desvios. Parte exige um modelo de linguagem: escrever o relatório do mês, resumir a semana, revisar riscos.

Para a parte com IA, há duas formas. A plataforma chama um modelo por conta própria; ou um agente de fora, agendado, se conecta à plataforma como qualquer cliente.

O usuário quer poder usar modelos e agentes de fornecedores diferentes.

## Decisão

1. **Rotinas determinísticas rodam dentro do serviço**, em código, sem modelo de IA.
2. **Rotinas com IA rodam num agente externo agendado**, que se conecta pelo mesmo MCP que os demais clientes.
3. **A plataforma nunca chama um modelo de linguagem** e não guarda chave de fornecedor de IA.
4. **O agente agendado usa um token de perfil `unattended`**: lê tudo, grava relatórios, marca alertas e dispara rotinas determinísticas. Não registra lançamentos, não confirma lotes e não faz escrita sensível.
5. **Os fluxos são prompts do servidor MCP.** O agente agendado executa o mesmo prompt que uma pessoa executaria numa conversa.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| A plataforma chama a API de um fornecedor de modelo | Prende a um fornecedor, exige guardar chave e gerir custo, e duplica dentro da plataforma o laço de agente que os clientes já têm |
| A plataforma chama um modelo local | Qualidade insuficiente para leitura de documentos e análise, e mais um componente para manter |
| Sem rotinas com IA: só sob demanda | O usuário pediu relatórios periódicos |

## Consequências

- A plataforma é neutra em relação a fornecedor: troca-se o agente sem tocar nela.
- Um só caminho de acesso para IA, com ou sem pessoa presente. A mesma auditoria e as mesmas regras valem para os dois.
- **Agendar o agente é configuração do usuário**, fora da plataforma: o agendador do sistema operacional ou o recurso de agendamento do próprio cliente de IA. A documentação traz exemplos.
- Se o agente não rodar, a plataforma não percebe sozinha. A rotina `month_close_ready` abre um alerta de fechamento pendente, que permanece aberto até o relatório do mês existir.
- O relatório de um agente sem supervisão lista como pendência o que depende da pessoa.

## Quando rever

- Se a plataforma virar produto para pessoas sem cliente de IA próprio. Ver [roadmap/futuro-produto.md](../roadmap/futuro-produto.md).

## Detalhe

[ia/rotinas.md](../ia/rotinas.md), [ia/fluxos-de-trabalho.md](../ia/fluxos-de-trabalho.md).
