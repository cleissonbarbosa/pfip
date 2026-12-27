# ADR 0003: Backend em Rust, dashboard em Gleam com Lustre

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

O código será escrito com ajuda de IA. O usuário escolheu as linguagens com um critério explícito: **evitar os erros comuns de código gerado por IA**.

Esses erros têm um padrão: valores nulos não tratados, exceções não previstas, tipos incoerentes entre partes do sistema, estado alterado em lugares inesperados. Linguagens com tipos estáticos fortes e sem `null` transformam boa parte disso em erro de compilação, que o próprio agente vê e corrige antes de o código rodar.

O domínio é financeiro: erro silencioso de tipo ou de arredondamento tem custo alto.

## Decisão

1. **Backend em Rust.**
2. **Dashboard em Gleam**, compilado para JavaScript, com o framework **Lustre**, como aplicação de página única.

## Por que essas duas

| Propriedade | Rust | Gleam |
|---|---|---|
| Tipos estáticos, sem `null` | Sim | Sim |
| Erro como valor, sem exceção | `Result` | `Result` |
| Tratamento exaustivo de casos | Sim | Sim |
| Uma forma canônica de organizar a aplicação | — | Modelo, mensagem e visão, no Lustre |
| Formatação e análise padronizadas | Sim | Sim |

No frontend, o Lustre impõe um só fluxo de dados. Um agente não tem como espalhar estado pela aplicação.

O banco escolhido, o FerrousDB, é escrito em Rust e é usado como biblioteca. Ver [ADR 0004](0004-ferrousdb-como-banco.md).

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| TypeScript no backend e no frontend | Tipos opcionais e contornáveis; `null` e exceções presentes. É onde o código gerado mais erra em silêncio |
| Python no backend | Tipos verificados só por ferramenta externa. Ponto flutuante como padrão numérico |
| Rust também no frontend, compilado para WebAssembly | Escolha do usuário pelo Gleam. Ciclo de compilação mais lento e ecossistema de interface menos direto |
| Lustre com componentes de servidor | Exigiria backend em Erlang ou em JavaScript. O backend é Rust |

## Consequências

- O compilador pega uma classe grande de erros antes da execução.
- **Gleam e Lustre são jovens e mudam rápido.** O conhecimento que um modelo de IA tem deles tende a estar desatualizado. É obrigatório consultar a documentação da versão fixada antes de usar uma função. A regra está em [arquitetura/frontend.md](../arquitetura/frontend.md) e em `AGENTS.md`.
- Não há biblioteca madura de componentes nem de tabelas em Gleam. Os componentes são do projeto.
- Os tipos precisam cruzar duas linguagens. O caminho é gerar os tipos Gleam a partir da descrição da API, com alternativa definida se a geração falhar.
- No alvo JavaScript, o inteiro do Gleam é um número de ponto flutuante. Dinheiro trafega como texto. Ver [ADR 0007](0007-dinheiro-como-texto-decimal.md).
- Gráficos exigem uma biblioteca JavaScript. Ver [ADR 0014](0014-graficos-por-componente-javascript.md).

## Quando rever

- Se a manutenção do frontend em Gleam se mostrar mais cara do que os erros que evita.
- Se o Lustre for descontinuado ou mudar de forma incompatível com o desenho.

## Detalhe

[arquitetura/backend.md](../arquitetura/backend.md), [arquitetura/frontend.md](../arquitetura/frontend.md).
