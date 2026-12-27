# Relatório de Evidências TDD — Fase 7: Impostos (PFIP)

**Data:** 2026-12-10  
**Especificação:** [fase-7-impostos.md](fase-7-impostos.md)  
**Branch ativa:** `main`  
**Runners:** Cargo / Rust (`rustc 1.100.0`, edition `2024`, MSRV `1.89`; cobertura `cargo +nightly llvm-cov`) + Gleam `1.19.2` (alvo JavaScript sobre Node `v20.19.6`, bundle `bun 1.2.21`).

---

## 1. Entregas da Fase 7

As entregas estão na árvore de trabalho, sobre o commit `52cc5d4`. O registro no controle de versão espera o pedido do usuário. A mesma pasta tem, sem registro, o trabalho do [aplicativo desktop](fase-1-aplicativo-desktop.md), feito em paralelo por outra sessão.

| Estágio | Resumo | Evidência |
|---|---|---|
| `pfip-tax` (crate novo) | Quatro conjuntos de regras com vigência e fontes (`br-2024-01`, `br-2026-01`, `br-2026-03`, `br-2026-07`); apuração mensal por categoria, com isenção de ações, prejuízo por categoria, IRRF registrado e esperado e frações de centavo desprezadas; DARFs com mínimo de R$ 10,00, vencimento pelo calendário e pagamentos; criptoativos em custódia brasileira; exterior anual; proventos e conferência das retenções; estimativa de venda; relatório anual nos blocos da declaração; motivos de "a conferir". `#![deny(clippy::float_arithmetic)]` | `cargo test -p pfip-tax`: **70/70** |
| `pfip-domain` | Casamento do day trade no reprocessamento das posições, com um só preço médio; alerta `darf_due`; imposto no rebalanceamento (`apply_rebalance_tax`, `split_class_sale`) | `cargo test -p pfip-domain`: **175/175** |
| Migração `0009` | Tabelas `tax_payment`, `tax_carryforward` (um vivo por categoria) e `tax_assessment`; `darf_due` em `alert.kind`, com o índice único recriado (FDB-18); rotinas `tax_month_assess` e `darf_due_reminder` | `cargo test -p pfip-store`: **77/77** |
| `pfip-app` | 7 capacidades novas (81 no total, 53 por HTTP): `tax_month_get`, `tax_darf_list`, `tax_payment_record`, `tax_carryforward_set`, `tax_estimate`, `tax_year_get`, `tax_rules_get`; `tax_assessment` refeita em todo reprocessamento; reconciliação do alerta de DARF na mesma transação do pagamento, do saldo inicial e do desfazer; `rebalance_simulate` com imposto estimado; `overview_get.pending.darfs_due`; erro `rules_unavailable` | `cargo test -p pfip-app`: **115/115** |
| `pfip-scheduler` | Rotinas `tax_month_assess` (`monthly 5 08:00`) e `darf_due_reminder` (`daily 09:00`) | `cargo test -p pfip-scheduler`: **19/19** |
| `pfip-mcp` | Catálogo de 81 ferramentas no retrato `insta` da fase 7; prompts `tax_month` e `tax_year`; passo de imposto no `monthly_close` | `cargo test -p pfip-mcp`: **25/25** |
| `pfip-http` | 3 leituras novas na API, OpenAPI atualizado, área SSE `tax`, 3 fixtures novos (42 no total) e `rebalance_simulate.json` e `routine_list.json` regerados | `cargo test -p pfip-http`: **25/25** |
| Carteira de demonstração | Em 2026: venda de ações acima de R$ 20.000,00 que compensa prejuízo de 2025, um day trade, IRRF levado de março a julho, DARF de julho pago, venda de criptoativos acima de R$ 35.000,00 com DARF 1897 a pagar | `pfip dev seed` num `PFIP_HOME` isolado (seção 3) |
| `web/` | Tela Impostos (`/tax`, `src/page/tax.gleam`) com mês, DARFs, prejuízos a compensar e ano, "a conferir", modo discreto e o aviso de `rules_unavailable`; rota `Tax(month, year)`; menu com 16 itens; `darf_due` em Alertas com o link para o mês do DARF; imposto estimado por classe em Alocação; nomes das rotinas novas em Sistema; bundle refeito | `gleam test`: **153/153** |

---

## 2. Tabela de Garantias Verificadas

| # | O que é garantido | Suíte | Tipo | Resultado | Comando |
|---|---|---|---|---|---|
| 1 | Conjuntos de regras e a troca de cada um; mês antes de 2024 recusado; isenção de ações abaixo, igual e acima de R$ 20.000,00; ganho isento que não consome prejuízo e prejuízo em mês isento; ETF e BDR sem isenção na mesma categoria; prejuízo compensado em parte e por inteiro; categorias que não se compensam; FII e Fiagro a 20%; fração de centavo desprezada; IRRF que abate, sobra que passa de mês e para em dezembro, esperado abaixo e acima de R$ 1,00; DARF abaixo do mínimo que acumula, vencimento com feriado e em dezembro, pagamento parcial e total; criptoativos abaixo e acima de R$ 35.000,00, códigos 4600 e 1897; exterior com variação cambial, perda levada ao ano seguinte e imposto pago fora; JCP a 15% e a 17,5%; dividendo acima de R$ 50.000,00; saldo inicial e a troca dele; estimativa que perde a isenção, que usa prejuízo e de renda fixa em cada faixa; Bens e Direitos; reapurar dá o mesmo resultado, o saldo de prejuízo nunca fica negativo e a venda de quantidade zero estima zero (propriedades) | `pfip-tax` (`phase7_rules`, `phase7_monthly`, `phase7_estimate`, `phase7_year`, `phase7_tax_properties`) | unit + property | **PASS (70/70)** | `cargo test -p pfip-tax` |
| 2 | Day trade puro, com posição anterior (o exemplo da seção 2.3 da especificação), compra que sobra, venda que sobra, lançamento dividido e duas instituições no mesmo dia; sem compra e venda no mesmo dia, as posições e custos de antes; `darf_due` aberto, urgente a 7 dias, resolvido e reaberto; imposto no rebalanceamento conferido à mão (seção 3) | `pfip-domain` (`phase7_day_trade`, `phase7_darf_alert`, `phase7_rebalance_tax` e as anteriores) | unit + property | **PASS (175/175)** | `cargo test -p pfip-domain` |
| 3 | 81 capacidades, 53 por HTTP; regras desde 2024 e recusa antes; apuração do mês, DARF, pagamento, saldo inicial, desfazer, perfis e o ciclo do alerta; estimativa, relatório anual, rebalanceamento e isolamento do `scenario`; simulação do pagamento; recusas de período, código, valor, multa, juros, documento, categoria, ano, data e quantidade; desfazer duas vezes e desfazer um saldo já substituído recusados; desfazer o saldo novo devolve o anterior (733,75, 718,75 e 733,75 de novo) | `pfip-app` (`phase7_capabilities_tdd`, `phase7_tax_refusals_tdd` e as anteriores) | integration | **PASS (115/115)** | `cargo test -p pfip-app` |
| 4 | Migração `0009` com o índice único de `alert` preservado (FDB-18); pagamento gravado, anulado e reaberto; um saldo inicial vivo por categoria; troca de `tax_assessment` e exportação lógica das 42 tabelas | `pfip-store` (`phase7_store_integration` e as anteriores) | integration | **PASS (77/77)** | `cargo test -p pfip-store` |
| 5 | Princípio 1 (81 capacidades == 81 ferramentas MCP == fases 0 a 7 de `docs/ia/ferramentas.md`), retrato `insta` do catálogo da fase 7; 8 prompts; `tax_month` e `tax_year` com os passos em ordem e os avisos; `monthly_close` verifica o imposto antes do relatório | `pfip-mcp` | compliance + E2E | **PASS (25/25)** | `cargo test -p pfip-mcp` |
| 6 | API HTTP com as 3 leituras novas, OpenAPI e 42 fixtures de contrato; `rebalance_simulate` com o imposto estimado | `pfip-http` | integration + E2E | **PASS (25/25)** | `cargo test -p pfip-http` |
| 7 | Agenda com as duas rotinas novas, dependências e despacho | `pfip-scheduler` | integration | **PASS (19/19)** | `cargo test -p pfip-scheduler` |
| 8 | Importadores, mercado e Telegram, sem mudança nesta fase | `pfip-ingest`, `pfip-market`, `pfip-notify` | unit + integration | **PASS (60/60, 32/32, 25/25)** | `cargo test -p <crate>` |
| 9 | Linha de comando, incluindo a semente da carteira de demonstração com os casos de imposto | `pfip-cli` | E2E + unit | **32/36** (seção 5) | `cargo test -p pfip-cli` |
| 10 | Decodificação dos 3 fixtures novos, do rebalanceamento com imposto (e da estimativa parcial) e do alerta `darf_due`; seletores de exposição contra o retrato da fase 7; rota `/tax` com mês e ano validados; menu de 16 itens com Impostos ativo; tela Impostos com as seções em ordem e os valores do fixture, modo discreto, DARF vencido, `rules_unavailable` sem texto repetido, mês padrão vindo da plataforma, seletores no endereço, resposta atrasada descartada e recarga pelo SSE; link do alerta de DARF; imposto no rebalanceamento | `web/` (`api_decoding_test`, `route_test`, `ui_components_test`, `pages_simulation_test`) | unit + contract + UI sim | **PASS (153/153)** | `cd web && gleam test` |

Total Rust: **655** de **659** passando; as 4 falhas são da seção 5.

---

## 3. Conferência à mão

| Caso | Cálculo | Resultado |
|---|---|---|
| Rebalanceamento com imposto: 6.000 e 4.000, alvo 50/50, imposto de 150 na venda da primeira classe | Venda de 1.000; compra de 1.000 − 150; depois 5.000 e 4.850 sobre 9.850 | Compra **850,00**; **50,76%** e **49,24%**; desvio total **1,52** p.p. |
| Três classes, imposto de 10,005 e 20,005 | Total 30,01; classes 10,00 e 20,01, os centavos distribuídos para a soma fechar | Compra **2.969,99** |
| Fixture `rebalance_simulate`: FII de 2.166,58 vendidos de 108,40 com custo 102,00 | 2.166,58 ÷ 108,40 × 6,40 = 127,92; × 20% | **25,58** |
| O mesmo, exterior: 9.216,58 vendidos de 12.470,00 com custo 11.000,00 | 9.216,58 − 0,7391 × 11.000 = 1.086,48; × 15% | **162,97**; total **188,55**; compras 11.383,16 − 188,55 = **11.194,61** |
| Fixture `tax_month_get`, setembro: 20 cotas de FII a 105,00, custo 102,00, IRRF de 0,11 | 20 × 3,00 = 60,00; × 20% = 12,00; − 0,11 | DARF **11,89**, pago |
| O mesmo, novembro: 10 cotas a 110,00 | 10 × 8,00 = 80,00; × 20% | DARF **16,00**, vence em **2026-12-30** (31 de dezembro não conta) |
| Carteira de demonstração, julho de 2026: ações acima de R$ 20.000,00 com prejuízo de 455,30 | 2.796,00 − 455,30 = 2.340,70; × 15% = 351,105, fração desprezada | **351,10** |
| O mesmo mês, day trade | 146,00 × 20% | **29,20**; DARF 351,10 + 29,20 − 1,09 − 1,46 − 0,11 (IRRF de março levado adiante) = **377,64**, pago |
| Carteira de demonstração, novembro de 2026: criptoativos com 41.850,00 vendidos | Ganho de 5.215,89 × 15% = 782,3837, fração desprezada | **782,38**, DARF 1897 a pagar, alerta `darf_due` aberto |

---

## 4. Ordem dos testes

- **Antes do código:** os casos de `pfip-tax` (regras, apuração mensal, estimativa, relatório anual e as propriedades), o casamento do day trade, o alerta `darf_due` e o imposto no rebalanceamento. O primeiro vermelho foi de compilação: as funções ainda não existiam. Depois de cada função escrita, os testes rodaram e passaram ou apontaram a correção.
- **Depois do código:** os testes das capacidades (`phase7_capabilities_tdd.rs`) e do armazenamento (`phase7_store_integration.rs`), escritos por outra sessão que trabalhou na mesma pasta; as recusas de entrada (`phase7_tax_refusals_tdd.rs`), escritas na verificação porque a cobertura de `capabilities/tax.rs` ficou em 70%; e as atualizações dos testes de MCP e HTTP (contagens, retratos e fixtures), dos prompts e da tela. Passaram contra o código sem mudá-lo, salvo o que a seção 5 lista. Cobrem o comportamento pedido, mas não nasceram antes dele.

---

## 5. Defeitos encontrados na verificação

1. **Ferramenta fora do catálogo.** `docs/ia/ferramentas.md` listava 6 ferramentas de imposto e o registro tem 7: faltava `tax_carryforward_set`. Acrescentada, com o detalhe de `tax_month_get`, `tax_payment_record`, `tax_carryforward_set` e `tax_estimate`.
2. **Prompts sem teste.** `tax_month` e `tax_year` foram escritos sem teste. Ganharam um teste cada, com os passos em ordem, os avisos e a recusa sem argumento, e outro para o passo de imposto do `monthly_close`.
3. **Clippy.** `&[dismissed.clone()]` em `phase7_darf_alert.rs`, trocado por `std::slice::from_ref`.
4. **Fixtures do rebalanceamento.** A simulação passou a estimar imposto e a encolher as compras, como pede a especificação. O fixture e o teste da fase 3 foram atualizados para o comportamento novo.
5. **Precisão guardada nas tabelas derivadas.** `tax_assessment.result` grava até 27 casas num ganho de criptoativos, e [calculos.md](../../dominio/calculos.md#convenções-numéricas) fala em até 8. O mesmo já acontece em `holding.avg_price` e nos retratos, antes desta fase. Fica registrado, sem mudança.
6. **Testes da linha de comando presos ao serviço.** Com um serviço PFIP no ar em `127.0.0.1:7341`, 4 testes de restauração falham: a restauração recusa operar com o serviço rodando antes de olhar o arquivo, e os testes usam a porta padrão. Não é efeito desta fase; os testes passam com a porta livre. **Corrigido em 2026-12-26:** os comandos reconhecem o serviço pelo bloqueio no próprio diretório, e não mais por quem responde na porta. Ver [Um serviço por diretório](../../arquitetura/operacao.md#um-serviço-por-diretório).
7. **Teste de registro instável.** `tracing_logs_never_leak_financial_values` falhou em 2 de 4 rodadas da suíte completa, com a máquina carregada, e passou nas 9 rodadas do arquivo sozinho. A asserção que falha é a da presença da linha `capability=valuation_record`, não a de vazamento: o cache de interesse dos pontos de `tracing` é global, e um teste paralelo que passa pelo mesmo ponto sem assinante pode desligá-lo. O teste é das fases anteriores; fica registrado, sem mudança.
8. **Testes do dashboard desatualizados.** Antes da tela, `gleam test` tinha 2 falhas: o fixture do rebalanceamento passou a trazer imposto, e o retrato do catálogo que os seletores de exposição liam passou da fase 6 para a fase 7. Os dois testes foram atualizados.
9. **Texto repetido no erro `rules_unavailable`.** Na conferência no navegador, a tela mostrava "a apuração começa em 01/01/2024. A apuração é feita a partir de 01/01/2024.", porque o painel junta a mensagem e a dica, e as duas traziam a data. A dica passou a dizer só o que fazer com os períodos anteriores, e a tela mostra o nome da ferramenta sem crases.

---

## 6. Cobertura e Verificações Estáticas

- **`cargo +nightly llvm-cov --workspace --summary-only --ignore-run-fail`:** **84,04% linhas** (`41.362 / 49.217`, meta `>= 80%` atingida) e **81,02% regiões** (`41.279 / 50.948`), com os testes da seção 5 falhando. Arquivos novos de `pfip-tax`: `rules.rs` 100%, `monthly.rs` 96,01%, `review.rs` 95,45%, `annual.rs` 94,86%, `income.rs` 90,81%, `output.rs` 90,68%, `foreign.rs` 88,03%, `darf.rs` 86,67%, `category.rs` 85,25%, `estimate.rs` 85,12%, `context.rs` 71,43% e `period.rs` 69,44%. Na aplicação, `alerts.rs` 89,15%, `allocation.rs` 85,18% e `capabilities/tax.rs` **86,42%**; este estava em 70,25% antes de `phase7_tax_refusals_tdd.rs`, que cobre as recusas de entrada que faltavam.
- **`cargo fmt --all -- --check` & `cd web && gleam format --check`:** **PASS**.
- **`cargo clippy --workspace --all-targets -- -D warnings`:** **PASS**, depois da correção 3 da seção 5. `pfip-tax` nega aritmética de ponto flutuante.
- **`cargo audit`:** **PASS** (0 vulnerabilidades em 381 dependências). Os 3 avisos de versão retirada (`serde`, `serde_core` e `serde_derive` 1.0.229) já existiam antes desta fase.
- **`make check-docs`:** **PASS** (`Links quebrados: 0 | Segredos/CPF: 0`).
- **`make web-build`:** **PASS** (bundle de 0,65 MB, `node --check` sem erro).
- **Conferência no navegador:** o serviço rodou com a carteira de demonstração num `PFIP_HOME` isolado, na porta 7391. A tela Impostos mostrou julho de 2026 com 351,10 e 29,20 e o DARF de 377,64 pago, novembro com 782,38 em criptoativos e o DARF 1897 a pagar. O modo discreto escondeu os valores e manteve as alíquotas, e dezembro de 2023 mostrou o aviso de `rules_unavailable` (defeito 9 da seção 5). Em Alertas, o `darf_due` aparece como "DARF a pagar", com o link para `/tax?month=2026-11`. O console ficou sem erros.

---

## 7. FerrousDB na Fase 7

Nenhuma limitação nova. A migração `0009` muda `alert.kind` com `MODIFY COLUMN` e recria o índice único `idx_alert_live_group` logo depois, pelo contorno já registrado de FDB-18 ([#9](https://github.com/cleissonbarbosa/FerrousDB/issues/9)), com teste em `phase7_store_integration.rs`.

---

## 8. Observações e pendências

- **Critérios de saída de [fases.md](../fases.md):** a apuração de um mês com vendas conferida com um cálculo independente, o relatório de um ano comparado com os informes de rendimentos e os itens não verificados resolvidos ou marcados "a conferir". Precisam ser demonstrados pelo usuário com o banco real.
- **Questões que continuam abertas:** Q-70 (dividendos de BDR), Q-76 (contas de negociação por saldo), Q-77 (regras de cada ano novo) e Q-81 (aluguel de ações). O resultado afetado sai "a conferir".
- **Regras conferidas até 2026.** Em 2027, a apuração usa o último conjunto com `rules_not_reverified`, até as regras do ano serem conferidas.
- **Escritas só pela IA.** Registrar um pagamento ou um saldo inicial não tem botão no dashboard nesta fase.
