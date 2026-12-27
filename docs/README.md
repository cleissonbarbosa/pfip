# Documentação do PFIP

PFIP (Personal Financial Intelligence Platform) é uma plataforma pessoal para consolidar todo o patrimônio de uma pessoa e apoiar decisões de alocação, operada principalmente por IA através do protocolo MCP.

**Estado atual.** As fases 0 a 9 estão construídas e aguardam avaliação. As fases 10 e 11, de criptoativos, foram removidas pela [ADR 0032](adr/0032-remocao-da-estrategia-cripto.md). O catálogo distingue as capacidades implementadas das propostas.

## Como ler

Quem chega agora deve ler nesta ordem:

1. [01-visao.md](01-visao.md): o problema, o objetivo e o que fica dentro e fora do escopo.
2. [02-principios.md](02-principios.md): as regras que decidem os casos duvidosos.
3. [03-glossario.md](03-glossario.md): os termos do domínio e seus nomes no código.
4. [dominio/modelo.md](dominio/modelo.md): as entidades e como se relacionam.
5. [ia/estrategia.md](ia/estrategia.md): o que "IA primeiro" significa na prática.
6. [arquitetura/visao-geral.md](arquitetura/visao-geral.md): como as partes se encaixam.
7. [roadmap/fases.md](roadmap/fases.md): a ordem de construção.

Depois disso, cada documento pode ser consultado isoladamente.

## Mapa

### Visão

| Documento | Responde |
|---|---|
| [01-visao.md](01-visao.md) | Para que serve, para quem, o que entra e o que não entra |
| [02-principios.md](02-principios.md) | Quais regras não podem ser quebradas |
| [03-glossario.md](03-glossario.md) | O que cada termo significa e como se chama no código |

### Domínio

| Documento | Responde |
|---|---|
| [dominio/modelo.md](dominio/modelo.md) | Quais entidades existem e quais invariantes valem |
| [dominio/classes-de-ativos.md](dominio/classes-de-ativos.md) | Como cada tipo de ativo é representado, avaliado e atualizado |
| [dominio/contas-e-instituicoes.md](dominio/contas-e-instituicoes.md) | Quais tipos de conta existem e como os dados de cada um entram |
| [dominio/lancamentos.md](dominio/lancamentos.md) | Quais tipos de lançamento existem e o que cada um altera |
| [dominio/calculos.md](dominio/calculos.md) | Como se calculam preço médio, valor de mercado, rentabilidade e proventos |
| [dominio/alocacao.md](dominio/alocacao.md) | Como funcionam a política, o desvio, o aporte e o rebalanceamento |
| [dominio/risco.md](dominio/risco.md) | Quais exposições, concentrações e cenários de estresse são medidos |
| [dominio/projecoes-e-fluxo-de-caixa.md](dominio/projecoes-e-fluxo-de-caixa.md) | Como se registram receitas e despesas e se projetam metas |
| [dominio/impostos.md](dominio/impostos.md) | Como o imposto é apurado por categoria e quais regras estão em vigor |

### IA

| Documento | Responde |
|---|---|
| [ia/estrategia.md](ia/estrategia.md) | Qual é o papel da IA e quais são os limites |
| [ia/servidor-mcp.md](ia/servidor-mcp.md) | Transportes, autenticação, convenções, recursos e prompts |
| [ia/ferramentas.md](ia/ferramentas.md) | O catálogo completo de ferramentas MCP |
| [ia/fluxos-de-trabalho.md](ia/fluxos-de-trabalho.md) | Como a IA conduz importação, fechamento, aporte e demais fluxos |
| [ia/rotinas.md](ia/rotinas.md) | O que roda agendado, com e sem IA |

### Integrações

| Documento | Responde |
|---|---|
| [integracoes/visao-geral.md](integracoes/visao-geral.md) | Que dado vem de onde, e por qual caminho |
| [integracoes/importacao.md](integracoes/importacao.md) | Importadores, leitura por IA e a área de conferência |
| [integracoes/dados-de-mercado.md](integracoes/dados-de-mercado.md) | Fontes de cotações, índices, câmbio e saldos em blockchain |
| [integracoes/notificacoes.md](integracoes/notificacoes.md) | Avisos na plataforma e pelo Telegram |

### Arquitetura

| Documento | Responde |
|---|---|
| [arquitetura/visao-geral.md](arquitetura/visao-geral.md) | Processos, camadas e fluxo de uma chamada |
| [arquitetura/backend.md](arquitetura/backend.md) | Crates, camadas e bibliotecas do backend em Rust |
| [arquitetura/frontend.md](arquitetura/frontend.md) | Estrutura do dashboard em Gleam e Lustre |
| [arquitetura/banco-de-dados.md](arquitetura/banco-de-dados.md) | Esquema, convenções de tipos e migrações |
| [arquitetura/ferrousdb.md](arquitetura/ferrousdb.md) | Como o FerrousDB é usado e como o PFIP ajuda a evoluí-lo |
| [arquitetura/api-http.md](arquitetura/api-http.md) | A API consumida pelo dashboard |
| [arquitetura/seguranca.md](arquitetura/seguranca.md) | Ameaças, proteções, segredos e privacidade |
| [arquitetura/qualidade.md](arquitetura/qualidade.md) | Testes, tratamento de erros e registro de eventos |
| [arquitetura/operacao.md](arquitetura/operacao.md) | Instalação, configuração, backup e atualização |
| [arquitetura/distribuicao.md](arquitetura/distribuicao.md) | O que é publicado para cada sistema, como conferir a origem e como uma versão sai |

### Interface e roadmap

| Documento | Responde |
|---|---|
| [interface/dashboard.md](interface/dashboard.md) | Quais telas existem e o que cada uma mostra |
| [interface/design/README.md](interface/design/README.md) | Apple Design e Liquid Glass no dashboard e no aplicativo desktop |
| [roadmap/especificacoes/fase-1-pagina-publica.md](roadmap/especificacoes/fase-1-pagina-publica.md) | Como a página pública apresenta o PFIP no GitHub Pages |
| [roadmap/fases.md](roadmap/fases.md) | O que cada fase entrega e como se sabe que terminou |
| [roadmap/futuro-produto.md](roadmap/futuro-produto.md) | O que mudaria para virar produto multiusuário |
| [roadmap/questoes-em-aberto.md](roadmap/questoes-em-aberto.md) | O que ainda não foi decidido ou verificado |
| [adr/README.md](adr/README.md) | As decisões tomadas, com contexto e consequências |

## Convenções

- **Idioma.** Documentos em português. Nomes no código (entidades, tabelas, colunas, ferramentas MCP, crates) em inglês. O [glossário](03-glossario.md) liga os dois.
- **Termos.** Um conceito tem um único nome. Se um documento usa um termo novo, ele entra no glossário.
- **Decisões.** Uma decisão que muda o desenho ganha um registro em [adr/](adr/README.md). O registro nunca é apagado; uma decisão nova substitui a antiga e aponta para ela.
- **Dados verificados.** Versões de bibliotecas, limites de serviços e regras de imposto foram pesquisados em 2026-12-07. Onde a pesquisa não confirmou em fonte primária, o texto diz "não verificado". Antes de implementar algo que dependa desses dados, confira de novo.
- **Dados pessoais.** Nenhum valor real, saldo, CPF ou extrato entra neste repositório, nem em exemplos. Também não entra em quais instituições alguém tem conta ([seguranca.md](arquitetura/seguranca.md#o-repositório)).

## Como manter

A documentação é a fonte da verdade do desenho. Quando o código e um documento divergirem, um dos dois está errado e deve ser corrigido na mesma mudança.

- Antes de implementar uma fase, escreva a especificação detalhada daquela fase em `docs/roadmap/especificacoes/` e o plano de implementação. Os documentos daqui dão o desenho; a especificação da fase dá o recorte exato.
- Ao adicionar uma capacidade, atualize [ia/ferramentas.md](ia/ferramentas.md) na mesma mudança.
- Ao mudar o esquema, atualize [arquitetura/banco-de-dados.md](arquitetura/banco-de-dados.md).
- Ao esbarrar em uma limitação do FerrousDB, registre em [arquitetura/ferrousdb.md](arquitetura/ferrousdb.md) antes de contorná-la.
- Ao resolver um item de [roadmap/questoes-em-aberto.md](roadmap/questoes-em-aberto.md), mova a resposta para o documento certo e remova o item.
