# Instruções para agentes

Este arquivo orienta qualquer agente de código que trabalhe neste repositório. Leia-o inteiro antes de agir.

## O projeto

PFIP é uma plataforma pessoal de inteligência financeira: consolida o patrimônio de uma pessoa e dá a uma IA as ferramentas para ajudá-la a decidir como alocá-lo. Atende um usuário, na máquina dele.

**Estado: em construção.** Há código das fases 0 a 9. As fases 10 e 11, de criptoativos, foram removidas pela [ADR 0032](docs/adr/0032-remocao-da-estrategia-cripto.md). A situação de cada fase está em [docs/roadmap/fases.md](docs/roadmap/fases.md#visão-geral).

A documentação **é** a especificação. O índice é [docs/README.md](docs/README.md).

## Antes de escrever código

1. Código só é escrito dentro de uma **fase** de [docs/roadmap/fases.md](docs/roadmap/fases.md), com a especificação da fase em `docs/roadmap/especificacoes/` aprovada pelo usuário.
2. Não construa nada fora do escopo da fase em curso, mesmo que pareça fácil.
3. Leia os documentos da área em que vai trabalhar. A tabela abaixo diz quais.

## Regras que não se quebram

1. **Toda capacidade tem uma ferramenta MCP.** Nenhuma operação existe só no dashboard. Há um teste para isso.
2. **Número não é calculado por modelo nem pelo frontend.** Cálculo é código determinístico no domínio, com teste conferido à mão.
3. **Dinheiro não usa ponto flutuante.** Decimal exato em Rust, texto no banco, texto no JSON, texto no frontend.
4. **Lançamentos são a fonte da verdade.** Tabelas derivadas precisam poder ser apagadas e refeitas. Nada de origem é apagado: anula-se, com motivo.
5. **Toda escrita é auditada e pode ser desfeita.**
6. **A plataforma nunca movimenta dinheiro, nunca envia ordens e nunca guarda credencial capaz disso.**
7. **A plataforma nunca chama um modelo de IA.** A IA é sempre um cliente, pelo MCP.
8. **Dados reais nunca entram no repositório.** Nem em teste, exemplo, documento, registro de alteração ou captura de tela. Use valores fictícios e arquivos sintéticos. Se você viu dados reais ao investigar um problema, não os copie.
9. **Regras com vigência.** Alíquotas, limites e códigos de imposto pertencem a um conjunto de regras com data. Não escreva um valor de regra solto no código.
10. **Simples, para um usuário.** Sem cache distribuído, fila, microsserviço ou multiusuário. Não construa para o produto futuro.

O motivo de cada regra está em [docs/02-principios.md](docs/02-principios.md) e nas ADRs.

## O que ler antes de quê

| Vai mexer em | Leia antes |
|---|---|
| Qualquer coisa | [docs/02-principios.md](docs/02-principios.md), [docs/03-glossario.md](docs/03-glossario.md) |
| Entidades, lançamentos, posições | [docs/dominio/modelo.md](docs/dominio/modelo.md), [docs/dominio/lancamentos.md](docs/dominio/lancamentos.md) |
| Avaliação, rentabilidade, proventos | [docs/dominio/classes-de-ativos.md](docs/dominio/classes-de-ativos.md), [docs/dominio/calculos.md](docs/dominio/calculos.md) |
| Política, aporte, rebalanceamento | [docs/dominio/alocacao.md](docs/dominio/alocacao.md) |
| Risco, metas, projeções | [docs/dominio/risco.md](docs/dominio/risco.md), [docs/dominio/projecoes-e-fluxo-de-caixa.md](docs/dominio/projecoes-e-fluxo-de-caixa.md) |
| Imposto | [docs/dominio/impostos.md](docs/dominio/impostos.md). Confira cada regra na fonte oficial antes de implementar |
| Ferramentas MCP | [docs/ia/servidor-mcp.md](docs/ia/servidor-mcp.md), [docs/ia/ferramentas.md](docs/ia/ferramentas.md) |
| Prompts e fluxos | [docs/ia/fluxos-de-trabalho.md](docs/ia/fluxos-de-trabalho.md) |
| Rotinas e alertas | [docs/ia/rotinas.md](docs/ia/rotinas.md), [docs/integracoes/notificacoes.md](docs/integracoes/notificacoes.md) |
| Importação | [docs/integracoes/importacao.md](docs/integracoes/importacao.md) |
| Fontes de mercado | [docs/integracoes/dados-de-mercado.md](docs/integracoes/dados-de-mercado.md) |
| Banco de dados, SQL, migrações | [docs/arquitetura/ferrousdb.md](docs/arquitetura/ferrousdb.md), [docs/arquitetura/banco-de-dados.md](docs/arquitetura/banco-de-dados.md), e o `llms.txt` do FerrousDB |
| Backend em geral | [docs/arquitetura/backend.md](docs/arquitetura/backend.md) |
| Interface gráfica, inclusive desktop | [Diretriz Apple Design e Liquid Glass](docs/interface/design/README.md), [fundamentos visuais](docs/interface/design/fundamentos-visuais.md) e [ADR 0027](docs/adr/0027-liquid-glass.md) |
| Dashboard | [docs/arquitetura/frontend.md](docs/arquitetura/frontend.md), [docs/interface/dashboard.md](docs/interface/dashboard.md) |
| Autenticação, segredos, registros | [docs/arquitetura/seguranca.md](docs/arquitetura/seguranca.md) |
| Testes | [docs/arquitetura/qualidade.md](docs/arquitetura/qualidade.md) |

## FerrousDB

O banco é o FerrousDB, desenvolvido pelo autor deste projeto. Em desenvolvimento, o repositório dele fica em `../FerrousDB`.

- **Leia o `llms.txt` do FerrousDB antes de escrever SQL.** O dialeto lembra o SQLite e é mais rigoroso. Não presuma comportamento de SQLite.
- Não existem tipos decimais nem de data. Dinheiro e datas são `TEXT`.
- Não há conversão implícita de tipos. Nomes diferenciam maiúsculas de minúsculas. Parâmetros são só posicionais.
- **Só o crate `pfip-store` conhece o banco.**
- **Limitação ou defeito encontrado:** reproduza com um teste mínimo, **abra uma issue** no [repositório do FerrousDB](https://github.com/cleissonbarbosa/FerrousDB/issues), registre na lista de [docs/arquitetura/ferrousdb.md](docs/arquitetura/ferrousdb.md) com o link da issue, contorne só dentro de `pfip-store` com um comentário `FERROUSDB(FDB-nn)`, e avise o usuário com o link. Evoluir o FerrousDB a partir deste uso é um objetivo do projeto.
- **A issue é obrigatória, sempre.** Vale para recurso que falta e para defeito, mesmo com contorno fácil.
  - Procure antes uma issue aberta sobre o mesmo ponto. Se existir, comente nela em vez de abrir outra.
  - Em inglês, como as demais do FerrousDB. Leva a versão do `ferrous_db`, a reprodução mínima (SQL ou Rust), o comportamento esperado e o obtido. Rótulo `bug` para defeito, `enhancement` para recurso que falta.
  - O repositório é público: a issue leva só dados fictícios, sem dado real, chave, caminho do ambiente real ou trecho de banco real.
  - **Falha de segurança não vai em issue pública** (criptografia, vazamento de dado, isolamento, limites de execução). Siga o `SECURITY.md` do FerrousDB: aviso privado pelo GitHub Security Advisories. Se não conseguir abrir o aviso, pare e avise o usuário.
- **Não altere o código do repositório do FerrousDB sem o usuário pedir.** Abrir ou comentar a issue da regra acima não depende de pedido.
- **Nunca escreva no banco real pelo servidor MCP do FerrousDB.** Ele serve para inspeção, só de leitura, de um banco de desenvolvimento ou de uma cópia.

## Gleam e Lustre

O que você lembra de Gleam e de Lustre provavelmente está desatualizado. **Consulte a documentação da versão fixada, em `https://hexdocs.pm/<pacote>/`, antes de usar uma função.**

- Decodificação de JSON: módulo `gleam/dynamic/decode`.
- O backend é Rust: recursos de servidor do Lustre não se aplicam.
- No alvo JavaScript, `Int` é ponto flutuante. Dinheiro é sempre texto.
- O frontend não calcula. Só formata.

## Versões fixadas

Verificadas em 2026-12-07. Confira de novo ao iniciar a fase 0.

| Item | Versão |
|---|---|
| Rust | 1.89 ou mais recente |
| `ferrous_db` | 0.1.0, exata |
| `rmcp` | 3.12.1, exata |
| Protocolo MCP | Revisão 2026-07-28 |
| `axum` | 0.8 |
| `rust_decimal` | 1.43 |
| Gleam | 1.19.2 |
| Bun | 1.2.21, exata, em `web/package.json`: o dashboard compilado precisa sair igual em toda máquina. Verificada em 2026-12-26 |
| `lustre` | 5.8.0 |
| `lustre_dev_tools` | 2.4.0 |
| `modem` | 2.1.3 |
| `rsvp` | 2.0.0 |
| `gleass` | 1.0.3, exata. Verificada em 2026-12-12 |
| `@ui-sdk/web` e `@ui-sdk/core` | 0.1.0-beta.13, exata, como pede o Gleass. Verificada em 2026-12-12 |

Atualizar uma versão é uma tarefa própria, nunca um efeito colateral de outra.

## Idioma

| O quê | Idioma |
|---|---|
| Documentação | Português |
| Identificadores, comentários, mensagens de registro de alteração | Inglês |
| Nomes de ferramentas, campos e enumerações | Inglês |
| Texto que chega à pessoa ou ao modelo: interface, descrições de ferramentas, erros, prompts | Português |

Use os pares do [glossário](docs/03-glossario.md). Um termo novo entra no glossário na mesma alteração.

## Como trabalhar

- **Documento primeiro.** Mudança de comportamento começa pelo documento. Documento e código divergentes são um defeito.
- **Decisão de arquitetura nova** gera uma ADR em `docs/adr/`. Uma ADR aceita não é editada para mudar a decisão.
- **Teste primeiro** para cálculo de domínio e de imposto: o caso conferido à mão vem antes do código.
- **Uma capacidade está pronta** quando cumpre o critério de [docs/arquitetura/qualidade.md](docs/arquitetura/qualidade.md).
- **Dúvida não decidida** está em [docs/roadmap/questoes-em-aberto.md](docs/roadmap/questoes-em-aberto.md). Não decida por conta própria: pergunte ao usuário. Ao resolver um item, mova a resposta para o documento certo e apague o item.
- **Datas de verificação.** Fatos externos nos documentos (versões, limites de serviços, regras de imposto) trazem a data em que foram verificados. Antes de depender de um deles, verifique de novo.

## O que não fazer

- Dar ao modelo dados brutos para ele somar.
- Criar uma operação no dashboard sem a ferramenta MCP correspondente.
- Usar `f64` para valor, quantidade ou taxa.
- Apagar lançamento, documento ou registro de auditoria.
- Escrever SQL fora de `pfip-store`.
- Colocar segredo em arquivo de configuração, no banco, em registro de execução ou no repositório.
- Registrar valores financeiros em arquivos de registro de execução.
- Inventar premissa de retorno, alíquota ou limite. O que não está documentado e verificado é perguntado.
- Emitir recomendação de investimento em texto fixo no código. A plataforma calcula e simula; a decisão é da pessoa.
