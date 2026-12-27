# Componentes e estados

O movimento de cada componente está no [catálogo de movimento](fundamentos-visuais.md#catálogo), e o uso do vidro, em [Vidro](fundamentos-visuais.md#vidro).

Os controles migrados usam o estilo do Gleass, com os requisitos de interação e acessibilidade deste guia. Ver [ADR 0020](../../adr/0020-gleass-nos-componentes-do-dashboard.md). Os componentes locais seguem a mesma forma, com os [tokens de forma](fundamentos-visuais.md#forma-superfícies-e-ícones). Ver [ADR 0021](../../adr/0021-forma-do-gleass-em-todo-o-dashboard.md). Os cartões de conteúdo são o cartão do Gleass, sólido. Ver [ADR 0022](../../adr/0022-cartoes-do-gleass-no-conteudo.md).

## Navegação e estrutura

| Elemento | Apresentação e comportamento |
|---|---|
| Barra superior | Marca em tela compacta, data do dado mais antigo no resumo global, contagem de pendências, alertas abertos a partir da fase 5, tema e modo discreto. A data local de cada métrica continua próxima ao valor. Fixe a barra sem cobrir destinos de foco. A barra é de vidro, e o conteúdo rola por baixo dela. Até 480 px, reserve uma segunda linha para **Pausar agora** quando a ação existir, inclusive durante a nova tentativa |
| Navegação lateral | Superfície flutuante de Liquid Glass, ícones de traço arredondado, rótulos em português e marca visível na página atual. Mostre as telas entregues na fase. Mantenha a mesma ordem nas telas largas e estreitas |
| Cabeçalho da página | Título sem repetição. Período, conta ou data de referência aparecem quando delimitam a leitura. A ação principal, quando houver, ocupa uma posição previsível junto ao título ou ao item correspondente |
| Filtros | Rótulo visível, valor atual e indicação de recorte. Escreva filtros no endereço conforme o contrato da rota. Voltar e abrir o mesmo endereço recuperam o recorte. Use paginação por cursor conforme a API |
| Atalho para a IA | Ação textual **Copiar pedido para a IA** junto ao objeto relevante. O texto identifica o objeto e a tarefa. Após copiar, confirme **Pedido copiado** sem mover o foco |
| Tema | Menu rotulado **Tema**, com opção atual identificável, as escolhas **Sistema**, **Claro** e **Escuro** e a opção **Reduzir transparência**, que torna o vidro opaco. Tema e Modo discreto são controles separados, cada um com seu contorno, e não formam um grupo segmentado |
| Modo discreto | Botão com ícone, rótulo **Modo discreto** e estado pressionado identificável. O estado aparece em qualquer tela e acompanha a navegação. Preserve a preferência local antes de desenhar os dados na próxima abertura |

## Resumo, tabela e painel de detalhe

O resumo patrimonial agrupa rótulo, valor, data do dado mais antigo e pendências. Logo abaixo de cada total aparece cada condição que o afeta, com a contagem do bloco de qualidade daquele total, como **1 conta fora do total · 1 avaliação vencida**. Cada condição é um link para a linha ou a pendência correspondente. Sem pendência, o total mostra **Em dia**. O link da cifra principal abre as posições do mesmo recorte. Um total auxiliar usa escala menor e mostra a qualidade própria. Separe o contexto do número da atualização global. Ver [Dados e gráficos](dados-e-graficos.md).

A tabela tem cabeçalhos associados às células e um título que informa o recorte. Conserve a ordem das colunas entre estados. Datas e valores financeiros têm leitura tabular. Links ficam no nome do objeto ou na ação de origem. Em larguras menores, mantenha os identificadores, o valor e o estado legíveis e permita rolar as colunas restantes na própria tabela. Mantenha o controle de ordenação acessível quando a tela e o contrato oferecerem ordenação.

Quando uma tabela abre detalhe no mesmo contexto, o nome do item, na primeira coluna, é um botão. Acioná-lo por clique, Enter ou Espaço seleciona a linha e atualiza o painel, e o foco fica no botão. A linha escolhida ganha o fundo `selected`, o `indicator` e `aria-current="true"` no botão. Não use chevron na linha: ele sugere navegação. Seleção, foco e ação são estados distintos. Em largura estreita, o painel fica abaixo da tabela e oferece **Voltar à linha**, que devolve o foco ao botão do item.

O painel de detalhe começa pelo objeto, segue pelo estado e explica seu efeito. Exemplo com dados fictícios: **Conta Lume**, **Saldo ausente**, **A conta está fora do patrimônio total e da carteira investível**. Mostre a origem disponível ou a ausência dela e ofereça **Abrir conta**. Quando o item tem pendência, o painel mostra também o pedido que a resolve, com **Copiar pedido para a IA**.

Ao abrir a tela, o painel mostra a primeira linha com pendência, já selecionada. Sem pendência, nenhuma linha fica selecionada, e o painel mostra **Todas as contas estão em dia** com a data do dado mais antigo. Se uma atualização retirar o item selecionado, o painel avisa e volta a esse estado inicial. Detalhes extensos e documentos abrem na tela do objeto.

## Controles, avisos e formulários

| Componente | Regra |
|---|---|
| Link | Navega para posição, origem, documento ou tela. O texto identifica o destino. Quando aparece no meio de um texto, distingue-se também pelo sublinhado. A seta ↗ indica só destino fora do PFIP |
| Botão principal | Executa uma ação do contexto, como **Confirmar lote** ou **Atualizar valor**. Use no máximo um botão principal por bloco de decisão |
| Botão secundário | Ação complementar, como **Cancelar**, **Ver tabela** ou limpar um recorte. Ver tabela e gráfico alternam a apresentação do mesmo recorte |
| Ação sensível | Descreve o efeito com verbo específico, como **Descartar lote** ou **Desfazer operação**. O diálogo mostra objeto, efeito e motivo. Siga o nível de escrita da capacidade e a auditoria prevista |
| Campo | Rótulo, unidade ou moeda aplicável e instrução curta quando necessária. O erro fica junto ao campo e explica o que corrigir. Preserve entradas quando a chamada falhar |
| Abas | Trocam partes do mesmo objeto, como posições e documentos de uma conta. O estado atual é visível e acessível. Use links de navegação quando o destino for uma tela independente |
| Selo de estado | Texto curto com cor semântica e ícone quando ajuda. Use para exceções e situações do fluxo. A situação de rotina pode aparecer em texto neutro |
| Aviso | Próximo ao valor, registro ou ação a que se refere. Inclui o que aconteceu, a consequência e a ação disponível. Avisos persistentes ficam no contexto mesmo após uma mensagem temporária |
| Diálogo | Superfície do Gleass sobre o véu (`scrim`), com versão opaca quando a preferência de transparência ou o contraste pedir. Título específico, resumo do efeito e ações com rótulos claros. Escape e o botão de fechar ficam disponíveis quando não há gravação em andamento. Um clique fora mantém o diálogo aberto para preservar o que foi digitado. Devolva o foco ao ponto de origem quando fechar. A entrada de motivo segue a capacidade |
| Arquivo | Na área de importação, ofereça um botão para escolher arquivo junto da área de arrastar. Mostre nome, situação e erro de envio no próprio contexto. O arquivo original é exibido numa superfície opaca |

Durante a gravação, o controle informa o andamento e evita novo acionamento da mesma tentativa. A confirmação vem da resposta da capacidade. Em erro, mantenha o contexto e identifique se a pessoa pode corrigir, tentar novamente ou abrir o detalhe. Para ações de leitura simulada, apresente o resultado como **Simulação**, junto dos parâmetros e do recorte usados.

Em ações assíncronas que mantêm a página, o próprio botão mostra o andamento e o resultado com texto e ícone do Gleass. Só a ação correspondente muda de estado. Após sucesso, o botão volta a ficar disponível em dois segundos se continuar na tela. Se a ação fechar o diálogo ou remover o botão, mostre o resultado no contexto atualizado. A cópia só indica sucesso quando o navegador a confirma. Em caso de falha, ofereça nova tentativa e mantenha a explicação do erro. Navegação, seleção, filtros, alternâncias e abertura ou fechamento de painéis e diálogos usam seu próprio estado visual.

### Linguagem

- Use termos do [glossário](../../03-glossario.md) e frases curtas em português. Nomeie a entidade quando evita ambiguidade, como **Saldo ausente**, **Histórico incompleto** ou **Confirmação bloqueada**.
- Use **declarado**, **esperado**, **antes** e **depois** quando houver comparação. Informe a ação no texto do botão. Um exemplo de erro é **Informe um valor em reais com até duas casas decimais** para um campo que aceite essa precisão.
- Separe a situação de um dado da ação possível. **Avaliação vencida** explica o estado. **Abrir conta** e **Atualizar valor** indicam ações distintas.
- Um pedido para a IA copia somente o contexto necessário da tarefa. Por exemplo, **Confira a divergência de posição no lote 24**. O destino da conversa é o cliente de IA.

## Estados de leitura

| Estado | O que aparece | O que a pessoa pode fazer |
|---|---|---|
| Sem consulta | Título e contexto. Instrução curta quando a tela aguarda um filtro ou parâmetro obrigatório | Escolher o recorte ou informar o parâmetro |
| Carregando pela primeira vez | Título e estrutura estável com rótulo **Carregando**. Marcadores neutros podem reservar espaço, com o brilho de carregamento, que para em 5 s | Continuar navegando |
| Atualizando dados já exibidos | Dados da última resposta com a data correspondente e indicação **Atualizando**, com o ícone de andamento, na região afetada | Continuar lendo ou trocar o recorte |
| Sem registros | Mensagem específica, como **Nenhuma posição neste recorte** | Limpar filtros ou seguir o caminho de entrada previsto |
| Erro de leitura | Mensagem em português na região afetada. Dados anteriores, quando mantidos, são identificados como anteriores | Tentar novamente, corrigir filtro ou voltar |
| Sessão encerrada | Página de entrada com instrução para abrir o PFIP novamente | Usar `pfip open` conforme a documentação de operação |
| Com dados | Valores, datas, escopo e navegação para a origem | Conferir a informação |
| Com dados parciais | Valor disponível, qualidade explícita e consequência. Lacunas preservam sua situação | Abrir a pendência ou a origem |

Um resultado vazio depende da resposta carregada. Nas atualizações ao vivo, recarregue as áreas pertinentes e preserve filtros, rolagem e item escolhido enquanto ele continuar disponível. O valor que mudou passa direto ao novo texto e recebe um único realce, sem repetir a entrada da tela. Se o item mudar ou for retirado, informe isso no painel e mantenha um ponto de foco válido. Com a conexão de eventos interrompida, indique o estado da atualização e preserve a data da última resposta. Siga o contrato de reconexão e releitura da [API HTTP](../../arquitetura/api-http.md#eventos-ao-vivo).

## Modo discreto

O modo discreto é uma escolha de apresentação para compartilhar a tela. Ao ativá-lo, substitua valores financeiros e quantidades absolutas por um marcador com nome acessível **Valor oculto**. Percentuais prontos fornecidos pela API, datas e estados continuam visíveis. Se a única série do gráfico tiver valores absolutos, mostre **Gráfico oculto no modo discreto** e mantenha o recorte. Se houver séries percentuais, mantenha as que podem ser lidas sem revelar valores absolutos.

Aplique a mesma regra às tabelas equivalentes, aos eixos, aos valores ao passar sobre os pontos, às descrições acessíveis e aos textos copiados. Impeça que valores mascarados continuem legíveis por seleção de texto ou nomes acessíveis. Em áreas não estruturadas, como extrato original, relatório livre e mensagem que possa conter valores, oculte o conteúdo enquanto o modo estiver ativo. Mostre o motivo e o controle global que restaura a visualização. Preserve os filtros e o item selecionado. O modo discreto é uma preferência visual local, distinta da [autenticação](../../arquitetura/api-http.md#autenticação-do-dashboard) e do [nível de detalhe do Telegram](../../integracoes/notificacoes.md#nível-de-detalhe).
