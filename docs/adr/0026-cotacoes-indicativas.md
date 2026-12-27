# ADR 0026 — Simulação por cotações e atenção no X

**Situação** — Substituída pela [ADR 0032](0032-remocao-da-estrategia-cripto.md) em 2026-12-19.

**Aceita em 2026-12-13** para a extensão da fase 11. O titular aprovou a modalidade indicativa opcional e a integração por contagens, sem contratação ou ativação.

## Contexto

Fontes públicas da Solana fornecem cotações e indícios de risco. Uma cotação inversa não demonstra que a venda seria executada após a compra. Uma série de preços tampouco demonstra liquidez.

## Decisão

Somente a pessoa pode selecionar `quoted: true` na criação de uma simulação contínua de agente. Manter o parecer estrito e os vetos conhecidos. Apurar a elegibilidade da estimativa em separado. A comparação mecânica segue a mesma modalidade. A coleta consulta rotas com montantes fictícios e sem carteira, não assina, não transmite e não recebe transação. A opção é imutável. A sessão real e as simulações estritas continuam independentes.

O X fornece contagens por endereço com credencial de aplicação opcional, limite mensal e ativação explícita. Nenhum texto social orienta uma ferramenta. A ausência de resultados ou cobertura nunca aprova o risco.

## Alternativas e consequências

Relaxar o parecer global afetaria o controle de custódia. Manter apenas o relatório de variação impediria comparar as escolhas com os custos estimados. O modo separado mantém auditáveis as hipóteses de saída, inclusive o risco de não haver mercado. Nenhum resultado é uma prova de venda, lucro ou autorização. Ampliar a integração social para texto ou contas individuais exige nova avaliação de privacidade e custo.
