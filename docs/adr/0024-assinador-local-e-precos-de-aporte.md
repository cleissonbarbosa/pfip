# ADR 0024 — Assinador local e conferência do aporte

- **Situação** — Substituída pela [ADR 0032](0032-remocao-da-estrategia-cripto.md) em 2026-12-19. Aceita pelo usuário em 2026-12-13 para implementação e homologação, com execução real bloqueada.
- **Alcance** — Complementa a [ADR 0023](0023-excecao-cripto.md), a [ADR 0018](0018-conexoes-so-de-leitura-em-crate-proprio.md) e a [ADR 0002](0002-monolito-modular.md) na fase 10.

## Contexto

A pessoa quer manter a autocustódia, sem mensalidade obrigatória, e poder encerrar a autorização mesmo quando o PFIP estiver indisponível. Restaurar o banco do patrimônio não pode restaurar permissões ou dinheiro já consumido.

## Decisão

1. Um executável Rust separado, `pfip-signer`, mantém a autoridade local. O serviço PFIP e a IA não recebem sua chave. A comunicação local usa socket Unix. O controle de custódia pertence à pessoa. A instalação deve isolar o assinador do usuário de serviço do PFIP.
2. O domínio em Rust valida quantidades e limites. Políticas Cedar embutidas precisam permitir a reserva e a entrega da mesma mensagem. Qualquer falha é uma recusa.
3. Somente SOL e o USDC nativo da Solana são elegíveis como aporte. Não presumir paridade. Usar Pyth para preço, Kraken para conferência e a PTAX para referência em reais. Custos externos exigem comprovantes. Sem fontes autênticas, horários compatíveis e tolerâncias escolhidas pela pessoa, bloquear.
4. O histórico do assinador usa outro FerrousDB criptografado e encadeamento de registros, com prova de continuidade fora do banco. Uma cópia no mesmo equipamento não protege contra a reversão simultânea de todos os arquivos. A âncora independente ainda precisa de validação em hardware ou equipamento separado.
5. A homologação assina somente comprovantes de ensaio e permite uma simulação sem transmissão na Devnet com identidade efêmera. Não há autorização para movimentar fundos, emitir ordens reais, armazenar chave de carteira ou contratar serviços.

## Alternativas consideradas

O controle por token do Squads e as políticas da Privy não demonstraram o controle vitalício integral da estratégia. O processo separado evita dar ao cliente da IA uma credencial de operação. A seção sobre a avaliação do ensaio saiu do guia de segurança com a [remoção da estratégia](0032-remocao-da-estrategia-cripto.md).

## Consequências

A instalação exige um ambiente protegido para o assinador e cópias de segurança sob controle do titular. Há trabalho adicional de validação, disponibilidade e recuperação. Sem o assinador, o Radar e o Laboratório continuam funcionando.

## Quando rever

Antes de qualquer mudança da rede, dos ativos de aporte, da custódia ou da permissão de transmissão. A autorização do desenho não libera o modo real.
