# Especificação — Fase 2: Importação

**Estado:** Concluída (2026-12-08; 346 testes passando, 81,78% cobertura de linhas — ver [fase-2-importacao.tdd.md](fase-2-importacao.tdd.md)).  
**Pré-requisito:** Fase 0 (125 testes) e Fase 1 (285 testes, 83,44% cobertura) concluídas.  
**Referências:** [fases.md](../fases.md), [integracoes/importacao.md](../../integracoes/importacao.md), [ia/ferramentas.md](../../ia/ferramentas.md), [ia/servidor-mcp.md](../../ia/servidor-mcp.md), [ia/fluxos-de-trabalho.md](../../ia/fluxos-de-trabalho.md), [arquitetura/banco-de-dados.md](../../arquitetura/banco-de-dados.md), [arquitetura/api-http.md](../../arquitetura/api-http.md), [arquitetura/seguranca.md](../../arquitetura/seguranca.md), [interface/dashboard.md](../../interface/dashboard.md), [interface/design/telas-e-fluxos.md](../../interface/design/telas-e-fluxos.md).

## 1. Objetivo e Escopo

Ao final da Fase 2, o usuário entrega planilhas, CSVs, PDFs ou imagens; a plataforma guarda o documento original criptografado dentro do banco, cria um **lote em conferência** (por importador determinístico ou por leitura da IA), executa a validação completa com conferência de posição, detecção de duplicatas e substituição segura de posições iniciais, e só grava os lançamentos no registro após confirmação explícita.

### Novos componentes da Fase 2

- **Novo crate `pfip-ingest`**:
  - Interface uniforme `Importer` (`name`, `recognize`, `parse`) sem descarte silencioso de linhas.
  - 4 importadores determinísticos: `b3_position`, `b3_trades`, `b3_movement` (`calamine` Excel `.xlsx`) e `coinbase_csv` (`csv`).
  - Motor determinístico de validação de lotes (`validate_import_batch`): 6 bloqueios (regras de lançamento, posição suficiente acumulada, conferência de posição declarada, ativo indefinido, conta incompatível, câmbio ausente), 6 avisos (duplicata provável por `fingerprint`/`external_id`, sobreposição de período, preço distante da cotação de mercado, lacuna de período, sem posição declarada, presença de `adjustment`), e verificação de substituição de `opening_position` (Q-55: quantidade exata ou `<= 1e-8` para cripto, custo `<= 0,05`).
  - Extrator de texto de documentos (UTF-8, CSV, XLSX) e normalizador de acentos em português para `search_text`.
- **Migração `migrations/0003_phase2_import_documents.sql`** (`CURRENT_SCHEMA_VERSION = 3`):
  - Tabelas `document`, `import_batch`, `import_entry`, `import_declared_position`.
  - `ALTER TABLE ledger_entry ADD COLUMN import_batch_id` / `document_id` e `ALTER TABLE valuation ADD COLUMN document_id` seguidos da recriação explícita dos índices únicos (`FERROUSDB(FDB-18)`).
  - Índices `FULLTEXT` sobre `document(filename)`, `document(text)`, `ledger_entry(notes)`, `asset(symbol)`, `asset(name)` com busca normalizada de acentos em português em `pfip-store`.
- **10 novas ferramentas MCP (total: 41 ferramentas)**:
  - `search_text` (L, Core, HTTP=true)
  - `document_register` (E, Import, HTTP=false)
  - `document_list` (L, Import, HTTP=true)
  - `import_run` (E, Import, HTTP=true)
  - `import_batch_create` (E, Import, HTTP=false)
  - `import_batch_add_entries` (E, Import, HTTP=false)
  - `import_batch_get` (L, Import, HTTP=true)
  - `import_batch_list` (L, Import, HTTP=true)
  - `import_batch_commit` (E, Import, HTTP=true; ponto `pre-import-<id>` acima do limite; `audit_undo` reverte para `reverted`)
  - `import_batch_discard` (S, Import, HTTP=true; exige `confirm` + `reason`)
- **Recurso & Prompt MCP**:
  - Recurso `pfip://documents/{id}/text` com marcação explícita de **dado não confiável** (proteção contra prompt injection).
  - Prompt `import_statement` (`path`, `account`).
- **API HTTP (`pfip-http`)**:
  - `POST /api/v1/documents` (upload multipart ou corpo binário, limite 20 MB, retorna documento + importador reconhecido ou pedido para a IA).
  - `GET /api/v1/documents/{id}/content` (download autenticado do arquivo original).
  - Áreas SSE CDC para `document`/`import_batch`/`import_entry`/`import_declared_position` → `"imports"`.
- **CLI (`pfip-cli`)**: `pfip import <arquivo> [--account <nome>] [--kind <tipo>]` (registra documento e cria lote em conferência se reconhecido; nunca confirma automaticamente).
- **Dashboard (`web/` Gleam + Lustre)**:
  - Nova tela **Importações (`/imports`)** e tela de **Conferência do lote (`/imports/{id}`)** com envio de arquivo, lista de documentos e lotes, bloqueios/avisos no topo, quadro de conferência de posição, tabela de lançamentos propostos, ativos novos, visualização/download opaco do documento (com vidro da barra superior em modo opaco e ocultação no modo discreto) e botões **Confirmar lote** / **Descartar lote**.

### Decisões técnicas fechadas para a Fase 2

- **Q-12:** Lotes em conferência usam as tabelas próprias (`import_batch`, `import_entry`, `import_declared_position`), conforme o desenho canônico.
- **Q-55:** Tolerância de substituição de posição inicial: quantidade exata para renda variável/renda fixa (`0`) e até `0.00000001` (`1e-8`) para criptoativos; tolerância de custo total de `0.05` (5 centavos). Diferença maior de custo gera aviso; diferença de quantidade gera bloqueio.
- **Q-56:** Em trocas entre criptoativos (`Convert` da Coinbase), o valor de mercado usa o `Subtotal` em moeda fiduciária informado no próprio CSV; na ausência dele, usa a cotação registrada em `price` na data da operação.
