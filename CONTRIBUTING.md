# Como contribuir

Relatos de defeito, dúvidas e sugestões são bem-vindos, em português ou em inglês, nas [issues](https://github.com/cleissonbarbosa/pfip/issues).

**Contribuições de código ainda não são aceitas.** Falta decidir com que termo elas entram ([Q-91](docs/roadmap/questoes-em-aberto.md)). Até lá, abra uma issue em vez de um pull request. Você pode modificar e redistribuir o programa por conta própria, nos termos da [licença](LICENSE).

## Nunca envie dados reais

As issues são públicas. Extrato, nota de corretagem, captura de tela, banco, backup, chave e token **não** entram nelas, nem com partes apagadas. Descreva o problema com valores inventados.

- Um arquivo que não importa: descreva as colunas e faça um exemplo com o mesmo formato e dados fictícios.
- Um número errado: diga os lançamentos, com valores inventados que deem o mesmo erro, o resultado esperado e o obtido. A [carteira de demonstração](README.md#experimentar-com-dados-fictícios) é um bom ponto de partida.
- A saída de `pfip doctor` não tem valores financeiros, mas mostra caminhos da sua máquina. Leia antes de colar.

Falha de segurança tem outro caminho: [SECURITY.md](SECURITY.md).

## Antes de sugerir um recurso

O PFIP atende uma pessoa, na máquina dela, e algumas escolhas são permanentes: não movimenta dinheiro, não envia ordens e não chama um modelo de IA. Os motivos estão em [docs/02-principios.md](docs/02-principios.md). O que está previsto fica em [docs/roadmap/fases.md](docs/roadmap/fases.md).

## Mexer no código

Para compilar e usar, siga os [pré-requisitos do sistema](docs/arquitetura/distribuicao.md#compilar-do-código). No Linux, lembre-se de instalar também o `pkg-config` e os cabeçalhos da `libdbus-1`. Para rodar as verificações com Make, você também precisa das ferramentas abaixo.

| Ferramenta | Para quê |
|---|---|
| Gleam e Bun, nas versões da [tabela de versões](AGENTS.md#versões-fixadas) | Dashboard |
| Node | Testes do dashboard |
| Python 3.11 ou mais recente | Verificações de documentos, versões e avisos de terceiros |

A versão do Rust vem de `rust-toolchain.toml`, e o `rustup` a instala sozinho.

```bash
make check
```

É o mesmo comando da integração contínua. `make help` lista os demais.

**Use sempre um ambiente separado do seu**, com dados fictícios. O [passo a passo da demonstração](README.md#experimentar-com-dados-fictícios) funciona com o executável instalado. Para usar o código em desenvolvimento, rode o comando abaixo na raiz do projeto. O alvo `demo-seed` apaga e recria a pasta de demonstração (`/tmp/pfip-demo` por padrão). Nunca aponte `DEMO_DIR` para uma pasta que queira conservar.

```bash
make demo-seed demo-serve
```

Em outro terminal, execute `make demo-open`.

As regras do projeto, para pessoas e para agentes de código, estão em [AGENTS.md](AGENTS.md). As principais: a documentação vem antes do código, dinheiro nunca usa ponto flutuante, e toda capacidade tem uma ferramenta MCP. Documentação em português; identificadores, comentários e mensagens de registro de alteração em inglês.

## Notas de versão

O mantenedor pode gerar uma [prévia da próxima versão](docs/arquitetura/distribuicao.md#preparar-no-github-actions) sem publicar. O título do commit segue em inglês. Use o rodapé `Release-note:` para descrever em português o que muda para quem usa o PFIP. Sem ele, o changelog cita o título original.
