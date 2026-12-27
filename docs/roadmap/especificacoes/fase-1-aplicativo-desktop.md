# Especificação — Aplicativo desktop de operação

**Estado** — Aprovada pelo usuário em 2026-12-10 como complemento à fase 1.

O usuário abre o PFIP pelo menu de aplicativos. Pela janela desktop ou pela bandeja do sistema, pode iniciar o serviço local, ver seu estado e abrir o dashboard autenticado. O primeiro alvo é Linux. [Operação do CLI](../../arquitetura/operacao.md) · [ADR 0017](../../adr/0017-aplicativo-desktop-de-operacao.md)

## Janela e bandeja

A janela adota a [direção visual do PFIP](../../interface/design/README.md) na variante sólida do GTK. Agrupa estado e ambiente, destaca a ação principal e separa os comandos de serviço.

A janela mostra o ambiente em uso, o estado do serviço e as ações **Iniciar servidor**, **Parar servidor**, **Reiniciar servidor** e **Abrir dashboard**. O menu do ícone na bandeja repete essas ações e o estado em texto, com as opções adicionais **Mostrar janela** e **Sair**.

O menu de aplicativos, a janela e a bandeja usam a mesma [imagem da marca do dashboard](../../interface/design/fundamentos-visuais.md#identidade). O ícone da bandeja tem um indicador sobreposto para o estado do serviço.

| Estado | Ações do serviço |
|---|---|
| Parado | Iniciar servidor |
| Iniciando, parando ou reiniciando | Exibir a operação em curso e desabilitar ações concorrentes |
| Em execução, iniciado pelo aplicativo | Abrir dashboard, Parar servidor, Reiniciar servidor |
| Em execução, iniciado pelo terminal ou pelo gerenciador de serviços | Abrir dashboard e informar onde o serviço é gerenciado |
| Falha ou identidade do serviço indeterminada | Explicar o que ocorreu e habilitar uma nova tentativa quando o estado for conhecido |

O aplicativo resolve o ambiente com as mesmas convenções do CLI, incluindo `PFIP_HOME`. Iniciar o aplicativo novamente para o mesmo ambiente traz a janela existente para frente. Com a bandeja disponível, fechar a janela a recolhe e o serviço continua em execução. Em sessões sem bandeja, a janela continua acessível pela lista de janelas. **Sair** pede confirmação se o aplicativo estiver gerenciando o servidor e, após confirmação, espera o encerramento ordenado antes de sair. Um servidor iniciado externamente segue sob o controle do terminal ou do gerenciador de serviços.

## Critérios de aceitação

| Critério | Resultado verificável | Verificação |
|---|---|---|
| AC-001 — Iniciar | Em um ambiente já inicializado, **Iniciar servidor** leva de **Parado** a **Iniciando** e, depois que o serviço desse ambiente responde, a **Em execução**. Cliques repetidos ou uma segunda abertura do aplicativo resultam em uma instância do serviço. | Integração com o binário `pfip` e verificação no menu de aplicativos |
| AC-002 — Abrir o dashboard | Com o serviço em execução, **Abrir dashboard** usa o fluxo de `pfip open` e abre o navegador padrão com sessão autenticada. O endereço de uso único fica restrito ao fluxo de abertura e o erro de lançamento do navegador aparece na janela. | Integração com navegador de teste e conferência de mensagens e registros |
| AC-003 — Parar e reiniciar | Com o servidor gerenciado pelo aplicativo, **Parar servidor** aguarda a saída do processo. **Reiniciar servidor** só inicia o novo processo após a saída do anterior. Conexões ativas do dashboard e do MCP são fechadas durante a parada. Ao atingir o tempo limite de encerramento, o aplicativo mostra o erro e mantém o estado disponível para consulta. | Integração com conexões abertas e com encerramento que excede o tempo limite |
| AC-004 — Conviver com o CLI | Com o ambiente já servido por `pfip serve` ou pelo systemd, o aplicativo identifica o serviço externo, oferece **Abrir dashboard** e desabilita as ações que mudariam o processo. Com outro programa ou outro ambiente na porta configurada, mostra o conflito e mantém a abertura do dashboard indisponível. | Integração com processo externo, outro ambiente e porta ocupada |
| AC-005 — Operar pela bandeja | Fechar a janela mantém o estado e as ações acessíveis pela bandeja. **Mostrar janela** recupera a mesma janela. Em uma sessão sem bandeja, os controles permanecem acessíveis pela janela. **Sair** tem o comportamento definido para cada origem do servidor. | Verificação no ambiente gráfico Linux com e sem bandeja |
| AC-006 — Recuperar de falhas | Configuração ausente, falha de partida ou saída inesperada do servidor gera mensagem em português na janela e atualiza o estado. Para ambiente sem configuração, a mensagem indica `pfip init`. As mensagens e os registros de execução ficam restritos ao estado operacional, à causa da falha e à ação possível. | Integração com ambiente temporário e com falhas controladas |

Os testes usam carteira fictícia, `PFIP_HOME` temporário, `PFIP_KEY_BACKEND=file` e porta local exclusiva. A janela e o ícone passam por verificação no ambiente gráfico Linux em que serão usados. A inicialização do ambiente, chaves, tokens, backups, importações e demais comandos administrativos continuam no CLI.
