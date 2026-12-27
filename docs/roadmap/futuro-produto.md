# Futuro: se virar produto

A plataforma é construída para uma pessoa por instalação, com o código aberto ([ADR 0033](../adr/0033-codigo-aberto-sob-agpl.md)). Existe a possibilidade de, um dia, ser oferecida a outras. Este documento registra o que isso mudaria.

**Nada do que está aqui é construído agora.** O objetivo é só evitar decisões que fechem esse caminho sem necessidade, e deixar anotado o tamanho do trabalho.

## A regra de hoje

> Documentar o ponto de extensão. Não construir a extensão.

Código escrito para um futuro hipotético custa agora e costuma errar o futuro. O que se faz hoje é manter algumas fronteiras limpas, que já são boas práticas para um usuário só.

## Fronteiras mantidas desde já

| Fronteira | Como é hoje | O que facilita depois |
|---|---|---|
| Todo acesso a dados passa pela porta `Store` | Um banco, um arquivo | Um banco por usuário, sem mudar domínio nem capacidades |
| Toda chamada carrega um contexto com o autor | O autor é o nome do token | O autor passa a ser um usuário autenticado |
| O domínio não lê relógio, disco nem ambiente | Código puro | Roda igual em qualquer hospedagem |
| A autenticação fica nas portas de entrada | Token local | Troca por OAuth sem tocar nas capacidades |
| Moeda base e fuso são configuração | Real e São Paulo | Outros países |
| Regras de imposto são conjuntos com vigência | Só Brasil | Outras jurisdições como novos conjuntos |
| Nenhum dado pessoal no código nem na documentação | Dados fora do repositório | Permitiu abrir o código |
| Capacidades num registro único | MCP e HTTP gerados dele | Outras interfaces sem duplicar regra |
| Textos de interface separados da lógica | Só português | Tradução |

## O que não se faz agora

- Coluna de usuário nas tabelas.
- Camada de permissões além dos três perfis de token.
- Abstração de "inquilino".
- Hospedagem em nuvem.
- Conversa com IA embutida no dashboard.
- Cobrança, planos ou cadastro.

## O que mudaria

### Vários usuários

**Caminho previsto: um banco por usuário.** Cada usuário teria seu próprio arquivo FerrousDB, com sua própria chave.

| Vantagem | Custo |
|---|---|
| Isolamento forte: um defeito não mistura dados de pessoas | Migrações aplicadas a muitos arquivos |
| O esquema atual serve sem mudança | Operações entre usuários (estatísticas) exigem outro caminho |
| Exportar ou apagar os dados de uma pessoa é mover ou apagar um arquivo | Gestão de muitas chaves |
| `sql_query` continua seguro: só enxerga o banco do próprio usuário | |

É também um bom teste para o FerrousDB: muitos bancos pequenos abertos sob demanda.

Os dados de mercado, que são públicos e iguais para todos, iriam para um banco compartilhado, só de leitura para os usuários.

### Autenticação e acesso remoto

| Hoje | Produto |
|---|---|
| Serviço em `127.0.0.1` | Serviço na internet, com transporte criptografado |
| Token fixo por cliente | OAuth 2.1, como a especificação do MCP define para servidores remotos |
| Ponte de stdio | Desnecessária: clientes conectam por HTTP |
| Link de uso único para o dashboard | Login de verdade, com segundo fator |

Um servidor MCP remoto é o que permite usar a plataforma em aplicativos de IA no celular e na web, que não iniciam programas locais.

### Hospedagem ou local

Há dois modelos, que não se excluem:

| Modelo | Descrição | Consequência |
|---|---|---|
| **Local, distribuído** | Cada pessoa instala e roda na própria máquina, como hoje | Privacidade máxima. Suporte e instalação são o desafio |
| **Hospedado** | Um serviço roda a plataforma para muitos usuários | Conveniência. A operadora passa a guardar dados financeiros de terceiros |

O modelo local distribuído é a continuação natural do que existe e exige menos mudança.

### IA dentro do produto

Hoje a plataforma não chama modelos: o usuário traz o próprio cliente de IA. Num produto para o público, parte dos usuários não terá um.

- **Conversa embutida** exigiria chamar um modelo, guardar chave de fornecedor e pagar pelo uso. Contraria a [ADR 0011](../adr/0011-rotinas-com-ia-por-agente-externo.md), que teria de ser revista.
- **Painéis dentro do cliente de IA.** O MCP tem uma extensão que permite a um servidor entregar interfaces interativas exibidas na conversa. Os gráficos da plataforma poderiam aparecer direto no cliente de IA. É a evolução mais alinhada com o [princípio 1](../02-principios.md), e independe de virar produto.

### Dados de mercado

Os planos gratuitos usados hoje são, em geral, para uso pessoal e não comercial. Um produto exige:

- planos pagos das fontes de cotação, com licença de redistribuição;
- atenção às regras da bolsa para uso comercial de cotações;
- um coletor central, em vez de cada instalação consultar as fontes.

### Conexão com instituições

Para o público, pedir extratos em arquivo é uma barreira. O caminho é o Open Finance, por um agregador, com custo mensal relevante e exigências de segurança e de contrato.

### Regulação

Este é o ponto com maior risco, e precisa de **orientação jurídica antes de qualquer oferta ao público**. Temas a examinar:

| Tema | Questão |
|---|---|
| Recomendação de investimento | Onde termina a ferramenta de organização e começa a consultoria ou a análise, atividades reguladas pela CVM. Uma plataforma que diz "compre isto" a uma pessoa específica entra nesse território |
| Proteção de dados | A LGPD passa a se aplicar por inteiro: base legal, direitos do titular, encarregado, resposta a incidentes |
| Apuração de imposto | Responsabilidade por erro de cálculo; limites da atividade frente à contabilidade |
| Open Finance | Condições para receber dados por agregador |

O desenho atual ajuda: a plataforma calcula e simula, a decisão é da pessoa, e ela nunca executa ordens. Isso não dispensa a análise.

### Licenças e contribuições

O PFIP e o FerrousDB são AGPL-3.0-or-later, e o Gleass é GPL-3.0-only. Enquanto o autor for o único detentor dos direitos dos três, ele pode usá-los num produto sob os termos que escolher, respeitadas as licenças dos demais componentes ([THIRD-PARTY-NOTICES.md](../../THIRD-PARTY-NOTICES.md)).

Se um deles receber contribuições de terceiros, cada contribuição mantém a licença do projeto, a menos que haja um acordo de contribuição que permita ao autor relicenciar. **Esse acordo precisa existir antes da primeira contribuição externa**, e não depois.

A AGPL também alcança serviços oferecidos pela rede: num produto hospedado construído sobre código AGPL de terceiros, o código do serviço teria de ser aberto.

### Operação

Um produto precisa do que uma instalação pessoal dispensa: monitoramento, cópia de segurança gerida, atualização sem parada, suporte, registro de acesso, limitação de uso, plano de resposta a incidentes.

## Ordem provável, se a decisão for tomada

1. Usar a plataforma por tempo suficiente para saber o que tem valor de fato.
2. Empacotar a instalação local para outra pessoa conseguir instalar.
3. Obter a orientação jurídica.
4. Resolver a licença das fontes de dados.
5. Só então decidir entre local distribuído e hospedado.

## Quando rever este documento

- Ao fim de cada fase, para confirmar que nenhuma fronteira foi quebrada.
- Quando alguém além do autor pedir para usar a plataforma.
- Quando o PFIP, o FerrousDB ou o Gleass estiverem para receber a primeira contribuição externa.
