# Dados de mercado

Cotações, câmbio, índices e saldos em blockchain vêm de fontes externas. Este documento lista as fontes, seus limites e como a plataforma as usa.

Os endereços e limites abaixo foram verificados em **2026-12-07**. Serviços gratuitos mudam de regra sem aviso: confira antes de implementar cada um.

## Regras gerais

- **Cada fonte atrás de uma interface.** O restante do sistema pede "a cotação deste ativo nesta data" e não sabe de onde ela vem.
- **Tudo é guardado.** Uma cotação buscada fica gravada com a fonte e a data de coleta. A mesma data nunca é buscada duas vezes.
- **Só fechamento diário.** A plataforma não acompanha preço durante o pregão. Uma cotação por ativo por dia basta para patrimônio, alocação e rentabilidade.
- **Só o que o usuário tem.** Buscam-se cotações dos ativos com posição, dos índices de referência e nada mais.
- **Sai o mínimo.** O pedido leva código e data, nunca quantidade.
- **Orçamento de chamadas.** Cada fonte tem um teto mensal configurado, abaixo do limite do plano. Perto do teto, a plataforma reduz a frequência e gera alerta.
- **Fonte de reserva.** Onde houver, uma segunda fonte é tentada quando a primeira falha.
- **Cotação manual.** `price_record` permite informar uma cotação à mão, para qualquer ativo, quando nenhuma fonte serve.

## Fontes por tipo de dado

### Índices e juros: Banco Central

| Série | Código | Frequência |
|---|---|---|
| Selic diária | 11 | Diária |
| Meta Selic (Copom) | 432 | Diária (confirmada na fase 1) |
| CDI diário | 12 | Diária |
| IPCA | 433 | Mensal |
| IGP-M | 189 | Mensal |

- **Endereço:** `https://api.bcb.gov.br/dados/serie/bcdata.sgs.{código}/dados?formato=json&dataInicial=dd/MM/aaaa&dataFinal=dd/MM/aaaa`
- **Custo:** gratuito, sem chave.
- **Limites:** séries diárias aceitam no máximo 10 anos por consulta.
- **Unidade:** o SGS publica as séries acima em percentual (CDI e Selic ao dia, IPCA e IGP-M ao mês, meta Selic ao ano): `0.043739` é 0,043739% ao dia. A plataforma divide por 100 ao coletar e guarda a fração decimal (0,00043739), como todo percentual guardado. Verificado em 2026-12-08.
- **Uso:** avaliação de renda fixa pela curva, referências de rentabilidade e rentabilidade real.

### Câmbio: Banco Central

- **Dado:** PTAX de compra e de venda do dólar, por dia.
- **Endereço:** serviço `CotacaoDolarPeriodo` em `https://olinda.bcb.gov.br/olinda/servico/PTAX/versao/v1/odata/`, com datas no formato `MM-DD-AAAA`.
- **Custo:** gratuito, sem chave.
- **Janela:** `price_refresh` pede os 10 dias até `as_of`. Para um lote com lançamentos em dólar mais antigos, `price_refresh` com `fx_from` pede desde essa data, numa consulta só. O bloqueio `missing_fx_rate` do lote diz a data ([importacao.md](importacao.md#bloqueios)).
- **Outras moedas:** o mesmo serviço oferece cotações por moeda. Entram quando houver ativo em outra moeda.

### Tesouro Direto: Tesouro Transparente

- **Dado:** preços e taxas de compra e de venda de cada título, por dia.
- **Formato:** arquivo CSV com todo o histórico, atualizado diariamente.
- **Endereço:** conjunto "Taxas dos títulos ofertados pelo Tesouro Direto" em `https://www.tesourotransparente.gov.br/ckan/dataset/taxas-dos-titulos-ofertados-pelo-tesouro-direto`.
- **Custo:** gratuito, licença aberta.
- **Atenção:** o antigo endereço em JSON do site do Tesouro Direto foi desativado.
- **Uso:** o preço de venda do dia avalia a posição a mercado.

#### Identificação do título

O arquivo identifica o título pelo tipo, na coluna "Tipo Titulo" (como "Tesouro Selic"), e pela data de vencimento. A plataforma procura cada ativo pela chave "tipo e ano de vencimento", como "Tesouro Selic 2029". Maiúsculas e espaços repetidos não contam.

- Quando o ativo tem `identifiers.tesouro_title`, a chave é esse texto, usado como está.
- Sem ele, a chave sai do nome do ativo, que é o nome do título na B3, como "Tesouro IPCA+ com Juros Semestrais 2035".

**Renda+ e Educa+.** O nome desses títulos traz o ano da conversão, em que começam os pagamentos mensais, e não o do vencimento. O vencimento é em 15 de dezembro do ano da conversão mais 19 no Renda+ (240 parcelas mensais) e mais 4 no Educa+ (60 parcelas). Quando a chave sai do nome, a plataforma troca o ano:

| Nome do ativo | Chave procurada no arquivo |
|---|---|
| Tesouro Renda+ Aposentadoria Extra 2065, ou só Tesouro Renda+ 2065 | Tesouro Renda+ Aposentadoria Extra 2084 |
| Tesouro Educa+ 2026 | Tesouro Educa+ 2030 |

Um `identifiers.tesouro_title` já traz o ano de vencimento e não é trocado.

Verificado em 2026-12-09:

- no arquivo, o tipo do Renda+ é "Tesouro Renda+ Aposentadoria Extra", com vencimentos de 15/12/2049 a 15/12/2084, de cinco em cinco anos: os títulos 2030 a 2065. O do Educa+ é "Tesouro Educa+", com vencimentos de 15/12/2030 a 15/12/2048: os títulos 2026 a 2044;
- o site do Tesouro Direto manda somar 19 anos à data de conversão para achar o ano de vencimento do Renda+;
- os balanços mensais do Tesouro Direto listam o Renda+ 2065 com vencimento em 15/12/2084 e o Educa+ 2026 com vencimento em 15/12/2030.

**Título fora do arquivo.** Quando o arquivo chega sem a chave de um ativo, `price_refresh` devolve um aviso com o nome do ativo e a chave procurada. O ativo fica sem cotação, aparece em `data_quality_get` e aceita `price_record`.

### Fundos: CVM

- **Dado:** valor da cota de cada fundo, por dia, pelo CNPJ.
- **Formato:** um arquivo CSV compactado por mês, em `https://dados.cvm.gov.br/dados/FI/DOC/INF_DIARIO/DADOS/`.
- **Custo:** gratuito, licença aberta.
- **Atualização:** os arquivos do mês corrente e do anterior são refeitos todo dia.
- **Atenção:** os arquivos são grandes, com todos os fundos do país. A plataforma baixa o mês, extrai só os fundos do usuário e descarta o resto. Verificado na fase 1 (RCVM 175 / leiaute v4.0): colunas `TP_FUNDO_CLASSE`, `CNPJ_FUNDO_CLASSE`, `ID_SUBCLASSE`, `DT_COMPTC` (`AAAA-MM-DD`) e `VL_QUOTA` (com fallback para o antigo `CNPJ_FUNDO` em arquivos históricos).

### Bolsa brasileira: brapi

- **Dado:** cotação de fechamento de ações, FIIs, ETFs e BDRs.
- **Plano gratuito:** 1.000 pedidos por mês, um ativo por pedido, 3 meses de histórico, atualização a cada 30 minutos.
- **Chave:** necessária para a maior parte dos ativos.

**Orçamento.** Uma cotação por ativo por dia útil consome cerca de 22 pedidos por ativo por mês. O plano gratuito cobre em torno de 40 ativos com folga pequena.

**Para caber no orçamento:**

- buscar só os ativos com posição;
- não repetir pedido de data já gravada;
- com muitos ativos, atualizar todos os dias os de maior peso e os demais em dias alternados, com a data do dado sempre visível.

**Histórico.** O plano gratuito só dá 3 meses. Histórico mais antigo vem dos arquivos anuais de cotações da B3, baixados manualmente pelo usuário: a página da B3 proíbe a coleta automatizada. Esses arquivos não são ajustados por proventos e desdobramentos.

### Arquivo anual de cotações da B3 (COTAHIST)

**Q-48 decidida em 2026-12-08:** entra na fase 4, pela ferramenta `price_history_import`. Leiaute conferido em 2026-12-08 no documento oficial *Layout do arquivo — Cotações históricas, COTAHIST.AAAA.TXT*, revisão 02, de 05/10/2020.

- **Arquivo:** `COTAHIST.AAAA.TXT`, um por ano. A plataforma aceita o texto ou o `.ZIP` que o contém. O usuário baixa o arquivo à mão; a plataforma nunca o busca.
- **Registros:** 245 posições cada. `00` cabeçalho, `01` cotação de um papel num dia, `99` trailer.
- **Cabeçalho e trailer:** tipo (1–2), nome fixo `COTAHIST.AAAA` (3–15), origem `BOVESPA` (16–23), data de geração `AAAAMMDD` (24–31). O trailer traz ainda o total de registros, incluindo cabeçalho e trailer (32–42).

| Campo do registro `01` | Posições | Formato | Uso |
|---|---|---|---|
| `TIPREG` | 1–2 | `01` | Tipo |
| Data do pregão | 3–10 | `AAAAMMDD` | Data da cotação |
| `CODBDI` | 11–12 | Texto | Não usado |
| `CODNEG` | 13–24 | Texto | Comparado com `symbol` do ativo |
| `TPMERC` | 25–27 | Número | Só `010` (à vista) |
| `PREULT` | 109–121 | 11 inteiros e 2 decimais implícitos | Preço de fechamento |
| `FATCOT` | 211–217 | Número | `1` cotação unitária, `1000` por lote de mil |
| `CODISI` | 231–242 | Texto | Guardado na auditoria |

- **Preço gravado:** `PREULT ÷ FATCOT`, em reais, fonte `b3_cotahist`.
- **Sem ajuste:** os preços não são ajustados por proventos e desdobramentos. Os lançamentos também não, de modo que quantidade e preço de cada data são coerentes.
- **Só o que o usuário tem:** são gravadas apenas as cotações de ativos do catálogo dos tipos negociados na B3.

**Plano pago.** Remove o limite de ativos e dá histórico longo. A [ADR 0013](../adr/0013-fontes-gratuitas-primeiro.md) registra que a decisão de pagar fica para quando o limite incomodar.

**Reserva (Q-47 decidido):** não usamos fonte não oficial (como Yahoo Finance `.SA`). Quando a brapi falhar ou atingir o orçamento, o ativo fica sinalizado em `data_quality_get` e aceita cotação manual via `price_record`.

### Proventos e eventos societários

A fonte principal é o **extrato de movimentação da B3**, que traz o que o usuário efetivamente recebeu, com data e valor. Ele entra pela importação, não pela busca de mercado.

A brapi tem dados de proventos e eventos, mas a disponibilidade no plano gratuito não foi confirmada. Fica como complemento, para avisar de um desdobramento antes de a movimentação ser importada.

### Criptoativos: CoinGecko

- **Dado:** preço em dólar e em real, por dia.
- **Plano gratuito:** 10.000 chamadas por mês, 100 por minuto, 1 ano de histórico, com chave gratuita e exigência de atribuição.
- **Identificação:** cada ativo usa o identificador próprio da CoinGecko, guardado no cadastro do ativo em `identifiers.coingecko_id`. O símbolo não basta, porque há símbolos repetidos. Sem o identificador, o ativo fica sem cotação, e `price_refresh` devolve um aviso com o nome dele.
- **Códigos conhecidos:** o ativo novo que um importador propõe recebe o identificador por uma tabela fechada de códigos que, numa corretora, não deixam dúvida. Conferida na CoinGecko em 2026-12-10:

  | Código | `coingecko_id` | Código | `coingecko_id` |
  |---|---|---|---|
  | BTC | `bitcoin` | LTC | `litecoin` |
  | ETH | `ethereum` | DOT | `polkadot` |
  | SOL | `solana` | LINK | `chainlink` |
  | USDC | `usd-coin` | AVAX | `avalanche-2` |
  | USDT | `tether` | BCH | `bitcoin-cash` |
  | DAI | `dai` | XLM | `stellar` |
  | XRP | `ripple` | ATOM | `cosmos` |
  | ADA | `cardano` | UNI | `uniswap` |
  | DOGE | `dogecoin` | BNB | `binancecoin` |
  | POL | `polygon-ecosystem-token` | | |

  Fora da tabela, o lote recebe o aviso `missing_coingecko_id`, e a IA confere o identificador com a pessoa ([importacao.md](importacao.md#avisos)). Um código entra na tabela com a conferência e a data, nunca por dedução. A tabela não muda ativo já cadastrado.
- **Frequência:** diária, inclusive fins de semana.
- **Atribuição:** o dashboard indica a fonte dos preços de cripto.

### Ativos no exterior

**Fonte escolhida na fase 1 (Q-41):** **Twelve Data** (800 créditos/dia, 8/min no plano gratuito, uso não comercial), escolhida pela maior folga gratuita para `stock_foreign`, `etf_foreign` e `reit`. Alternativas documentadas permanecem atrás da porta `MarketData` caso o limite mude no futuro:

| Fonte | Plano gratuito | Observação |
|---|---|---|
| **Twelve Data (adotada)** | 800 créditos por dia, 8 por minuto, uso não comercial | Fonte padrão da fase 1 |
| Alpha Vantage | 25 pedidos por dia | Alternativa documentada |
| Finnhub | 60 chamadas por minuto | Alternativa documentada |

### Índices de bolsa

O Ibovespa e um índice de ações dos Estados Unidos são usados só como referência de rentabilidade.

**Q-42 decidida em 2026-12-08:**

| Código em `index_value` | Fonte | Dado |
|---|---|---|
| `IBOV` | brapi, código `^BVSP` | Nível de fechamento do índice |
| `US_EQUITY` | Twelve Data, ETF `IVV` | Fechamento do ETF em dólar, usado como aproximação do S&P 500 |

- **Verificado em 2026-12-08:** a brapi oferece `^BVSP` no plano gratuito, com chave e histórico de 3 meses; o plano gratuito da Twelve Data não indica cobertura de índices, mas cobre ações e ETFs dos EUA. Por isso o índice dos EUA vem de um ETF que o replica, com a taxa de administração embutida.
- **Histórico:** começa na primeira coleta, limitado pelo histórico de cada plano. Um período anterior fica com a referência indisponível, e a ferramenta diz isso.

## Calendário

Renda fixa conta dias úteis. A plataforma gera os feriados nacionais brasileiros de forma determinística (fixos + móveis via algoritmo da Páscoa + Dia da Consciência Negra a partir de 2024), persiste na tabela `holiday` e permite atualização anual via fonte pública (`https://brasilapi.com.br/api/feriados/v1/{ano}`).

## Saldos em blockchain (fase 8)

Para a carteira de autocustódia, o saldo de cada token é lido da rede pelo endereço público.

Redes lidas: `ethereum`, `arbitrum`, `optimism`, `base`, `polygon`, `bnb`, `bitcoin` e `solana`.

| Família | Provedor | Plano gratuito, verificado em 2026-12-10 | Segredo |
|---|---|---|---|
| EVM e Solana | [Alchemy](https://www.alchemy.com/pricing), pelo JSON-RPC padrão de cada rede | 30 milhões de unidades de cálculo (CU) por mês, 300 CU por segundo; `eth_getBalance` custa 20 CU e `eth_call`, 26 CU | `alchemy` |
| Bitcoin | [mempool.space](https://mempool.space/docs/api/rest), `GET /api/address/{endereço}` | Sem chave. Não publica limite; o excesso recebe HTTP 429 | Nenhum |

- **Por que não o Etherscan:** o plano gratuito deixou de cobrir Base, BNB Chain e Optimism ([redes cobertas](https://docs.etherscan.io/supported-chains)), e a Arbitrum divide uma cota só entre todos os usuários gratuitos.
- **Fonte trocável:** os leitores usam o protocolo padrão de cada família. A configuração troca a URL de uma rede por outra sem chave, como um nó público. Detalhes em [fase 8, seção 2.3](../roadmap/especificacoes/fase-8-conexoes-automaticas.md#23-leitura).

- **O que é lido:** saldo da moeda nativa e dos tokens, por rede cadastrada.
- **Para que serve:** conferência. O saldo lido é comparado com a posição calculada pelos lançamentos. Diferença gera o alerta `wallet_mismatch`.
- **O que não é feito:** interpretar automaticamente cada transação da rede como lançamento. Entradas e saídas são registradas pela IA, com o usuário, porque a natureza de uma transferência (compra, movimentação entre contas próprias, pagamento) não está na blockchain.
- **Segurança:** só o endereço público é usado. Nenhuma chave privada, nenhuma assinatura, nenhuma transação enviada.

## Rotina de atualização

`price_refresh` roda nos dias úteis depois do fechamento do mercado, e `crypto_price_refresh` todos os dias.

1. Lista os ativos com posição e os índices de referência.
2. Para cada fonte, pede o que falta desde a última data gravada.
3. Grava as cotações com fonte e data de coleta.
4. Registra o consumo do orçamento de cada fonte.
5. Lista o que não conseguiu obter, para a verificação de qualidade.

Uma falha numa fonte não interrompe as outras.

## Qualidade das cotações

| Verificação | Ação |
|---|---|
| Variação diária muito grande | A cotação é gravada com marca de suspeita e gera aviso. Pode ser um desdobramento não registrado |
| Cotação igual por muitos dias úteis | Aviso de possível ativo sem negociação ou fonte parada |
| Ativo sem cotação há mais dias que o prazo | Entra em `data_quality_get` e gera alerta |
| Fonte devolve erro de código inexistente | Aviso para revisar o cadastro do ativo |

Quando um desdobramento é registrado, as cotações anteriores **não** são alteradas. O ajuste é feito na leitura, pelo fator do evento, para que o dado bruto continue igual ao da fonte.

## Fases

| Fase | Fontes |
|---|---|
| 1 | Banco Central, Tesouro Transparente, CVM, brapi, CoinGecko, fonte do exterior, calendário |
| 2 | Proventos pelo extrato de movimentação da B3 |
| 8 | Provedor de blockchain |
