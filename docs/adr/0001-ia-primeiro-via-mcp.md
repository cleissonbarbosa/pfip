# ADR 0001: A IA é a interface principal, pelo MCP

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

O objetivo da plataforma é ajudar uma pessoa a decidir sobre o próprio patrimônio. A maior parte do trabalho é de leitura, cruzamento e explicação: ler extratos, comparar com a política, explicar um desvio. Um modelo de linguagem faz isso bem, desde que tenha acesso aos dados e a operações confiáveis.

Sistemas que acrescentam IA depois costumam expor a ela só uma parte do que a tela faz. A IA vira um acessório, e o usuário volta para a tela.

O usuário quer usar o Claude Code, o Claude Desktop e também outros modelos e agentes.

## Decisão

1. **Toda capacidade da plataforma é exposta como ferramenta.** Não existe operação que só a tela faça.
2. **O protocolo é o MCP** (Model Context Protocol), sem extensão proprietária de fornecedor.
3. **O dashboard é uma segunda interface**, que chama as mesmas capacidades.
4. **Um teste automático falha** quando existe capacidade sem ferramenta.
5. **A plataforma não tem conversa embutida.** O usuário traz o cliente de IA que preferir.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| API REST, com a IA usando chamadas HTTP genéricas | Sem descoberta de ferramentas, sem esquema para o modelo, mais erro. Cada cliente exigiria integração própria |
| Ferramentas no formato de um só fornecedor | Prende a plataforma a um modelo |
| Conversa embutida no dashboard, com modelo chamado pela plataforma | Exige chave e custo de fornecedor, e reescreve o que os clientes de IA já fazem melhor |
| Dar à IA só acesso em SQL ao banco | Sem regra de domínio, sem validação, sem auditoria. Escrever direto no banco quebraria as invariantes |

## Consequências

- O desenho das ferramentas, com nomes, descrições e formato de saída, é parte central do produto, e é tratado como contrato.
- As descrições das ferramentas são escritas para um modelo, e uma descrição que confunde é um defeito.
- A plataforma funciona com qualquer cliente que fale MCP, hoje e no futuro.
- Sem um cliente de IA, a plataforma é só um dashboard de leitura. Isso é aceito.
- O protocolo evolui rápido. O SDK é fixado em versão exata, e atualizar é tarefa própria.

## Quando rever

- Se o MCP deixar de ser o padrão comum entre clientes de IA.
- Se a plataforma virar produto para pessoas sem cliente de IA. Ver [roadmap/futuro-produto.md](../roadmap/futuro-produto.md).

## Detalhe

[ia/estrategia.md](../ia/estrategia.md), [ia/servidor-mcp.md](../ia/servidor-mcp.md), [ia/ferramentas.md](../ia/ferramentas.md).
