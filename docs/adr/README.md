# Decisões de arquitetura

Cada decisão que molda o projeto tem um registro (ADR) nesta pasta. Um registro explica **por que** algo é como é, para que ninguém, pessoa ou agente, desfaça a decisão sem conhecer o motivo.

## Índice

| Nº | Decisão | Situação |
|---|---|---|
| [0001](0001-ia-primeiro-via-mcp.md) | A IA é a interface principal, pelo MCP | Aceita |
| [0002](0002-monolito-modular.md) | Um processo só, com módulos de fronteira clara | Aceita |
| [0003](0003-rust-e-gleam-lustre.md) | Backend em Rust, dashboard em Gleam com Lustre | Aceita |
| [0004](0004-ferrousdb-como-banco.md) | O banco de dados é o FerrousDB | Aceita |
| [0005](0005-lancamentos-como-fonte-da-verdade.md) | Lançamentos são a fonte da verdade; o resto é derivado | Aceita |
| [0006](0006-numeros-calculados-pelo-codigo.md) | Todo número vem do código, nunca do modelo | Aceita |
| [0007](0007-dinheiro-como-texto-decimal.md) | Dinheiro é decimal exato, gravado como texto | Aceita |
| [0008](0008-ia-escreve-sem-movimentar-dinheiro.md) | A IA lê e escreve na plataforma, e nunca movimenta dinheiro | Aceita |
| [0009](0009-entrada-por-arquivos-e-ia.md) | Os dados entram por arquivos e por leitura da IA | Aceita |
| [0010](0010-local-primeiro.md) | Tudo roda na máquina do usuário | Aceita |
| [0011](0011-rotinas-com-ia-por-agente-externo.md) | Rotinas com IA rodam num agente externo | Aceita |
| [0012](0012-documentacao-em-portugues-codigo-em-ingles.md) | Documentação em português, código em inglês | Aceita |
| [0013](0013-fontes-gratuitas-primeiro.md) | Fontes de dados gratuitas primeiro | Aceita |
| [0014](0014-graficos-por-componente-javascript.md) | Gráficos por biblioteca JavaScript em elemento personalizado | Substituída por 0016 |
| [0015](0015-direcao-visual-do-dashboard.md) | Direção visual do dashboard | Substituída em parte pela [0027](0027-liquid-glass.md) |
| [0016](0016-graficos-em-svg-proprio.md) | Gráficos em SVG próprio, dentro do elemento personalizado | Aceita |
| [0017](0017-aplicativo-desktop-de-operacao.md) | O aplicativo desktop opera o serviço local existente | Aceita |
| [0018](0018-conexoes-so-de-leitura-em-crate-proprio.md) | Conexões automáticas só de leitura, num crate próprio | Aceita |
| [0019](0019-open-finance-pelo-meu-pluggy.md) | Open Finance pelo Meu Pluggy, com credencial sem pagamento habilitado | Aceita |
| [0020](0020-gleass-nos-componentes-do-dashboard.md) | Gleass nos componentes compartilhados do dashboard | Aceita |
| [0021](0021-forma-do-gleass-em-todo-o-dashboard.md) | Forma do Gleass em todo o dashboard | Substituída em parte pela [0027](0027-liquid-glass.md) |
| [0022](0022-cartoes-do-gleass-no-conteudo.md) | Cartões do Gleass no conteúdo | Substituída em parte pela [0027](0027-liquid-glass.md) |
| [0023](0023-excecao-cripto.md) | Trocas de criptoativos em sessão limitada, com aporte vitalício de até US$ 50 | Substituída por [0032](0032-remocao-da-estrategia-cripto.md) |
| [0024](0024-assinador-local-e-precos-de-aporte.md) | Assinador local, Cedar e preços de aporte em homologação | Substituída por [0032](0032-remocao-da-estrategia-cripto.md) |
| [0025](0025-agente-em-simulacao.md) | Agente agendado em simulações iniciadas pela pessoa | Substituída por [0032](0032-remocao-da-estrategia-cripto.md) |
| [0026](0026-cotacoes-indicativas.md) | Simulação por cotações e atenção no X | Substituída por [0032](0032-remocao-da-estrategia-cripto.md) |
| [0027](0027-liquid-glass.md) | Apple Design e Liquid Glass no PFIP | Aceita |
| [0028](0028-agente-workers-ai.md) | Cliente externo com Workers AI em simulação | Substituída por [0032](0032-remocao-da-estrategia-cripto.md) |
| [0029](0029-supervisao-local-agente.md) | Serviço único automático e supervisão local do agente externo | Substituída por [0032](0032-remocao-da-estrategia-cripto.md) |
| [0030](0030-ensaio-claude.md) | Ensaio limitado com Claude em simulação indicativa | Substituída por [0032](0032-remocao-da-estrategia-cripto.md) |
| [0031](0031-indicadores-sem-ia.md) | Simulação indicativa por indicadores sem IA | Substituída por [0032](0032-remocao-da-estrategia-cripto.md) |
| [0032](0032-remocao-da-estrategia-cripto.md) | Remoção da estratégia de criptoativos das fases 10 e 11 | Aceita |
| [0033](0033-codigo-aberto-sob-agpl.md) | Código aberto sob a AGPL-3.0-or-later | Aceita |
| [0034](0034-pagina-publica-estatica.md) | Página pública estática separada do dashboard | Aceita |

## Formato

Cada registro tem:

- **Situação**: `Proposta`, `Aceita`, `Substituída por NNNN` ou `Abandonada`.
- **Data**.
- **Contexto**: o problema e as forças em jogo.
- **Decisão**: o que foi decidido.
- **Alternativas consideradas**: o que foi descartado e por quê.
- **Consequências**: o que fica mais fácil, o que fica mais difícil, o que passa a ser obrigatório.
- **Quando rever**: o fato que faria a decisão merecer nova discussão.

## Regras

- Um registro aceito **não é editado** para mudar a decisão. Uma decisão nova é um registro novo, que marca o anterior como substituído.
- Correções de texto e de links são permitidas.
- O número é sequencial e nunca reaproveitado.
- Um registro é curto. O detalhe de como a decisão é aplicada fica nos documentos de arquitetura e de domínio, que apontam para o registro.

## Quando escrever um registro

Escreva quando a decisão:

- é difícil de desfazer depois;
- contraria o que seria a escolha mais comum;
- foi tomada entre alternativas razoáveis;
- restringe o que o código pode fazer daqui em diante.

Uma escolha de biblioteca trocável ou de nome não precisa de registro.
