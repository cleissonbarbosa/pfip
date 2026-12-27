# CLAUDE.md

@AGENTS.md

## Específico do Claude Code

- As instruções do projeto estão em `AGENTS.md`, importado acima. Este arquivo acrescenta só o que é próprio do Claude Code.
- A documentação do projeto fica em `docs/` e é em português. Converse com o usuário em português.
- Quando o serviço existir (a partir da fase 0), o servidor MCP da plataforma é configurado com a saída de `pfip mcp-config claude-code`. Para desenvolver, use sempre um ambiente separado do real, pela variável `PFIP_HOME`, com a carteira de demonstração.
- O servidor MCP do próprio FerrousDB pode ser usado para inspecionar um banco de desenvolvimento, só em modo de leitura. Nunca aponte para o banco real.
- Registre alterações no controle de versão só quando o usuário pedir.
