# ADR 0013: Fontes de dados gratuitas primeiro

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

A plataforma precisa de cotações, câmbio, índices e, no futuro, de dados de contas. Existem fontes públicas, planos gratuitos de serviços comerciais e planos pagos.

O uso é pessoal, com dezenas de ativos e uma atualização por dia. O usuário pediu para começar sem custo.

A pesquisa de 2026-12-07 mostrou que os dados oficiais brasileiros (Banco Central, Tesouro, CVM) são gratuitos e abertos, e que os planos gratuitos de cotações de bolsa e de cripto têm limites que cabem nesse uso, com folga pequena no caso da bolsa brasileira.

## Decisão

1. **Usar fontes públicas e planos gratuitos** enquanto atenderem.
2. **Cada fonte fica atrás de uma interface.** Trocar de fornecedor, ou passar a um plano pago, não muda o restante do sistema.
3. **Cada fonte tem um orçamento de chamadas** configurado abaixo do limite do plano, com alerta ao se aproximar.
4. **A plataforma se adapta ao limite**: busca só ativos com posição, uma vez por dia, sem repetir o que já tem.
5. **Cotação manual é sempre possível**, para o que nenhuma fonte cobre.
6. **Pagar é uma decisão do usuário**, tomada quando um limite incomodar de fato, e registrada.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Plano pago desde o início | Custo mensal antes de saber se o limite gratuito é um problema real |
| Agregador de Open Finance pago | Custo alto para uso pessoal. Fica para uma avaliação na fase 8 |
| Fonte não oficial de cotações como principal | Sem termos claros e sujeita a bloqueio. Fica, no máximo, como reserva |
| Coleta automatizada nas páginas da bolsa | Proibida pelos termos da página |

## Consequências

- Custo zero de dados na operação normal.
- **Fechamento do dia, e não tempo real.** É o suficiente para patrimônio, alocação e rentabilidade.
- **Histórico curto** nos planos gratuitos. Histórico antigo de bolsa vem de arquivos baixados manualmente.
- **Limites podem mudar sem aviso.** A verificação de qualidade detecta a fonte que parou, e o dado fica velho, com aviso, em vez de errado.
- **Planos gratuitos costumam ser para uso não comercial.** Se a plataforma virar produto, as fontes precisam ser revistas. Ver [roadmap/futuro-produto.md](../roadmap/futuro-produto.md).
- Alguns planos gratuitos exigem atribuição, que o dashboard exibe.

## Quando rever

- Quando o número de ativos passar do que o plano gratuito da bolsa brasileira cobre.
- Quando uma fonte mudar os termos ou o limite.
- Quando a falta de histórico prejudicar uma análise que o usuário quer.

## Detalhe

[integracoes/dados-de-mercado.md](../integracoes/dados-de-mercado.md).
