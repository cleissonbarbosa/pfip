# Relatório de Evidências TDD — Fase 4: Rentabilidade e proventos (PFIP)

**Data:** 2026-12-08  
**Especificação:** [fase-4-rentabilidade-e-proventos.md](fase-4-rentabilidade-e-proventos.md)  
**Branch ativa:** `main`  
**Runners:** Cargo / Rust (`rustc 1.100.0`, edition `2024`, MSRV `1.89`; cobertura `cargo +nightly llvm-cov`) + Gleam `1.19.2` (alvo JavaScript sobre Node `v20.19.6`, bundle `bun 1.2.21`).

---

## 1. Entregas da Fase 4

As entregas estão na árvore de trabalho, sobre o commit de conclusão da Fase 3. O registro no controle de versão espera o pedido do usuário.

| Estágio | Resumo | Evidência |
|---|---|---|
| `pfip-domain` | `performance.rs` (fronteira, fluxo do dia por recorte, TWR encadeado só com posições comparáveis, resultado dos ativos, MWR por bisseção em decimal, períodos padrão, rentabilidade real), `benchmark.rs` (CDI, IPCA, IPCA + taxa, Ibovespa, dólar e índice dos EUA em reais, com cobertura parcial declarada), `income.rs` (renda por mês, tipo, ativo e classe; bruto, líquido e retido; rendimento sobre custo e sobre valor; média de 12 meses; todos os meses da janela) e a decomposição da variação do patrimônio com identidade exata | `cargo test -p pfip-domain`: **89/89** (26 novos, conferidos à mão) |
| Migração `0005` | Visão `v_income` e índice `idx_ledger_entry_type_date`; nenhuma tabela nova, exportação lógica com 34 tabelas | `cargo test -p pfip-store`: **57/57** |
| `pfip-market` | Leitor do `COTAHIST.AAAA.TXT` (ou `.ZIP`) da B3, Ibovespa (`^BVSP` na brapi), índice dos EUA (`IVV` na Twelve Data), carga retroativa das séries do Banco Central desde o primeiro retrato e conversão das taxas do SGS de percentual para fração | `cargo test -p pfip-market`: **31/31** |
| `pfip-app` | 4 capacidades novas (57 no total): `performance_get`, `income_get`, `networth_change_get` (grupo `core`, leitura) e `price_history_import` (grupo `market`, escrita, refaz os retratos do período coberto) | `cargo test -p pfip-app`: **69/69** |
| `pfip-mcp` | Catálogo de 57 ferramentas no retrato `insta`; o prompt `monthly_close` cita as três leituras novas no passo 5 | `cargo test -p pfip-mcp`: **21/21** |
| `pfip-http` | 3 capacidades novas em `POST /api/v1/call/*` (39 no total), OpenAPI 3.1 atualizado, 3 fixtures novos (28 no total) | `cargo test -p pfip-http`: **25/25** |
| `web/` | Menu com 12 itens; telas **Rentabilidade** e **Proventos**; gráficos de várias linhas, barras empilhadas e cascata no `<pfip-chart>`, cada um com a tabela equivalente; modo discreto esconde valores absolutos e mantém percentuais | `gleam test`: **102/102** |

---

## 2. Tabela de Garantias Verificadas (451 Testes)

| # | O que é garantido | Suíte | Tipo | Resultado | Comando |
|---|---|---|---|---|---|
| 1 | Domínio sem `f64`/`f32`. Fase 4: TWR é o encadeamento dos passos diários; posição sem valor numa ponta sai do passo com aviso; MWR por bisseção com estados `ok`, `no_solution`, `no_unique_solution` e `not_enough_data`; referências com cobertura parcial nunca apresentadas como completas; rentabilidade real só com IPCA do período inteiro; renda por mês lista todos os meses da janela; a decomposição soma exatamente a variação | `pfip-domain` (`calculations_hand_checked`, `domain_coverage`, `domain_properties`, `phase1_calculations`, `phase3_calculations`, `phase4_calculations`) | unit + property | **PASS (89/89)** | `cargo test -p pfip-domain` |
| 2 | 4 importadores determinísticos, extração de texto e `IngestImporterAdapter` | `pfip-ingest` | unit + integration | **PASS (24/24)** | `cargo test -p pfip-ingest` |
| 3 | 57 capacidades com nível, toolset e exposição HTTP exatos; `performance_get` por período, recorte de classe e de conta; `income_get` com média de 12 meses e sinal de pouca confiança; `networth_change_get` indisponível sem os dois retratos; `price_history_import` grava cotações e refaz retratos, auditado e desfeito por `audit_undo` | `pfip-app` (`capabilities_tdd`, `phase1_capabilities_tdd`, `phase2_import_tdd`, `phase3_capabilities_tdd`, `phase4_capabilities_tdd`) | integration | **PASS (69/69)** | `cargo test -p pfip-app` |
| 4 | Migração `0005` do zero (0→5) e upgrade; `v_income` só com lançamentos válidos de renda; leituras de proventos e de retratos por intervalo | `pfip-store` (`ferrousdb_verification`, `store_integration`, `phase1_store_integration` a `phase4_store_integration`) | integration | **PASS (57/57)** | `cargo test -p pfip-store` |
| 5 | 7 provedores de mercado, orçamento mensal e isolamento de falhas; leitor do `COTAHIST` (registro de cotação, fator de cotação, `.ZIP`); taxas do SGS guardadas como fração | `pfip-market` | unit + mock HTTP | **PASS (31/31)** | `cargo test -p pfip-market` |
| 6 | Agendamento `America/Sao_Paulo`, catch-up, backfill, exclusão mútua e retry | `pfip-scheduler` | integration | **PASS (9/9)** | `cargo test -p pfip-scheduler` |
| 7 | Princípio 1 (57 capacidades == 57 ferramentas MCP == Fases 0–4 de `docs/ia/ferramentas.md`), snapshot `insta` do catálogo da fase 4 | `pfip-mcp` | compliance + E2E | **PASS (21/21)** | `cargo test -p pfip-mcp` |
| 8 | API HTTP com as 3 leituras da fase 4, `price_history_import` fora da API, OpenAPI 3.1 com 39 capacidades, 28 fixtures de contrato | `pfip-http` | integration + E2E | **PASS (25/25)** | `cargo test -p pfip-http` |
| 9 | CLI completa, incluindo migração até a versão 5 | `pfip-cli` | E2E + unit | **PASS (24/24)** | `cargo test -p pfip-cli` |
| 10 | Rotas `/performance?period=…` e `/income`, menu de 12 itens, decodificação dos 28 fixtures reais, simulações Lustre das 2 telas novas (ordem das seções, troca de período com respostas atrasadas descartadas, recarga por SSE, barras, tabelas e modo discreto) | `web/` (`gleam test`) | unit + contract + UI sim | **PASS (102/102)** | `cd web && gleam test` |

Total: **349** testes Rust + **102** testes Gleam = **451**.

---

## 3. Conferência à mão dos fixtures da Fase 4

Cenário sintético de `contract_fixtures_match_live_http_api`, de 2026-12-03 a 2026-12-07.

| Valor | Cálculo | Resultado |
|---|---|---|
| Rendimento de ABCD3 | 40,50 ÷ 3.325,00 (custo); 40,50 ÷ 3.799,50 (valor) | **1,22% / 1,07%** |
| Rendimento de XPTO11 | 40,00 ÷ 5.100,00 (custo); 40,00 ÷ 5.420,00 (valor) | **0,78% / 0,74%** |
| Imposto retido | 85,00 − 80,50 | **4,50** |
| Média mensal de 12 meses | 80,50 ÷ 12 | **6,71** (pouca confiança: histórico menor que 12 meses) |
| Identidade da decomposição | −15,00 + 18.052,90 + 0 + 0 + 0 = 36.689,50 − 18.651,60 | **18.037,90 = 18.037,90** |
| Variação sobre o patrimônio inicial | 18.037,90 ÷ 18.651,60 | **96,71%** (aviso `partial_valuation`: posição sem valor no retrato de partida) |
| CDI no período | 2 dias úteis a 0,04%: 1,0004² − 1 = 0,080016% | **0,08%** |
| Diferença para as referências | TWR 0,59 − CDI 0,08; 0,59 − Ibovespa 1,50 | **+0,51 p.p. / −0,91 p.p.** |
| Unidade do SGS | 0,043739% ao dia ÷ 100; IPCA 0,56% ÷ 100; meta Selic 15,00% ÷ 100 | **0,00043739 / 0,0056 / 0,15** |

Também conferido no app real, num ambiente de demonstração isolado, depois da correção do SGS: no ano, carteira +8,64%, CDI +10,82% e IPCA +3,07% (parcial, porque o IPCA de dezembro ainda não saiu; por isso sem rentabilidade real). Proventos lista os 13 meses da janela, com zero nos meses sem provento, e a tabela equivalente bate com as barras.

---

## 4. Defeitos encontrados na conferência visual

1. **Unidade das taxas do Banco Central (defeito da Fase 1).** O SGS publica CDI, Selic, IPCA, IGP-M e meta Selic em percentual (`0.043739` = 0,043739% ao dia), e o coletor gravava o número cru. O domínio compõe `1 + valor`, como fração. Na demonstração, o CDI do ano aparecia com +195%. O mesmo erro afetaria a avaliação pela curva de títulos atrelados ao CDI e ao IPCA. O parser agora divide por 100, com teste conferido à mão, e a unidade está documentada em [dados-de-mercado.md](../../integracoes/dados-de-mercado.md) e [banco-de-dados.md](../../arquitetura/banco-de-dados.md). Linhas já gravadas em percentual num banco que coletou dados reais não são corrigidas sozinhas, porque a coleta só continua depois do último valor. A correção desse banco depende de decisão do usuário (seção 7).
2. **Meses sem provento omitidos.** A série mensal pulava meses vazios, e o gráfico escondia as lacunas. O domínio agora lista todos os meses da janela; a especificação e [calculos.md](../../dominio/calculos.md) dizem isso.
3. **Marcas dos eixos.** As marcas não eram redondas, e um eixo misturava unidades ("R$ 507 mil" e "R$ 1.0 mi"). Agora são valores redondos (1, 2, 2,5 ou 5 × 10ⁿ), com uma só unidade e um só número de casas por eixo.
4. **Pontos das linhas espaçados por posição.** Onze meses sem retrato ocupavam a mesma largura que um dia. Agora cada ponto fica na sua data; a lacuna aparece como trecho reto, e o aviso `snapshot_gaps` a explica.
5. **Cartões de indicador.** Valores de seis dígitos estouravam a largura; a grade passou a ter mínimo de 15rem por cartão.
6. **Rentabilidade real vazia sem explicação.** O cartão mostrava só "—"; agora diz que ela é calculada quando o IPCA publicado cobre o período inteiro.

---

## 5. Cobertura e Verificações Estáticas

- **`cargo +nightly llvm-cov --workspace --summary-only`:** **82,73% linhas** (`28.194 / 34.078`, meta `>= 80%` atingida) e **79,68% regiões** (`28.003 / 35.145`).
- **`cargo fmt --all -- --check` & `cd web && gleam format --check`:** **PASS**.
- **`cargo clippy --workspace --all-targets -- -D warnings`:** **PASS** (uma asserção constante num teste da Fase 3 foi trocada por uma verificação real da migração aplicada).
- **Bundle estático (`web/priv/static/`):** `index.html` (346 B), `pfip.css` (54 KiB), `pfip_web.mjs` (493 KiB, `node --check` OK).
- **`cargo audit`:** **PASS** (0 vulnerabilidades em 379 dependências).
- **`make check-docs`:** **PASS** (`Links quebrados: 0 | Segredos/CPF: 0`).

---

## 6. FerrousDB na Fase 4

Nenhuma limitação nova. A visão `v_income` e o índice por tipo e data funcionam no `ferrous_db` 0.1.0, do zero e no upgrade.

---

## 7. Observações e pendências

- **Critérios de saída de [fases.md](../fases.md):** rentabilidade de uma conta num período conferida à mão, proventos de um mês iguais ao extrato e período anterior ao histórico completo com o aviso. Precisam ser demonstrados com o banco real.
- **Taxas do SGS já gravadas em percentual:** um banco que já coletou dados reais guarda linhas `bcb_sgs` em percentual, e os retratos avaliados com elas ficaram errados na renda fixa atrelada ao CDI e ao IPCA. Corrigir exige apagar essas linhas de mercado (dado externo, coletável de novo), coletar de novo e refazer os retratos do período. Decisão do usuário.
- **Q-64 (nova):** na carteira de demonstração, os valores declarados em 2026-12-07 (vindos da Fase 0) não batem com as cotações sintéticas da Fase 1. Pela ordem de preferência de [classes-de-ativos.md](../../dominio/classes-de-ativos.md), o declarado vale só no próprio dia, e a TWR ganha um degrau em 07/12 que se desfaz em 08/12. O cálculo segue a regra; a dúvida sobre a regra para extratos importados está em [questoes-em-aberto.md](../questoes-em-aberto.md).
- **Gráficos em SVG próprio:** [frontend.md](../../arquitetura/frontend.md) e a [ADR 0014](../../adr/0014-graficos-por-componente-javascript.md) preveem o ECharts, mas o `<pfip-chart>` desenha em SVG próprio desde a Fase 1. A divergência é anterior a esta fase; registrar a escolha pede uma ADR nova.
- **Referência por classe:** a política do usuário segue a ideia da ARCA. Comparar a classe de FIIs com o IFIX é um próximo passo possível.
- **Q-24 e Q-80:** continuam em [questoes-em-aberto.md](../questoes-em-aberto.md) até o usuário confirmar.
