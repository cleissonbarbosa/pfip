//// Shared presentation helpers, Remote state renderers, Q-79 freshness badges,
//// discreet-mode wrappers, and Portuguese domain enum labels used across all
//// Phase 1 screens.
////
//// ZERO financial calculations happen here — formatting only.

import api/types.{
  type JsonValue, type QualityBlock, JsonInt, JsonObject, JsonString,
}
import format
import gleam/dict
import gleam/float
import gleam/int
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/string
import lustre/attribute
import lustre/element.{type Element}
import lustre/element/html
import remote.{type ApiError}
import ui/badge
import ui/controls
import ui/icons

// ---------------------------------------------------------------------------
// Discreet-safe monetary & quantity rendering
// ---------------------------------------------------------------------------

/// Renders a masked value placeholder with accessible name `"Valor oculto"`.
pub fn discreet_mask() -> Element(msg) {
  html.span(
    [
      attribute.class("pfip-discreet-mask"),
      attribute.aria_label("Valor oculto"),
    ],
    [element.text("•••")],
  )
}

/// Renders a monetary amount formatted in pt-BR, or `"•••"` (`Valor oculto`) in discreet mode.
pub fn money_view(
  amount: String,
  currency: String,
  discreet: Bool,
) -> Element(msg) {
  case discreet {
    True -> discreet_mask()
    False -> element.text(format.format_money(amount, currency, False))
  }
}

/// Renders an optional monetary value, falling back to `—` with accessible description.
pub fn optional_money_view(
  money: Option(types.Money),
  discreet: Bool,
  missing_label: String,
) -> Element(msg) {
  case money {
    None ->
      html.span([attribute.aria_label(missing_label)], [element.text("—")])
    Some(m) -> money_view(m.amount, m.currency, discreet)
  }
}

/// Renders an optional BRL decimal amount string, or `—` when absent.
pub fn optional_brl_view(
  amount: Option(String),
  discreet: Bool,
  missing_label: String,
) -> Element(msg) {
  case amount {
    None ->
      html.span([attribute.aria_label(missing_label)], [element.text("—")])
    Some(a) -> money_view(a, "BRL", discreet)
  }
}

/// Renders a signed BRL amount (used for unrealized gain/loss or net worth change),
/// preserving explicit `+` / `-` sign so color is never the sole indicator.
pub fn signed_money_view(
  amount: String,
  currency: String,
  discreet: Bool,
) -> Element(msg) {
  case discreet {
    True -> discreet_mask()
    False -> {
      let trimmed = string.trim(amount)
      let formatted = format.format_money(trimmed, currency, False)
      let is_neg = string.starts_with(trimmed, "-")
      let is_zero =
        format.round_decimal_string(trimmed, 2) == "0.00"
        || format.round_decimal_string(trimmed, 2) == "0"
      case is_neg, is_zero {
        True, _ ->
          html.span([attribute.class("pfip-value-negative")], [
            element.text(formatted),
          ])
        False, True -> element.text(formatted)
        False, False ->
          html.span([attribute.class("pfip-value-positive")], [
            element.text("+" <> formatted),
          ])
      }
    }
  }
}

/// Renders the primary `type-total` monetary headline using `format_money_parts`
/// (currency symbol and cents at half scale on the same baseline).
pub fn total_money_view(
  amount: String,
  currency: String,
  discreet: Bool,
) -> Element(msg) {
  case discreet {
    True ->
      html.span([attribute.class("type-total")], [
        html.span(
          [
            attribute.class("pfip-discreet-mask"),
            attribute.aria_label("Valor oculto"),
          ],
          [element.text("•••")],
        ),
      ])
    False -> {
      let #(sign, symbol, integer_grouped, cents) =
        format.format_money_parts(amount, currency)
      // The length of the grouped integer part lets the stylesheet shrink the
      // figure only when it would not fit its column (`R$ 49.676.987,38`).
      html.span(
        [
          attribute.class("type-total"),
          attribute.style(
            "--total-chars",
            int.to_string(string.length(sign <> integer_grouped)),
          ),
        ],
        [
          html.span([attribute.class("pfip-total-symbol")], [
            element.text(sign <> symbol),
          ]),
          element.text(integer_grouped),
          html.span([attribute.class("pfip-total-cents")], [
            element.text("," <> cents),
          ]),
        ],
      )
    }
  }
}

/// Renders a formatted asset quantity, or `"•••"` (`Valor oculto`) in discreet mode.
pub fn quantity_view(quantity: String, discreet: Bool) -> Element(msg) {
  case discreet {
    True -> discreet_mask()
    False -> element.text(format.format_quantity(quantity, False))
  }
}

/// Formats `oldest_data` ISO date as `"Dado mais antigo dd/mm/aaaa"` or fallback.
pub fn oldest_data_label(oldest_data: Option(String)) -> String {
  case oldest_data {
    Some(iso) if iso != "" -> "Dado mais antigo " <> format.format_date(iso)
    _ -> "Dado mais antigo: Data indisponível"
  }
}

/// Renders the Q-79 status + oldest_data bar for a `QualityBlock`.
/// Highlights `"Em dia"` or pending counts first, with `Dado mais antigo` as secondary metadata.
pub fn quality_meta_bar(quality: QualityBlock) -> Element(msg) {
  let missing_n = list.length(quality.missing)
  let stale_n = list.length(quality.stale)
  let incomplete_n = list.length(quality.incomplete_history)
  let total_pending = missing_n + stale_n + incomplete_n

  let status_node = case total_pending {
    0 -> badge.up_to_date()
    _ -> {
      let parts =
        []
        |> append_count(missing_n, "item sem valor", "itens sem valor")
        |> append_count(stale_n, "avaliação vencida", "avaliações vencidas")
        |> append_count(
          incomplete_n,
          "histórico incompleto",
          "históricos incompletos",
        )
      badge.view(badge.Warning, string.join(parts, " · "))
    }
  }

  html.div([attribute.class("pfip-quality-bar")], [
    status_node,
    html.span([attribute.class("type-meta")], [
      element.text(oldest_data_label(quality.oldest_data)),
    ]),
  ])
}

fn append_count(
  acc: List(String),
  count: Int,
  singular: String,
  plural: String,
) -> List(String) {
  case count {
    0 -> acc
    1 -> list.append(acc, ["1 " <> singular])
    n -> list.append(acc, [int.to_string(n) <> " " <> plural])
  }
}

// ---------------------------------------------------------------------------
// Standard Remote states (NotAsked, Loading, Updating, Empty, Failed)
// ---------------------------------------------------------------------------

/// Renders an explicit `NotAsked` instruction card.
pub fn not_asked_state(title: String, instruction: String) -> Element(msg) {
  controls.card_as(html.section, "pfip-state-card", [], [
    html.h2([attribute.class("type-section-title")], [element.text(title)]),
    html.p([attribute.class("type-meta")], [element.text(instruction)]),
  ])
}

/// Renders a stable first-load skeleton with explicit `"Carregando"` status label.
pub fn loading_state(label: String) -> Element(msg) {
  controls.card_as(
    html.section,
    "pfip-state-card",
    [
      attribute.role("status"),
      attribute.aria_live("polite"),
    ],
    [
      html.div([attribute.class("pfip-loading-header")], [
        html.span([icons.spinner_class()], [icons.refresh(icons.Inline)]),
        html.span([attribute.class("type-ui-bold")], [
          element.text("Carregando " <> label <> "…"),
        ]),
      ]),
      html.div([attribute.class("pfip-shimmer pfip-skeleton-bar--lg")], []),
      html.div([attribute.class("pfip-shimmer pfip-skeleton-bar--md")], []),
      html.div([attribute.class("pfip-shimmer pfip-skeleton-bar--sm")], []),
    ],
  )
}

/// Placeholder for a line of text that arrives with the data. It holds the
/// text it stands for, transparent, so the line wraps and takes the same
/// height the real text will: nothing below moves when the data lands.
pub fn skeleton_text(stands_for: String) -> Element(msg) {
  html.span(
    [
      attribute.class("pfip-shimmer pfip-skeleton-text"),
      attribute.attribute("aria-hidden", "true"),
    ],
    [element.text(stands_for)],
  )
}

/// Renders an inline `"Atualizando"` indicator while refreshing already-displayed data.
pub fn updating_badge() -> Element(msg) {
  html.span(
    [
      attribute.class("pfip-badge pfip-badge--info"),
      attribute.role("status"),
      attribute.aria_live("polite"),
    ],
    [
      html.span([icons.spinner_class()], [icons.refresh(icons.Inline)]),
      html.span([], [element.text("Atualizando")]),
    ],
  )
}

/// Renders an explicit empty state explaining what happened and what to do next.
pub fn empty_state(
  title: String,
  description: String,
  action: Option(Element(msg)),
) -> Element(msg) {
  controls.card_as(html.section, "pfip-state-card", [], [
    html.h2([attribute.class("type-section-title")], [element.text(title)]),
    html.p([attribute.class("type-body")], [element.text(description)]),
    case action {
      Some(el) -> html.div([attribute.class("pfip-state-actions")], [el])
      None -> element.none()
    },
  ])
}

/// Renders a Portuguese error card with a retry button.
pub fn error_state(
  title: String,
  err: ApiError,
  on_retry: msg,
) -> Element(msg) {
  // Retrying replaces the error card with the loading state.
  error_card(
    title,
    err,
    html.div([attribute.class("pfip-state-actions")], [
      controls.button(controls.Secondary)
      |> controls.compact
      |> controls.action(
        controls.Idle,
        "Tentar novamente",
        "Carregando…",
        "Carregado",
        "Tentar novamente",
        on_retry,
        False,
        [],
      ),
    ]),
  )
}

/// When the original action stays on screen it already offers a retry.
pub fn error_notice(title: String, err: ApiError) -> Element(msg) {
  error_card(title, err, element.none())
}

fn error_card(
  title: String,
  err: ApiError,
  action: Element(msg),
) -> Element(msg) {
  html.section(
    [
      attribute.class("pfip-notice pfip-notice--critical pfip-error-card"),
      attribute.role("alert"),
    ],
    [
      icons.error(icons.Nav),
      html.div([attribute.class("pfip-error-content")], [
        html.p([attribute.class("type-ui-bold")], [element.text(title)]),
        html.p([attribute.class("type-ui")], [element.text(err.message)]),
        action,
      ]),
    ],
  )
}

// ---------------------------------------------------------------------------
// Chart coordinate helper (ONLY for SVG plotting — NEVER domain arithmetic)
// ---------------------------------------------------------------------------

/// Parses a canonical decimal string into a `Float` exclusively for `<pfip-chart>`
/// SVG coordinate positioning (`docs/arquitetura/frontend.md#nenhum-cálculo-no-frontend`).
pub fn parse_plot_float(decimal_str: String) -> Option(Float) {
  let trimmed = string.trim(decimal_str)
  case float.parse(trimmed) {
    Ok(f) -> Some(f)
    Error(Nil) ->
      case int.parse(trimmed) {
        Ok(i) -> Some(int.to_float(i))
        Error(Nil) -> None
      }
  }
}

/// Short Portuguese month label for chart X-axis ticks (e.g. `"2026-12-07"` -> `"Dez/26"`).
pub fn short_month_label(iso_date: String) -> String {
  case string.split(string.trim(iso_date), "-") {
    [year, month, _day] -> {
      let m = case month {
        "01" -> "Jan"
        "02" -> "Fev"
        "03" -> "Mar"
        "04" -> "Abr"
        "05" -> "Mai"
        "06" -> "Jun"
        "07" -> "Jul"
        "08" -> "Ago"
        "09" -> "Set"
        "10" -> "Out"
        "11" -> "Nov"
        "12" -> "Dez"
        other -> other
      }
      let short_y = string.slice(year, at_index: 2, length: 2)
      m <> "/" <> short_y
    }
    _ -> format.format_date(iso_date)
  }
}

// ---------------------------------------------------------------------------
// Valuation form string validation (ZERO floating-point math)
// ---------------------------------------------------------------------------

/// Validates and normalizes a pt-BR or canonical decimal amount string (up to 2dp, >= 0)
/// into canonical API format (`"15000.50"`).
pub fn validate_valuation_amount(
  raw: String,
  currency: String,
) -> Result(String, String) {
  let trimmed = string.trim(raw)
  let err_msg = case currency {
    "BRL" -> "Informe um valor em reais com até duas casas decimais."
    other -> "Informe um valor em " <> other <> " com até duas casas decimais."
  }
  case trimmed == "" || string.starts_with(trimmed, "-") {
    True -> Error(err_msg)
    False -> {
      // Allow pt-BR format like "15.000,50" (strip dot thousands if comma present)
      // or canonical format like "15000.50"
      let canonical = case string.contains(trimmed, ",") {
        True ->
          trimmed
          |> string.replace(".", "")
          |> string.replace(",", ".")
        False -> trimmed
      }
      case string.split_once(canonical, ".") {
        Ok(#(int_part, frac_part)) ->
          case
            int_part != ""
            && frac_part != ""
            && string.length(frac_part) <= 2
            && all_digits(int_part)
            && all_digits(frac_part)
          {
            True -> Ok(int_part <> "." <> frac_part)
            False -> Error(err_msg)
          }
        Error(Nil) ->
          case canonical != "" && all_digits(canonical) {
            True -> Ok(canonical)
            False -> Error(err_msg)
          }
      }
    }
  }
}

/// Validates a PTAX quote without converting the decimal text to a number.
pub fn validate_valuation_fx_rate(
  raw: String,
  currency: String,
) -> Result(Option(String), String) {
  case currency {
    "BRL" -> Ok(None)
    _ -> {
      let rate = raw |> string.trim |> string.replace(",", ".")
      let parts = string.split(rate, ".")
      let valid_digits =
        list.all(parts, fn(part) { part != "" && all_digits(part) })
      let positive = string.replace(string.join(parts, ""), "0", "") != ""
      case list.length(parts) <= 2 && valid_digits && positive {
        True -> Ok(Some(rate))
        False ->
          Error("Informe uma taxa PTAX positiva em reais por unidade da moeda.")
      }
    }
  }
}

/// Validates an ISO civil date string `"AAAA-MM-DD"`.
pub fn validate_iso_date(raw: String) -> Result(String, String) {
  let trimmed = string.trim(raw)
  case string.split(trimmed, "-") {
    [y, m, d] ->
      case
        string.length(y) == 4
        && string.length(m) == 2
        && string.length(d) == 2
        && all_digits(y)
        && all_digits(m)
        && all_digits(d)
      {
        True -> Ok(trimmed)
        False -> Error("Informe uma data válida no formato AAAA-MM-DD.")
      }
    _ -> Error("Informe uma data válida no formato AAAA-MM-DD.")
  }
}

fn all_digits(s: String) -> Bool {
  s
  |> string.to_graphemes
  |> list.all(fn(c) {
    case c {
      "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" -> True
      _ -> False
    }
  })
}

/// Returns True for asset kinds that are non-investable (`fgts`, `real_estate`, `vehicle`, `personal_asset`).
pub fn is_non_investable_kind(kind: String) -> Bool {
  case kind {
    "fgts" | "real_estate" | "vehicle" -> True
    _ -> False
  }
}

/// Returns True for asset kinds that support manual/declared valuation updates in the dashboard.
pub fn supports_declared_valuation(kind: String) -> Bool {
  case kind {
    "fgts"
    | "real_estate"
    | "vehicle"
    | "pension"
    | "cash"
    | "trading_balance"
    | "bank_bond"
    | "exempt_bond"
    | "corporate_bond"
    | "fund" -> True
    _ -> False
  }
}

// ---------------------------------------------------------------------------
// Portuguese labels for PFIP glossary terms (`docs/03-glossario.md`)
// ---------------------------------------------------------------------------

pub fn asset_kind_label(kind: String) -> String {
  case kind {
    "stock_br" -> "Ação Brasil"
    "etf_br" -> "ETF Brasil"
    "fii" -> "FII"
    "fiagro" -> "Fiagro"
    "bdr" -> "BDR"
    "stock_foreign" -> "Ação exterior"
    "etf_foreign" -> "ETF exterior"
    "reit" -> "REIT"
    "treasury" -> "Tesouro Direto"
    "bank_bond" -> "CDB / RDB"
    "exempt_bond" -> "LCI / LCA / CRI / CRA"
    "corporate_bond" -> "Debênture"
    "etf_fixed_income_br" -> "ETF renda fixa"
    "fund" -> "Fundo"
    "pension" -> "Previdência"
    "crypto" -> "Criptoativo"
    "stablecoin" -> "Stablecoin"
    "cash" -> "Caixa"
    "fgts" -> "FGTS"
    "real_estate" -> "Imóvel"
    "vehicle" -> "Veículo"
    "trading_balance" -> "Saldo em corretora"
    other -> other
  }
}

pub fn entry_type_label(entry_type: String) -> String {
  case entry_type {
    "opening_position" -> "Posição inicial"
    "buy" -> "Compra"
    "sell" -> "Venda"
    "subscription" -> "Subscrição"
    "redemption" -> "Resgate"
    "dividend" -> "Dividendo"
    "jcp" -> "JCP"
    "fund_distribution" -> "Rendimento de fundo"
    "interest" -> "Juros"
    "lending_fee" -> "Aluguel de ações"
    "amortization" -> "Amortização"
    "reward" -> "Recompensa"
    "split" -> "Desdobramento"
    "reverse_split" -> "Grupamento"
    "bonus_shares" -> "Bonificação"
    "symbol_change" -> "Troca de código"
    "transfer_out" -> "Transferência (saída)"
    "transfer_in" -> "Transferência (entrada)"
    "deposit" -> "Depósito"
    "withdrawal" -> "Retirada"
    "fx_conversion" -> "Câmbio"
    "fee" -> "Taxa"
    "tax_withheld" -> "Imposto retido"
    "come_cotas" -> "Come-cotas"
    "adjustment" -> "Ajuste"
    other -> other
  }
}

pub fn account_kind_label(kind: String) -> String {
  case kind {
    "brokerage" -> "Corretora"
    "bank" -> "Banco"
    "crypto_exchange" -> "Corretora cripto"
    "crypto_wallet" -> "Carteira cripto"
    "trading" -> "Conta de negociação"
    "pension" -> "Previdência"
    "fgts" -> "FGTS"
    "personal_assets" -> "Bens pessoais"
    other -> other
  }
}

pub fn tracking_mode_label(mode: String) -> String {
  case mode {
    "ledger" -> "Lançamentos"
    "balance" -> "Saldo periódico"
    other -> other
  }
}

pub fn jurisdiction_label(jurisdiction: String) -> String {
  case jurisdiction {
    "br" -> "Brasil"
    "foreign" -> "Exterior"
    other -> other
  }
}

pub fn institution_kind_label(kind: String) -> String {
  case kind {
    "bank" -> "Banco"
    "broker" -> "Corretora"
    "crypto_exchange" -> "Corretora cripto"
    "wallet" -> "Carteira própria"
    "government" -> "Governo"
    "insurer" -> "Seguradora"
    "self" -> "Custódia própria"
    other -> other
  }
}

pub fn valuation_source_label(source: String) -> String {
  case source {
    "statement" -> "Extrato"
    "manual" -> "Manual"
    "appraisal" -> "Avaliação"
    "reference_table" -> "Tabela de referência"
    other -> other
  }
}

pub fn discreet_note(note: Option(String), discreet: Bool) -> Element(msg) {
  case note, discreet {
    Some(_), True -> discreet_mask()
    Some(text), False -> element.text(text)
    None, _ -> element.text("—")
  }
}

pub fn period_label(period: String) -> String {
  case period {
    "day" -> "Dia"
    "month" -> "Mês"
    "year" -> "Ano"
    "3m" -> "3 meses"
    "6m" -> "6 meses"
    "12m" -> "12 meses"
    "ytd" -> "No ano"
    "all" -> "Todo o período"
    other -> other
  }
}

pub fn group_by_label(group_by: String) -> String {
  case group_by {
    "class" -> "Classe"
    "account" -> "Conta"
    "institution" -> "Instituição"
    "kind" -> "Tipo"
    "currency" -> "Moeda"
    other -> other
  }
}

pub fn freshness_badge(freshness: String) -> Element(msg) {
  case freshness {
    "fresh" -> badge.up_to_date()
    "stale" -> badge.stale_valuation()
    "missing" -> badge.missing_value()
    other -> badge.from_status(other)
  }
}

// ---------------------------------------------------------------------------
// Phase 2 Portuguese labels & helpers (`document_*`, `import_*`)
// ---------------------------------------------------------------------------

pub fn document_kind_label(kind: String) -> String {
  case kind {
    "position_statement" -> "Extrato de posição"
    "trade_statement" -> "Extrato de negociação"
    "movement_statement" -> "Extrato de movimentação"
    "income_report" -> "Informe de rendimentos"
    "tax_report" -> "Relatório fiscal"
    "balance_statement" -> "Extrato de saldo"
    "connection_data" -> "Dados de conexão"
    "other" -> "Outro documento"
    other -> other
  }
}

pub fn importer_label(importer: String) -> String {
  case importer {
    "b3_position" -> "B3 — Posição"
    "b3_trades" -> "B3 — Negociação"
    "b3_movement" -> "B3 — Movimentação"
    "coinbase_csv" -> "Coinbase — CSV"
    "coinbase_api" -> "Coinbase — API"
    "pluggy_api" -> "Open Finance — API"
    other -> other
  }
}

pub fn batch_status_label(status: String) -> String {
  case status {
    "draft" -> "Rascunho (bloqueado)"
    "validated" -> "Validado para confirmar"
    "committed" -> "Confirmado"
    "discarded" -> "Descartado"
    "reverted" -> "Desfeito"
    other -> other
  }
}

pub fn batch_status_badge(status: String) -> Element(msg) {
  case status {
    "draft" -> badge.view(badge.Warning, "Rascunho")
    "validated" -> badge.view(badge.Info, "Validado")
    "committed" -> badge.view(badge.Positive, "Confirmado")
    "discarded" -> badge.view(badge.Neutral, "Descartado")
    "reverted" -> badge.view(badge.Critical, "Desfeito")
    other -> badge.view(badge.Neutral, other)
  }
}

pub fn import_entry_status_badge(status: String) -> Element(msg) {
  case status {
    "pending" -> badge.view(badge.Info, "Pendente")
    "duplicate" -> badge.view(badge.Warning, "Duplicata provável")
    "excluded" -> badge.view(badge.Neutral, "Excluído")
    "error" -> badge.view(badge.Critical, "Erro")
    "committed" -> badge.view(badge.Positive, "Confirmado")
    other -> badge.view(badge.Neutral, other)
  }
}

pub fn period_range_label(
  start: Option(String),
  end: Option(String),
) -> String {
  case start, end {
    Some(s), Some(e) if s != "" && e != "" ->
      format.format_date(s) <> " a " <> format.format_date(e)
    Some(s), _ if s != "" -> "A partir de " <> format.format_date(s)
    _, Some(e) if e != "" -> "Até " <> format.format_date(e)
    _, _ -> "Sem período"
  }
}

pub fn format_bytes(size_bytes: Int) -> String {
  case size_bytes {
    n if n >= 1_048_576 -> {
      let mb = n / 1_048_576
      let tenths = { { n % 1_048_576 } * 10 } / 1_048_576
      int.to_string(mb) <> "," <> int.to_string(tenths) <> " MB"
    }
    n if n >= 1024 -> {
      let kb = n / 1024
      int.to_string(kb) <> " KB"
    }
    n -> int.to_string(n) <> " B"
  }
}

pub fn json_object_string(value: JsonValue, key: String) -> Option(String) {
  case value {
    JsonObject(map) ->
      case dict.get(map, key) {
        Ok(JsonString(s)) if s != "" -> Some(s)
        _ -> None
      }
    _ -> None
  }
}

pub fn json_object_int(value: JsonValue, key: String) -> Option(Int) {
  case value {
    JsonObject(map) ->
      case dict.get(map, key) {
        Ok(JsonInt(n)) -> Some(n)
        _ -> None
      }
    _ -> None
  }
}

// ---------------------------------------------------------------------------
// Phase 3 Portuguese labels & helpers (`allocation_*`, `policy_*`, `report_*`)
// ---------------------------------------------------------------------------

pub fn allocation_status_label(status: String) -> String {
  case status {
    "within_band" -> "Na banda"
    "underweight" -> "Abaixo da banda"
    "overweight" -> "Acima da banda"
    other -> other
  }
}

pub fn allocation_status_badge(status: String) -> Element(msg) {
  case status {
    "within_band" -> badge.view(badge.Positive, "Na banda")
    "underweight" -> badge.view(badge.Warning, "Abaixo da banda")
    "overweight" -> badge.view(badge.Warning, "Acima da banda")
    other -> badge.view(badge.Neutral, other)
  }
}

pub fn band_type_label(band_type: String) -> String {
  case band_type {
    "absolute" -> "Absoluta (p.p.)"
    "relative" -> "Relativa (% do alvo)"
    other -> other
  }
}

pub fn rebalance_mode_label(mode: String) -> String {
  case mode {
    "to_target" -> "Até o alvo"
    "to_band" -> "Até a borda da banda"
    other -> other
  }
}

pub fn rebalance_rule_label(rule: String) -> String {
  case rule {
    "band_breach" -> "Ao sair da banda"
    "periodic" -> "Periódico"
    "contribution_only" -> "Somente via aportes"
    other -> other
  }
}

pub fn policy_status_badge(status: String) -> Element(msg) {
  case status {
    "active" -> badge.view(badge.Positive, "Ativa")
    "archived" -> badge.view(badge.Neutral, "Arquivada")
    other -> badge.view(badge.Neutral, other)
  }
}

/// Formats a signed deviation in percentage points (e.g. `"-10.00"` -> `"-10,00 p.p."`).
pub fn format_signed_pp(pct: String) -> String {
  format.format_signed_percent(pct)
  |> string.replace("%", " p.p.")
}

/// Validates a year-month string `"AAAA-MM"` (months `"01"`..`"12"`).
pub fn validate_year_month(raw: String) -> Result(String, String) {
  let trimmed = string.trim(raw)
  let err_msg = "Informe o mês no formato AAAA-MM (ex.: 2026-12)."
  case string.split(trimmed, "-") {
    [y, m] -> {
      let valid_month = case m {
        "01"
        | "02"
        | "03"
        | "04"
        | "05"
        | "06"
        | "07"
        | "08"
        | "09"
        | "10"
        | "11"
        | "12" -> True
        _ -> False
      }
      case string.length(y) == 4 && all_digits(y) && valid_month {
        True -> Ok(trimmed)
        False -> Error(err_msg)
      }
    }
    _ -> Error(err_msg)
  }
}

/// Renders a horizontal allocation bar (`.pfip-alloc-bar`) showing actual weight,
/// target mark, and tolerance band purely from API percentage strings.
/// Safe in discreet mode because only percentages are plotted or labeled.
pub fn render_alloc_bar(
  class_name: String,
  actual_pct: String,
  target_pct: String,
  lower_bound_pct: String,
  upper_bound_pct: String,
  status: String,
) -> Element(msg) {
  let actual_w = clamp_plot_pct(parse_plot_float(actual_pct))
  let target_left = clamp_plot_pct(parse_plot_float(target_pct))
  let band_left = clamp_plot_pct(parse_plot_float(lower_bound_pct))
  let band_right = clamp_plot_pct(parse_plot_float(upper_bound_pct))
  let band_width = case band_right >=. band_left {
    True -> band_right -. band_left
    False -> 0.0
  }
  let actual_class = case status {
    "within_band" -> "pfip-alloc-actual"
    _ -> "pfip-alloc-actual pfip-alloc-actual--out"
  }
  let aria_summary =
    class_name
    <> ": atual "
    <> format.format_percent(actual_pct)
    <> ", alvo "
    <> format.format_percent(target_pct)
    <> ", banda "
    <> format.format_percent(lower_bound_pct)
    <> " a "
    <> format.format_percent(upper_bound_pct)

  html.div([attribute.class("pfip-alloc-bar")], [
    html.div(
      [
        attribute.class("pfip-alloc-track"),
        attribute.role("img"),
        attribute.aria_label(aria_summary),
      ],
      [
        html.div(
          [
            attribute.class("pfip-alloc-band"),
            attribute.style("left", float.to_string(band_left) <> "%"),
            attribute.style("width", float.to_string(band_width) <> "%"),
          ],
          [],
        ),
        html.div(
          [
            attribute.class(actual_class),
            attribute.style("width", float.to_string(actual_w) <> "%"),
          ],
          [],
        ),
        html.div(
          [
            attribute.class("pfip-alloc-target-mark"),
            attribute.style("left", float.to_string(target_left) <> "%"),
          ],
          [],
        ),
      ],
    ),
  ])
}

fn clamp_plot_pct(opt: Option(Float)) -> Float {
  case opt {
    None -> 0.0
    Some(v) if v <. 0.0 -> 0.0
    Some(v) if v >. 100.0 -> 100.0
    Some(v) -> v
  }
}

pub fn report_kind_label(kind: String) -> String {
  case kind {
    "monthly_close" -> "Fechamento mensal"
    "policy_review" -> "Revisão de política"
    "contribution_plan" -> "Plano de aporte"
    "rebalance_plan" -> "Plano de rebalanceamento"
    "risk_review" -> "Revisão de risco"
    "tax_month" -> "Apuração mensal de imposto"
    "tax_year" -> "Declaração anual"
    "tax_annual" -> "Declaração anual"
    "tax_summary" -> "Resumo fiscal"
    "summary" -> "Resumo"
    "custom" -> "Relatório personalizado"
    "other" -> "Outro relatório"
    other -> other
  }
}

// ---------------------------------------------------------------------------
// Phase 8: connections (`wallet_balance_get`, `connection_list`)
// ---------------------------------------------------------------------------

/// Portuguese label of a reconciliation status of `wallet_balance_get`.
pub fn wallet_status_label(status: String) -> String {
  case status {
    "match" -> "Confere"
    "mismatch" -> "Diverge"
    "not_in_ledger" -> "Só na rede"
    "not_on_chain" -> "Só no registro"
    "unreadable" -> "Sem leitura"
    "not_tracked" -> "Não acompanhado"
    other -> other
  }
}

/// Badge of a reconciliation status. The three statuses that open the
/// `wallet_mismatch` alert are warnings; color is never the only sign.
pub fn wallet_status_badge(status: String) -> Element(msg) {
  badge.view(wallet_status_tone(status), wallet_status_label(status))
}

fn wallet_status_tone(status: String) -> badge.Tone {
  case status {
    "match" -> badge.Positive
    "mismatch" | "not_in_ledger" | "not_on_chain" -> badge.Warning
    "not_tracked" -> badge.Info
    _ -> badge.Neutral
  }
}

/// The routine that stores the readings of an account linked to a Meu Pluggy
/// item (Fase 9): the institution plays the part of the network.
pub const pluggy_reading_source = "pluggy_sync"

/// Status label of a reading from `source` (`wallet_balance_get`). On an Open
/// Finance account the institution, not a network, is compared with the
/// ledger (`fase-9-open-finance.md`, 2.6).
pub fn reading_status_label(source: String, status: String) -> String {
  case source == pluggy_reading_source, status {
    True, "not_on_chain" -> "Não aparece na instituição"
    True, "not_in_ledger" -> "Só na instituição"
    _, _ -> wallet_status_label(status)
  }
}

/// Badge of a status of a reading from `source`, with the same tones as
/// `wallet_status_badge`.
pub fn reading_status_badge(source: String, status: String) -> Element(msg) {
  badge.view(wallet_status_tone(status), reading_status_label(source, status))
}

/// Name of a network of a wallet reading, `coinbase` for the balances read
/// from the Coinbase account, or `pluggy` for the institution read through the
/// Open Finance (Fase 9).
pub fn network_label(network: String) -> String {
  case network {
    "ethereum" -> "Ethereum"
    "arbitrum" -> "Arbitrum"
    "optimism" -> "Optimism"
    "base" -> "Base"
    "polygon" -> "Polygon"
    "bnb" -> "BNB Chain"
    "bitcoin" -> "Bitcoin"
    "solana" -> "Solana"
    "coinbase" -> "Coinbase"
    "pluggy" -> "Instituição (Open Finance)"
    other -> other
  }
}

/// Name of the provider that reads a network (`connection_list`).
pub fn chain_provider_label(provider: String) -> String {
  case provider {
    "alchemy" -> "Alchemy"
    "mempool_space" -> "mempool.space"
    "rpc" -> "Nó configurado"
    other -> other
  }
}

/// Why a network was not read, when the platform sent no message.
pub fn chain_read_failure_label(reason: String) -> String {
  case reason {
    "not_configured" -> "Nenhum provedor configurado para a rede."
    "unavailable" -> "O provedor da rede não respondeu ou respondeu com erro."
    "rate_limited" -> "O provedor da rede limitou as chamadas."
    "out_of_range" -> "O saldo lido não cabe em decimal exato."
    "malformed" ->
      "A resposta do provedor, o endereço ou o contrato não pôde ser interpretado."
    "budget_exhausted" -> "O orçamento mensal do provedor acabou."
    "unresolved_investment" ->
      "A instituição mostra um investimento desta classe ainda sem ativo no catálogo. Ligue-o ao ativo certo pela conversa com a IA."
    other -> other
  }
}

/// Kind of a read-only connection.
pub fn connection_kind_label(kind: String) -> String {
  case kind {
    "wallet" -> "Carteira de autocustódia"
    "coinbase" -> "Coinbase"
    "pluggy" -> "Open Finance (Meu Pluggy)"
    other -> other
  }
}

/// The routine behind a `system:<routine>` author, the only way a routine
/// signs what it writes (`docs/ia/rotinas.md`).
pub fn routine_author(created_by: String) -> Option(String) {
  case string.split_once(created_by, "system:") {
    Ok(#("", routine)) if routine != "" -> Some(routine)
    _ -> None
  }
}

/// Header text of a batch created by a routine. The Open Finance routine is
/// named by what it is (`fase-9-open-finance.md`, 3.5).
pub fn created_by_routine_label(routine: String) -> String {
  case routine {
    "pluggy_sync" -> "Rotina do Open Finance"
    _ -> "Criado pela rotina " <> routine
  }
}

/// Origin of a batch in a list, when a routine with its own name created it:
/// `system:pluggy_sync` is the "Rotina do Open Finance". `None` keeps the
/// importer's name, as for the other batches.
pub fn batch_routine_origin(created_by: String) -> Option(String) {
  case routine_author(created_by) {
    Some("pluggy_sync") -> Some(created_by_routine_label("pluggy_sync"))
    _ -> None
  }
}
