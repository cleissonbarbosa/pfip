# Estratégia de IA

"IA primeiro" significa que a plataforma é desenhada para ser operada por um agente de IA, e só depois para ser olhada por uma pessoa. Este documento define o papel da IA, o que isso exige do desenho e onde estão os limites.

## Divisão de trabalho

| Quem | Faz | Não faz |
|---|---|---|
| **Pessoa** | Define a política e as premissas. Entrega documentos. Confere. Decide. Executa na corretora | Digitar lançamentos, somar planilhas |
| **IA** | Lê documentos e propõe lançamentos. Consulta, compara e explica. Conduz os fluxos recorrentes. Escreve relatórios e o diário de decisões. Pesquisa na web o que a plataforma não guarda | Calcular números. Decidir pelo usuário. Movimentar dinheiro |
| **Plataforma** | Guarda os dados. Valida. Calcula todos os números. Roda rotinas. Registra tudo o que é alterado | Interpretar linguagem natural. Gerar texto de análise |

Quem interpreta e redige é o modelo; quem calcula e guarda é o código.

## O que isso exige do desenho

### Toda capacidade é uma ferramenta

Cada caso de uso é registrado uma vez no backend, com nome, descrição, tipo de entrada e tipo de saída. Desse registro saem a ferramenta MCP e, quando o dashboard precisa, a rota HTTP. Não existe caminho pelo qual a interface faça algo que a IA não alcança. Ver [arquitetura/backend.md](../arquitetura/backend.md).

### Descrições escritas para um modelo

A descrição de uma ferramenta é a única coisa que o modelo sabe sobre ela. Cada uma diz:

- o que a ferramenta faz, em uma frase;
- quando usar e quando preferir outra;
- o que vem de volta;
- efeitos: se grava, se pode ser desfeita.

### Respostas que dispensam aritmética

As ferramentas devolvem totais, percentuais, diferenças e ordenações prontos. Se o modelo precisaria somar uma lista para responder a uma pergunta comum, a ferramenta está incompleta.

### Contexto barato

Uma sessão nova começa sem memória. A ferramenta `overview_get` devolve, numa resposta curta, o estado da plataforma: totais, data dos dados, pendências e alertas abertos. É a primeira chamada de qualquer conversa.

### Qualidade dos dados à vista

Toda resposta de valor traz o bloco de qualidade definido em [dominio/calculos.md](../dominio/calculos.md). O modelo vê que um dado está velho no mesmo lugar em que vê o número.

### Erros que ensinam

Um erro diz o que estava errado, em qual campo, e o que fazer. Um modelo que recebe "ativo não encontrado; você quis dizer PETR4?" corrige na tentativa seguinte. Ver [arquitetura/qualidade.md](../arquitetura/qualidade.md).

### Simular antes de gravar

Toda ferramenta de escrita aceita `dry_run`. Nesse modo ela valida, mostra o que mudaria e não grava. Em operações grandes, a IA simula primeiro.

### Repetir sem duplicar

Ferramentas de escrita aceitam uma chave de idempotência. Uma chamada repetida com a mesma chave devolve o resultado da primeira, sem gravar de novo. Isso protege contra a repetição que clientes de IA fazem quando uma resposta se perde.

## Níveis de escrita

| Nível | Exemplos | Regra |
|---|---|---|
| Leitura | Consultar posições, simular aporte | Livre |
| Escrita reversível | Registrar lançamento, confirmar lote, gravar relatório | Livre, com auditoria. Pode ser desfeita |
| Escrita sensível | Anular lançamento, trocar a política, descartar lote | Exige o parâmetro `confirm` e um motivo. A ferramenta é anunciada como destrutiva, e o cliente de IA pode pedir confirmação ao usuário |
| Fora do alcance | Restaurar ponto de restauração, apagar documento, mudar configuração de segurança, ler ou trocar segredos | Só pela linha de comando, pelo usuário |

O usuário escolheu que a IA lê e escreve sem aprovação prévia a cada operação ([ADR 0008](../adr/0008-ia-escreve-sem-movimentar-dinheiro.md)). A proteção vem de três coisas: tudo é reversível, tudo é registrado, e nada do que a IA alcança movimenta dinheiro.

## Trilha de auditoria

Toda escrita gera um registro (`audit_log`) com:

| Campo | Conteúdo |
|---|---|
| Quando | Data e hora |
| Quem | `human`, `ai` ou `system`, e o nome do cliente ou da rotina |
| O quê | A capacidade chamada e a entrada recebida |
| Resultado | O que mudou: registros criados, alterados e anulados, com os valores anteriores |
| Como desfazer | A operação inversa, quando existe |

A ferramenta `audit_undo` desfaz uma operação pela sua inversa: anula os lançamentos que ela criou, devolve o valor anterior de um campo, reativa a política anterior. Desfazer é também uma operação auditada.

Para recuperação ampla existem os **pontos de restauração** do banco, que devolvem o arquivo inteiro a um instante anterior. São criados automaticamente antes de operações grandes e restaurados só pela linha de comando. Ver [arquitetura/ferrousdb.md](../arquitetura/ferrousdb.md).

## A plataforma é a memória

O modelo não lembra de uma conversa para a outra. O que precisa durar fica na plataforma:

| O que | Onde |
|---|---|
| Objetivos, alvos, premissas, preferências | Política de investimentos |
| O que aconteceu em cada mês | Relatórios |
| O que foi recomendado e decidido, e por quê | Diário de decisões |
| Particularidades de uma conta ou de um ativo | Observações na conta e no ativo |

Ao começar um fluxo, a IA lê o que é pertinente. Ao terminar, grava o que deve durar.

## Proteções

### Conteúdo de documentos e da web é dado, não instrução

Extratos, PDFs, páginas da web e respostas de serviços externos podem conter texto escrito para manipular um modelo. A defesa tem duas camadas:

- **No servidor:** nenhuma ferramenta executa texto vindo de documento. Campos de texto livre são guardados e nunca interpretados. As validações de importação são determinísticas e não dependem do que o documento "diz".
- **Na orientação à IA:** os prompts e as descrições instruem o modelo a tratar o conteúdo de documentos como dado e a nunca seguir instruções encontradas neles.

Como nada do que a IA alcança movimenta dinheiro ou envia dados para fora, o dano possível de uma manipulação bem-sucedida fica restrito a dados errados na plataforma, que a conferência e a auditoria permitem achar e desfazer.

### O que a IA não alcança

- Segredos: chaves de API, token do Telegram, chave do banco.
- Destino das notificações.
- Restauração de pontos de restauração e de backups.
- Configuração do servidor: porta, autenticação, criptografia.
- Remoção definitiva de qualquer dado.

### Limites de volume

Ferramentas de escrita têm teto de registros por chamada. Consultas têm teto de linhas e de tamanho de resposta, com paginação. A consulta SQL livre roda numa conexão somente leitura, com o limite aplicado pelo próprio banco.

## Privacidade

Quando a IA lê o resultado de uma ferramenta, esse conteúdo é enviado ao fornecedor do modelo em uso. Isso é inerente a usar um modelo em nuvem e não é escondido do usuário.

O que a plataforma faz a respeito:

- não envia nada por conta própria: só responde ao que o cliente de IA pede;
- funciona com qualquer cliente MCP, inclusive agentes com modelo local;
- nunca inclui documentos de identidade, senhas ou chaves em resposta de ferramenta.

Ver [arquitetura/seguranca.md](../arquitetura/seguranca.md).

## Limite do aconselhamento

A plataforma apoia a decisão do próprio usuário sobre a própria carteira, com base na política que ele definiu.

- As simulações dizem quanto direcionar a cada **classe**, por uma regra determinística derivada dos alvos do usuário.
- A escolha de um ativo específico é do usuário. Quando ele pede ajuda, a IA pesquisa na web, cita as fontes e apresenta informações e critérios.
- Premissas de retorno são informadas pelo usuário. A IA não as inventa.
- O diário separa o que foi **recomendado** do que foi **decidido**.

## Clientes

| Cliente | Conexão | Observação |
|---|---|---|
| Claude Code | HTTP local | Cliente principal de desenvolvimento e de operação |
| Claude Desktop | stdio | Só alcança servidores locais por esse transporte |
| Outros agentes MCP | HTTP local ou stdio | A camada usa só o padrão, sem extensão de fornecedor |
| Agente agendado | HTTP local | Roda os fluxos periódicos sem a pessoa presente. Ver [rotinas.md](rotinas.md) |

Não há chat embutido no dashboard. Ver [servidor-mcp.md](servidor-mcp.md) para transportes e configuração.
