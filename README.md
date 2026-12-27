# <img src="web/priv/static/pfip-icon-glass.png" width="40" alt=""> PFIP

**Acompanhe seu patrimônio e veja quanto dele faz parte da carteira investível.** O PFIP consolida investimentos, saldos, previdência, FGTS, imóveis e veículos em reais. Você pode conferir a origem de cada valor e saber quando ele foi atualizado.

[Instalar](#instalar) · [Experimentar com dados fictícios](#experimentar-com-dados-fictícios) · [Conectar uma IA](#conectar-um-cliente-de-ia) · [Documentação](docs/README.md)

<picture>
  <source media="(prefers-reduced-motion: reduce) and (prefers-color-scheme: dark)" srcset="docs/interface/design/imagens/visao-geral-escuro.png">
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/interface/design/imagens/visao-geral-claro.png">
  <source media="(prefers-color-scheme: dark)" srcset="docs/interface/design/imagens/demo-escuro.gif">
  <img alt="Na carteira fictícia do PFIP, o cursor consulta a evolução do patrimônio, filtra as posições da carteira investível e confere os proventos de um mês." src="docs/interface/design/imagens/demo-claro.gif">
</picture>

*Demonstração com dados fictícios. [Imagem estática clara](docs/interface/design/imagens/visao-geral-claro.png) · [Imagem estática escura](docs/interface/design/imagens/visao-geral-escuro.png)*

O PFIP é uma plataforma pessoal de inteligência financeira para quem investe no Brasil. Roda na sua máquina, com banco criptografado, sem cadastro no projeto nem telemetria. **Nunca movimenta dinheiro nem envia ordens.**

- **No navegador**, confira posições, rentabilidade e proventos. Revise importações antes de confirmá-las e consulte a trilha de auditoria.
- **No seu cliente de IA**, use as [ferramentas MCP](docs/ia/ferramentas.md) para cadastrar contas, registrar lançamentos e simular aportes conforme sua política de alocação. O PFIP calcula os números em Rust e a IA explica os resultados.
- **Para planejar**, acompanhe a concentração da carteira, simule cenários de risco e projete o caminho até uma meta com suas próprias premissas.

O projeto está [em avaliação](docs/roadmap/fases.md#visão-geral). Guarde os extratos originais e confira os resultados, principalmente os de imposto. O PFIP não substitui consultoria de investimentos nem contabilidade profissional.

## Instalar

Baixe o programa para o seu sistema. A [versão mais recente](https://github.com/cleissonbarbosa/pfip/releases/latest) já inclui o dashboard. Você só precisa do executável e de um navegador para [experimentar com dados fictícios](#experimentar-com-dados-fictícios).

| Sistema | Processador | Download |
|---|---|---|
| Linux com glibc 2.35 ou mais recente | Intel ou AMD de 64 bits | [pfip-linux-x86_64.tar.gz](https://github.com/cleissonbarbosa/pfip/releases/latest/download/pfip-linux-x86_64.tar.gz) |
| Linux com glibc 2.35 ou mais recente | ARM de 64 bits | [pfip-linux-arm64.tar.gz](https://github.com/cleissonbarbosa/pfip/releases/latest/download/pfip-linux-arm64.tar.gz) |
| macOS 11 ou mais recente | Apple Silicon (série M) | [pfip-macos-arm64.tar.gz](https://github.com/cleissonbarbosa/pfip/releases/latest/download/pfip-macos-arm64.tar.gz) |
| macOS 11 ou mais recente | Intel | [pfip-macos-x86_64.tar.gz](https://github.com/cleissonbarbosa/pfip/releases/latest/download/pfip-macos-x86_64.tar.gz) |
| Windows 10 ou mais recente | Intel ou AMD de 64 bits | [pfip-windows-x86_64.zip](https://github.com/cleissonbarbosa/pfip/releases/latest/download/pfip-windows-x86_64.zip) |

No Linux, `uname -m` identifica o processador. Para `aarch64`, escolha `arm64`. No Mac, consulte **Sobre Este Mac**.

Se você já usa o PFIP, siga o [guia de atualização](docs/arquitetura/operacao.md#atualização) antes de substituir o programa.

Antes de executar, [confira a origem do arquivo](docs/arquitetura/distribuicao.md#conferir-a-origem). Os programas não têm assinatura da Apple nem da Microsoft. O GitHub fornece atestados de origem e o arquivo [SHA256SUMS](https://github.com/cleissonbarbosa/pfip/releases/latest/download/SHA256SUMS) permite conferir a integridade dos downloads.

### Instalação no Linux e no macOS

Extraia o arquivo `.tar.gz` e abra um terminal na pasta que contém `pfip` e `LEIA-ME.txt`. Para instalar apenas para o seu usuário, execute os comandos abaixo.

```sh
mkdir -p "$HOME/.local/bin"
install -m 755 pfip "$HOME/.local/bin/pfip"
export PATH="$HOME/.local/bin:$PATH"
pfip --version
```

Se outro terminal não encontrar `pfip`, repita nele a linha `export PATH` ou adicione-a a `~/.bashrc` (Bash) ou `~/.zshrc` (Zsh). No Linux, se faltar `libdbus-1.so.3`, instale `libdbus-1-3` no Debian ou Ubuntu, ou `dbus-libs` no Fedora.

### Instalação no Windows

No Explorador de Arquivos, clique com o botão direito no ZIP e escolha **Extrair tudo**. Abra o PowerShell na pasta que contém `pfip.exe` e confira a versão.

```powershell
.\pfip.exe --version
```

Nos passos seguintes, use `.\pfip.exe` no lugar de `pfip` nessa pasta, ou adicione a pasta ao `Path` do seu usuário e abra um novo terminal.

**Próximo passo** · [Testar a demonstração](#experimentar-com-dados-fictícios) · [Usar seus dados](#usar-com-os-seus-dados) · [Compilar do código](docs/arquitetura/distribuicao.md#compilar-do-código)

## Experimentar com dados fictícios

Você pode explorar o dashboard **sem conectar uma IA ou uma conta bancária**. Use uma pasta nova fora do repositório. A demonstração já cria o banco e a chave, então pule o `pfip init`.

### Linux e macOS

No primeiro terminal, crie a carteira e deixe o serviço em execução. É normal o terminal ficar sem novas mensagens.

```sh
pfip dev seed --dir "$HOME/pfip-demo"
PFIP_HOME="$HOME/pfip-demo" pfip serve
```

No segundo terminal, abra o dashboard no navegador.

```sh
PFIP_HOME="$HOME/pfip-demo" pfip open
```

### Windows com PowerShell

Abra os dois terminais na pasta extraída. Os exemplos abaixo usam o executável dessa pasta.

No primeiro terminal, crie a carteira e deixe o serviço em execução.

```powershell
$env:PFIP_HOME = "$HOME\pfip-demo"
.\pfip.exe dev seed --dir "$env:PFIP_HOME"
.\pfip.exe serve
```

No segundo terminal, selecione a mesma pasta de dados e abra o dashboard.

```powershell
$env:PFIP_HOME = "$HOME\pfip-demo"
.\pfip.exe open
```

### O que explorar

1. Em **Visão geral**, passe o cursor pelo gráfico de evolução. Observe a data do valor e os avisos de dados incompletos.
2. Em **Posições**, ative **Só carteira investível**. Compare a participação de cada classe antes e depois do filtro.
3. Em **Proventos**, passe o cursor por uma barra para ver o que entrou naquele mês.

Se a porta `7341` já estiver em uso, troque `port` na seção `[server]` de `pfip-demo/config/config.toml` e inicie o serviço da demonstração de novo. [Outros problemas comuns](docs/arquitetura/operacao.md#problemas-comuns)

**Para encerrar**, pressione Ctrl+C no primeiro terminal e feche os dois terminais. No PowerShell, isso evita que `PFIP_HOME` continue apontando para a demonstração. Para voltar à mesma carteira, repita os passos sem o comando `dev seed`.

## Usar com os seus dados

Em um terminal novo, sem `PFIP_HOME` apontando para a demonstração, execute `pfip init` uma vez.

**Guarde a chave fora da máquina.** Se você perder a chave, não será possível abrir o banco nem os backups. Depois de guardar a cópia, execute `pfip key export --confirm-saved`. O comando mostra a chave novamente para comparação.

1. Inicie `pfip serve` e deixe o terminal aberto. No Linux, você também pode [iniciar com a sessão](docs/arquitetura/operacao.md#rodar-como-serviço).
2. Em outro terminal, rode `pfip open`. Se o navegador não abrir, `pfip open --no-browser` mostra um endereço de uso único, válido por um minuto.
3. Conecte seu cliente de IA para o cadastro inicial. O registro de lançamentos é feito pelo cliente.
4. Configure [uma cópia dos backups fora da máquina](docs/arquitetura/operacao.md#o-que-é-do-usuário). Use `pfip doctor` para verificar o que falta.

### Conectar um cliente de IA

O PFIP oferece um servidor local pelo Model Context Protocol (MCP). A conversa acontece no seu cliente de IA. **Os dados que o cliente consultar podem chegar ao provedor do modelo.** Veja [o que sai da máquina](docs/arquitetura/seguranca.md#o-que-sai-da-máquina) antes de conectar um cliente.

Com o serviço em execução, escolha uma opção. Para usar os plugins, execute o comando na raiz do repositório com Make, Python 3, `pfip` e a CLI do cliente no `PATH`.

| Cliente | Como conectar |
|---|---|
| Codex no Linux ou macOS | `make plugin-install PLUGIN_CLIENT=codex PFIP=pfip` |
| Claude Code com o plugin | `make plugin-install PFIP=pfip` |
| Claude Desktop | Execute `pfip token create --name claude-desktop --write-bridge` uma vez. Depois, `pfip mcp-config claude-desktop` mostra a configuração para copiar. |
| Cliente MCP por HTTP | Crie um token próprio com `pfip token create --name meu-cliente`. Use o endereço `http://127.0.0.1:7341/mcp` e a autenticação Bearer. |

O perfil padrão permite leitura e escrita. Para testar apenas consultas, acrescente `--profile read_only` ao criar um token. Guarde o token no cliente, fora da conversa. Veja [configuração, requisitos e revogação](docs/ia/servidor-mcp.md#autenticação).

Para o [cadastro inicial](docs/ia/fluxos-de-trabalho.md#cadastro-inicial), abra uma conversa com permissão de escrita.

> Use o PFIP para me guiar pelo cadastro inicial, seguindo o roteiro `onboarding`. Comece por uma conta e me mostre o que pretende registrar antes de gravar.

## Documentação e suporte

- [Guia de operação](docs/arquitetura/operacao.md) · [Fluxos com IA](docs/ia/fluxos-de-trabalho.md) · [Telas do dashboard](docs/interface/dashboard.md)
- [Visão do projeto](docs/01-visao.md) · [Arquitetura](docs/arquitetura/visao-geral.md) · [Índice completo](docs/README.md) · [Histórico de versões](CHANGELOG.md)
- [Relatar defeitos ou sugerir melhorias](CONTRIBUTING.md) · [Comunicar uma falha de segurança em particular](SECURITY.md)

Use **somente dados fictícios** em relatos públicos. Por enquanto, o projeto recebe dúvidas, sugestões e relatos de defeitos por issues. Contribuições de código ainda não estão abertas.

## Licença

Copyright (C) 2026 Cleisson Barbosa

O código e a documentação são software livre sob a [GNU AGPL versão 3 ou posterior](LICENSE), sem garantia. A [ADR 0033](docs/adr/0033-codigo-aberto-sob-agpl.md) explica a licença do binário. Consulte também os [avisos de terceiros](THIRD-PARTY-NOTICES.md).
