# Notificações

A plataforma avisa o usuário por dois canais: dentro dela mesma e pelo Telegram. O que gera um aviso está em [ia/rotinas.md](../ia/rotinas.md); este documento trata de como ele chega.

## Canais

| Canal | O que recebe | Quando o usuário vê |
|---|---|---|
| Plataforma | Todos os alertas e relatórios | Ao abrir o dashboard ou ao iniciar uma conversa com a IA |
| Telegram | Alertas de severidade `attention` e `urgent`, e a conclusão de rotinas com IA | Na hora, no celular |

O canal da plataforma é a fonte completa. O Telegram é um aviso de que há algo para ver.

## Na plataforma

- Alertas ficam gravados com situação (`open`, `seen`, `dismissed`, `resolved`) e aparecem no dashboard: na tela **Alertas**, ordenados por severidade e data; no sino da barra superior, com a contagem dos `open` e a prévia dos cinco mais recentes.
- `overview_get` devolve a contagem de alertas abertos, e a IA os menciona no início de toda conversa.
- Relatórios gravados aparecem na lista de relatórios, com marca de não lido.

Nada mais é necessário para esse canal: ele existe a partir da fase 5 sem nenhum serviço externo.

## Telegram

### Funcionamento

A plataforma usa um bot do Telegram criado pelo próprio usuário. Ela só **envia** mensagens, pela API de bots, para uma conversa definida pelo usuário.

| Item | Definição |
|---|---|
| Direção | Só saída. A plataforma não recebe nem interpreta mensagens |
| Destino | Um identificador de conversa fixo, guardado como segredo junto do token |
| Credencial | O token do bot, guardado como segredo. Ver [arquitetura/seguranca.md](../arquitetura/seguranca.md) |
| Falha de envio | Tenta de novo com intervalo crescente: 1, 2, 4, ... minutos, até 60. Uma resposta `429` respeita o `retry_after` do Telegram. Depois de 24 horas, desiste e marca a linha como `failed`. O alerta continua na plataforma de qualquer forma |
| Ritmo | No máximo uma mensagem por segundo, o limite do Telegram para uma conversa |
| Máquina desligada | Nada é enviado. Ao voltar, a plataforma envia um único resumo do que se acumulou, e não uma mensagem por alerta atrasado |

O bot não aceita comandos. Receber mensagens abriria um caminho de controle remoto da plataforma por um serviço de terceiro, o que contraria o [princípio 5](../02-principios.md). Se isso for desejado no futuro, é uma decisão própria, com registro.

### Fila e despacho

- Um alerta criado, reaberto ou com severidade aumentada entra na fila (`notification`) como `pending`. O mesmo vale para um relatório gravado por um token `unattended`, que é a conclusão de uma rotina com IA.
- O despacho roda no agendador, ao iniciar o serviço e a cada minuto. A linha é pulada (`skipped`) quando o envio está desabilitado, quando o alerta está abaixo de `min_severity` (relatórios passam sempre) ou quando o alerta já foi resolvido ou dispensado. Por isso, habilitar o Telegram não despeja avisos antigos.
- Uma linha pronta sai como mensagem própria. Duas ou mais saem num único resumo. Uma mensagem tem no máximo 4096 caracteres; um resumo maior é cortado, com "e mais N".
- O registro de execução guarda só contagens: nunca o texto enviado, valores, o token ou o identificador da conversa.

### Nível de detalhe

Mensagens do Telegram passam pelos servidores do serviço e ficam no histórico da conversa. O usuário escolhe quanto dos seus dados sai da máquina:

| Nível | O que a mensagem contém | Exemplo |
|---|---|---|
| `minimal` | Só o tipo de aviso | "PFIP: 1 alerta de atenção." |
| `percent_only` | Tipo, assunto e percentuais; nenhum valor em moeda | "PFIP: a classe Exterior saiu da banda. Atual 27,4%, alvo 20%." |
| `full` | Tudo, inclusive valores | "PFIP: a classe Exterior saiu da banda. Atual 27,4% (R$ ...), alvo 20%." |

O padrão é `percent_only`. O nível vale para todas as mensagens e fica na configuração, fora do alcance da IA.

### O que nunca vai por Telegram

- Texto de documentos.
- O conteúdo de relatórios. A mensagem avisa que o relatório existe.
- Identificadores pessoais, números de conta e chaves.

### Configuração

```toml
[notify.telegram]
enabled = true
detail = "percent_only"
min_severity = "attention"
quiet_hours = { from = "22:00", to = "07:00" }
```

| Campo | Valores | Padrão |
|---|---|---|
| `enabled` | `true` ou `false` | `false` |
| `detail` | `minimal`, `percent_only` ou `full` | `percent_only` |
| `min_severity` | `attention` ou `urgent` | `attention` |
| `quiet_hours` | `from` e `to` em `HH:MM`, hora de São Paulo. Com `from` igual a `to`, não há silêncio | Das 22:00 às 07:00 |

O token do bot e o identificador da conversa ficam no armazenamento de segredos, não neste arquivo: `pfip secret set telegram_bot_token` e `pfip secret set telegram_chat_id`. O serviço lê a configuração ao iniciar; uma mudança vale depois de reiniciá-lo.

No horário de silêncio, alertas `attention` são acumulados e enviados depois, num resumo. Alertas `urgent` são enviados na hora.

### Teste

`pfip notify test` confere o token do bot com `getMe`, envia uma mensagem de teste e diz o que deu certo ou errado, sem mostrar o token nem a conversa. Funciona mesmo com `enabled = false`, e nesse caso avisa que as rotinas ainda não vão enviar. É o único comando que envia algo fora de uma rotina.

## Mensagens

Cada tipo de alerta tem um modelo de mensagem para cada nível de detalhe, em português. Os modelos ficam no código, junto do tipo de alerta, e são cobertos por teste que verifica que o nível `percent_only` não contém nenhum valor em moeda.

A mensagem é texto simples, curta, e começa por "PFIP:" para ser reconhecida.

## Outros canais

E-mail e notificação no sistema operacional foram considerados e ficaram de fora por escolha do usuário. A camada de notificação tem uma interface única (`Notifier`), de modo que um canal novo é uma implementação a mais, sem mudança no restante.
