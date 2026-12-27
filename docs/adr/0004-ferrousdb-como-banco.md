# ADR 0004: O banco de dados é o FerrousDB

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

A plataforma precisa de um banco local, embutido, num arquivo, com transações e SQL.

O autor da plataforma desenvolve o **FerrousDB**, um banco de dados SQL embutido, escrito em Rust. Ele pediu que a plataforma o utilize, com um segundo objetivo declarado: **evoluir o banco a partir de uma aplicação real**.

O FerrousDB está na versão 0.1.0. Seu formato de arquivo pode mudar enquanto a versão for 0.x. Ele recusa tipos decimais e de data, e é mais rigoroso que o SQLite em tipos e nomes.

Em troca, oferece recursos que servem diretamente a uma plataforma operada por IA: limites de execução aplicados pelo motor, pré-visualização de escritas, pontos de restauração, ramificações com comparação, captura de alterações, busca de texto, criptografia em repouso e erros com diagnóstico estruturado.

## Decisão

1. **O FerrousDB é o único banco da plataforma**, usado como biblioteca embutida.
2. **Só o crate `pfip-store` o conhece.** O restante do sistema fala com a porta `Store`.
3. **A versão é fixada exatamente.** Atualizar é uma tarefa própria, com protocolo definido.
4. **A plataforma é, assumidamente, um campo de prova do banco.** Limites encontrados são registrados, contornados dentro de `pfip-store`, e resolvidos no FerrousDB quando fizer sentido para o banco.
5. **Os riscos de um banco jovem são compensados fora dele:** backup diário, exportação lógica independente do formato, verificação de integridade e teste de restauração.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| SQLite | Maduro e estável, e seria a escolha padrão. Não atende ao objetivo de evoluir o FerrousDB, e não tem os recursos voltados a agentes |
| PostgreSQL | Exige um servidor instalado e mantido. Excessivo para um usuário numa máquina |
| DuckDB | Voltado a análise, e não a escrita transacional frequente |
| Arquivos de texto (como contabilidade em texto puro) | Sem consultas, sem transações, sem os recursos de segurança para escrita por IA |

## Consequências

**Ganhos:**

- uso real e contínuo do FerrousDB, com uma lista de evolução alimentada pela prática;
- recursos do banco substituem código que a plataforma teria de escrever: restrição de consultas da IA, pontos de restauração, cenários por ramificação, eventos por captura de alterações.

**Custos e riscos:**

- **Formato instável.** Uma troca de versão pode exigir exportar e reimportar todos os dados. A exportação lógica existe desde a fase 0 por isso.
- **Sem tipo decimal.** Dinheiro é gravado como texto, e toda aritmética é feita em Rust. Ver [ADR 0007](0007-dinheiro-como-texto-decimal.md).
- **Banco menos testado em campo.** Defeitos no banco podem afetar dados financeiros reais. A verificação de integridade semanal e os backups diários são obrigatórios, e não opcionais.
- **Sem ecossistema.** Não há ORM, ferramenta de migração ou cliente de terceiros. O que for preciso é escrito.
- **Dois projetos se influenciam.** É preciso disciplina para não moldar o banco a um atalho da aplicação.

**Obrigações:**

- a fase 0 começa por verificar as perguntas listadas em [arquitetura/ferrousdb.md](../arquitetura/ferrousdb.md);
- todo contorno de limitação fica em `pfip-store`, marcado, com teste;
- o teste de restauração faz parte dos critérios de saída da fase 0.

## Quando rever

- Se um defeito do banco causar perda de dados que os backups não recuperem.
- Se uma limitação bloquear uma fase sem contorno razoável.

Em qualquer dos casos, a porta `Store` permite trocar o banco sem alterar domínio nem capacidades. O custo ficaria em `pfip-store` e nos recursos que dependem do FerrousDB: cenários, eventos e pontos de restauração.

## Licença

O FerrousDB é AGPL-3.0-or-later, e o autor da plataforma detém seus direitos. As implicações para um eventual produto estão em [roadmap/futuro-produto.md](../roadmap/futuro-produto.md).

## Detalhe

[arquitetura/ferrousdb.md](../arquitetura/ferrousdb.md), [arquitetura/banco-de-dados.md](../arquitetura/banco-de-dados.md).
