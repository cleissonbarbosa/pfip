# ADR 0009: Os dados entram por arquivos e por leitura da IA

- **Situação:** Aceita
- **Data:** 2026-12-07

## Contexto

O patrimônio de uma pessoa costuma estar em vários bancos, corretoras e exchanges, além de carteiras de autocustódia. Os dados precisam chegar à plataforma.

A pesquisa de 2026-12-07 mostrou que:

- bancos e corretoras brasileiros não oferecem API para pessoa física;
- a Área do Investidor da B3 exporta planilhas com posição, negociação e movimentação de bolsa e de parte da renda fixa, de todas as instituições;
- o Open Finance, para uma pessoa acessar os próprios dados, depende de um agregador, com custo ou com cobertura de investimentos incerta;
- cada instituição entrega extratos e informes, quase sempre em PDF, cada uma num formato;
- a Coinbase tem exportação em CSV e API de leitura.

Extrair tabelas de PDF por código é frágil: quebra a cada mudança de layout. Modelos de linguagem leem esses documentos com robustez, mas erram dígitos.

## Decisão

1. **Na primeira versão, a entrada é por arquivo.** Não há conexão permanente a contas.
2. **Formatos estruturados e estáveis têm importador em código**: as planilhas da B3 e o CSV da Coinbase.
3. **Todo o resto é lido pela IA**, que extrai os lançamentos do documento.
4. **Os dois caminhos passam pelo mesmo lote em conferência**, com a mesma validação determinística.
5. **A conferência de posição é a principal defesa** contra erro de leitura: a posição final declarada no documento precisa bater com a posição calculada.
6. **O arquivo original é guardado**, e cada lançamento aponta para ele.
7. **Conexões automáticas são a fase 8**, opcionais, só de leitura, e também passam pelo lote em conferência.

## Alternativas consideradas

| Alternativa | Por que não |
|---|---|
| Digitação manual | Trabalhosa e sujeita a erro. A plataforma seria abandonada |
| Importadores em código para cada PDF de cada instituição | Muitos formatos, instáveis. Custo de manutenção alto para um usuário |
| Open Finance desde o início | Custo, credenciais guardadas e dependência de terceiro, antes de o modelo de dados estar provado |
| Automação de navegador nos sites das instituições | Frágil, contra os termos de uso de muitas delas, e exige guardar senhas |
| Confiar na leitura da IA sem conferência | Erros de leitura entrariam direto no registro |

## Consequências

- A plataforma funciona com qualquer instituição que entregue um documento, sem código novo.
- Manter os dados em dia exige uma rotina do usuário: baixar os documentos do mês e entregá-los. O fechamento mensal organiza isso.
- A qualidade da importação depende do modelo usado. A validação não depende.
- Documentos sem posição final declarada ficam sem a principal conferência, e isso é sinalizado.
- A plataforma guarda documentos pessoais. Eles ficam dentro do banco criptografado.

## Quando rever

- Se surgir acesso gratuito e confiável aos próprios dados por Open Finance, com boa cobertura de investimentos.
- Se o trabalho mensal de baixar documentos se mostrar o principal obstáculo ao uso.

## Detalhe

[integracoes/visao-geral.md](../integracoes/visao-geral.md), [integracoes/importacao.md](../integracoes/importacao.md), [dominio/contas-e-instituicoes.md](../dominio/contas-e-instituicoes.md).
