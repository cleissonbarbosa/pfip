# Operação

Como instalar, configurar, manter e recuperar a plataforma. Tudo roda na máquina do usuário ([ADR 0010](../adr/0010-local-primeiro.md)).

Os comandos descritos aqui são o desenho da linha de comando. Passam a existir conforme as fases.

## Instalação

O PFIP é um programa só, `pfip`, com o dashboard dentro. Siga o [README](../../README.md#instalar) para instalar a partir do código ou o [guia de distribuição](distribuicao.md#instalar-pelo-arquivo) para usar um pacote publicado para Linux, macOS ou Windows.

Instalar não cria nada além do programa. Para experimentar, [crie a carteira fictícia em uma pasta separada](../../README.md#experimentar-com-dados-fictícios). Para usar seus dados, a configuração, a chave e o banco nascem no `pfip init` ([Primeira execução](#primeira-execução)).

## Arquivos e diretórios

| Caminho | Conteúdo |
|---|---|
| `~/.config/pfip/config.toml` | Configuração |
| `~/.config/pfip/bridge.token` | Token da ponte de stdio, com permissão só para o usuário |
| `~/.local/share/pfip/pfip.ferrous` | O banco |
| `~/.local/share/pfip/pfip.ferrous.wal` | Registro de escrita antecipada do banco |
| `~/.local/share/pfip/pfip.ferrous.restore/` | Pontos de restauração |
| `~/.local/share/pfip/pfip.ferrous.branches/` | Ramificações |
| `~/.local/share/pfip/backups/` | Backups |
| `~/.local/share/pfip/pfip.lock` | Bloqueio do serviço em execução. Ver [Um serviço por diretório](#um-serviço-por-diretório) |
| `~/.local/state/pfip/logs/` | Registros de execução |

Os caminhos da tabela são os do Linux, que seguem as variáveis de ambiente padrão do sistema. No macOS, a configuração e os dados ficam em `~/Library/Application Support/pfip`. No Windows, a configuração fica em `%APPDATA%\pfip`, e os dados em `%LOCALAPPDATA%\pfip`. Os registros de execução ficam em `.local/state/pfip/logs`, na pasta do usuário, nos três sistemas. A variável `PFIP_HOME` troca todos de uma vez, para um ambiente de desenvolvimento ou de demonstração separado do real. Cada diretório tem também as próprias entradas no armazenamento de segredos do sistema. Ver [seguranca.md](seguranca.md#um-ambiente-por-diretório).

**Os arquivos ao lado do banco fazem parte dele.** Copiar só `pfip.ferrous` com o serviço rodando não é um backup válido. Use `pfip backup`.

## Linha de comando

| Comando | O que faz |
|---|---|
| `pfip init` | Cria configuração, chave e banco. Mostra a chave uma vez |
| `pfip serve` | Inicia o serviço: MCP, API, dashboard e agendador |
| `pfip open` | Abre o dashboard no navegador, já autenticado |
| `pfip mcp [--token-file <caminho>]` | Ponte de stdio que usa `bridge.token` por padrão ou o arquivo de credencial indicado pelo cliente |
| `pfip mcp-config <cliente>` | Imprime a configuração para um cliente de IA |
| `pfip token create --name <nome> [--profile <perfil>]` | Cria um token de cliente |
| `pfip token list` e `pfip token revoke --name <nome>` | Lista e revoga tokens |
| `pfip secret set <nome>` | Grava um segredo no armazenamento do sistema: chave de dados de mercado, `telegram_bot_token`, `telegram_chat_id` ou `alchemy`, a chave do provedor de leitura das redes EVM e da Solana. Recusa os nomes da chave da Coinbase, que entra só por `pfip connect coinbase`, e os da credencial do Meu Pluggy, que entra só por `pfip connect pluggy` |
| `pfip connect coinbase` | Lê o nome e a chave privada da chave de API da Coinbase pela entrada padrão, com a chave sem eco, consulta as permissões e guarda as duas partes só se a chave for só de leitura. Recusa, sem guardar nada, chave com permissão de negociar ou de transferir, chave que não é ECDSA P-256 e falha na consulta. Exige o banco criado. Com o serviço ligado, avisa que a chave vale depois de reiniciá-lo |
| `pfip connect coinbase --remove` | Apaga a chave da Coinbase do armazenamento de segredos. A última verificação de permissões fica registrada |
| `pfip connect pluggy` | Lê da entrada padrão o identificador do cliente do Meu Pluggy, na primeira linha não vazia, e o segredo, na linha seguinte, sem eco. Exige o banco criado. Autentica, faz a conferência de pagamento e só então guarda os dois segredos e a data do cadastro. Recusa, sem guardar nada, credencial que a Pluggy não aceita e aplicação que pode iniciar pagamento. Com o serviço ligado, avisa que a credencial vale depois de reiniciá-lo. Ver [Open Finance pelo Meu Pluggy](#open-finance-pelo-meu-pluggy) |
| `pfip connect pluggy --remove` | Apaga o identificador e o segredo do cliente. A data do cadastro fica registrada |
| `pfip connect status [--json]` | Mostra cada conexão, com o conteúdo de `connection_list`: configurada ou não, redes e provedores, permissões da chave da Coinbase, data do cadastro e idade do segredo do Meu Pluggy, resultado da conferência de pagamento, situação de cada item, confirmação automática e última execução. Sem segredo, endereço nem identificador do item |
| `pfip key export` | Mostra a chave do banco |
| `pfip import <arquivo>` | Registra um documento e, se um importador o reconhece, cria o lote em conferência. Não confirma |
| `pfip notify test` | Confere o token do bot e envia uma mensagem de teste pelo Telegram |
| `pfip routine list [--json]` | Lista as rotinas com agenda, última e próxima execução e resultado |
| `pfip routine run <rotina> [--json]` | Executa uma rotina agora. Exige o serviço parado; com ele ligado, use **Executar agora** em Sistema ou a ferramenta `routine_run` |
| `pfip backup now`, `list`, `verify` | Faz, lista e verifica backups |
| `pfip restore <arquivo>` | Restaura um backup |
| `pfip restore-point list` e `restore <nome>` | Lista e restaura pontos de restauração |
| `pfip export <diretório>` | Exportação lógica, em texto |
| `pfip doctor` | Diagnóstico |
| `pfip dev seed --dir <pasta>` | Cria um banco de demonstração com dados fictícios. Inclui uma carteira de autocustódia conectada, uma conta da Coinbase conectada e uma conta ligada a um item fictício do Meu Pluggy, preenchidas pelas rotinas `wallet_sync`, `coinbase_sync` e `pluggy_sync` sobre fontes sintéticas, sem chave nem rede. A do Meu Pluggy fica com um lote em conferência, uma leitura em `match` e o alerta `consent_expiring` |

**Demonstração.** Use uma pasta nova, fora do repositório, e aponte `PFIP_HOME` para ela ao executar `serve`, `open` e `doctor`. Sem `--dir`, `dev seed` usa o ambiente atual, que é o padrão se `PFIP_HOME` estiver ausente. O comando recusa um banco já existente.

Comandos que alteram o banco por fora das capacidades (`restore`, `restore-point restore`) exigem o serviço parado. `pfip routine run` também, porque as rotinas rodam no serviço, que impede duas execuções da mesma rotina ao mesmo tempo.

Comandos locais como `pfip open`, `pfip token` e `pfip doctor` podem abrir o banco enquanto o serviço está em execução. A ponte `pfip mcp` depende do serviço e encaminha as chamadas por HTTP.

## Primeira execução

1. `pfip init`
   - cria o arquivo de configuração com os padrões;
   - gera a chave do banco e a guarda no armazenamento de segredos;
   - **mostra a chave e pede que seja guardada fora da máquina**;
   - cria o banco e aplica as migrações.

   Se o diretório já tem banco, `pfip init` recusa e não toca na chave. Com a chave guardada, o ambiente já existe e `pfip key export` a mostra. Sem ela, a chave vem de `pfip init --restore`.
   Depois de guardar a chave, execute `pfip key export --confirm-saved`. O comando exibe a chave para conferência e registra a confirmação.
2. `pfip serve`, ou a instalação como serviço.
3. Configure o cliente de IA. Com o repositório na máquina, use `make plugin-install` no Claude Code ou `make plugin-install PLUGIN_CLIENT=codex` no Codex. Cada instalador cria o token do seu cliente. Sem o repositório, ou para os outros clientes, use `pfip token create --name <cliente>` e consulte [a configuração nos clientes](../ia/servidor-mcp.md#configuração-nos-clientes).
4. `pfip open`.
5. Com o cliente de IA, o prompt `onboarding` conduz o cadastro inicial. Ver [ia/fluxos-de-trabalho.md](../ia/fluxos-de-trabalho.md).

## Rodar como serviço

No Linux, o aplicativo **PFIP** oferece os controles do servidor e a abertura autenticada do dashboard em uma janela e, quando disponível, na bandeja do sistema. A janela funciona em sessões gráficas com GTK 3. O ícone usa a bandeja X11 compatível com GTK 3. [Especificação do aplicativo desktop](../roadmap/especificacoes/fase-1-aplicativo-desktop.md) · [Documentação do GtkStatusIcon](https://docs.gtk.org/gtk3/class.StatusIcon.html), consultada em 2026-12-10.

Com o Python do sistema, PyGObject e GTK 3 instalados, rode `make install-desktop PFIP_BIN=/caminho/para/pfip` e abra **PFIP** no menu de aplicativos. O comando usa `~/.cargo/bin/pfip` por padrão. Compile ou instale o CLI da mesma versão antes de instalar o aplicativo (`make build-release` ou `make install`). Para o ambiente de demonstração, use `PFIP_HOME=/caminho/do/ambiente PFIP_KEY_BACKEND=file ~/.local/bin/pfip-desktop`.

O aplicativo reconhece serviços da mesma versão iniciados via CLI ou systemd. Nesse caso, a janela abre o dashboard e indica que o controle do serviço fica com quem o iniciou. Ao fechar a janela com a bandeja disponível, o aplicativo fica em segundo plano. A ação **Sair** pede confirmação e para de forma ordenada o servidor iniciado pelo aplicativo.

No Linux, para iniciar com a sessão, use uma unidade de usuário do systemd. O exemplo supõe a instalação pelo Cargo. Se instalou em `~/.local/bin`, use `ExecStart=%h/.local/bin/pfip serve`.

```ini
# ~/.config/systemd/user/pfip.service
[Unit]
Description=PFIP

[Service]
ExecStart=%h/.cargo/bin/pfip serve
Restart=on-failure

[Install]
WantedBy=default.target
```

Depois de salvar o arquivo, pare a instância iniciada no terminal e execute `systemctl --user daemon-reload` e `systemctl --user enable --now pfip.service`.

No macOS e no Windows ainda não há início automático: rode `pfip serve` num terminal e deixe-o aberto.

O serviço roda como o usuário, nunca como administrador, e precisa da sessão aberta para alcançar o armazenamento de segredos.

### Um serviço por diretório

Enquanto roda, `pfip serve` mantém bloqueado o arquivo `pfip.lock`, no diretório de dados. O sistema solta o bloqueio quando o processo termina, mesmo numa queda. O arquivo continua lá com o serviço parado, e isso não indica nada.

- **Quem usa o bloqueio.** Os comandos descobrem por ele se o serviço **daquele diretório** está em execução. Um PFIP de outro diretório, na mesma porta ou em outra, não conta.
- **Operações com o serviço parado.** `pfip restore`, `pfip restore-point restore` e `pfip routine run` tomam o mesmo bloqueio enquanto rodam. O serviço não inicia no meio de uma restauração.
- **Porta.** Dois ambientes ligados ao mesmo tempo precisam de portas diferentes em `[server] port`. Com a porta ocupada, `pfip serve` não inicia e diz qual é.
- **Atualização.** Um serviço iniciado por uma versão sem o bloqueio ainda é reconhecido, pelo arquivo `pfip.pid` e pela resposta na porta, até a primeira partida da versão nova.

**A máquina não fica ligada o tempo todo, e isso é previsto.** Ao iniciar, o agendador executa as rotinas que perderam a hora. O retrato diário preenche os dias que faltam com as cotações daqueles dias. Ver [ia/rotinas.md](../ia/rotinas.md).

## Configuração

```toml
# ~/.config/pfip/config.toml

[server]
port = 7341                 # o endereço é sempre 127.0.0.1

[locale]
timezone = "America/Sao_Paulo"
base_currency = "BRL"

[documents]
max_size_mb = 20

[dashboard]
session_days = 30

[market.brapi]
enabled = true
monthly_budget = 900        # abaixo do limite do plano

[market.coingecko]
enabled = true
monthly_budget = 8000

[routines.price_refresh]
schedule = "weekdays 19:30"

[routines.backup]
schedule = "daily 20:30"

[backup]
# Entre aspas simples, o caminho do Windows vale como está: extra_dir = 'D:\Backups'
extra_dir = ""              # segunda cópia: disco externo ou pasta sincronizada
keep_daily = 7
keep_weekly = 4
keep_monthly = 12

[notify.telegram]
enabled = false
detail = "percent_only"
min_severity = "attention"
quiet_hours = { from = "22:00", to = "07:00" }

[connections.rpc]           # opcional: troca o nó de uma rede por uma URL sem chave
bnb = "https://bsc-rpc.publicnode.com"
```

- O arquivo não contém segredos. Eles são gravados com `pfip secret set` e, os da Coinbase e do Meu Pluggy, com `pfip connect coinbase` e `pfip connect pluggy`.
- `[connections.rpc]` troca o provedor de leitura de uma rede da carteira por outra URL, como um nó público. A chave é o nome da rede. Só aceita URL `http` ou `https` sem credencial. É recusada na partida, por qualquer comando que leia a configuração, a URL com usuário e senha, com consulta (`?`) ou fragmento (`#`), com um trecho depois de `v2` ou `v3`, ou com um trecho longo que parece chave: 20 ou mais caracteres hexadecimais ou Base58, ou 32 ou mais letras e dígitos misturados. A mensagem diz a rede e o motivo, sem repetir a URL. Sem a rede na seção, vale o provedor padrão: Alchemy nas redes EVM e na Solana, com a URL montada a partir do segredo `alchemy` na hora da chamada, e mempool.space no Bitcoin. Ver [fase 8, seção 2.3](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#23-leitura).
- O endereço de escuta não é configurável. Expor o serviço fora da máquina exige o que está em [roadmap/futuro-produto.md](../roadmap/futuro-produto.md).
- Mudança de configuração vale depois de reiniciar o serviço.
- Chave desconhecida no arquivo é erro na partida, com a linha indicada. Um erro de digitação não é ignorado em silêncio. A mensagem de erro do arquivo mostra linha e coluna, sem o texto da linha, e troca os valores entre aspas por `…`, para não expor uma chave colada por engano.

O que é do **domínio** não fica neste arquivo: política de alocação, metas, premissas e limites de alerta ficam no banco, alterados por ferramenta, com auditoria.

## Open Finance pelo Meu Pluggy

A conexão da fase 9 lê, só para leitura, as instituições que o usuário conectou no Meu Pluggy ([fase 9](../roadmap/especificacoes/fase-9-open-finance.md), [ADR 0019](../adr/0019-open-finance-pelo-meu-pluggy.md)). O cadastro tem uma parte no Meu Pluggy e outra na plataforma.

**No Meu Pluggy**, pelo [guia da Pluggy](https://docs.pluggy.ai/en/docs/guides/meu-pluggy-personal-use), verificado em 2026-12-10:

1. Conectar cada instituição no Meu Pluggy. O Meu Pluggy aceita até **5 conexões**. O limite é regra dele, verificada em 2026-12-10, e pode mudar; a plataforma não o impõe.
2. No painel da Pluggy, habilitar o conector MeuPluggy, em Personal, aba Direct Connectors.
3. Em Applications, Demo, Connect Account, escolher MeuPluggy. Cada instituição vira um **item**.
4. Copiar o identificador de cada item, e o identificador (*Client ID*) e o segredo (*Client Secret*) do cliente. A listagem de itens não funciona no Meu Pluggy, e por isso a plataforma guarda o identificador de cada item.
5. Se o IP da máquina for fixo, restringir a credencial a ele, na lista de IPs permitidos da aplicação ([credenciais](https://docs.pluggy.ai/en/docs/security/credentials)). É recomendado, e não exigido.

A aplicação precisa estar sem iniciação de pagamento habilitada. Antes de cadastrar a credencial, peça ao suporte do Meu Pluggy a confirmação por escrito de que a sua aplicação está assim: a API não tem consulta que revele isso ([seguranca.md](seguranca.md#credencial-do-meu-pluggy-fase-9)). Se a aplicação ganhar pagamento habilitado, a credencial sai, com `pfip connect pluggy --remove`.

**Na plataforma:**

1. `pfip connect pluggy`, com o identificador do cliente na primeira linha e o segredo na seguinte. O segredo não aparece na tela. Com o serviço ligado, reinicie-o: a credencial é lida na partida.
2. Peça à IA para ligar cada conta ao seu item, por `account_upsert`, em `external_refs.pluggy` ([contas-e-instituicoes.md](../dominio/contas-e-instituicoes.md#open-finance-pelo-meu-pluggy)). O prompt `onboarding` conduz o passo. A IA nunca pede o identificador nem o segredo do cliente, nem senha de banco.
3. A primeira leitura acontece na próxima execução de `pluggy_sync`, às 20:12, ou com **Executar agora** em Sistema ou `routine_run`. O item não se atualiza sob demanda: a rotina lê o que o Meu Pluggy atualizou por último.
4. Pare de importar a planilha de Negociação da B3 da conta ligada. A Movimentação continua, por causa dos proventos.

**Renovações.** São feitas pela pessoa, fora da plataforma. O alerta `connection_attention` avisa antes, e fecha na execução seguinte da rotina depois de resolvido:

| O quê | Validade | Aviso | Como renovar |
|---|---|---|---|
| Segredo do cliente | 180 dias. Os gerados antes de 2026-11-24 vencem em 2027-11-24 (verificado em 2026-12-10). A API não informa o vencimento: conta a data do cadastro | `secret_expiring` com 165 dias, urgente com 175. `pfip doctor` também avisa com 165 | Gerar outro segredo no painel da Pluggy e rodar `pfip connect pluggy` |
| Autorização no banco | 1 ano | `consent_expiring` a 30 dias do vencimento (`consent_warning_days`), urgente a 7 | Renovar no Meu Pluggy. Se o identificador do item mudar, atualizar `external_refs.pluggy.item_id` na conta |
| Conexão com o banco | — | `item_error`, com o código do erro, quando o item está em `LOGIN_ERROR`, `OUTDATED` ou `WAITING_USER_INPUT`; `stale_item` com mais de 3 dias sem atualização (`stale_days`) | Resolver no Meu Pluggy |

**Teto de chamadas.** Uma execução faz uma autenticação e, por item, três chamadas mais uma por investimento. O teto da rotina é 10.000 chamadas por mês, no registro de consumo com o provedor `pluggy`. Passar dele deixa os itens restantes sem leitura até o mês seguinte.

**Testes.** A variável `PFIP_PLUGGY_BASE_URL`, e a opção escondida `--base-url` de `pfip connect pluggy`, trocam a URL da API por um servidor local (`localhost`, `127.0.0.0/8`, `::1`), como `PFIP_COINBASE_BASE_URL`. Outro endereço é recusado. Use sempre um ambiente separado, com `PFIP_HOME`.

## Backup

### O que é feito

A rotina `backup` roda todos os dias:

1. faz uma cópia consistente do banco, pelo FerrousDB, com o serviço em funcionamento;
2. grava em `backups/pfip-<data>.ferrous`, com um manifesto: versão da plataforma, versão do FerrousDB, versão do esquema, resumo do arquivo;
3. abre a cópia e roda a verificação de integridade;
4. copia para `extra_dir`, se configurado;
5. remove cópias antigas conforme a retenção: 7 diárias, 4 semanais, 12 mensais;
6. gera alerta se qualquer passo falhar.

A cópia é criptografada com a mesma chave do banco.

### O que é do usuário

- **Guardar a chave fora da máquina.** Sem ela, nenhum backup serve.
- **Ter uma cópia fora da máquina.** Um backup no mesmo disco não protege contra a perda do disco. `extra_dir` deve apontar para outro dispositivo ou para uma pasta sincronizada. Como a cópia é criptografada, um serviço de sincronização não vê o conteúdo.

`pfip doctor` avisa enquanto `extra_dir` estiver vazio.

### Teste de restauração

Um backup que nunca foi restaurado é uma esperança. `pfip backup verify`:

1. restaura a cópia mais recente num diretório temporário;
2. abre o banco e roda as verificações de integridade;
3. reconstrói os derivados e compara o patrimônio total com o do banco em uso;
4. apaga o diretório temporário.

O comando deve ser executado ao fim da fase 0 e, depois, a cada troca de versão do FerrousDB. A execução fica registrada, e `pfip doctor` avisa quando a última tem mais de 90 dias.

## Restauração

| Situação | Caminho |
|---|---|
| Uma operação errada | `audit_undo`, pela IA ou pelo dashboard |
| Várias operações erradas em sequência | `pfip restore-point restore <nome>`, se houver ponto anterior |
| Banco corrompido ou máquina nova | `pfip restore <arquivo>` |
| Backup de versão antiga do FerrousDB que a atual não lê | Abrir com o binário indicado no manifesto, exportar com `pfip export`, e reimportar |

`pfip restore`:

1. exige o serviço parado;
2. guarda o banco atual como `pre-restore-<data>`;
3. restaura a cópia e roda as verificações;
4. aplica migrações pendentes, se o backup é de esquema anterior;
5. reconstrói os derivados.

Numa máquina nova, o passo anterior é gravar a chave com `pfip init --restore`, que pede a chave guardada. Quando o diretório já tem banco, `pfip init --restore` abre o banco com a chave informada antes de guardá-la: uma chave errada é recusada, e a chave já guardada continua a mesma.

## Atualização

### Da plataforma

1. Parar o serviço.
2. `pfip backup now`.
3. Instalar o binário novo, do mesmo modo que o primeiro ([Instalação](#instalação)). O [CHANGELOG](../../CHANGELOG.md) diz o que mudou.
4. Iniciar. As migrações pendentes rodam na partida, com ponto de restauração antes.
5. `pfip doctor`.

Se a migração falhar, o serviço restaura o ponto e não inicia. O binário anterior volta a funcionar.

### De uma versão com as fases 10 e 11

A [ADR 0032](../adr/0032-remocao-da-estrategia-cripto.md) removeu a estratégia de criptoativos. Na primeira partida depois da atualização, a migração 0014 apaga os dados dessa estratégia, com o ponto de restauração antes, como toda migração. O que fica fora do banco não muda, e a pessoa remove se quiser:

- **Configuração.** As seções `[crypto_scan]` e `[crypto_signer]` do `config.toml` são ignoradas, com um aviso no registro de execução. Podem ser apagadas.
- **Cliente externo.** O antigo `make install` (alvo `install-agent`) instalou `pfip-agent`, `pfip-agent-control` e `pfip-claude-test` em `~/.local/bin`, e as unidades `pfip-agent.service`, `pfip-agent@.service` e `pfip-claude-test@.service` em `~/.config/systemd/user/`. Para remover: desativar as unidades com `systemctl --user disable --now`, apagar os arquivos e rodar `systemctl --user daemon-reload`.
- **Segredos.** O token do X (`x_bearer_token`) fica no serviço do ambiente, no armazenamento de segredos. As credenciais do cliente externo têm o atributo `application` igual a `pfip-agent`. Saem pelo gerenciador de senhas do sistema.

### Do FerrousDB

A troca de versão do banco pode mudar o formato do arquivo. O protocolo, com exportação lógica antes e comparação de números depois, está em [ferrousdb.md](ferrousdb.md).

## Diagnóstico

`pfip doctor` verifica e explica:

| Verificação | Problema que detecta |
|---|---|
| Serviço em execução e respondendo | Serviço parado, sem resposta na porta configurada, ou porta ocupada por outro programa ou por outro ambiente |
| Chave acessível | Armazenamento de segredos indisponível |
| Chave guardada pelo usuário | Usuário ainda não confirmou |
| Integridade do banco | Arquivo corrompido |
| Versão do esquema | Migração pendente |
| Derivados coerentes | Divergência entre origem e derivados |
| Último backup | Backup atrasado ou falhando |
| Cópia fora da máquina | `extra_dir` vazio |
| Último teste de restauração | Mais de 90 dias |
| Fontes de mercado | Chave ausente, fonte fora do ar, orçamento perto do fim |
| Rotinas | Rotina falhando ou atrasada |
| Telegram | Configurado e sem resposta |
| Conexões (fases 8 e 9) | Para cada conexão, se está configurada: a chave do Alchemy, as redes com URL em `[connections.rpc]`, a chave da Coinbase, mais as permissões da última verificação dela, e a credencial do Meu Pluggy, com a idade do segredo e a situação dos itens na última execução de `pluggy_sync`. Mostra só a presença, nunca o segredo, a URL nem o identificador do item. Conexão não configurada é informação, e não aviso; aviso é metade da chave da Coinbase ou da credencial do Meu Pluggy guardada, permissão além de leitura, segredo do Meu Pluggy com 165 dias ou mais, data do cadastro não registrada, ou item que não foi lido |
| Permissões de arquivos | Configuração ou token legível por outros usuários |
| Relógio e fuso | Fuso do sistema diferente do configurado |

Opções:

| Opção | Efeito |
|---|---|
| `--rebuild` | Reconstrói todas as tabelas derivadas |
| `--rehearse-migration` | Aplica as migrações pendentes numa ramificação, sem tocar no banco |

O resultado do `doctor` pode mostrar caminhos locais. Antes de pedir ajuda, remova nomes de usuário e outros dados pessoais, conforme [CONTRIBUTING.md](../../CONTRIBUTING.md).

## Registros de execução

- Arquivos diários em `~/.local/state/pfip/logs/`, com retenção de 30 dias.
- Sem valores, posições ou conteúdo de documentos. Ver [seguranca.md](seguranca.md).
- `pfip serve --verbose` aumenta o detalhe.

Para entender **o que mudou nos dados**, a fonte é a trilha de auditoria, pela ferramenta `audit_list` ou pelo dashboard. Os registros de execução dizem como o programa se comportou.

## Problemas comuns

| Sintoma | Causa provável | Ação |
|---|---|---|
| Cliente de IA não conecta | Serviço parado | `pfip serve`, ou verificar a unidade do systemd |
| Cliente recebe "não autorizado" | Token errado ou revogado | `pfip token list`; criar outro |
| `pfip serve` diz que a porta está em uso | Outro programa, ou o PFIP de outro diretório, usa a porta | Parar o outro, ou trocar `port` em `[server]` |
| Claude Desktop não mostra as ferramentas | A ponte não encontrou o serviço | A mensagem de erro da ponte diz o que falta |
| Valores parados há dias | Fonte fora do ar ou orçamento esgotado | `pfip doctor`; ferramenta `data_quality_get` |
| Serviço não inicia depois de atualizar | Migração falhou | Ler a mensagem; o banco foi restaurado ao ponto anterior |
| "Chave indisponível" | Sessão sem acesso ao armazenamento de segredos | Abrir a sessão do usuário; em máquina sem ambiente gráfico, usar a alternativa em arquivo |
| Dashboard pede login de novo | Sessão vencida | `pfip open` |
| `pfip connect coinbase` recusa a chave por não ser ECDSA | A chave foi criada com o algoritmo padrão da Coinbase, Ed25519 (verificado em 2026-12-10 na [documentação da Coinbase](https://docs.cdp.coinbase.com/get-started/authentication/cdp-api-keys)), que é uma linha só, sem `-----BEGIN` | Criar outra chave na Coinbase Developer Platform escolhendo ECDSA nas opções avançadas, só com *View*, e colar o PEM inteiro, até a linha `-----END EC PRIVATE KEY-----` |
| `coinbase_sync` falha por permissão | A chave da Coinbase ganhou permissão de negociar ou de transferir | Criar uma chave só com *View* e cadastrá-la com `pfip connect coinbase` |
| Rede da carteira sempre `unreadable` | Provedor sem chave ou sem a rede, ou teto mensal atingido | `pfip connect status`; `pfip secret set alchemy` ou uma URL em `[connections.rpc]` |
| `pfip connect pluggy` diz que a Pluggy recusou o identificador e o segredo | Credencial copiada errada, trocada no painel ou aplicação desativada | Copiar de novo o *Client ID* e o *Client Secret* no painel da Pluggy |
| `pluggy_sync` falha com o segredo vencido | O segredo passou dos 180 dias | Gerar outro segredo no painel da Pluggy e rodar `pfip connect pluggy` |
| `pluggy_sync` falha porque a Pluggy recusou o IP | A credencial está restrita a uma lista de IPs, e o IP da máquina mudou | Atualizar a lista de IPs permitidos no painel da Pluggy |
| Item não achado (HTTP 404) | `item_id` errado, ou o item mudou depois de renovar a autorização | Conferir o identificador no painel da Pluggy e atualizar `external_refs.pluggy.item_id` |
| Conta do Open Finance sem leitura, com o item `budget_exhausted` | Teto mensal de chamadas da rotina atingido | Esperar o mês seguinte; `pfip connect status` mostra a situação de cada item |

## Remoção

Para apagar tudo: parar o serviço, apagar os diretórios de dados, de configuração e de registros, remover a chave e os segredos do armazenamento de segredos e revogar os tokens configurados nos clientes de IA. Cada ambiente criado com `PFIP_HOME` tem entradas próprias nesse armazenamento, que saem à parte. Ver [seguranca.md](seguranca.md#um-ambiente-por-diretório).

Os backups em `extra_dir` precisam ser apagados à parte.
