# Relatório de Evidências TDD — Fase 6: Risco e projeções (PFIP)

**Data:** 2026-12-09  
**Especificação:** [fase-6-risco-e-projecoes.md](fase-6-risco-e-projecoes.md)  
**Branch ativa:** `main`  
**Runners:** Cargo / Rust (`rustc 1.100.0`, edition `2024`, MSRV `1.89`; cobertura `cargo +nightly llvm-cov`) + Gleam `1.19.2` (alvo JavaScript sobre Node `v20.19.6`, bundle `bun 1.2.21`).

---

## 1. Entregas da Fase 6

As entregas estão na árvore de trabalho, sobre o commit de conclusão da Fase 5 e a correção de fuso que veio depois dele. O registro no controle de versão espera o pedido do usuário.

| Estágio | Resumo | Evidência |
|---|---|---|
| `pfip-domain` | `risk.rs`: atributos de risco por tipo e ajuste por ativo, exposição nas oito dimensões, concentração, índice de concentração, FGC por grupo de emissor com teto global e regra com vigência, liquidez com reserva e calendário de vencimentos, estresse com choques compostos e aproximação de juros, medidas históricas, tetos da política e os quatro alertas de risco. `projection.rs`: projeção determinística, marcos e aporte necessário das metas, independência financeira. `simulation.rs`: gerador com semente, normal, percentis e simulação por sorteio | `cargo test -p pfip-domain`: **146/146** (28 novos, conferidos à mão) |
| Migração `0007` | Tabelas `goal`, `stress_scenario` (com os cinco exemplos vazios) e `scenario`; coluna `asset.risk`; tipos e assuntos novos em `alert`; rotina `risk_check`; índices únicos recriados depois de cada `ALTER TABLE` (FDB-18) | `cargo test -p pfip-store`: **72/72** |
| Cenários (`pfip-store`) | Cópia do banco com `save_copy`, criptografada com a mesma chave e aberta à parte (FDB-19); descarte guardado por 30 dias; `with_fresh_read` para a autenticação (FDB-20) | Incluído em `pfip-store` |
| `pfip-app` | 13 capacidades novas (74 no total, 50 por HTTP): `exposure_get`, `concentration_get`, `liquidity_get`, `stress_test_run`, `stress_scenario_upsert`, `risk_history_get`, `goal_list`, `goal_upsert`, `projection_run`, `scenario_create`, `scenario_list`, `scenario_diff`, `scenario_discard`; parâmetro `scenario` nas capacidades que o aceitam; `asset_upsert.risk`; `overview_get.next_maturities`; rotina `risk_check`; código de erro `assumptions_missing` | `cargo test -p pfip-app`: **102/102** |
| `pfip-mcp` | Catálogo de 74 ferramentas no retrato `insta`; prompt `risk_review` | `cargo test -p pfip-mcp`: **22/22** |
| `pfip-http` | Capacidades novas na API, OpenAPI 3.1 atualizado, `assumptions_missing` como 422, 7 fixtures novos (39 no total) | `cargo test -p pfip-http`: **25/25** |
| `web/` | Menu com 15 itens em três grupos com título; tela **Risco** (exposição com seletores no endereço, concentração, FGC, liquidez, estresse, histórico, aviso único de cadastro incompleto); tela **Metas** (tabela de metas, gráfico de projeção com a faixa da simulação, chance de alcançar cada meta, premissas usadas); bloco **Próximos vencimentos** na Visão geral; alertas de risco com rótulo, filtro e link para Risco | `gleam test`: **137/137** |

---

## 2. Tabela de Garantias Verificadas (631 Testes)

| # | O que é garantido | Suíte | Tipo | Resultado | Comando |
|---|---|---|---|---|---|
| 1 | Fase 6: cada atributo da seção 2.1 tipo a tipo e o ajuste marcado; exposição que soma o total; cinco maiores e índice de concentração; FGC com grupo abaixo, igual e acima do limite, conglomerado e teto global; liquidez com vencimento no mês, vencido e sem data; estresse composto, juros num prefixado, título pela curva e piso em zero; volatilidade e maior queda numa série curta e as fronteiras de 60 retornos e 6 meses; projeção de 12 e 24 meses com aporte, crescimento do aporte e inflação; aporte necessário; independência financeira; gerador conferido contra a referência, normal com média 0 e variância 1 numa amostra grande, percentis pelo posto sem interpolação; aumentar o aporte nunca atrasa a data, mesma semente dá a mesma simulação e volatilidade zero dá a projeção determinística (propriedades) | `pfip-domain` (`phase6_risk`, `phase6_projection` e as suítes anteriores) | unit + property | **PASS (146/146)** | `cargo test -p pfip-domain` |
| 2 | 4 importadores determinísticos, extração de texto e `IngestImporterAdapter` | `pfip-ingest` | unit + integration | **PASS (24/24)** | `cargo test -p pfip-ingest` |
| 3 | 74 capacidades, 50 por HTTP; `scenario` só no esquema de quem o aceita; ajuste de risco muda a exposição e é desfeito; tetos com excesso igual e acima; vencimento na liquidez e na Visão geral; choques avulsos e exemplos vazios; projeção sem premissas recusada com `assumptions_missing`; data da meta, aporte necessário e folga conferidos à mão; pontos e faixas com `date`; escrita no cenário não chega ao principal; `scenario_diff` com a alocação por classe, o lançamento anulado, a política e as datas das metas conferidos à mão; perfil `unattended` não cria cenário; no máximo 5 abertos; descarte reaberto por `audit_undo` e apagado depois de 30 dias; `risk_check` cria e resolve o alerta de concentração e trata a reserva em meses sem fluxo de caixa | `pfip-app` (`phase6_capabilities_tdd` e as anteriores) | integration | **PASS (102/102)** | `cargo test -p pfip-app` |
| 4 | Migração `0007` do zero e no upgrade, com os índices únicos preservados; ida e volta de metas, cenários de estresse, cenários e `asset.risk`; cópia do cenário isolada e aberta com a chave principal; exportação lógica das tabelas novas; testes mínimos de FDB-18 (`MODIFY COLUMN`), FDB-19 e FDB-20 | `pfip-store` (`phase6_store_integration` e as anteriores) | integration | **PASS (72/72)** | `cargo test -p pfip-store` |
| 5 | 7 provedores de mercado, orçamento mensal e isolamento de falhas | `pfip-market` | unit + mock HTTP | **PASS (31/31)** | `cargo test -p pfip-market` |
| 6 | Cliente do Telegram contra servidor local, sem segredo em erro, `Debug` ou registro | `pfip-notify` | integration | **PASS (25/25)** | `cargo test -p pfip-notify` |
| 7 | Agenda, dependências e despacho das notificações | `pfip-scheduler` | integration | **PASS (19/19)** | `cargo test -p pfip-scheduler` |
| 8 | Princípio 1 (74 capacidades == 74 ferramentas MCP == fases 0 a 6 de `docs/ia/ferramentas.md`), retrato `insta` do catálogo da fase 6 | `pfip-mcp` | compliance + E2E | **PASS (22/22)** | `cargo test -p pfip-mcp` |
| 9 | API HTTP com as capacidades novas, OpenAPI e 39 fixtures de contrato | `pfip-http` | integration + E2E | **PASS (25/25)** | `cargo test -p pfip-http` |
| 10 | Linha de comando das fases anteriores | `pfip-cli` | E2E + unit | **PASS (28/28)** | `cargo test -p pfip-cli` |
| 11 | Rotas `/risk` (dimensão e recorte, valores desconhecidos voltam ao padrão) e `/goals`; menu com 15 itens em três grupos; decodificação dos 39 fixtures; seletores de Risco iguais aos valores aceitos por `exposure_get` no retrato do catálogo; simulações da tela Risco (seções, modo discreto, troca de dimensão com resposta atrasada descartada, SSE, aviso único de cadastro incompleto); da tela Metas (tabela, projeção, premissas, modo discreto, SSE, sem variabilidade volta à projeção sem simulação, sem premissas mostra o pedido); bloco de vencimentos na Visão geral; alertas de risco com rótulo e link para Risco | `web/` (`gleam test`) | unit + contract + UI sim | **PASS (137/137)** | `cd web && gleam test` |

Total: **494** testes Rust + **137** testes Gleam = **631**.

---

## 3. Conferência à mão

| Caso | Cálculo | Resultado |
|---|---|---|
| Taxa mensal de 6% ao ano | 1,06^(1/12) − 1 | **0,004867550565** |
| Projeção de 12 meses: 100.000, 6% real, aporte de 1.000 no fim de cada mês | 100.000 × 1,06 + 1.000 × (1,06 − 1) ÷ 0,004867550565 | **118.326,53** real; aportado 12.000,00; rendido 6.326,53 |
| A mesma, com inflação de 4% | 118.326,53 × 1,04 | **123.059,59** nominal |
| Aporte que cresce 10% ao ano, 24 meses | 12 × 1.000 + 12 × 1.100 | **25.200,00** aportado; **138.985,30** real |
| Cenário sem as ações: 10.000 investíveis viram 7.000 | 1.000 ÷ 7.000 e 6.000 ÷ 7.000; meta de 16.000 com 1.000 por mês: 10.000 + 6 × 1.000 e 7.000 + 9 × 1.000 | FIIs **14,29%**, renda fixa **85,71%**; meta em **08/06/2027** no principal e **08/09/2027** no cenário |
| FGC: cinco grupos, limite de 250.000 por grupo | 4 × 250.000 + 100.000 dentro do limite; teto global de 1.000.000 | **1.100.000,00** dentro dos limites; **100.000,00** acima do teto global; 50.000,00 acima do limite em cada um dos dois grupos de 300.000 |

---

## 4. Ordem dos testes

- **Antes do código:** os casos de domínio da seção 5 da especificação (atributos, exposição, concentração, FGC, liquidez, estresse, medidas históricas, projeção, simulação e as propriedades), as capacidades e os testes mínimos das limitações do FerrousDB.
- **Depois do código, com o teste escrito logo em seguida:** as telas do dashboard e os ajustes da conferência visual (seção 5).
- **Depois do código, achado pela cobertura:** a comparação de `scenario_diff` além das posições (alocação, lançamento anulado, política e datas das metas) não tinha teste. O teste veio na verificação e passou sem mudar o código. Os testes cobrem o comportamento pedido, mas não nasceram antes dele.

---

## 5. Defeitos encontrados na verificação

Conferido no app real, num ambiente de demonstração isolado (`PFIP_HOME` próprio, porta 7351), com a carteira fictícia. A política, as metas e um cenário de estresse foram gravados pela MCP, e `risk_check` criou dois alertas de concentração.

1. **Datas da projeção calculadas no frontend.** O gráfico precisaria somar meses a `as_of`. `projection_run` passou a devolver `date` em cada ponto e em cada faixa, e o frontend só formata.
2. **Aviso de cadastro incompleto repetido.** Cada seção de Risco repetia o mesmo aviso. Agora há um único aviso no alto da tela.
3. **Avisos de cada meta escondidos.** O aviso de uma meta, como a falta de fluxo de caixa para a independência financeira, não aparecia. Agora vem abaixo da tabela, com o nome da meta.
4. **Dica do gráfico fora da tela.** A dica com a faixa da simulação é mais larga que a largura fixa usada na conta e abria uma rolagem horizontal. A posição passou a usar a largura medida e a dica vira para a esquerda do cursor quando não cabe.
5. **Premissas apertadas.** A lista em colunas quebrava os rótulos. Virou a tabela Premissa, Valor e Origem.
6. **Cabeçalhos de linha centralizados.** `<th scope="row">` no corpo das tabelas ficava centralizado, em todas as telas que o usam. Agora alinha à esquerda.
7. **Data de vencimento alinhada à direita** sob um cabeçalho alinhado à esquerda, na Visão geral.
8. **Alertas de risco sem nome.** A tela Alertas mostrava `concentration_limit` cru, e o filtro de tipo não tinha os quatro tipos de risco. Ganharam rótulo e entraram no filtro.
9. **Dimensão errada.** O seletor **Tipo** pedia `dimension=kind`, e `exposure_get` só aceita `asset_kind`. Corrigido, com um teste que compara os seletores da tela com o esquema da ferramenta no retrato do catálogo.
10. **Documento divergente.** `ferramentas.md` dizia `total`, `value` e `curve_rate_sensitive`, e as saídas são `total_brl`, `value_brl` e `curve_rate_sensitive_brl`. Na especificação, as seções 2.10 e 2.11 estavam trocadas.

---

## 6. Cobertura e Verificações Estáticas

- **`cargo +nightly llvm-cov --workspace --summary-only`:** **83,31% linhas** (`35.162 / 42.206`, meta `>= 80%` atingida) e **80,20% regiões** (`35.039 / 43.688`). Arquivos novos: `simulation.rs` 97,83%, `projection.rs` 94,19%, `scenarios.rs` da aplicação 90,05%, `risk.rs` da aplicação 88,37%, `goals.rs` 87,63%, `risk.rs` do domínio 81,96% e `scenario.rs` do armazenamento 68,99%. Este último fica abaixo porque as falhas de disco (criar o diretório, copiar, apagar e listar), a trava envenenada e o `Debug` não rodam nos testes.
- **`cargo fmt --all -- --check` & `cd web && gleam format --check`:** **PASS**.
- **`cargo clippy --workspace --all-targets -- -D warnings`:** **PASS**, depois de duas correções: um empréstimo desnecessário em `goals.rs` e uma asserção sobre constante em `phase5_store_integration.rs`, agora `const { assert!(..) }`.
- **Bundle estático (`web/priv/static/`):** `index.html` (346 B), `pfip.css` (57 KiB), `pfip_web.mjs` (582 KiB, `node --check` OK).
- **`cargo audit`:** **PASS** (0 vulnerabilidades em 380 dependências, com a base de avisos local). Os 3 avisos de versão retirada (`serde`, `serde_core` e `serde_derive` 1.0.229) já existiam antes desta fase.
- **`make check-docs`:** **PASS** (`Links quebrados: 0 | Segredos/CPF: 0`).

---

## 7. FerrousDB na Fase 6

Três pontos, todos com issue pública, dados fictícios e contorno só dentro de `pfip-store`:

| Item | O que acontece | Contorno | Issue |
|---|---|---|---|
| FDB-18 (ampliado) | `ALTER TABLE ... MODIFY COLUMN` também limpa a flag `unique` de índices únicos já existentes, e não só `ADD COLUMN` | A migração `0007` recria os índices únicos depois de cada `ALTER TABLE` | Comentário em [#9](https://github.com/cleissonbarbosa/FerrousDB/issues/9) |
| FDB-19 | Uma ramificação não abre como conexão própria: `branch_switch` troca o arquivo ativo para todas as conexões | Cenários são cópias feitas com `save_copy` e abertas com `open_encrypted` | [#12](https://github.com/cleissonbarbosa/ferrousDB/issues/12) (`enhancement`) |
| FDB-20 | Uma leitura não vê a confirmação de outro processo enquanto outra leitura ou escrita do mesmo processo está em curso | A autenticação do MCP e do dashboard usa `with_fresh_read`, que lê dentro de uma transação de escrita desfeita, para um token revogado por `pfip token revoke` não continuar aceito | [#13](https://github.com/cleissonbarbosa/ferrousDB/issues/13) (`bug`) |

Os três estão na lista de [ferrousdb.md](../../arquitetura/ferrousdb.md), e cada contorno leva o comentário `FERROUSDB(FDB-nn)`.

---

## 8. Observações e pendências

- **Critérios de saída de [fases.md](../fases.md):** a primeira revisão de risco feita e gravada, ao menos uma meta com data projetada, e um cenário criado, comparado com o real e descartado. Precisam ser demonstrados pelo usuário com o banco real.
- **Choques dos cenários de exemplo:** os cinco entram vazios (Q-62). A revisão de risco pede os percentuais ao usuário; até lá, a tela Risco lista os cenários vazios com o pedido para a IA.
- **Reserva em meses de despesa sem fluxo de caixa:** `risk_check` não avalia a reserva e diz por quê; a tela mostra "Sem despesa para calcular".
- **Cenários como cópia:** enquanto valer o FDB-19, cada cenário ocupa o tamanho de uma cópia do banco, e as cópias não entram no backup diário.
