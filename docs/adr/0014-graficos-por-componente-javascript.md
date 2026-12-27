# ADR 0014: Gráficos por biblioteca JavaScript em elemento personalizado

- **Situação:** Substituída por [0016](0016-graficos-em-svg-proprio.md)
- **Data:** 2026-12-07

## Contexto

O dashboard precisa de gráficos: evolução do patrimônio, composição, alvo e atual, rentabilidade contra referências, proventos, projeções.

O frontend é em Gleam com Lustre ([ADR 0003](0003-rust-e-gleam-lustre.md)). O ecossistema de Gleam não tem uma biblioteca de gráficos madura. Existe uma opção nativa, recente, que desenha em SVG.

Bibliotecas de gráficos em JavaScript são maduras e mantêm estado próprio no elemento em que desenham. O Lustre controla o que está na página. Os dois precisam conviver sem que um desfaça o trabalho do outro.

## Decisão

1. **Os gráficos usam uma biblioteca JavaScript**, envolvida num **elemento personalizado** (`<pfip-chart>`).
2. **O elemento isola a biblioteca.** O Lustre cria o elemento e lhe entrega configuração e dados como propriedade. O que acontece dentro do elemento é da biblioteca.
3. **A montagem do gráfico fica em Gleam**: séries, eixos, formatação. O JavaScript escrito à mão se resume ao elemento, sem conhecimento do domínio.
4. **A biblioteca prevista é o ECharts**, por cobrir todos os tipos necessários numa só dependência.
5. **Todo gráfico tem uma tabela equivalente**, com os mesmos dados.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Biblioteca de gráficos nativa em Gleam, em SVG | Recente, com cobertura de tipos e de interação a comprovar. Reavaliar quando amadurecer |
| Desenhar SVG à mão em Lustre | Viável para barras simples, caro para eixos, escalas, legendas e interação |
| Gráficos gerados no backend como imagem | Sem interação, e sem adaptação a tema e a tamanho de tela |
| Chamar a biblioteca JavaScript direto, sem elemento personalizado | O Lustre e a biblioteca disputariam o mesmo trecho da página |

## Consequências

- Gráficos completos e interativos, com pouco código próprio.
- **Uma dependência JavaScript no frontend**, com seu tamanho no carregamento. Aceitável num serviço local.
- **Uma fronteira sem tipos**: a configuração entregue ao elemento não é verificada pelo compilador do Gleam. O risco é contido concentrando a montagem num só módulo, com testes.
- Os números do gráfico são convertidos em ponto flutuante só para o desenho. Os valores exatos estão na tabela equivalente e nos rótulos, formatados a partir do texto.
- A integração entre o elemento e o Lustre precisa ser comprovada no início da fase 1.

## Quando rever

- Quando a opção nativa em Gleam cobrir os tipos de gráfico do dashboard.
- Se o elemento personalizado se mostrar frágil nas atualizações ao vivo.

## Detalhe

[arquitetura/frontend.md](../arquitetura/frontend.md), [interface/dashboard.md](../interface/dashboard.md).
