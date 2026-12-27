# ADR 0032 · Remoção da estratégia de criptoativos das fases 10 e 11

- **Situação** Aceita em 2026-12-19 a pedido da pessoa.
- **Alcance** Substitui as ADRs [0023](0023-excecao-cripto.md), [0024](0024-assinador-local-e-precos-de-aporte.md), [0025](0025-agente-em-simulacao.md), [0026](0026-cotacoes-indicativas.md), [0028](0028-agente-workers-ai.md), [0029](0029-supervisao-local-agente.md), [0030](0030-ensaio-claude.md) e [0031](0031-indicadores-sem-ia.md). A [ADR 0008](0008-ia-escreve-sem-movimentar-dinheiro.md) volta a valer por inteiro.

## Contexto

As fases 10 e 11 construíram o Radar de criptoativos, o Laboratório, a cota de aporte, as sessões automáticas, o assinador local, o cliente externo de simulação e a Mesa. A pessoa avaliou o resultado e concluiu que não funciona como imaginou. Pediu a remoção de tudo o que se refere a ele, inclusive no banco.

## Decisão

Remover as fases 10 e 11 inteiras:

- O Radar, o Laboratório, a cota de aporte, as sessões, a Mesa e a tela do dashboard.
- Os crates `pfip-crypto`, `pfip-signer` e `pfip-agent`.
- As ferramentas MCP e as rotas HTTP de criptoativos, a rotina `crypto_scan` e os alertas `crypto_risk` e `crypto_control`.
- As skills de trading do plugin.

Fica a carteira cripto comum da fase 8 (`wallet_sync` e `crypto_price_refresh`), só de leitura.

A migração `0014_remove_crypto_strategy` apaga:

- As tabelas `crypto_*`.
- Os alertas e as notificações dos tipos removidos.
- A rotina `crypto_scan` e suas execuções.
- As preferências `crypto.*`.
- O uso das fontes de criptoativos.
- As chaves de idempotência das capacidades removidas.

A migração também revoga os tokens do agente. A importação lógica de uma exportação anterior faz a mesma limpeza.

A trilha de auditoria não é apagada. Os registros antigos continuam legíveis como histórico, mas não podem ser desfeitos.

O estado anterior está preservado no branch privado `backup/radar-2026-12-19`, fora do [histórico público](../arquitetura/distribuicao.md#histórico-público).

## Alternativas consideradas

- **Desligar por configuração e manter o código.** Sobrariam código, tabelas, ferramentas e documentos sem uso, que ainda precisariam de manutenção e auditoria.
- **Manter só o Radar de observação.** A pessoa pediu a remoção de tudo o que se refere a ele.
- **Apagar também a trilha de auditoria.** Contraria a regra de nunca apagar um registro de auditoria.

## Consequências

- A plataforma volta a nunca movimentar dinheiro, enviar ordens ou guardar credencial capaz disso, sem exceção.
- O catálogo MCP volta às ferramentas da fase 9, e o agendador às rotinas da fase 9.
- O esquema passa à versão 14. Os scripts 0012 e 0013 ficam no código para que um banco antigo chegue à versão 14 na ordem. Antes de migrar, o serviço cria o ponto de restauração automático, como em toda migração.
- Um `config.toml` com as seções `[crypto_scan]` ou `[crypto_signer]` continua carregando. As seções são ignoradas, com um aviso no registro de execução.
- A plataforma não apaga o que foi instalado fora dela: o executável do agente, as unidades do systemd do usuário e os segredos no cofre do sistema. A pessoa os remove se quiser.

## Quando rever

Quando a pessoa quiser voltar a simular ou executar operações com criptoativos. A retomada começa por uma especificação nova. O branch de backup serve de referência.
