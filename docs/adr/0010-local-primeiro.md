# ADR 0010: Tudo roda na máquina do usuário

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

A plataforma guarda o retrato financeiro completo de uma pessoa: patrimônio, operações, renda e documentos com identificação.

Ela atende um usuário. Os clientes de IA usados no início, o Claude Code e o Claude Desktop, rodam na mesma máquina e conseguem falar com um servidor local.

## Decisão

1. **O serviço, o banco e os documentos ficam na máquina do usuário.**
2. **O serviço escuta só em `127.0.0.1`.** O endereço não é configurável.
3. **Não há serviço em nuvem, conta, nem telemetria.**
4. **O que sai da máquina é mínimo e listado**: consultas de cotação, com o código do ativo; alertas pelo Telegram, se ativado; e o que a IA lê, que segue para o fornecedor do modelo pelo cliente de IA.
5. **O banco é criptografado em repouso.**
6. **Backup é local**, com cópia adicional num destino escolhido pelo usuário.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Serviço hospedado em nuvem | Dados financeiros num servidor exposto à internet, com custo mensal e superfície de ataque, para um usuário só |
| Servidor na rede doméstica | Exige autenticação de verdade, transporte criptografado e manutenção de um servidor. Ganho pequeno no início |
| Local, com túnel para acesso remoto | Expõe o serviço local à internet. Fica como possibilidade futura, com autenticação adequada |

## Consequências

- Privacidade e simplicidade: nada para hospedar, nada exposto.
- **A máquina não fica ligada o tempo todo.** O agendador recupera rotinas perdidas ao iniciar. Alertas e relatórios podem atrasar.
- **Sem acesso pelo celular.** Clientes de IA móveis e na web só conectam a servidores remotos. O Telegram cobre os avisos; consultas ficam para quando o usuário está na máquina.
- **O backup é responsabilidade do usuário.** A plataforma faz a cópia, verifica e avisa; a cópia fora da máquina depende de configuração.
- A segurança se apoia na segurança da máquina. Um programa malicioso rodando como o usuário está fora do alcance da plataforma.

## Quando rever

- Se o acesso pelo celular se tornar uma necessidade frequente.
- Se a plataforma for oferecida a outras pessoas. Ver [roadmap/futuro-produto.md](../roadmap/futuro-produto.md).

## Detalhe

[arquitetura/seguranca.md](../arquitetura/seguranca.md), [arquitetura/operacao.md](../arquitetura/operacao.md).
