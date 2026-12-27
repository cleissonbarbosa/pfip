# Frontend

O dashboard é uma aplicação de página única escrita em **Gleam**, com **Lustre**, compilada para JavaScript e servida pelo próprio backend. O que as telas mostram está em [interface/dashboard.md](../interface/dashboard.md).

A escolha de Gleam e Lustre está na [ADR 0003](../adr/0003-rust-e-gleam-lustre.md): tipos estáticos, sem `null`, sem exceções e uma só forma de organizar a aplicação reduzem os erros comuns em código escrito com IA.

## Regra para quem escreve código aqui

Gleam e Lustre mudam rápido, e o que um modelo de IA "lembra" costuma ser de versões antigas. **Antes de usar uma função de Lustre, modem, rsvp ou da biblioteca padrão, confira a documentação da versão fixada** em `https://hexdocs.pm/<pacote>/`.

Enganos frequentes:

| Engano | Correto na versão fixada |
|---|---|
| Decodificar JSON com as funções antigas de `gleam/dynamic` | Módulo `gleam/dynamic/decode` |
| Usar recursos de servidor do Lustre (componentes de servidor, renderização no servidor) | Não se aplicam: o backend é Rust. A aplicação roda inteira no navegador |
| Procurar um roteador pronto | `modem` entrega a URL; a conversão em rota é uma função escrita à mão |
| Tratar `Int` como inteiro de precisão arbitrária | No alvo JavaScript, `Int` é um número de ponto flutuante de 64 bits |
| Procurar bibliotecas de componentes ou de tabelas | Os controles compartilhados vêm do Gleass, pelo módulo `ui/controls` ([ADR 0020](../adr/0020-gleass-nos-componentes-do-dashboard.md)). Tabelas, painéis e gráficos são do projeto |

## Versões

Verificadas em **2026-12-07**:

| Pacote | Versão | Uso |
|---|---|---|
| Gleam | 1.19.2 | Linguagem. Alvo JavaScript |
| `lustre` | 5.8.0 | Estrutura da aplicação |
| `lustre_dev_tools` | 2.4.0 | Ferramentas de desenvolvimento do Lustre |
| `gleass` | 1.0.3 | Controles de vidro, verificado em 2026-12-12 |
| `modem` | 2.1.3 | Navegação e URL |
| `rsvp` | 2.0.0 | Chamadas HTTP |
| `formal` | 3.0.2 | Validação de formulários |
| `gleam_stdlib` | 1.3.1 | Biblioteca padrão |
| `gleam_json` | 3.1.0 | JSON |
| `birdie` | A fixar na fase 1 | Testes de retrato |

## Arquitetura da aplicação

Lustre segue o padrão modelo, mensagem e visão: o estado é um valor (`Model`), toda mudança é uma mensagem (`Msg`) tratada por uma função (`update`), e a tela é uma função do estado (`view`). Efeitos, como chamadas HTTP, são valores devolvidos por `update`.

```
web/
├── gleam.toml
├── src/
│   ├── pfip_web.gleam          entrada: init, update, view
│   ├── route.gleam             tipo Route e conversão de URL
│   ├── api/
│   │   ├── client.gleam        chamada de capacidade, tratamento de erro
│   │   ├── types.gleam         tipos de entrada e saída (gerados)
│   │   └── events.gleam        fluxo de eventos do servidor
│   ├── page/                   uma tela por módulo
│   │   ├── overview.gleam
│   │   ├── positions.gleam
│   │   └── ...
│   ├── ui/                     componentes visuais do projeto
│   │   ├── table.gleam
│   │   ├── detail_panel.gleam
│   │   ├── badge.gleam
│   │   └── chart.gleam
│   ├── format.gleam            dinheiro, percentual e data em pt-BR
│   └── ffi/                    JavaScript mínimo
│       ├── events.ffi.mjs
│       └── chart_element.ffi.mjs
└── test/
```

### Telas

Cada tela é um módulo com seu `Model`, seu `Msg`, e as funções `init`, `update` e `view`. O módulo principal guarda a rota atual e o estado da tela ativa, e repassa as mensagens.

Um dado que vem do servidor tem sempre um de quatro estados, representados por um tipo:

```gleam
// Ilustrativo.
pub type Remote(data) {
  NotAsked
  Loading
  Loaded(data)
  Failed(ApiError)
}
```

Toda tela trata os quatro. Não há tela em branco sem explicação.

### Rotas

`modem` avisa quando a URL muda. `route.gleam` converte a URL num valor do tipo `Route` e de volta. Filtros de tela (período, conta, classe) ficam na URL, para que um endereço possa ser guardado e que a IA possa indicar um link exato ao usuário.

## Regras

### Nenhum cálculo no frontend

O dashboard **não soma, não calcula percentual e não converte moeda**. Todo número exibido vem pronto da API. É o [princípio 2](../02-principios.md) aplicado à tela: um total calculado em dois lugares acaba diferente em um deles.

O que o frontend faz com números: formatar para exibição e, só para desenhar gráficos, converter em ponto flutuante.

### Dinheiro é texto

A API entrega valores como texto decimal. O frontend os mantém como texto.

`format.gleam` formata por manipulação de texto, sem passar por número: separa parte inteira e decimal, agrupa milhares com ponto, usa vírgula decimal e acrescenta o símbolo da moeda.

| Entrada | Saída |
|---|---|
| `{amount: "1234567.8", currency: "BRL"}` | `R$ 1.234.567,80` |
| `{amount: "-250", currency: "USD"}` | `-US$ 250,00` |
| `"12.345"` em campo `_pct` | `12,35%` |
| `"2026-12-07"` | `07/12/2026` |
| `"2026-12-07T14:03:11Z"` | `07/12/2026 11:03` |

O arredondamento para exibição é o único arredondamento feito no frontend, e é feito sobre o texto.

### Instantes no fuso de referência

A API entrega instantes em UTC, no formato ISO 8601 (`2026-12-07T14:03:11Z`). A tela os mostra no fuso de referência da plataforma, `America/Sao_Paulo` (ver [backend.md](backend.md#dinheiro-quantidades-e-datas)), como `DD/MM/AAAA HH:MM`, sem o sufixo do fuso. Um instante perto da meia-noite em UTC pode cair no dia anterior: `2026-12-08T01:30:00Z` aparece como `07/12/2026 22:30`.

- A conversão de fuso é formatação, e o frontend pode fazê-la. É a única conta que `format.gleam` faz com datas: não soma prazos, não calcula "há quanto tempo" e não decide o que está vencido. Isso vem pronto da API.
- A conversão usa o `Intl.DateTimeFormat` do navegador com `timeZone: "America/Sao_Paulo"`, por `datetime.ffi.mjs`. O deslocamento nunca é escrito à mão: a regra de horário do fuso muda, e a base de fusos do navegador acompanha.
- Texto que não é um instante válido é mostrado como chegou.
- Datas civis (`2026-12-07`) não têm fuso e não são convertidas.

### Idade do dado sempre visível

Toda tela que mostra valores lê o bloco `quality` da resposta e mostra a data do dado mais antigo e um aviso quando há dado vencido ou ausente. Ver [interface/dashboard.md](../interface/dashboard.md).

### JavaScript mínimo

Código JavaScript escrito à mão existe só onde o navegador exige:

| Arquivo | Motivo |
|---|---|
| `events.ffi.mjs` | Abrir o fluxo de eventos do servidor e entregar as mensagens à aplicação |
| `alert_preview.ffi.mjs` | Coordenar ponteiro, foco, Escape e posição da prévia nativa do sino |
| `chart_element.ffi.mjs` | Elemento personalizado que envolve a biblioteca de gráficos |
| `datetime.ffi.mjs` | Mostrar um instante UTC no fuso `America/Sao_Paulo`, pelo `Intl.DateTimeFormat` |

Cada arquivo tem uma interface pequena e tipada do lado Gleam.

## Gráficos

Os gráficos são desenhados em **SVG próprio**, sem biblioteca de gráficos, dentro de um **elemento personalizado** (`<pfip-chart>`, em `ffi/chart_element.ffi.mjs`). A aplicação Lustre cria o elemento e lhe passa a especificação do gráfico como propriedade. O elemento cuida de escalas, eixos, legenda, dica, navegação por teclado e animação, e desliga a animação quando o sistema pede movimento reduzido. Cores, fontes e tempos vêm dos tokens do guia, como variáveis CSS. Ver [ADR 0016](../adr/0016-graficos-em-svg-proprio.md).

| Tipo na especificação | Gráfico | Tela |
|---|---|---|
| `line` | Linha | Evolução do patrimônio, na Visão geral; histórico de cotações do ativo, em Posições |
| `horizontal_bar` | Barras horizontais | Composição por classe e liquidez por prazo, na Visão geral |
| `multi_line` | Várias linhas | Carteira e referências, em Rentabilidade |
| `stacked_bar` | Barras empilhadas | Proventos por mês e tipo, na Visão geral e em Proventos |
| `waterfall` | Cascata | Decomposição da variação do patrimônio, em Rentabilidade |

Um tipo novo entra no elemento quando a fase que precisa dele chega. A faixa de cenários da projeção ainda não existe.

A montagem de cada gráfico (séries, rótulos e valores formatados a partir do texto decimal) fica em `ui/chart.gleam`, em Gleam, que também desenha a tabela equivalente. O JavaScript não conhece o domínio: posiciona o que recebe e só formata as marcas arredondadas dos eixos.

A barra de atual e alvo da Alocação, com a marca do alvo e a faixa da banda, é desenhada pela própria tela, em HTML e CSS, fora do elemento.

## Estilo

- **CSS próprio, sem Tailwind.** `web/priv/static/pfip.css` guarda os [tokens do guia de design](../interface/design/fundamentos-visuais.md) como variáveis do tema; nenhuma tela usa valor visual solto. O `gleass.css` pré-compilado da biblioteca vem antes dele. Classes passadas aos componentes do Gleass vêm do `pfip.css`.
- **Liquid Glass em todas as telas.** A barra superior flutuante, a navegação permanente ou sobreposta e a prévia de alertas usam `backdrop-filter` com a tinta do guia. Menus, diálogos e demais controles migrados usam o vidro do Gleass. O menu abre na camada superior do navegador. Ver [Vidro](../interface/design/fundamentos-visuais.md#vidro).
- **Movimento.** As telas usam os tokens do guia em transições CSS, `@keyframes` e `@starting-style`. Componentes migrados usam o movimento do Gleass. Conteúdo novo entra por ter chave nova, com `lustre/element/keyed`. Ver [Movimento](../interface/design/fundamentos-visuais.md#movimento).
- **Componentes compartilhados.** O dashboard usa o estilo Gleass nas peças compatíveis, com os comportamentos definidos no guia. Tabelas, painéis de detalhe, estados semânticos, gráficos e controles sem equivalente compatível conservam componentes locais. Ver [ADR 0020](../adr/0020-gleass-nos-componentes-do-dashboard.md). Os cartões de conteúdo usam o cartão do Gleass, sólido, pelo mesmo módulo `ui/controls`. Ver [ADR 0022](../adr/0022-cartoes-do-gleass-no-conteudo.md).
- **Tema claro e escuro.** Na primeira abertura, segue a preferência do sistema; a escolha entre Sistema, Claro e Escuro e a opção Reduzir transparência ficam guardadas no navegador.
- **Números alinhados à direita** e com algarismos de largura fixa nas tabelas.
- **Cor nunca é o único sinal**: ganho e perda levam sempre o sinal, e cada estado leva um rótulo.
- **Texto da interface em português.** Identificadores no código em inglês.

A [ADR 0027](../adr/0027-liquid-glass.md) unifica a fonte do sistema, os materiais e a composição das telas. A [direção visual aprovada](../interface/design/README.md) define a hierarquia, os tokens de design, os componentes e os estados. A especificação da fase 1 aplica o guia e valida o protótipo nos dois temas.

## Tipos compartilhados com o backend

Os tipos de entrada e de saída das capacidades existem em Rust. O frontend precisa dos mesmos tipos e dos decodificadores.

**Caminho previsto:** o backend gera `openapi.json`; uma ferramenta gera, a partir dele, tipos, decodificadores e chamadas em Gleam, gravados em `web/src/api/types.gleam`. O arquivo gerado é versionado e nunca editado à mão.

**Risco:** a ferramenta de geração é recente, e a compatibilidade com o que o backend emite não foi testada. O teste é a primeira tarefa da fase 1.

**Alternativa**, se a geração não servir: tipos e decodificadores escritos à mão, protegidos por **exemplos compartilhados**. O backend grava, em `fixtures/api/`, um exemplo real da saída de cada capacidade; o teste do frontend decodifica cada exemplo. Uma mudança no backend que quebre o frontend faz o teste falhar.

Os exemplos compartilhados são mantidos mesmo com a geração funcionando, como verificação independente.

## Desenvolvimento e empacotamento

| Situação | Como roda |
|---|---|
| Desenvolvimento | `make web-build` compila o dashboard. `make demo-serve` serve os arquivos com a carteira de demonstração |
| Produção | `make build-release` compila e minifica a aplicação e embute os arquivos resultantes no binário `pfip` |

`make web-deps` resolve os arquivos de dependências travadas do Gleam e do Bun. O build usa o Gleass 1.0.3, `@ui-sdk/web` e `@ui-sdk/core` 0.1.0-beta.13, conforme a documentação do Gleass verificada em 2026-12-12. O build grava o JavaScript e o CSS resultantes em `web/priv/static/`.

O resultado é um só binário, sem dependência de servidor web nem de Node em produção.

## Testes

| Tipo | Ferramenta | O que cobre |
|---|---|---|
| Unidade | `gleeunit` | `format`, `route`, montagem de gráficos |
| Contraste | `gleeunit` | Pares de tokens usados juntos, nos dois temas, inclusive sobre o vidro, no pior fundo definido pelo guia, contra os mínimos do [guia](../interface/design/acessibilidade-e-validacao.md#contraste-e-legibilidade) |
| Decodificação | Exemplos compartilhados | Todo tipo que vem da API |
| Comportamento de tela | Simulação do Lustre | Sequência de mensagens leva ao estado esperado |
| Retrato | `birdie` | A visão de cada tela para estados fixos: carregando, erro, vazia, com dados, com dado vencido |

Não há teste de navegador automatizado na primeira versão. A verificação visual de cada fase é manual, com dados fictícios. Ver [qualidade.md](qualidade.md).

## Acessibilidade

- Navegação completa por teclado.
- Tabelas com cabeçalhos marcados.
- Gráficos acompanhados de uma tabela com os mesmos dados.
- Contraste suficiente nos dois temas.
- Movimento reduzido e transparência reduzida obedecidos.

## Fora do escopo

- Aplicativo móvel e uso offline.
- Tradução para outros idiomas.
- Edição de lançamentos pela tela.
- Conversa com IA dentro do dashboard. A conversa acontece no cliente de IA.
