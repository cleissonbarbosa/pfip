# ADR 0016: Gráficos em SVG próprio, dentro do elemento personalizado

- **Situação:** Aceita
- **Data:** 2026-12-08

Substitui a [ADR 0014](0014-graficos-por-componente-javascript.md).

## Contexto

A [ADR 0014](0014-graficos-por-componente-javascript.md) decidiu que os gráficos usariam uma biblioteca JavaScript, o ECharts, envolvida no elemento personalizado `<pfip-chart>`.

Na fase 1, o elemento foi escrito desenhando o SVG ele mesmo, sem biblioteca. Até a fase 4 ele passou a cobrir cinco tipos de gráfico:

| Tipo | Uso |
|---|---|
| Linha | Evolução do patrimônio; histórico de cotações de um ativo |
| Barras horizontais | Composição por classe |
| Várias linhas | Rentabilidade contra as referências |
| Barras empilhadas | Proventos por mês e tipo |
| Cascata | Decomposição da variação do patrimônio |

O ECharts nunca entrou no projeto. A documentação continuava a prevê-lo, e documento e código divergentes são um defeito.

O resto da ADR 0014 vale como foi decidido: o elemento isola o desenho do Lustre, a montagem fica em Gleam, o JavaScript não conhece o domínio e todo gráfico tem uma tabela equivalente.

## Decisão

1. **O `<pfip-chart>` desenha em SVG próprio**, sem biblioteca de gráficos. Escalas, eixos, legenda, dica, navegação por teclado e animação são código do elemento.
2. **O elemento continua isolando o desenho.** O Lustre cria o elemento e lhe entrega a especificação do gráfico como propriedade. O que acontece dentro do elemento é dele.
3. **A montagem fica em Gleam**: séries, rótulos e valores já formatados a partir do texto decimal. O elemento posiciona o que recebe. O único texto numérico que ele produz são as marcas arredondadas dos eixos.
4. **Cada tipo de gráfico é um tipo da especificação.** Um tipo novo entra no elemento quando a fase que precisa dele chega, nunca antes.
5. **Cores, fontes e tempos de movimento vêm dos tokens do guia de design**, lidos como variáveis CSS. O elemento segue o tema e o pedido de movimento reduzido do sistema.
6. **Todo gráfico tem uma tabela equivalente**, com os mesmos dados.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Voltar ao ECharts, como previa a ADR 0014 | Troca um desenho que já funciona, nos dois temas e com teclado, por uma dependência grande. As cores e os tempos viriam de configuração em JavaScript, não das variáveis do guia |
| Biblioteca de gráficos nativa em Gleam, em SVG | Recente, com cobertura de tipos e de interação a comprovar. Reavaliar quando amadurecer |
| Desenhar o SVG em Gleam, na própria tela | Dica, teclado, redimensionamento e animação de entrada passariam a ser estado de cada tela, misturado ao estado dela |

## Consequências

- **Nenhuma dependência JavaScript de terceiros** no frontend. Nada a atualizar ou a auditar além do próprio código.
- **Mais código próprio.** Escalas, eixos, dica e teclado são escritos e mantidos no projeto. Cada tipo novo é trabalho do projeto, como a faixa de cenários da projeção.
- **A fronteira continua sem tipos**: a especificação entregue ao elemento não é verificada pelo compilador do Gleam. O risco é contido concentrando a montagem num só módulo, com testes.
- **O desenho não tem teste automático.** É conferido visualmente, nos dois temas.
- Os números do gráfico continuam convertidos em ponto flutuante só para o desenho. Os valores exatos estão nos rótulos e na tabela equivalente.

## Quando rever

- Se um tipo de gráfico necessário custar mais para desenhar do que adotar uma biblioteca.
- Quando a opção nativa em Gleam cobrir os tipos de gráfico do dashboard.
- Se o elemento se mostrar frágil nas atualizações ao vivo.

## Detalhe

[arquitetura/frontend.md](../arquitetura/frontend.md#gráficos), [interface/design/dados-e-graficos.md](../interface/design/dados-e-graficos.md), [interface/dashboard.md](../interface/dashboard.md).
