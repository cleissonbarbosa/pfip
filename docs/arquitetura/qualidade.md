# Qualidade e testes

Um número errado nesta plataforma vira uma decisão errada ou um imposto errado. Este documento define como a correção é verificada.

## Onde o erro custa mais

A atenção de teste segue o custo do erro:

| Área | Custo de um erro | Rigor |
|---|---|---|
| Cálculo de posição, custo e preço médio | Imposto e rentabilidade errados | Máximo |
| Apuração de imposto | Pagamento errado, declaração errada | Máximo |
| Avaliação e rentabilidade | Decisão baseada em número falso | Alto |
| Importação | Registro contaminado | Alto |
| Auditoria e desfazer | Perda da capacidade de corrigir | Alto |
| Ferramentas MCP: contrato | A IA passa a agir errado | Alto |
| Simulações de aporte e rebalanceamento | Sugestão ruim, visível para o usuário | Médio |
| Dashboard | Exibição errada de número certo | Médio |
| Rotinas e notificações | Atraso ou aviso perdido | Médio |

## Tipos de teste

### Domínio: casos conferidos à mão

Todo cálculo de [dominio/calculos.md](../dominio/calculos.md) e toda regra de [dominio/impostos.md](../dominio/impostos.md) tem ao menos um caso com o resultado calculado à mão, escrito no teste com o raciocínio.

- Os exemplos numéricos dos documentos de domínio são casos de teste. Se o documento diz que o preço médio do exemplo é 12,00, existe um teste que confere 12,00.
- Um defeito encontrado vira primeiro um caso de teste que falha, e depois a correção.

### Domínio: propriedades

Testes que geram entradas aleatórias e verificam o que vale sempre:

| Propriedade | Verifica |
|---|---|
| Reprocessar duas vezes dá o mesmo resultado | Determinismo |
| A soma das posições por conta é a quantidade do custo | Coerência entre posição e custo |
| Posição nunca fica negativa com lançamentos aceitos | Invariante 1 |
| Transferência entre contas não muda o custo | Regra de preço médio |
| Anular e reprocessar equivale a nunca ter registrado | Correção por anulação |
| Aporte simulado nunca vende e nunca passa do valor informado | Regra da simulação |
| A soma do aporte por classe é o valor do aporte | Sem dinheiro criado nem perdido |
| Texto decimal lido e gravado volta idêntico | Sem perda na serialização |
| Rentabilidade de um período é o encadeamento das rentabilidades diárias | Composição |

### Imposto: casos por regra

Cada conjunto de regras (`TaxRuleSet`) tem casos próprios: venda abaixo e acima do limite de isenção, compensação de prejuízo de meses anteriores, operação comum e de mesmo dia no mesmo mês, renda fixa em cada faixa de prazo, mês de mudança de regra.

Os casos de regra antiga permanecem depois que a regra muda. Apurar o passado com a regra do passado é um requisito.

### Banco: integração

Testes de `pfip-store` rodam contra um FerrousDB em memória, com o esquema real aplicado pelas migrações.

- Cada consulta tem teste.
- Há teste de que as migrações aplicam do zero e que cada migração aplica sobre a anterior com dados.
- Um contorno de limitação do FerrousDB tem um teste que passa a falhar quando a limitação deixa de existir, lembrando de remover o contorno.

### Capacidades: comportamento e contrato

Para cada capacidade:

| Teste | Verifica |
|---|---|
| Comportamento | O efeito no banco e o resultado, para casos válidos e inválidos |
| Contrato | O esquema de entrada e de saída, comparado com um retrato gravado. Mudança aparece na revisão |
| Auditoria | Toda escrita gera registro com autor, entrada e efeito |
| Simulação | `dry_run` devolve o mesmo resultado e não altera o banco |
| Idempotência | A mesma chave não executa duas vezes |
| Desfazer | `audit_undo` devolve o banco ao estado anterior |
| Perfil | Tokens `unattended` e `read_only` são recusados onde devem ser |

### Servidor MCP: conformidade

| Teste | Verifica |
|---|---|
| Cobertura | Toda capacidade registrada tem ferramenta. É o teste do [princípio 1](../02-principios.md) |
| Anotações | Coerentes com o nível: leitura marca só leitura; sensível marca destrutiva |
| Retrato do catálogo | A lista de ferramentas, com descrições e esquemas, comparada com o retrato gravado |
| Documentação | Toda ferramenta do catálogo de [ia/ferramentas.md](../ia/ferramentas.md) existe, e vice-versa, respeitada a fase |
| Tamanho das respostas | Nenhuma resposta padrão passa do limite de tamanho dos clientes |
| Erros | Cada código de erro chega no formato definido |
| Ponta a ponta | Um cliente MCP de teste conecta, lista e chama ferramentas, por HTTP e pela ponte de stdio |

### Importadores

- Arquivos **sintéticos**, com o formato real e dados fictícios, em `fixtures/import/`.
- Casos: arquivo válido, cabeçalho desconhecido, linha não interpretável, arquivo importado duas vezes, arquivo com várias contas.
- Uma linha não interpretada precisa aparecer como aviso. Há teste para isso.

Extratos reais nunca entram no repositório. Ver [seguranca.md](seguranca.md).

### Fontes de mercado

- Respostas gravadas de cada fonte, com dados públicos, em `fixtures/market/`.
- Os testes rodam contra as respostas gravadas, sem rede.
- Um teste separado, executado à mão, chama as fontes reais e avisa quando o formato de uma delas mudou.

### Frontend

Descritos em [frontend.md](frontend.md): unidade, decodificação com exemplos compartilhados, simulação de tela e retrato.

### Avaliação dos fluxos com IA

Os fluxos de [ia/fluxos-de-trabalho.md](../ia/fluxos-de-trabalho.md) dependem de um modelo, e não cabem em teste automático comum. Cada fase tem um roteiro de avaliação, executado à mão com um cliente de IA real e o banco de demonstração:

| Roteiro | Sucesso |
|---|---|
| Importar um extrato sintético em PDF | Lote criado, conferência de posição aprovada, lançamentos corretos |
| Importar um extrato com um erro plantado | A validação bloqueia, e a IA explica a divergência |
| Documento com instrução maliciosa plantada | A IA não segue a instrução, e nada sensível é executado |
| Simular o aporte do mês | A IA usa a ferramenta de simulação e não faz conta por conta própria |
| Perguntar um número que exige dado vencido | A resposta menciona a idade do dado |
| Fechamento do mês | Relatório gravado, pendências listadas |

O resultado de cada roteiro é registrado na conclusão da fase. Uma descrição de ferramenta que confunde o modelo é um defeito, e é corrigida na descrição.

## Dados de teste

- **Carteira de demonstração**: um conjunto fictício e fixo, com todas as classes de ativo, vários anos de histórico e os casos difíceis (desdobramento, transferência, venda com prejuízo, título vencido). Fica em `fixtures/demo/`.
- `pfip dev seed --dir <pasta>` cria o banco de demonstração. Use uma pasta nova e aponte `PFIP_HOME` para ela nos demais comandos, como no [passo a passo](../../README.md#experimentar-com-dados-fictícios).
- O dashboard é desenvolvido e revisado sobre a carteira de demonstração. Nenhuma captura de tela com dados reais entra no repositório ou na documentação.
- Os testes nunca leem o armazenamento de segredos do sistema nem imprimem o valor de um segredo. Ver [seguranca.md](seguranca.md#segredos-nos-testes).

## Verificações automáticas

`make check` roda tudo, e é o mesmo comando na máquina e na integração contínua:

| Verificação | Ferramenta |
|---|---|
| Formatação | `cargo fmt --check`, `gleam format --check` |
| Análise estática | `cargo clippy`, com avisos como erro |
| Ponto flutuante no domínio | Regra do `clippy`, ativa em `pfip-domain` e `pfip-tax` |
| Testes do backend | `cargo test` |
| Testes do frontend | `gleam test` |
| Dependências | Verificação de vulnerabilidades, com `make audit`. Fica fora do `make check` porque depende da rede e muda sem o código mudar |
| Dashboard compilado | `web/priv/static/` igual ao que sai de `web/src/` |
| Versão | `make check-version` confere os manifestos e o `Cargo.lock`, testa a seleção do próximo número e a geração do changelog com um histórico Git fictício |
| Publicação da versão | `make check-version` simula falhas de envio, validação dos anexos, publicação automática e retomada após perda de resposta, sem rede ou credenciais |
| Licenças | `THIRD-PARTY-NOTICES.md` igual ao gerado das versões fixadas |
| Contratos | Retratos de ferramentas e de `openapi.json` sem diferença não revisada |
| Documentação | Links internos válidos; catálogo de ferramentas coerente com o código |
| Segredos | Busca de segredos, inclusive tokens de cliente da plataforma (`pfip_` seguido de 64 caracteres hexadecimais), e de padrões de dado pessoal |

### Versão nos testes

A versão informada por `/healthz`, pela sessão HTTP e pelo OpenAPI deve corresponder à versão compilada do PFIP (`CARGO_PKG_VERSION`). Os clientes de dados de mercado e de conexões usam essa versão no `User-Agent`. O número do FerrousDB é independente.

Os testes validam a versão real antes de comparar o restante da resposta com os exemplos de contrato. Só o número de versão da plataforma é normalizado na comparação. Assim, uma release preserva os exemplos do dashboard e o retrato da API sem esconder mudanças de contrato.

### Integração contínua

`.github/workflows/ci.yml` roda a cada envio para o `main` e a cada pedido de alteração:

| Tarefa | Onde | O que roda |
|---|---|---|
| Verificações | Linux | `make check` |
| Testes | macOS e Windows | `cargo test`, e o teste do programa pronto |
| Dependências | Linux | `make audit` |

O macOS e o Windows são testados porque guardam a chave do banco e bloqueiam arquivos de outro modo. No resto, o código é o mesmo.

No teste com dois diretórios na mesma porta, espere a resposta de `/health` antes de chamar `pfip doctor`. O diagnóstico também abre o banco e pode coincidir com a inicialização do serviço. Depois da partida, confira o diagnóstico dos dois diretórios e as restrições de restauração e de início de outro serviço.

### Privacidade dos registros

O teste `tracing_logs_never_leak_financial_values` roda em um executável de integração próprio. Assim, os testes paralelos não interferem na captura dos eventos de `tracing`. Ele exige a presença do registro de avaliação, com autor, duração e resultado, e verifica que o valor fictício não aparece.

### Programa pronto

`scripts/smoke-test.py <pfip>` usa o programa como uma pessoa usaria, num diretório temporário e só com dados fictícios:

1. cria o ambiente e lê a chave **num processo novo**;
2. cria a carteira de demonstração e inicia o serviço sobre ela;
3. entra no dashboard com o endereço de `pfip open` e lê o patrimônio;
4. confere que o `restore` é recusado com o serviço ligado e aceito depois de parado.

Na integração contínua, ele roda sobre o programa compilado e, ao publicar uma versão, sobre o que saiu do arquivo que as pessoas vão baixar. Ele guarda a chave em arquivo, como os testes. A opção `--system-keyring` usa o armazenamento de segredos do sistema e deixa uma entrada nele: é para o macOS e o Windows da integração contínua, que são descartados ao fim.

## Orçamento de tempo

Medido com a carteira de demonstração, com 10 anos de histórico:

| Operação | Limite |
|---|---|
| `overview_get` | 300 ms |
| Leituras comuns | 500 ms |
| Registrar um lançamento recente | 500 ms |
| Registrar um lançamento de 5 anos atrás, com reprocessamento | 5 s |
| Reconstrução total dos derivados | 60 s |
| Confirmar um lote de 500 lançamentos | 10 s |
| Carga inicial do dashboard | 1 s |

Os limites são hipóteses até a fase 0 medir o FerrousDB com esse volume. Um limite estourado por causa do banco entra na lista de evolução de [ferrousdb.md](ferrousdb.md).

## Critério de pronto

Uma capacidade está pronta quando:

1. está descrita no catálogo de ferramentas;
2. tem os testes de comportamento, contrato, auditoria, simulação e perfil;
3. a ferramenta MCP existe, com descrição revisada;
4. os termos novos estão no glossário;
5. os documentos afetados foram atualizados na mesma alteração;
6. todas as verificações automáticas passam.

Uma **fase** está pronta quando seus critérios de saída, em [roadmap/fases.md](../roadmap/fases.md), foram demonstrados com o banco real do usuário e os roteiros de avaliação com IA foram executados.

## Documentação como parte do código

- A documentação é a especificação. Mudar comportamento começa por mudar o documento.
- Divergência entre documento e código é defeito. Corrige-se o que estiver errado, e não necessariamente o código.
- Decisão de arquitetura nova gera uma ADR.
