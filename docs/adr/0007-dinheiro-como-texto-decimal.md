# ADR 0007: Dinheiro é decimal exato, gravado como texto

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

Ponto flutuante binário não representa valores decimais com exatidão: `0.1 + 0.2` não é `0.3`. Em somas longas, preço médio e imposto, o erro se acumula e aparece em centavos, que é onde uma conferência falha.

O caminho de um valor nesta plataforma cruza quatro lugares, cada um com sua limitação:

| Lugar | Limitação |
|---|---|
| FerrousDB | Recusa tipos decimais. Tem `INTEGER`, `REAL` e `TEXT` |
| Rust | Tem decimal exato, por biblioteca |
| JSON | O tipo numérico é interpretado como ponto flutuante por muitos leitores |
| Gleam, no alvo JavaScript | Inteiros e frações são ponto flutuante de 64 bits |

Quantidades de criptoativos chegam a 18 casas decimais.

## Decisão

1. **No domínio**, valores, quantidades, preços e taxas são decimais exatos (`rust_decimal`). Ponto flutuante é proibido nos crates de domínio e de imposto.
2. **No banco**, são colunas `TEXT`, em forma decimal canônica.
3. **No JSON** das ferramentas e da API, são texto: `"1234.56"`.
4. **No frontend**, permanecem texto. A formatação para exibição é feita sobre o texto.
5. **Colunas de apoio `_approx`**, do tipo `REAL` e geradas pelo banco, existem só para ordenar, filtrar e explorar por SQL. Nenhum número apresentado ao usuário sai delas.
6. **Toda soma é feita em Rust**, nunca por `SUM` no banco.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Inteiros em centavos | Não serve para quantidades fracionárias, preços com muitas casas e criptoativos. Exigiria uma escala por tipo de valor, com risco de misturar escalas |
| Inteiros com escala fixa alta (por exemplo, 10⁻⁸) | Não cobre 18 casas sem estourar 64 bits em valores grandes |
| `REAL` no banco, decimal só no código | A gravação já perderia exatidão |
| Número no JSON | Leitores em JavaScript, incluindo o frontend, converteriam para ponto flutuante |
| Esperar um tipo decimal no FerrousDB | É o desejo registrado como FDB-01. A plataforma não pode esperar por ele |

## Consequências

- Exatidão do banco à tela, sem conversão para ponto flutuante no caminho.
- **O banco não soma dinheiro.** Agregações acontecem em Rust, o que traz linhas para a memória. No volume esperado, isso não pesa.
- `sql_query` não produz totais exatos. A IA é avisada pelo esquema e pelo guia, e usa as ferramentas de domínio para números definitivos.
- Cada coluna decimal filtrável tem uma coluna de apoio, o que alarga as tabelas.
- A forma canônica do texto é verificada na gravação e pela rotina de integridade.
- A única exceção ao decimal exato é a rentabilidade ponderada pelo dinheiro, que usa método numérico iterativo, isolada num módulo.

## Quando rever

- Quando o FerrousDB tiver tipo decimal exato com soma exata. As colunas `TEXT` migrariam para o tipo novo, e as colunas `_approx` sairiam. O formato em JSON e no frontend não mudaria.

## Detalhe

[arquitetura/banco-de-dados.md](../arquitetura/banco-de-dados.md), [arquitetura/backend.md](../arquitetura/backend.md), [dominio/calculos.md](../dominio/calculos.md).
