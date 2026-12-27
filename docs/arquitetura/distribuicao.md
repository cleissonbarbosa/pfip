# Distribuição

O PFIP pode ser [compilado do código](#compilar-do-código) ou [instalado pelo arquivo](#instalar-pelo-arquivo) de uma versão publicada. Para experimentar, siga o [guia da carteira fictícia](../../README.md#experimentar-com-dados-fictícios).

## O que é publicado

Cada versão fica na página *Releases* do repositório, com um arquivo por sistema:

| Arquivo | Sistema |
|---|---|
| `pfip-linux-x86_64.tar.gz` e `pfip-linux-arm64.tar.gz` | Linux com glibc 2.35 ou mais recente, como o Ubuntu 22.04 e o Debian 12 |
| `pfip-macos-arm64.tar.gz` e `pfip-macos-x86_64.tar.gz` | macOS 11 ou mais recente, em Apple Silicon e em Intel |
| `pfip-windows-x86_64.zip` | Windows 10 ou mais recente |
| `SHA256SUMS` | Resumo de cada arquivo |

O nome não leva a versão. Assim, o endereço `releases/latest/download/<arquivo>` vale sempre para a mais recente, e as instruções de instalação não mudam.

Cada arquivo tem uma pasta de mesmo nome, com:

- `pfip`, o programa, com o dashboard dentro;
- `LEIA-ME.txt`, `CHANGELOG.md`, `LICENSE` e `THIRD-PARTY-NOTICES.md`;
- no Linux, a [janela de operação](operacao.md#rodar-como-serviço), que se instala com `/usr/bin/python3 desktop/install.py <caminho do pfip>`.

**No Linux, o programa usa a `libdbus-1` do sistema**, para alcançar o armazenamento de segredos. Ela já vem nas distribuições com ambiente gráfico. Sem ela, o programa não inicia, e o sistema diz que falta `libdbus-1.so.3`.

## Instalar pelo arquivo

1. Escolha o arquivo do seu sistema na [tabela de downloads](../../README.md#instalar). Para usar uma versão anterior, procure a mesma combinação de sistema e processador em [Releases](https://github.com/cleissonbarbosa/pfip/releases).
2. [Confira a origem](#conferir-a-origem) antes de executar. Os programas não têm assinatura da Apple nem da Microsoft.
3. Extraia o arquivo. Abra um terminal dentro da pasta extraída e rode `./pfip --version` no Linux ou macOS, ou `.\pfip.exe --version` no PowerShell.

Para usar `pfip` de qualquer pasta no Linux ou macOS, copie o programa para uma pasta do `PATH`. Na primeira instalação, execute os comandos abaixo dentro da pasta extraída. Se já usa o PFIP, siga o [procedimento de atualização](operacao.md#atualização) antes de substituir o programa.

```sh
mkdir -p "$HOME/.local/bin"
install -m 755 pfip "$HOME/.local/bin/pfip"
export PATH="$HOME/.local/bin:$PATH"
pfip --version
```

O `export` vale apenas para esse terminal. Se necessário, repita-o no segundo terminal ou acrescente a linha ao arquivo de inicialização do seu shell. No Windows, adicione a pasta de `pfip.exe` ao `PATH` do usuário ou continue a usar `.\pfip.exe` na pasta extraída.

No Linux, se o sistema não encontrar `libdbus-1.so.3`, instale `libdbus-1-3` (Debian e Ubuntu) ou `dbus-libs` (Fedora).

## O que não há

- **Assinatura da Apple e da Microsoft.** Exigem conta paga. Quem baixa pelo navegador vê um aviso do sistema na primeira execução. A origem se confere de outro modo, descrito abaixo.
- **Atualização automática.** A plataforma não procura versão nova nem se troca sozinha. A pessoa atualiza quando quiser ([operacao.md](operacao.md#atualização)).
- **Pacote de gerenciador** (Homebrew, winget, apt). Entra se houver procura.

## Conferir a origem

O fluxo de publicação do PFIP gera atestados do GitHub quando o repositório é público. Para conferir o vínculo do arquivo com o código e a execução que o compilou, use uma versão da [CLI do GitHub com o comando `gh attestation verify`](https://cli.github.com/manual/gh_attestation_verify) na pasta do download (verificado em 2026-12-27). Troque o nome pelo do arquivo baixado.

```bash
gh attestation verify pfip-linux-x86_64.tar.gz --repo cleissonbarbosa/pfip
```

Para verificar a integridade do download, baixe também `SHA256SUMS` da mesma versão. Salve os dois arquivos na mesma pasta. Compare o resultado com a linha correspondente ao nome do pacote. No Linux, o comando já faz a comparação.

| Sistema | Comando na pasta do download |
|---|---|
| Linux | `sha256sum --check --ignore-missing SHA256SUMS` |
| macOS | `shasum -a 256 pfip-macos-arm64.tar.gz` (no Intel, troque `arm64` por `x86_64`) |
| Windows, no PowerShell | `Get-FileHash .\pfip-windows-x86_64.zip -Algorithm SHA256` |

Se o resumo divergir, não execute o programa. A conferência do resumo indica se o arquivo chegou inteiro. Para verificar a origem, use o atestado.

## Histórico público

Em 2026-12-27, o responsável pelo PFIP decidiu manter o repositório de desenvolvimento original privado e iniciar um novo repositório em [cleissonbarbosa/pfip](https://github.com/cleissonbarbosa/pfip) (Q-90). A `main` pública começa com um único commit dos arquivos revisados, sem o histórico, as demais branches, as tags ou os registros de automação anteriores. As referências a commits anteriores nos relatórios de testes pertencem ao histórico privado.

O [GitHub deixa de redirecionar o endereço anterior quando o nome é reutilizado](https://docs.github.com/en/repositories/creating-and-managing-repositories/renaming-a-repository) (verificado em 2026-12-27). Quem tiver um clone anterior à abertura deve atualizar o remoto para o endereço privado antes de enviar qualquer alteração. Para trabalhar na versão pública, faça um clone novo.

## Verificações da primeira publicação

- [x] Conferir a autoria e o e-mail do primeiro commit, a ausência de ancestrais e o destino de envio de cada clone.
- [x] Conferir a árvore que será publicada, inclusive as imagens, planilhas sintéticas e os arquivos compilados. Rodar `make check` em uma cópia limpa. A busca por padrões de CPF e segredos não revisa o histórico.
- [x] Conferir se o endereço público coincide com os links de download, de suporte, de verificação dos atestados e dos manifestos. Procurar por `cleissonbarbosa/pfip` se o endereço mudar.
- [x] No repositório público, [habilitar o recebimento privado de relatos de segurança](https://docs.github.com/en/code-security/how-tos/report-and-fix-vulnerabilities/report-privately) e verificar o formulário indicado em [SECURITY.md](../../SECURITY.md). O arquivo por si só não ativa o canal (verificado em 2026-12-26).
- [x] Conferir a integração contínua e os pacotes dos cinco destinos. Depois de publicar a versão, testar o download sem autenticação e a [demonstração](../../README.md#experimentar-com-dados-fictícios) com o programa extraído.

Na [versão 0.1.0](https://github.com/cleissonbarbosa/pfip/releases/tag/v0.1.0), em 2026-12-27, os testes e as cinco compilações passaram. O envio ao rascunho [expirou no GitHub Actions](https://github.com/cleissonbarbosa/pfip/actions/runs/52053822183) depois da emissão do [atestado de origem](https://github.com/cleissonbarbosa/pfip/attestations/87329452). O envio foi concluído pela CLI com os mesmos pacotes. Os seis downloads públicos coincidiram com os arquivos verificados, e o teste do programa extraído passou no Linux x86_64.

Enquanto a [Q-91](../roadmap/questoes-em-aberto.md#publicação) estiver aberta, vale a política de [CONTRIBUTING.md](../../CONTRIBUTING.md) para receber relatos e sugestões.

## Como uma versão é publicada

Uma versão do PFIP tem o mesmo número em `[workspace.package]` do `Cargo.toml`, no `web/gleam.toml`, nos dois `plugin.json` e nas entradas dos crates locais no `Cargo.lock`. A preparação atualiza esses arquivos juntos. As versões de dependências, inclusive o FerrousDB, ficam intactas. O comando `python3 scripts/release.py check` confere a consistência sem consultar a rede.

### Preparar no GitHub Actions

1. Abra [Actions → Preparar versão](https://github.com/cleissonbarbosa/pfip/actions/workflows/prepare-release.yml), clique em **Run workflow** e escolha a branch `main`.
2. Mantenha `auto` ou escolha `patch`, `minor` ou `major`. Deixe **Publicar** desmarcado para ver a versão sugerida, os commits e o texto do changelog no resumo da execução. A prévia não envia alterações.
3. Para lançar, execute novamente com **Publicar** marcado. A preparação usa os commits da `main` selecionada nessa execução. Se chegaram mudanças desde a prévia, faça uma nova conferência antes de publicar.

A base é a [última release estável publicada](https://docs.github.com/en/rest/releases/releases#get-the-latest-release) no GitHub (verificado em 2026-12-27). Uma tag sem release ou um rascunho não substitui essa base. O histórico precisa estar completo e conter a tag. A preparação é interrompida quando faltam commits novos, a versão atual diverge da base ou a próxima tag já existe.

### Número e notas

No modo automático, vale a maior mudança entre os commits desde a release anterior, seguindo [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) (verificado em 2026-12-27). As regras abaixo também valem antes da versão 1.0.

| Sinal no histórico | Incremento | Exemplo a partir de `0.1.0` |
|---|---|---|
| `!` antes dos dois-pontos no título ou rodapé `BREAKING CHANGE:` ou `BREAKING-CHANGE:` | `major` | `1.0.0` |
| `feat:` ou `feat(escopo):` | `minor` | `0.2.0` |
| Demais mudanças, inclusive correções, documentação e manutenção | `patch` | `0.1.1` |

O changelog agrupa os commits por tipo e inclui links para os registros e para a comparação completa. Os commits de merge ficam de fora para evitar repetições. O título do commit continua em inglês. Para descrever a mudança ao público em português, acrescente uma linha `Release-note:` no rodapé da mensagem.

```text
fix(import): handle empty rows in statements

Release-note: A importação de extratos agora ignora linhas vazias.
```

Sem essa nota, a entrada cita o título original. A nova seção usa a data de São Paulo, incorpora o conteúdo de `## Não publicado` se houver e mantém as versões anteriores.

### Da preparação à publicação

A preparação registra os arquivos de versão e o `CHANGELOG.md` em um commit e envia o commit e a tag juntos. Se a `main` avançar antes do envio, o Git recusa a atualização. O workflow chama **Versão** explicitamente na nova tag porque [um push feito com o token do GitHub Actions não inicia outro workflow de push](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow) (verificado em 2026-12-27). Nenhum token pessoal é necessário.

O envio direto de uma tag preparada continua funcionando. O workflow **Versão** verifica os números e o changelog, roda a CI, compila os cinco pacotes e testa os programas extraídos. Depois gera `SHA256SUMS`, emite os atestados de origem no repositório público, envia os arquivos e publica após validar os seis anexos, a tag, o commit, o título e as notas.

Executar **Versão** sem pedir publicação, abrir um pull request ou apagar uma tag não publica nada. Se o envio da tag tiver funcionado e a chamada de **Versão** falhar, retome a mesma tag em vez de preparar outro número. Por exemplo, para `v0.2.0`, execute `gh workflow run release.yml --ref v0.2.0 -f publish=true` no clone público.

### Retomada de um envio interrompido

O workflow envia um arquivo por vez. A cada tentativa, `scripts/release_upload.py` consulta o rascunho da tag e compara os anexos com os cinco pacotes locais e o `SHA256SUMS`. Se a resposta se perder depois de o GitHub receber um arquivo, a próxima consulta reconhece o envio pelo nome, pelo tamanho e pelo SHA-256. O arquivo fica intacto.

Em caso de falha, há até cinco tentativas, com esperas de 5, 10, 20 e 40 segundos. Se o GitHub deixar um [anexo vazio no estado `starter`](https://docs.github.com/en/rest/releases/assets#upload-a-release-asset) após uma falha, o fluxo pode remover apenas esse anexo incompleto do rascunho para reenviá-lo (verificado em 2026-12-27). Um arquivo completo com conteúdo diferente interrompe o processo. Se alguém alterar o título ou as notas no rascunho, o fluxo interrompe a publicação e preserva a edição.

### Confirmação da publicação

Depois de [publicar o rascunho](https://docs.github.com/en/rest/releases/releases#update-a-release) (API verificada em 2026-12-27), o workflow consulta a mesma versão e confere novamente os anexos. Se a resposta da publicação se perder, essa consulta distingue uma versão já publicada de um rascunho que precisa de nova tentativa. Uma reexecução com a versão já publicada e os mesmos dados termina com sucesso, sem editar a versão. Divergências exigem revisão.

Se as tentativas se esgotarem, confira o motivo e repita **Publicação da versão** na execução da tag enquanto os artefatos originais estiverem disponíveis. Recompilar pode gerar arquivos com outros resumos.

## Compilar do código

O dashboard compilado está no repositório. Você precisa de Rust com Cargo e de um compilador de C. O `rustup` usa a versão de [rust-toolchain.toml](../../rust-toolchain.toml) quando você executa o comando na raiz do projeto.

No Linux, instale também o `pkg-config` e os cabeçalhos da `libdbus-1` (no Debian e no Ubuntu, `sudo apt install build-essential pkg-config libdbus-1-dev`).

Na raiz do código que você baixou ou clonou, instale a versão daquela cópia.

```bash
cargo install --locked --path crates/pfip-cli
pfip --version
```

Para compilar diretamente da branch padrão do GitHub, use `cargo install --locked --git https://github.com/cleissonbarbosa/pfip pfip-cli`. Essa branch pode ter mudanças posteriores à última versão publicada.

Gleam, Bun e Node só são necessários para **alterar** o dashboard. `make check` falha se os arquivos compilados em `web/priv/static/` não vierem do código em `web/src/`.
