# ADR 0002: Um processo só, com módulos de fronteira clara

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

A plataforma atende uma pessoa, numa máquina. Precisa de um servidor MCP, uma API para o dashboard, um agendador de rotinas e acesso a um banco embutido.

O código será escrito, em grande parte, com ajuda de IA. Fronteiras claras e verificadas pelo compilador reduzem o erro de um agente que altera um módulo sem conhecer os outros.

## Decisão

1. **Um único processo**, o serviço `pfip serve`, contém o servidor MCP, a API HTTP, o agendador e o acesso ao banco.
2. **Um workspace Rust com um crate por módulo.** A regra de dependência entre camadas é imposta pelo `Cargo.toml`: o que não está declarado não compila.
3. **O domínio é código puro**, sem banco, rede ou relógio.
4. **Todas as portas de entrada chamam as mesmas capacidades**, definidas uma vez.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Serviços separados: API, servidor MCP, agendador, coletor de cotações | Vários processos para instalar, iniciar e coordenar, numa máquina de um usuário. Nenhum ganho de escala que se aproveite |
| Um crate só, com módulos internos | A fronteira entre camadas viraria convenção, fácil de quebrar sem perceber |
| Servidor MCP como processo próprio, abrindo o banco por conta própria | Dois escritores no mesmo banco, dois lugares para auditoria e eventos |

## Consequências

- Instalação e operação simples: um binário, um serviço, um arquivo de banco.
- Um escritor no banco, sem conflito entre transações.
- Clientes que só falam stdio precisam de uma ponte até o serviço. Ver [ia/servidor-mcp.md](../ia/servidor-mcp.md).
- Uma falha grave derruba tudo de uma vez. Para um usuário, é aceitável: o serviço reinicia.
- Extrair um módulo para um processo próprio, se um dia for preciso, é possível, porque as fronteiras já existem.

## Quando rever

- Se houver vários usuários simultâneos num serviço hospedado.
- Se uma parte passar a exigir recursos que prejudiquem as outras, como coleta pesada de dados.

## Detalhe

[arquitetura/visao-geral.md](../arquitetura/visao-geral.md), [arquitetura/backend.md](../arquitetura/backend.md).
