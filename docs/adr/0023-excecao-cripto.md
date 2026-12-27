# ADR 0023 — Trocas de criptoativos em sessão limitada

- **Situação** — Substituída pela [ADR 0032](0032-remocao-da-estrategia-cripto.md) em 2026-12-19. Aceita pelo usuário em 2026-12-13
- **Alcance** — Substitui parcialmente os itens 2, 5 e 8 da [ADR 0008](0008-ia-escreve-sem-movimentar-dinheiro.md) exclusivamente para a fase 10. A especificação técnica ainda requer aprovação.

## Contexto

O usuário quer testar uma estratégia complementar de ganho com criptoativos e controlar quanto capital novo pode perder. A regra anterior impede qualquer execução real. A autorização precisa limitar tanto o dinheiro que entra como o tempo e as condições em que o sistema pode operar.

## Decisão

1. A única exceção permite trocas à vista entre criptoativos em carteira exclusiva. A estratégia fica desligada por padrão, fora da alocação principal, sem acesso às demais contas. Não há alavancagem, crédito, saque, pagamento, transferência livre ou aporte automático.
2. **US$ 50 de aporte bruto acumulado por toda a vida da estratégia**, incluindo custos pagos por fora. O teto é único para todas as sessões e carteiras sucessoras. Perda, retirada, passagem do tempo, restauração ou recriação de cadastro nunca liberam nova cota. Ganhos realizados e conciliados que permanecerem na carteira podem ser reinvestidos. O saldo e a perda possível sobre ganhos acumulados podem superar US$ 50.
3. Só a pessoa autoriza localmente uma sessão automática com vencimento e limites próprios. Pode pausá-la imediatamente. O motor determinístico pode executar trocas dentro da autorização, sem nova confirmação por troca. Nenhuma renovação automática. Uma autorização ausente, vencida ou duvidosa impede novos envios.
4. A IA não autoriza, assina ou envia. O PFIP não recebe a chave da carteira principal. Só se admite autoridade de execução restrita à sessão e à carteira exclusiva. As conexões da [ADR 0018](0018-conexoes-so-de-leitura-em-crate-proprio.md) continuam só de leitura. O usuário conserva a custódia.
5. A trilha é obrigatória inclusive para recusas. Um efeito já enviado à rede pode se concretizar depois da pausa. Desfazer, restaurar ou corrigir o registro local não reverte a rede, não restaura autorização e não recompõe orçamento. Uma troca inversa é outra operação sujeita às mesmas regras.

## Alternativas consideradas

| Alternativa | Benefício | Motivo da escolha |
|---|---|---|
| Apenas simular | Evita perda financeira direta | Continua disponível, mas o usuário também quer sessões reais |
| Aprovar troca por troca | Controle individual | Impede a automação autorizada por prazo |
| Renovar US$ 50 por sessão ou repor perdas | Facilita recomeçar | Permite aportes acumulados acima da decisão |
| Entregar uma chave irrestrita ao agente | Simplifica a execução | Expõe fundos além da autorização e mistura análise e custódia |

## Consequências

Há risco de perda de todo o saldo da estratégia, inclusive lucros. Limites de perda interrompem novas operações e não garantem saída a determinado preço. O histórico dos aportes e a autorização precisam sobreviver com segurança a falhas e restaurações. Se o sistema não puder comprovar os limites, só pesquisa e simulação ficam disponíveis.

A decisão autoriza o desenho da exceção. Não ativa uma sessão, não aprova código nem autoriza movimentação agora.

## Quando rever

Qualquer ampliação de ativo, finalidade, teto, autoridade de assinatura ou acesso a outra carteira exige nova decisão explícita do usuário e nova ADR.
