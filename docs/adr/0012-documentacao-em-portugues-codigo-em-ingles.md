# ADR 0012: Documentação em português, código em inglês

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

O usuário pensa e conversa sobre suas finanças em português. O domínio é brasileiro e tem termos sem tradução natural: come-cotas, DARF, FII, PTAX, previdência.

O código, as bibliotecas e as convenções das linguagens usadas são em inglês. Identificadores em português misturados a uma base em inglês geram nomes híbridos e inconsistentes.

A plataforma pode virar produto, e o código deve ser legível por outras pessoas.

## Decisão

| O quê | Idioma |
|---|---|
| Documentação, ADRs, especificações de fase | Português |
| Identificadores: crates, módulos, tipos, funções, tabelas, colunas | Inglês |
| Nomes de ferramentas MCP, campos e valores de enumeração | Inglês |
| Comentários no código | Inglês |
| Mensagens de registro de alteração no controle de versão | Inglês |
| **Texto que chega à pessoa ou ao modelo em uso:** interface do dashboard, títulos e descrições de ferramentas, mensagens de erro, prompts, guia de operação | Português |
| Termos sem tradução (DARF, FII, PTAX, come-cotas) | Mantidos, inclusive em identificadores quando necessário: `come_cotas`, `darf` |

O [glossário](../03-glossario.md) liga cada conceito em português ao seu nome no código. O par é fixo: um conceito tem um nome em cada idioma, e só um.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Tudo em português | Identificadores acentuados ou sem acento, mistura com bibliotecas em inglês, código pouco legível para terceiros |
| Tudo em inglês | A documentação é o instrumento de trabalho diário do usuário com a IA, sobre um domínio brasileiro. Traduzir termos locais criaria ambiguidade |
| Descrições de ferramentas em inglês | O usuário conversa em português, e as descrições usam os termos do glossário. Manter o idioma da conversa evita que o modelo alterne vocabulário |

## Consequências

- O glossário é obrigatório e precisa estar sempre em dia: é a ponte entre os dois idiomas.
- Um termo novo entra no glossário na mesma alteração que o introduz.
- Os textos de interface ficam separados da lógica, o que também prepara uma tradução futura.
- Quem lê só o código precisa do glossário para ligar um nome à regra de negócio documentada.

## Quando rever

- Se a plataforma for oferecida a usuários de outro idioma.

## Detalhe

[03-glossario.md](../03-glossario.md).
