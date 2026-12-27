# Princípios

Estes princípios decidem os casos que a especificação não previu. Quando dois entram em conflito, vale o de número menor.

## 1. IA primeiro

Toda capacidade da plataforma existe como caso de uso com uma ferramenta MCP. O dashboard é uma segunda porta sobre os mesmos casos de uso, usada para visualizar e conferir.

**Na prática:**
- Uma capacidade só está pronta quando tem ferramenta MCP, descrição, esquema de entrada e de saída.
- O dashboard nunca faz algo que a IA não possa fazer.
- A descrição de cada ferramenta é escrita para um modelo ler: diz quando usar, quando não usar e o que vem de volta.

**Como se verifica:** um teste automático falha se algum caso de uso registrado não tiver ferramenta MCP. Ver [arquitetura/qualidade.md](arquitetura/qualidade.md).

## 2. Números vêm do código, nunca do modelo

Preço médio, valor de mercado, rentabilidade, desvio de alocação e imposto são calculados em Rust, por código determinístico e testado. A IA pede o número, explica e raciocina sobre ele.

**Na prática:**
- Se a IA precisa de um número que nenhuma ferramenta entrega, falta uma ferramenta. A solução é criá-la, não deixar o modelo calcular.
- As ferramentas devolvem totais, percentuais e diferenças já calculados, para que o modelo não precise somar listas.
- Relatórios escritos pela IA citam valores devolvidos por ferramentas.

**Motivo:** modelos de linguagem erram aritmética sem perceber. Um patrimônio somado errado é pior do que nenhum número.

## 3. Lançamentos são a fonte da verdade

O estado da carteira é derivado de lançamentos. Posições, preço médio e históricos podem ser recalculados do zero a qualquer momento.

**Na prática:**
- Nada altera uma posição diretamente; altera-se ou acrescenta-se um lançamento.
- Um lançamento errado é corrigido ou anulado com registro na trilha de auditoria. Nada some sem deixar rastro.
- Dados derivados guardados em tabela são cache: podem ser apagados e reconstruídos.

**Exceção:** contas acompanhadas por saldo (negociação ativa, FGTS, previdência) têm como fonte da verdade os saldos registrados. Ver [dominio/modelo.md](dominio/modelo.md).

## 4. A pessoa decide

A plataforma nunca movimenta dinheiro. A IA analisa, simula e recomenda dentro da política definida pelo usuário; a decisão e a execução são dele.

**Na prática:**
- Não existe integração de envio de ordens, transferência ou pagamento.
- Toda escrita da IA entra na trilha de auditoria com autor, entrada e resultado, e pode ser desfeita.
- Recomendações e decisões ficam registradas no diário de decisões, separadas uma da outra.
- Premissas (retorno esperado, inflação, taxa de retirada) são do usuário e ficam gravadas na política. A IA não inventa premissa em silêncio.

## 5. Local e privado

Os dados ficam na máquina do usuário. Nada sai dela sem que ele saiba.

**Na prática:**
- Sem telemetria, sem serviço em nuvem obrigatório.
- O banco é criptografado em disco.
- Segredos (chaves de API, token do Telegram, chave do banco) ficam fora do repositório e fora do banco.
- Chamadas externas levam o mínimo: um pedido de cotação leva o código do ativo, nunca a quantidade.
- Um fato inevitável é dito com clareza: quando a IA lê o resultado de uma ferramenta, esse conteúdo vai para o fornecedor do modelo. Ver [arquitetura/seguranca.md](arquitetura/seguranca.md).

## 6. Regras com vigência

Regras que mudam com o tempo (imposto, limites de isenção, tabelas) têm data de início e de fim. Um cálculo sobre um mês usa as regras que valiam naquele mês.

**Na prática:**
- Nenhuma alíquota fica solta no código; todas pertencem a uma versão de regra com vigência.
- Mudar uma regra é acrescentar uma versão, não editar a antiga.
- Recalcular um mês passado dá o mesmo resultado de antes.

## 7. Todo dado tem origem

Cada lançamento, saldo, cotação e avaliação sabe de onde veio: qual documento, qual importador, qual fonte externa ou qual pessoa digitou.

**Na prática:**
- Lançamentos importados apontam para o lote de importação e para o documento original, que fica guardado.
- Cotações guardam a fonte e a data de coleta.
- Dados informados à mão são marcados como manuais.

## 8. Dado incompleto fica explícito

A plataforma prefere dizer "não sei" a mostrar um número enganoso.

**Na prática:**
- Toda consulta de valor informa a data do dado mais antigo que a compõe.
- Posição sem cotação aparece como "sem preço", não como zero nem com o último valor disfarçado de atual.
- Conta de saldo não atualizada há muito tempo gera alerta.
- A ferramenta `data_quality_get` lista o que está faltando ou velho, e a IA a consulta antes de qualquer análise.

## 9. Simples, para um usuário

O sistema atende uma pessoa. Nada é construído para um cenário que ainda não existe.

**Na prática:**
- Um processo, um arquivo de banco, sem fila, sem serviço separado.
- Pontos de extensão para produto ficam documentados, não implementados.
- Uma funcionalidade só entra quando há uma fase que a pede.

## 10. O FerrousDB evolui junto

O PFIP usa o FerrousDB, banco desenvolvido pelo próprio usuário, e serve de aplicação real para amadurecê-lo.

**Na prática:**
- Uma limitação do banco encontrada no PFIP vira item registrado em [arquitetura/ferrousdb.md](arquitetura/ferrousdb.md) e, quando fizer sentido, melhoria no próprio banco.
- Contornos são permitidos, mas nunca silenciosos: ficam anotados com o motivo e a condição para serem removidos.
- O acesso ao banco fica isolado numa camada, para que a aplicação não dependa de detalhes que ainda vão mudar.
