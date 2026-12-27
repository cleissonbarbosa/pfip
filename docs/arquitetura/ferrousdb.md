# FerrousDB

A plataforma guarda todos os seus dados no **FerrousDB**, o banco de dados embutido desenvolvido pelo próprio autor do projeto. A decisão está na [ADR 0004](../adr/0004-ferrousdb-como-banco.md).

Há dois objetivos, e os dois valem:

1. **A plataforma precisa de um banco** local, num arquivo, com transações e SQL.
2. **O FerrousDB precisa de uma aplicação real** que o exercite, mostre o que falta e oriente sua evolução ([princípio 10](../02-principios.md)).

## Fonte da verdade

Este documento descreve **como a plataforma usa** o FerrousDB. O que o FerrousDB faz está na documentação dele, que é a referência:

| Arquivo, no repositório do FerrousDB | Conteúdo |
|---|---|
| `llms.txt` | Resumo para agentes: regras, diferenças em relação ao SQLite, índice da documentação |
| `docs/sql.md` | O dialeto SQL completo |
| `docs/bindings.md` | A API em Rust |
| `docs/agents.md` | O servidor MCP do banco, limites de execução, pré-visualização |
| `docs/architecture.md` | Armazenamento, transações, replicação |
| `CHANGELOG.md` | Mudanças por versão |

Em desenvolvimento, o repositório do FerrousDB fica ao lado deste, em `../FerrousDB`.

**Regra para quem escreve código:** antes de escrever SQL ou usar a API, leia o `llms.txt` da versão fixada. **Não presuma comportamento de SQLite.** O dialeto é parecido e o rigor é outro.

Os fatos abaixo foram lidos da versão **0.1.0**, em **2026-12-07**.

## Estado do FerrousDB

| Item | Situação |
|---|---|
| Versão | 0.1.0 |
| Formato de arquivo | Pode mudar enquanto a versão for 0.x |
| Versão mínima do Rust | 1.89 |
| Licença | AGPL-3.0-or-later |

O formato instável é o fato com mais consequência para a plataforma. Ele define a política de backup e o protocolo de atualização, mais abaixo.

## Como entra no projeto

- **Biblioteca embutida.** O crate `ferrous_db` é dependência de `pfip-store`, e só dele. Nenhum outro crate conhece o banco.
- **Versão exata.** `ferrous_db = "=0.1.0"`. Atualizar é uma tarefa própria.
- **Origem da dependência.** Registro público de crates (`crates.io`), fixada em `ferrous_db = "=0.1.0"`. Para desenvolvimento conjunto local, usa-se override em `.cargo/config.toml` (fora do controle de versão).
- **Desenvolvimento conjunto.** Para testar uma mudança do FerrousDB ainda não publicada, a dependência é redirecionada para a cópia local em `.cargo/config.toml`, que fica fora do controle de versão. O `Cargo.toml` do repositório sempre aponta para uma versão publicada.

## Diferenças que moldam o projeto

| Regra do FerrousDB | Consequência na plataforma |
|---|---|
| Tipos aceitos: `INTEGER`, `REAL`, `TEXT`, `BOOLEAN`, `BLOB`, `VECTOR` | O esquema usa só esses |
| Tipos decimais são recusados | Dinheiro e quantidades em `TEXT` decimal, com aritmética em Rust. [ADR 0007](../adr/0007-dinheiro-como-texto-decimal.md) |
| Tipo de data é recusado | Datas em `TEXT` ISO 8601 |
| Sem conversão implícita entre tipos | Todo parâmetro tem o tipo exato da coluna. Conversões usam `CAST` |
| Nomes diferenciam maiúsculas de minúsculas | Tudo em `snake_case` minúsculo |
| Chaves estrangeiras sempre verificadas | A ordem de gravação respeita as dependências. Não há como desligar para importar |
| Só UTC; hora local é recusada | Instantes em UTC. O fuso de São Paulo é aplicado em Rust |
| Parâmetros só posicionais (`?`, `?N`) | As consultas em `pfip-store` usam parâmetros numerados |
| Gatilhos só `AFTER`; visões só de leitura | Regras de negócio ficam em Rust, não em gatilhos |
| Colunas geradas exigem `STORED` ou `VIRTUAL` | As colunas `_approx` declaram `STORED` |
| `COLLATE NOCASE` só trata as 26 letras sem acento | Busca sem diferenciar acento é feita pelo índice de texto ou em Rust |
| Erros com diagnóstico estruturado e sugestão | `pfip-store` registra o diagnóstico inteiro; `sql_query` o repassa à IA |

## Mapa de recursos

O que o FerrousDB oferece e onde a plataforma usa.

| Recurso do FerrousDB | Uso na plataforma | Fase |
|---|---|---|
| Arquivo único com registro de escrita antecipada | Todo o estado em `pfip.ferrous` | 0 |
| Transações | Cada escrita de capacidade é uma transação | 0 |
| `PRAGMA user_version` | Versão do esquema, para as migrações | 0 |
| Verificação de integridade | Rotina `integrity_check` e `pfip doctor` | 0 |
| Criptografia em repouso | Banco criptografado, com chave no armazenamento de segredos do sistema | 0 |
| Limites de execução aplicados pelo motor | Conexão de `sql_query`: só leitura, com teto de linhas | 0 |
| Pontos de salvamento | `dry_run`: executa e desfaz | 0 |
| Pontos de restauração | Antes de migração e de lote de importação grande | 0 e 2 |
| Cópia consistente do banco | Comando `pfip backup` e rotina `backup` | 0 e 1 |
| Funções de JSON | Colunas de estrutura variável | 0 |
| Funções de janela e expressões de tabela | Séries e acumulados em `sql_query` e nas visões | 1 |
| Captura de alterações | Eventos ao vivo para o dashboard | 1 |
| Busca de texto completo | Ferramenta `search_text` | 2 |
| Ramificações e comparação | Ensaio de migração. Os cenários hipotéticos usam uma cópia do banco enquanto vale o FDB-19 | 0 e 6 |
| Servidor MCP próprio | Inspeção em desenvolvimento, só leitura | 0 |
| Interface gráfica e protocolo de rede | Inspeção em desenvolvimento | 0 |
| Busca vetorial e híbrida | Busca por significado em documentos e decisões. Não planejada | Futuro |
| Replicação por registro de escrita | Cópia em outra máquina. Não planejada | Futuro |
| Escrita concorrente otimista | Não usada: há uma fila única de escrita | — |

## Conexões

A plataforma abre o banco uma vez, no serviço `pfip serve`, e mantém:

| Conexão | Quantidade | Limites | Uso |
|---|---|---|---|
| Escrita | 1 | Sem `DROP`; sem `UPDATE` ou `DELETE` sem filtro | Todas as escritas das capacidades |
| Leitura | Poucas | Só leitura | Leituras das capacidades |
| Consulta livre | 1 | Só leitura, teto de linhas | Ferramenta `sql_query` |
| Migração | 1, temporária | Permite alterar esquema | Só na partida |

Os limites são aplicados **pelo motor**, por conexão. Um defeito no código da aplicação não consegue, pela conexão de leitura, escrever; nem, pela de escrita, apagar uma tabela.

A API do banco é síncrona, e cada conexão vive numa thread própria. O desenho está em [backend.md](backend.md). A API assíncrona do FerrousDB é avaliada na fase 0.

## Simulação (`dry_run`)

Toda capacidade de escrita aceita `dry_run`. A implementação:

1. abre a transação;
2. executa a capacidade inteira, com validação, gravação, reprocessamento e auditoria;
3. coleta o resultado e os efeitos;
4. **desfaz a transação**;
5. devolve o resultado, marcado como simulação.

O que a IA vê numa simulação é o resultado do mesmo código que rodaria de verdade, e não uma estimativa à parte.

O FerrousDB tem também uma pré-visualização de instrução SQL, que mostra o efeito sem aplicar. Ela serve a uma instrução; as capacidades executam várias, e por isso usam a transação desfeita.

## Pontos de restauração

Um ponto de restauração guarda o estado do banco para que se possa voltar a ele.

| Criado | Nome | Retenção |
|---|---|---|
| Antes de cada migração | `pre-migration-<versão>` | Até a migração seguinte ser confirmada |
| Antes de confirmar um lote de importação grande | `pre-import-<lote>` | 30 dias |
| Pela ferramenta `restore_point_create` | Escolhido | Até ser removido |
| Antes de `pfip restore` | `pre-restore-<data>` | 30 dias |

**Restaurar é só pela linha de comando**, com o serviço parado: `pfip restore-point restore <nome>`. A IA cria e lista pontos, e não restaura. Voltar o banco inteiro desfaz também o que veio depois, e essa decisão é da pessoa.

Para desfazer **uma** operação, o caminho é `audit_undo`, que age no nível do domínio: anula os lançamentos daquela operação e reprocessa, sem tocar no restante.

## Trilha de auditoria: a da plataforma e a do banco

São duas coisas diferentes.

| | Trilha da plataforma | Histórico do FerrousDB |
|---|---|---|
| Onde | Tabela `audit_log` | Recurso do motor |
| Unidade | Uma chamada de capacidade | Uma instrução SQL |
| Conteúdo | Autor, capacidade, entrada, efeito, motivo | A instrução e o que alterou |
| Desfazer | `audit_undo`, por operação de domínio | Volta o banco a um passo anterior |

A referência é a trilha da plataforma. O histórico do motor pode ser ligado na conexão de escrita como segunda camada, para diagnóstico. A decisão fica para a fase 0, depois de medir o custo.

## Ramificações

O FerrousDB cria ramificações do banco: cópias que divergem do principal e podem ser comparadas com ele.

### Cenários (fase 6)

Um cenário responde "e se": e se eu vender este imóvel e aplicar o valor, e se eu mudar os alvos.

1. `scenario_create` cria a cópia isolada.
2. As ferramentas de escrita aceitam o parâmetro `scenario` e gravam na cópia, com validação, reprocessamento e auditoria dentro dela.
3. As ferramentas de leitura, com o mesmo parâmetro, leem dela.
4. `scenario_diff` compara o cenário com o principal, em termos de domínio: patrimônio, alocação, posições, lançamentos, política e metas. O imposto estimado entra na fase 7.
5. `scenario_discard` tira a cópia de uso e a guarda por 30 dias, para `audit_undo`. Depois a rotina `backup` a apaga.

**Um cenário nunca é incorporado ao principal.** Se o usuário decidir fazer o que simulou, as operações são registradas de novo, no principal, quando acontecerem de fato.

**Por que uma cópia, e não uma ramificação.** A ramificação do FerrousDB é lida só por `branch_switch`, que troca o arquivo ativo para todas as conexões do banco (FDB-19). O serviço não pode trocar o banco real de lugar enquanto atende. Por isso, dentro de `pfip-store`, o cenário é uma cópia feita com `save_copy`, criptografada com a mesma chave, em `data/scenarios/`, e aberta com `open_encrypted` como um banco à parte. As cópias não entram no backup diário. Quando o FerrousDB abrir uma ramificação como conexão própria, a cópia volta a ser uma ramificação.

### Ensaio de migração

Antes de migrar o banco real, as migrações são aplicadas numa ramificação e verificadas. Ver [banco-de-dados.md](banco-de-dados.md).

### Lote de importação por ramificação

O lote em conferência usa tabelas próprias (`import_batch`, `import_entry`). Fazer o lote numa ramificação, com comparação e incorporação, é uma alternativa interessante para exercitar o FerrousDB. Fica como experimento da fase 2, sem substituir o desenho com tabelas até se provar melhor.

## Captura de alterações

O FerrousDB publica, dentro do processo, os eventos de cada transação confirmada: linhas inseridas, alteradas e apagadas, por tabela.

`pfip-http` assina esse fluxo, traduz tabelas em áreas (`entries`, `positions`, `prices`) e envia um evento ao dashboard. Ver [api-http.md](api-http.md).

A vantagem sobre publicar eventos à mão em cada capacidade: nenhuma escrita fica sem evento, porque a origem é o próprio banco.

O canal é limitado. Se o consumidor atrasar e perder eventos, o dashboard recebe a instrução de recarregar tudo.

## Busca de texto

Índices de texto completo, com ordenação por relevância, sustentam `search_text`. As tabelas indexadas estão em [banco-de-dados.md](banco-de-dados.md).

O tratamento de acentos e de variações de palavras em português precisa ser verificado na fase 2. Se não atender, o texto é normalizado em Rust antes de ser indexado e antes de ser buscado.

## Criptografia

- O banco é aberto com criptografia em repouso, com chave de 32 bytes.
- A chave é gerada na primeira execução e guardada no armazenamento de segredos do sistema.
- `pfip key export` mostra a chave para o usuário guardar fora da máquina. **Sem a chave, nem o banco nem os backups podem ser lidos.**
- A troca de chave, se o FerrousDB não a oferecer, é feita copiando os dados para um banco novo.

Ver [seguranca.md](seguranca.md).

## Backup e formato

Como o formato pode mudar, há dois tipos de cópia.

| Tipo | Como | Para quê |
|---|---|---|
| **Cópia do banco** | Cópia consistente feita pelo FerrousDB, criptografada com a mesma chave | Backup diário. Restauração rápida, com a mesma versão do banco |
| **Exportação lógica** | Um arquivo de texto por tabela, em JSON por linha, mais o esquema | Independe do formato do arquivo. Usada na troca de versão do FerrousDB e como última garantia |

Cada cópia leva um manifesto com a versão da plataforma, a versão do FerrousDB e a versão do esquema. O manifesto diz com que binário aquela cópia pode ser aberta.

A exportação lógica é feita pela plataforma, tabela por tabela, e pode ser reimportada num banco vazio. A rotina está em [operacao.md](operacao.md).

## Atualizar o FerrousDB

1. Ler o `CHANGELOG.md` da versão nova: mudanças de formato, de dialeto e de API.
2. Trocar a versão em `Cargo.toml` e rodar todos os testes.
3. Com o serviço parado, fazer a cópia do banco e a exportação lógica com o **binário antigo**.
4. Se o formato mudou e a versão nova não lê o antigo: criar um banco novo e reimportar a exportação lógica.
5. Rodar a verificação de integridade e a reconstrução dos derivados, e comparar o patrimônio total antes e depois.
6. Manter a cópia antiga e o binário antigo até um ciclo de uso sem problemas.

O passo 5 é o teste real: os mesmos lançamentos precisam produzir os mesmos números.

## O servidor MCP do FerrousDB

O FerrousDB tem seu próprio servidor MCP, com ferramentas de esquema, consulta, execução e ramificação.

| Uso | Permitido |
|---|---|
| Inspecionar o banco em desenvolvimento, em modo só leitura | Sim |
| Inspecionar uma **cópia** do banco real | Sim |
| Escrever no banco real | **Não** |

Escrever direto pelo servidor do banco contorna as capacidades: sem validação de domínio, sem reprocessamento e sem trilha de auditoria. O banco ficaria incoerente com as próprias regras.

A IA que opera a plataforma usa o servidor `pfip`. A IA que desenvolve a plataforma pode usar o servidor do FerrousDB para entender o que o código gravou.

## Evolução conjunta

Usar o FerrousDB numa aplicação real vai revelar limites. O processo abaixo transforma cada limite em melhoria.

### Quando a plataforma esbarra no banco

1. **Reproduzir** no menor exemplo possível, como teste em `pfip-store`. O teste passa a falhar quando a limitação deixa de existir ([qualidade.md](qualidade.md)).
2. **Abrir uma issue** no [repositório do FerrousDB](https://github.com/cleissonbarbosa/FerrousDB/issues), sempre, para recurso que falta e para defeito. Se já houver uma aberta sobre o mesmo ponto, comentar nela. As regras de conteúdo estão no `AGENTS.md`. Falha de segurança vai por aviso privado, como pede o `SECURITY.md` do FerrousDB, e não por issue pública.
3. **Registrar** na lista abaixo, com um identificador e o link da issue.
4. **Contornar** só dentro de `pfip-store`, com um comentário `FERROUSDB(FDB-nn)` no ponto do contorno.
5. **Resolver** no FerrousDB quando fizer sentido para o banco, e não só para esta aplicação.
6. **Remover** o contorno quando a correção sair numa versão publicada e a versão fixada for atualizada, e tirar o item da lista.

O contorno fica em `pfip-store` para que o restante do sistema não dependa de uma limitação temporária. A issue fechada não basta para remover o contorno: a correção precisa estar na versão que o projeto usa.

### O que não fazer

- Mudar o FerrousDB só para acomodar um atalho da plataforma.
- Depender de comportamento não documentado.
- Usar um recurso do banco onde uma solução simples em Rust basta, só para exercitá-lo.

### Lista de evolução

FDB-01 a FDB-12 vieram do desenho: são desejos e dúvidas, ainda não confirmados contra o FerrousDB atual e ainda sem issue. De FDB-13 em diante, são limites encontrados no uso.

FDB-13 a FDB-16 foram corrigidos no FerrousDB depois da versão 0.1.0 (issues fechadas em 2026-12-08). Até sair uma versão com as correções e a versão fixada ser atualizada, os contornos continuam.

| Id | Item | Efeito na plataforma hoje | Issue |
|---|---|---|---|
| FDB-01 | Tipo decimal exato, com soma exata | Dinheiro em texto, somas em Rust, colunas `_approx` | Sem issue |
| FDB-02 | Tipo de data | Datas em texto | Sem issue |
| FDB-03 | Parâmetros com nome | Parâmetros numerados, mais sujeitos a erro de ordem | Sem issue |
| FDB-04 | Exportação e importação lógica pelo próprio banco | A plataforma escreve a sua | Sem issue |
| FDB-05 | Garantia de leitura de formatos anteriores, ou ferramenta de conversão | Protocolo de atualização com exportação lógica | Sem issue |
| FDB-06 | Lista de tabelas permitidas nos limites de uma conexão | `sql_query` enxerga todas as tabelas | Sem issue |
| FDB-07 | Autor por transação no histórico do motor | O histórico do motor não distingue os clientes | Sem issue |
| FDB-08 | Pré-visualização de várias instruções numa chamada | `dry_run` por transação desfeita | Sem issue |
| FDB-09 | Captura de alterações entre processos | A ponte de stdio existe em parte por isso | Sem issue |
| FDB-10 | Troca da chave de criptografia | Cópia para um banco novo | Sem issue |
| FDB-11 | Busca de texto ciente de acentos e do português (`FTS_MATCH` não remove diacríticos) | Confirmada na fase 2 (`0.1.0`): `search_text` faz normalização sem acentos em Rust dentro de `pfip-store` (`FERROUSDB(FDB-11)`) | [#11](https://github.com/cleissonbarbosa/FerrousDB/issues/11) |
| FDB-12 | Velocidade de carga em massa | Sem efeito no volume esperado; relevante para reconstrução total | Sem issue |
| FDB-13 | `restore_to`, `branch_diff` e `branch_switch` falham em banco criptografado (`open_encrypted`) ao ler bytes `FeENC001` sem a chave | Em `pfip-store`, restauração offline copia `.restore/<nome>.ferrous` e ensaio de migração usa `save_copy` em tempdir | [#5](https://github.com/cleissonbarbosa/FerrousDB/issues/5), corrigida após 0.1.0 |
| FDB-14 | Coluna chamada `key` sem aspas em `CREATE TABLE` é interpretada como constraint `KEY (...)` no parser | Coluna `"key"` entre aspas duplas em `idempotency_key` e `setting` | [#6](https://github.com/cleissonbarbosa/FerrousDB/issues/6), corrigida após 0.1.0 |
| FDB-15 | `enable_audit` pula transações `BEGIN..COMMIT` e grava `.audit.jsonl` em texto claro fora da criptografia | Não habilitado no PFIP; auditoria fica apenas em `audit_log` dentro do banco criptografado | [#7](https://github.com/cleissonbarbosa/FerrousDB/issues/7), corrigida após 0.1.0 |
| FDB-16 | `AsyncDatabase` abre conexão efêmera por chamada, sem transações multi-instrução, `execute_with` ou `ExecutionLimits` | `pfip-store` usa threads dedicadas sobre `Database` síncrono | [#8](https://github.com/cleissonbarbosa/FerrousDB/issues/8), corrigida após 0.1.0 |
| FDB-17 | `CREATE VIEW` recusa subqueries (`WHERE x = (SELECT ...)`, `FROM (SELECT ...)`) e `WITH` CTEs | `v_price_latest` reescrita com anti-join `LEFT JOIN` em `0002_phase1_market_snapshots_dashboard.sql` | [#10](https://github.com/cleissonbarbosa/FerrousDB/issues/10) |
| FDB-18 | `ALTER TABLE ... ADD COLUMN` e `MODIFY COLUMN` limpam a flag `unique` de índices únicos já existentes na tabela | `0002`, `0003`, `0007`, `0008`, `0009` e `0010` recriam índices únicos logo após cada `ALTER TABLE`; o caso do `MODIFY COLUMN` tem teste em `phase6_store_integration.rs` | [#9](https://github.com/cleissonbarbosa/FerrousDB/issues/9) |
| FDB-19 | Uma ramificação não abre como conexão própria: `branch_switch` troca o arquivo ativo para todas as conexões do banco | Cenários da fase 6 são cópias com `save_copy` abertas com `open_encrypted` em `pfip-store` (`FERROUSDB(FDB-19)`); teste em `phase6_store_integration.rs` | [#12](https://github.com/cleissonbarbosa/ferrousDB/issues/12) |
| FDB-20 | Uma leitura não procura as confirmações de outro processo enquanto outra leitura ou uma escrita do mesmo processo está em curso, e pode devolver um retrato antigo | Com o serviço ocupado, um token ou uma sessão revogados por `pfip token revoke` podiam continuar aceitos por alguns instantes. A autenticação do MCP e do dashboard usa `with_fresh_read`, que lê dentro de uma transação de escrita desfeita (`FERROUSDB(FDB-20)` em `pfip-store`); teste em `pfip-store/src/lib.rs` | [#13](https://github.com/cleissonbarbosa/ferrousDB/issues/13) |
| FDB-21 | `DELETE` e `UPDATE` recusam subconsulta no `WHERE` (`x IN (SELECT ...)`) | A migração `0014_remove_crypto_strategy` precisa apagar as notificações dos alertas removidos antes dos alertas, por causa da chave estrangeira. Um passo em Rust, na mesma transação da migração, lê os identificadores e apaga as notificações uma a uma (`FERROUSDB(FDB-21)` em `pfip-store/src/migrations.rs`); teste em `pfip-store/tests/remove_crypto_strategy.rs` | [#17](https://github.com/cleissonbarbosa/ferrousDB/issues/17) |

### Verificado na fase 0 (2026-12-07, `ferrous_db = 0.1.0`, build debug)

Resultados medidos pela suíte `crates/pfip-store/tests/ferrousdb_verification.rs`:

| Pergunta | Resultado medido | Decisão |
|---|---|---|
| Coluna gerada `CAST(texto AS REAL) STORED` | Funciona em `INSERT`, `UPDATE`, `ORDER BY`, faixa e `NULL` → `NULL`; recusa texto não numérico | Adotado para todas as colunas `_approx` |
| Custo de `SAVEPOINT` / `ROLLBACK` (`dry_run`) | `BEGIN+ROLLBACK`: **0,745 ms/iter**; `SAVEPOINT+ROLLBACK TO`: **0,644 ms/iter**; RSS +880 KiB em 100 iterações | $O(\text{dirty pages})$ confirmado; seguro para `dry_run` em toda escrita |
| Maturidade da `AsyncDatabase` | Sem transações persistentes, parâmetros ou `ExecutionLimits` (`FDB-16`) | Manter threads dedicadas em `pfip-store` |
| Semântica do `CDC` | Ordem exata `[Insert, Update, Delete, Commit]`, 0 eventos em rollback, canal cheio não bloqueia escritor e incrementa `dropped_count()` | Pronto para a fase 1 (com reload completo quando `dropped_count > 0`) |
| `save_copy` com banco aberto e criptografado | **20,06 ms** em uso concorrente; mantém cabeçalho `FeENC001`; passa `integrity_check` com mesma chave e falha com chave errada | Seguro para `pfip backup` ao vivo |
| `BLOB` de 20 MiB em banco criptografado | Gravação **8,26 s** (debug), leitura **1,20 s**, integridade **3,60 s**, overhead em disco **+1,55%** (20,31 MiB) | Comporta documentos até 20 MB com baixíssimo overhead |
| Custo de ponto de restauração e ramificação | Em banco plano (1k linhas): `rp_create` 11,7 ms, `branch_create` 0,97 ms (~3× tamanho base). Em banco criptografado: `restore_to`/`branch_diff`/`branch_switch` falham (`FDB-13`) | Contorno `FERROUSDB(FDB-13)` em `pfip-store` até correção no motor |
| Reconstrução total com 10 anos (10k lançamentos, criptografado) | **177,48 ms** (leitura 160,8 ms + cálculo 2,4 ms + escrita 14,4 ms; 4,11 MiB em disco) | **338× abaixo** do orçamento de 60 s (Q-63 validada) |
| Segundo handle só leitura em arquivo criptografado | Funciona com isolamento de snapshot WAL; `checkpoint(Truncate)` não trunca enquanto leitor segue aberto | Manter ponte `stdio` na fase 0; reavaliar após fase 1 (Q-10) |
| Custo de `enable_audit` na conexão de escrita (Q-11) | 3,19× mais lento, 50× cópias do banco, pula `BEGIN..COMMIT` e vaza SQL em `.audit.jsonl` claro (`FDB-15`) | **Não usar** `enable_audit`; usar apenas `audit_log` |

## Licença

O FerrousDB é AGPL-3.0-or-later, a mesma licença do PFIP ([ADR 0033](../adr/0033-codigo-aberto-sob-agpl.md)).

O que muda se um dos dois receber contribuições de terceiros e a plataforma virar produto está em [roadmap/futuro-produto.md](../roadmap/futuro-produto.md).
