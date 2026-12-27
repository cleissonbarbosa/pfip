# ADR 0017 — O aplicativo desktop opera o serviço local existente

- **Situação** — Aceita
- **Data** — 2026-12-10

## Contexto

Hoje, `pfip serve` inicia o serviço local e `pfip open` abre o dashboard no navegador com um código de uso único. O servidor também pode rodar como serviço de usuário do systemd. A janela desktop e a bandeja do sistema devem oferecer o mesmo fluxo de operação sem terminal.

## Decisão

1. O aplicativo desktop reutiliza os fluxos do CLI para iniciar o serviço e abrir o dashboard. `pfip serve` continua sendo o processo que hospeda o MCP, a API HTTP e o agendador.
2. O aplicativo encerra de forma ordenada somente o processo que ele iniciou e cuja identidade pode confirmar. Pode abrir o dashboard de um serviço iniciado fora dele quando confirmar que o serviço pertence ao ambiente selecionado.
3. Os controles de processo ficam no aplicativo local. As capacidades da plataforma continuam no registro de `pfip-app`, acessíveis pelo MCP.

## Alternativas consideradas

| Alternativa | Consequência |
|---|---|
| Embutir o serviço e o dashboard na janela | Acopla o ciclo de vida do serviço à interface e exige outra integração para abrir o dashboard |
| Gerenciar tudo pelo systemd | Exige instalar uma unidade de usuário e vincular a unidade ao ambiente em que o aplicativo foi aberto |

## Consequências

- CLI e aplicativo podem ser usados na mesma instalação e com a mesma configuração.
- O aplicativo pode oferecer controles de processo mesmo quando o serviço estiver parado.
- A distribuição desktop precisa oferecer um ponto de entrada no menu de aplicativos e um meio de localizar o executável `pfip` no ambiente gráfico.

## Quando rever

Se o aplicativo precisar instalar, configurar ou passar a controlar unidades do gerenciador de serviços.

## Detalhe

[Especificação do aplicativo desktop](../roadmap/especificacoes/fase-1-aplicativo-desktop.md) e [operação do serviço](../arquitetura/operacao.md).
