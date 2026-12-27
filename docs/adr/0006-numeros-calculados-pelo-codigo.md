# ADR 0006: Todo número vem do código, nunca do modelo

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

Modelos de linguagem erram aritmética de forma plausível: somam errado, arredondam diferente a cada vez, trocam uma casa decimal, e apresentam o resultado com a mesma confiança de um acerto.

Numa plataforma em que a IA é a interface principal, o risco é o usuário receber um valor de patrimônio, de imposto ou de aporte que o modelo calculou "de cabeça" a partir de dados brutos.

## Decisão

1. **Todo número que chega ao usuário é calculado por código determinístico da plataforma**, coberto por teste.
2. **As ferramentas devolvem resultados prontos**: totais, percentuais, desvios, rentabilidades e impostos. Elas não devolvem dados brutos para o modelo somar.
3. **Para cada pergunta numérica previsível há uma ferramenta.** Se uma pergunta recorrente não tem ferramenta, cria-se a ferramenta.
4. **O guia de operação instrui a IA** a nunca fazer conta, a citar os números como vieram e a dizer quando um dado não existe.
5. **O dashboard segue a mesma regra**: não soma nem calcula percentual.
6. **`sql_query` é para exploração.** Seus resultados usam colunas aproximadas e são apresentados como tal. Um número definitivo vem de uma ferramenta de domínio.

O papel do modelo é escolher a ferramenta, interpretar o resultado, explicar e ponderar. O papel do código é calcular.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Dar os dados ao modelo e deixá-lo calcular | Erros silenciosos e resultados não reproduzíveis |
| Dar ao modelo um ambiente para executar código e calcular | Melhor que conta de cabeça, mas cada conversa reescreveria as regras de preço médio e de imposto, sem teste e sem garantia de usar a mesma regra duas vezes |
| Conferir a resposta do modelo depois | Não há como validar texto livre de forma confiável |

## Consequências

- O catálogo de ferramentas é grande, porque cada análise tem a sua.
- Simulações (aporte, rebalanceamento, venda hipotética, projeção) são ferramentas, e não raciocínio do modelo.
- Respostas são reproduzíveis: a mesma pergunta, com os mesmos dados, dá o mesmo número.
- Uma pergunta sem ferramenta recebe a resposta honesta de que a plataforma ainda não calcula aquilo, e vira candidata a ferramenta nova.
- O terceiro critério de sucesso do projeto mede exatamente isso.

## Quando rever

Não há condição prevista. Modelos melhores em aritmética não mudam o argumento: o cálculo financeiro precisa de uma só implementação, testada.

## Detalhe

[02-principios.md](../02-principios.md), [ia/estrategia.md](../ia/estrategia.md), [dominio/calculos.md](../dominio/calculos.md).
