# ADR 0029 — Serviço único automático e supervisão local do agente externo

**Situação** — Substituída pela [ADR 0032](0032-remocao-da-estrategia-cripto.md) em 2026-12-19. Aceita em 2026-12-13. Complementa e substitui em parte a [ADR 0028](0028-agente-workers-ai.md) quanto à criação, configuração inicial e controle local do processo `pfip-agent`. Preserva as regras das ADRs [0001](0001-ia-primeiro-via-mcp.md), [0011](0011-rotinas-com-ia-por-agente-externo.md), [0023](0023-excecao-cripto.md) e [0025](0025-agente-em-simulacao.md).

## Contexto

Na [ADR 0028](0028-agente-workers-ai.md), cada simulação exigia criar uma entrada separada no cofre (`pfip-agent-control configure <id>`) e iniciar manualmente uma unidade `pfip-agent@<id>.service` pelo terminal. Na prática, ao criar novas simulações pela página **Radar**, o serviço anterior parava e a nova simulação ficava sem agente até nova configuração manual.

## Decisão

1. **Serviço único com acompanhamento automático (`pfip-agent.service`).** O cliente externo `pfip-agent` ganha o modo `--auto`, alimentado por uma única entrada global no cofre do sistema (`application=pfip-agent`, `scope=default`, com migração automática transparente se existir credencial legada por execução). Ele consulta `crypto_run_list` pelo MCP local com perfil `unattended`, acompanha automaticamente a simulação ativa com `agent: true` (priorizando `quoted: true` e o identificador mais recente) e permanece em espera sem chamadas de inferência quando não há execução ativa.
2. **Supervisão local por porta dedicada (`AgentSupervisorPort`).** O servidor PFIP continua sem chamar nenhum modelo de IA. Ele supervisiona apenas o ciclo de vida local da unidade de usuário `pfip-agent.service` no Linux (criando/atualizando a unidade automaticamente ao configurar ou iniciar), exposto via MCP e dashboard pelas capacidades `crypto_agent_service_get` (leitura) e `crypto_agent_service_control` (escrita sensível, vedada a `read_only` e `unattended`). Ao iniciar uma simulação `paper` com `agent: true` e `auto_start` habilitado, o serviço configurado é iniciado automaticamente.
3. **Cadastro único de credenciais pela página local (fora do MCP).** A rota local autenticada `POST /api/v1/local/agent-credentials` (protegida por validação de `Host`, `Origin`, cookie `HttpOnly; SameSite=Strict` e cabeçalho `X-PFIP-Requested-With: pfip-web`, sem exposição no MCP) permite informar uma única vez a confirmação explícita do plano **Workers Free** e as credenciais da Cloudflare pela página Radar. O servidor gera automaticamente um token exclusivo `unattended` no banco, grava o pacote diretamente no cofre do sistema (`secret-tool`) por pipe na entrada padrão, valida o cliente e inicia `pfip-agent.service`. Credenciais da Cloudflare nunca entram no banco, na configuração, na auditoria, em logs ou em respostas HTTP/MCP.

## Alternativas consideradas

- Manter o cadastro exclusivamente pelo terminal: preserva o isolamento extremo, mas mantém atrito desnecessário na máquina pessoal onde o próprio navegador já opera com sessão local autenticada.
- Criar uma unidade `pfip-agent@<id>.service` por execução: prolifera unidades e entradas de cofre a cada simulação encerrada.

## Consequências

- O usuário configura a conta Workers Free uma única vez pela página Radar e toda simulação `paper` com agente já nasce com o serviço ativo automaticamente.
- A plataforma continua sem fazer chamadas de IA: toda inferência permanece restrita ao processo externo `pfip-agent`.
- O estado operacional do serviço (`installed`, `configured`, `running`, `active_run_id`, `auto_start`) fica visível e controlável tanto pelo MCP quanto pela página Radar.
- Nenhuma credencial da Cloudflare é persistida fora do cofre do sistema nem retornada por qualquer endpoint.

## Quando rever

Se o PFIP passar a suportar múltiplos provedores de inferência externos, Windows/macOS sem systemd ou operação fora de `127.0.0.1`.
