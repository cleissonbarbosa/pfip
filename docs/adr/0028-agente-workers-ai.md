# ADR 0028 — Cliente externo de simulação com Workers AI

**Situação** — Substituída pela [ADR 0032](0032-remocao-da-estrategia-cripto.md) em 2026-12-19.

**Decisão aprovada para implementação em 2026-12-13**, complementando as ADRs [0011](0011-rotinas-com-ia-por-agente-externo.md), [0025](0025-agente-em-simulacao.md) e [0026](0026-cotacoes-indicativas.md).

## Contexto

A coleta local não inicia um cliente de IA. Uma simulação pode acumular dados sem receber pareceres. A pessoa solicitou ciclos regulares com limite de custo zero e controle local.

## Decisão

Distribuir o cliente independente `pfip-agent`, sem acesso ao banco, ao assinador ou às demais contas. A chave da Cloudflare fica com o cliente. Apenas ele faz inferência, por HTTPS no destino fixo. O serviço PFIP não o inicia. O perfil `unattended` pode também registrar pelo MCP a reserva e o resultado operacional de um ciclo fictício. Apenas `crypto_agent_decide` registra uma escolha. Nenhum evento concede autoridade financeira.

A reserva fica em eventos auditados, atômicos e vinculados à execução. Um único orçamento local diário atende todos os ciclos desse serviço. O limite externo de custo exige uma conta dedicada no plano Workers Free, sem cobrança de excedentes. A pessoa confirma o plano ao configurar o cliente. A reserva local é estimativa, não comprova plano nem substitui o limite do fornecedor.

## Consequências

Não publicar o MCP na internet. Somente uma seleção de evidências públicas e o estado da posição fictícia saem da máquina. O cliente não envia histórico patrimonial, endereços ou texto de terceiros. Resultados inválidos e falhas não geram escolha automática. Parar ou vencer a execução encerra o acompanhamento. O cliente depende do serviço local, do acesso à internet e da disponibilidade gratuita do fornecedor.

Rever a decisão antes de permitir cobrança, outro destino externo ou acesso a outro modo de execução.
