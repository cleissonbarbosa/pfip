//// Tax screen (`/tax` — Impostos · Fase 7).
////
//// Reading order per `docs/interface/design/telas-e-fluxos.md` and
//// `fase-7-impostos.md` (3.4):
//// 1. Cabeçalho: mês e ano no endereço, o conjunto de regras usado e o aviso fixo
//// 2. Mês: uma linha por categoria, o IRRF registrado e o esperado, e as operações
//// 3. DARFs: período, código, valor, acumulado, pago, vencimento e situação
//// 4. Prejuízos a compensar no fim do mês escolhido
//// 5. Ano: os blocos de `tax_year_get`, cada um numa seção que abre e fecha
////
//// "A conferir" sits next to the category, item or block it affects, with the
//// reason's text. The discreet mode hides money and quantities and keeps rates,
//// dates and statuses. The two writes (`tax_payment_record`,
//// `tax_carryforward_set`) are MCP-only: the screen offers the request for the
//// AI. ZERO calculations happen here — formatting only (`AGENTS.md` rules 2, 3).

import api/client
import api/types.{
  type Darf, type TaxAssetItem, type TaxBalanceAccount,
  type TaxCategoryAssessment, type TaxComeCotasItem, type TaxCryptoMonthRow,
  type TaxDarfListResponse, type TaxForeignYear, type TaxIncomeBlock,
  type TaxIncomeItem, type TaxMinimumComponents, type TaxMonthResponse,
  type TaxOperation, type TaxReviewReason, type TaxVariableIncomeRow,
  type TaxWithholdingCheck, type TaxYearResponse,
}
import format
import gleam/int
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/string
import lustre/attribute
import lustre/effect.{type Effect}
import lustre/element.{type Element}
import lustre/element/html
import lustre/event
import page/common
import remote.{type ApiError, type Remote, Failed, Loaded, Loading, NotAsked}
import route.{type Route}
import ui/ai_prompt
import ui/badge
import ui/clipboard
import ui/controls
import ui/icons

pub type Model {
  Model(
    /// The month `AAAA-MM` on screen. `None` until the platform's date is known.
    month: Option(String),
    /// The year chosen in the selector or the URL. `None`: the annual blocks
    /// follow the month, and the DARFs are the current year and all still due.
    year: Option(Int),
    month_data: Remote(TaxMonthResponse),
    darfs: Remote(TaxDarfListResponse),
    year_data: Remote(TaxYearResponse),
    reloading: Bool,
    live_highlight: Bool,
    clipboard: clipboard.Model(String),
  )
}

pub type Msg {
  GotMonth(String, Result(TaxMonthResponse, ApiError))
  GotDarfs(Option(Int), Result(TaxDarfListResponse, ApiError))
  GotYear(Int, Result(TaxYearResponse, ApiError))
  ChangeMonth(String)
  ChangeYear(String)
  Clipboard(clipboard.Msg(String))
  RetryAll
}

/// Opens the screen. Without a month, the DARF list (always read) brings the
/// platform's date, and the screen opens on that month.
pub fn init(month: Option(String), year: Option(Int)) -> #(Model, Effect(Msg)) {
  let model =
    Model(
      month:,
      year:,
      month_data: Loading,
      darfs: Loading,
      year_data: Loading,
      reloading: False,
      live_highlight: False,
      clipboard: clipboard.init(),
    )
  #(
    model,
    effect.batch([
      fetch_darfs(year),
      case month {
        Some(m) -> fetch_month(m)
        None -> effect.none()
      },
      case effective_year(model) {
        Some(y) -> fetch_year(y)
        None -> effect.none()
      },
    ]),
  )
}

/// Reloads in place (SSE `tax`, `entries`, `positions`), keeping the period.
pub fn reload(model: Model) -> #(Model, Effect(Msg)) {
  #(
    Model(..model, reloading: True, live_highlight: False),
    effect.batch([
      fetch_darfs(model.year),
      case model.month {
        Some(m) -> fetch_month(m)
        None -> effect.none()
      },
      case effective_year(model) {
        Some(y) -> fetch_year(y)
        None -> effect.none()
      },
    ]),
  )
}

/// Applies a URL change (back/forward, a link) to the open screen. A URL
/// without a month keeps the month on screen.
pub fn sync_route(
  model: Model,
  month: Option(String),
  year: Option(Int),
) -> #(Model, Effect(Msg)) {
  case option.or(month, model.month) == model.month && year == model.year {
    True -> #(model, effect.none())
    False -> select(model, month, year)
  }
}

pub fn current_route(model: Model) -> Route {
  route.Tax(month: model.month, year: model.year)
}

/// The calendar year of the annual blocks: the chosen one, or the month's.
pub fn effective_year(model: Model) -> Option(Int) {
  case model.year {
    Some(year) -> Some(year)
    None -> option.then(model.month, year_of_month)
  }
}

pub fn update(model: Model, msg: Msg) -> #(Model, Effect(Msg)) {
  case msg {
    // A late answer for a period no longer on screen is dropped.
    GotMonth(month, result) ->
      case Some(month) == model.month, result {
        False, _ -> #(model, effect.none())
        True, Ok(data) -> #(
          settle(Model(..model, month_data: Loaded(data))),
          effect.none(),
        )
        True, Error(err) -> #(
          settle(Model(..model, month_data: Failed(err))),
          effect.none(),
        )
      }

    GotDarfs(year, result) ->
      case year == model.year, result, model.month {
        False, _, _ -> #(model, effect.none())
        True, Ok(data), Some(_) -> #(
          settle(Model(..model, darfs: Loaded(data))),
          effect.none(),
        )
        True, Ok(data), None -> {
          let loaded = Model(..model, darfs: Loaded(data))
          case month_of_date(data.as_of) {
            Some(month) -> open_month(loaded, month)
            None -> #(settle(without_period(loaded)), effect.none())
          }
        }
        True, Error(err), Some(_) -> #(
          settle(Model(..model, darfs: Failed(err))),
          effect.none(),
        )
        True, Error(err), None -> #(
          settle(without_period(Model(..model, darfs: Failed(err)))),
          effect.none(),
        )
      }

    GotYear(year, result) ->
      case Some(year) == effective_year(model), result {
        False, _ -> #(model, effect.none())
        True, Ok(data) -> #(
          settle(Model(..model, year_data: Loaded(data))),
          effect.none(),
        )
        True, Error(err) -> #(
          settle(Model(..model, year_data: Failed(err))),
          effect.none(),
        )
      }

    ChangeMonth(raw) ->
      case common.validate_year_month(raw) {
        Ok(month) -> select(model, Some(month), model.year)
        Error(_) -> #(model, effect.none())
      }

    ChangeYear(raw) ->
      case parse_year(raw) {
        Some(year) -> select(model, model.month, Some(year))
        None -> #(model, effect.none())
      }

    Clipboard(message) -> {
      let #(next, fx) = clipboard.update(model.clipboard, message)
      #(Model(..model, clipboard: next), effect.map(fx, Clipboard))
    }

    RetryAll -> init(model.month, model.year)
  }
}

/// The default month is known: read it, and the year that follows it.
fn open_month(model: Model, month: String) -> #(Model, Effect(Msg)) {
  let next = Model(..model, month: Some(month), month_data: Loading)
  let year_fx = case model.year, year_of_month(month) {
    None, Some(year) -> fetch_year(year)
    _, _ -> effect.none()
  }
  #(settle(next), effect.batch([fetch_month(month), year_fx]))
}

/// Without a month nothing more can be read: the sections ask for one.
fn without_period(model: Model) -> Model {
  Model(..model, month_data: NotAsked, year_data: case effective_year(model) {
    Some(_) -> model.year_data
    None -> NotAsked
  })
}

/// Moves to another month or year, reading only what changed.
fn select(
  model: Model,
  month: Option(String),
  year: Option(Int),
) -> #(Model, Effect(Msg)) {
  let next =
    Model(
      ..model,
      month: option.or(month, model.month),
      year:,
      live_highlight: False,
    )
  let #(next, month_fx) = case next.month != model.month, next.month {
    True, Some(m) -> #(Model(..next, month_data: Loading), fetch_month(m))
    _, _ -> #(next, effect.none())
  }
  let #(next, darfs_fx) = case next.year != model.year {
    True -> #(Model(..next, darfs: Loading), fetch_darfs(next.year))
    False -> #(next, effect.none())
  }
  let #(next, year_fx) = case
    effective_year(next) != effective_year(model),
    effective_year(next)
  {
    True, Some(y) -> #(Model(..next, year_data: Loading), fetch_year(y))
    _, _ -> #(next, effect.none())
  }
  #(next, effect.batch([month_fx, darfs_fx, year_fx]))
}

/// On a reload the values stay on screen; the badge leaves, and the
/// highlight comes, when no read is pending.
fn settle(model: Model) -> Model {
  let pending =
    remote.is_loading(model.month_data)
    || remote.is_loading(model.darfs)
    || remote.is_loading(model.year_data)
  case model.reloading, pending {
    True, False -> Model(..model, reloading: False, live_highlight: True)
    _, _ -> model
  }
}

fn fetch_month(month: String) -> Effect(Msg) {
  client.get_tax_month(month, GotMonth(month, _))
}

fn fetch_darfs(year: Option(Int)) -> Effect(Msg) {
  client.list_darfs(year, GotDarfs(year, _))
}

fn fetch_year(year: Int) -> Effect(Msg) {
  client.get_tax_year(year, GotYear(year, _))
}

/// `"2026-11"` → `Some(2026)`.
fn year_of_month(month: String) -> Option(Int) {
  case string.split(month, "-") {
    [year, _] -> parse_year(year)
    _ -> None
  }
}

/// `"2026-12-07"` → `Some("2026-12")`: the month of a date, as text.
fn month_of_date(date: String) -> Option(String) {
  case common.validate_year_month(string.slice(date, 0, 7)) {
    Ok(month) -> Some(month)
    Error(_) -> None
  }
}

fn parse_year(raw: String) -> Option(Int) {
  let trimmed = string.trim(raw)
  case string.length(trimmed), int.parse(trimmed) {
    4, Ok(year) if year >= 1000 -> Some(year)
    _, _ -> None
  }
}

// ---------------------------------------------------------------------------
// Labels
// ---------------------------------------------------------------------------

/// A tax category, as the platform names it.
pub fn category_label(category: String) -> String {
  case category {
    "exchange_common" -> "Bolsa, operações comuns"
    "day_trade" -> "Bolsa, day trade"
    "fii_fiagro" -> "FIIs e Fiagros"
    "crypto" -> "Criptoativos"
    "foreign" -> "Exterior"
    other -> other
  }
}

fn line_label(line: String) -> String {
  case line {
    "stocks" -> "Ações"
    "etf_bdr" -> "ETFs e BDRs"
    other -> other
  }
}

pub fn darf_status_label(status: String) -> String {
  case status {
    "due" -> "A pagar"
    "paid" -> "Pago"
    "waived" -> "Dispensado"
    other -> other
  }
}

/// The status of a DARF; an overdue one says so.
pub fn darf_status_badge(darf: Darf) -> Element(msg) {
  case darf.overdue, darf.status {
    True, _ -> badge.view(badge.Critical, "Vencido")
    False, "due" -> badge.view(badge.Warning, darf_status_label("due"))
    False, "paid" -> badge.view(badge.Positive, darf_status_label("paid"))
    False, status -> badge.view(badge.Neutral, darf_status_label(status))
  }
}

fn code_status_label(status: String) -> Option(String) {
  case status {
    "confirmed" | "" -> None
    "secondary_source" -> Some("Número em fonte secundária")
    "divergent" -> Some("Fontes divergentes")
    other -> Some(other)
  }
}

fn withholding_kind_label(kind: String) -> String {
  case kind {
    "jcp" -> "Juros sobre capital próprio"
    "dividend_threshold" -> "Dividendos acima do limite do mês"
    "etf_distribution" -> "Distribuição de ETF"
    "fixed_income" -> "Renda fixa"
    other -> other
  }
}

/// `"2026-11"` → `"11/2026"`.
pub fn month_label(month: String) -> String {
  case string.split(month, "-") {
    [year, mm] -> mm <> "/" <> year
    _ -> month
  }
}

/// A date (`AAAA-MM-DD`) or a month (`AAAA-MM`), in pt-BR.
fn period_label(period: String) -> String {
  case string.length(period) {
    7 -> month_label(period)
    _ -> format.format_date(period)
  }
}

/// Writes the dates and months of a platform message in pt-BR
/// (`"começa em 2024-01-01."` → `"começa em 01/01/2024."`).
pub fn humanize_periods(text: String) -> String {
  string.split(text, " ")
  |> list.map(fn(word) {
    let #(core, tail) = split_trailing_punctuation(word)
    case string.length(core), common.validate_year_month(core) {
      10, _ ->
        case format.format_date(core) {
          formatted if formatted != core -> formatted <> tail
          _ -> word
        }
      7, Ok(_) -> month_label(core) <> tail
      _, _ -> word
    }
  })
  |> string.join(" ")
}

fn split_trailing_punctuation(word: String) -> #(String, String) {
  case string.last(word) {
    Ok(last) ->
      case string.contains(".,:;)", last) {
        True -> #(string.drop_end(word, 1), last)
        False -> #(word, "")
      }
    Error(Nil) -> #(word, "")
  }
}

// ---------------------------------------------------------------------------
// AI requests (the writes of this phase are MCP-only)
// ---------------------------------------------------------------------------

/// Asks the AI to record a DARF payment, naming the DARFs still due (period and
/// code only: no amounts in the request).
pub fn payment_prompt(darfs: List(Darf)) -> String {
  let due =
    list.filter(darfs, fn(d) { d.status == "due" })
    |> list.map(fn(d) {
      month_label(d.period) <> " (código " <> d.revenue_code <> ")"
    })
  "Registre com tax_payment_record o pagamento de DARF que eu fiz"
  <> case due {
    [] -> ""
    _ -> ". DARFs a pagar: " <> string.join(due, ", ")
  }
  <> ". Pergunte-me o período, o código da receita, o valor principal, a data do pagamento e, se houver, a multa, os juros e o comprovante."
}

/// Asks the AI to record the loss carried from before the platform's history.
pub fn carryforward_prompt() -> String {
  "Informe meu saldo inicial de prejuízo a compensar com tax_carryforward_set. Pergunte-me a categoria, o período e o valor que consta da minha última declaração."
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

pub fn view(model: Model, display: controls.Display) -> Element(Msg) {
  let discreet = display.discreet
  let highlight_class = case model.live_highlight {
    True -> " pfip-highlight"
    False -> ""
  }

  html.div([attribute.class("pfip-page-stack")], [
    render_header(model),
    render_selectors(model),
    render_disclaimer(model),
    render_month_section(model, discreet, highlight_class),
    render_darf_section(model, discreet, highlight_class),
    render_losses_section(model, discreet),
    render_year_section(model, discreet, highlight_class),
  ])
}

fn render_header(model: Model) -> Element(Msg) {
  let subtitle = case model.month_data {
    Loaded(data) ->
      "Conjunto de regras "
      <> data.rule_set.id
      <> case data.rule_set.verified_on {
        "" -> "."
        date -> ", conferido em " <> format.format_date(date) <> "."
      }
    _ ->
      "Apuração do mês, DARFs, prejuízos a compensar e os blocos da declaração anual."
  }
  html.div([attribute.class("pfip-page-header")], [
    html.div([attribute.class("pfip-page-header-titles")], [
      html.h1([attribute.class("type-page-title")], [element.text("Impostos")]),
      html.p([attribute.class("type-meta")], [
        case model.month_data {
          Loading ->
            common.skeleton_text(
              "Conjunto de regras br-0000-00, conferido em 00/00/0000.",
            )
          _ -> element.text(subtitle)
        },
      ]),
    ]),
    case model.reloading {
      True -> common.updating_badge()
      False -> element.none()
    },
  ])
}

fn render_selectors(model: Model) -> Element(Msg) {
  let max_month = case model.darfs {
    Loaded(data) ->
      case month_of_date(data.as_of) {
        Some(month) -> attribute.max(month)
        None -> attribute.none()
      }
    _ -> attribute.none()
  }
  html.section(
    [
      attribute.class("pfip-filter-bar"),
      attribute.aria_label("Período da apuração"),
    ],
    [
      html.div([attribute.class("pfip-filter-field")], [
        html.label(
          [attribute.for("tax-month"), attribute.class("pfip-field-label")],
          [element.text("Mês")],
        ),
        controls.input([
          attribute.id("tax-month"),
          attribute.type_("month"),
          attribute.placeholder("AAAA-MM"),
          attribute.pattern("[0-9]{4}-[0-9]{2}"),
          attribute.value(option.unwrap(model.month, "")),
          max_month,
          event.on_change(ChangeMonth),
        ]),
      ]),
      html.div([attribute.class("pfip-filter-field")], [
        html.label(
          [attribute.for("tax-year"), attribute.class("pfip-field-label")],
          [element.text("Ano")],
        ),
        controls.input([
          attribute.id("tax-year"),
          attribute.type_("number"),
          attribute.inputmode("numeric"),
          attribute.step("1"),
          attribute.value(case effective_year(model) {
            Some(year) -> int.to_string(year)
            None -> ""
          }),
          event.on_change(ChangeYear),
        ]),
      ]),
    ],
  )
}

/// The fixed notice: the assessment supports, and does not replace, the
/// person's or an accountant's check. The text comes from the platform.
fn render_disclaimer(model: Model) -> Element(Msg) {
  let from_month = case model.month_data {
    Loaded(d) -> d.disclaimer
    _ -> ""
  }
  let from_darfs = case model.darfs {
    Loaded(d) -> d.disclaimer
    _ -> ""
  }
  let from_year = case model.year_data {
    Loaded(d) -> d.disclaimer
    _ -> ""
  }
  case
    list.find([from_month, from_darfs, from_year], fn(text) {
      string.trim(text) != ""
    })
  {
    Ok(text) ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--info"),
          attribute.role("note"),
        ],
        [icons.info(icons.Inline), html.span([], [element.text(text)])],
      )
    // Still loading: the notice's place is held with the text it always
    // carries, transparent, so the selectors and sections below stay put.
    Error(Nil) ->
      case model.month_data, model.darfs {
        Loading, _ | _, Loading ->
          html.div(
            [
              attribute.class("pfip-notice pfip-notice--info"),
              attribute.attribute("aria-hidden", "true"),
            ],
            [
              icons.info(icons.Inline),
              html.span([], [
                common.skeleton_text(
                  "Apuração de apoio, calculada a partir dos lançamentos registrados. Confira com os informes de rendimentos, as notas de corretagem e o seu contador antes de pagar ou declarar. A plataforma não entrega declaração nem emite DARF.",
                ),
              ]),
            ],
          )
        _, _ -> element.none()
      }
  }
}

// ---------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------

fn section(
  id: String,
  title: String,
  classes: String,
  body: List(Element(Msg)),
) -> Element(Msg) {
  html.section(
    [
      attribute.class("pfip-section pfip-region" <> classes),
      attribute.aria_labelledby(id),
    ],
    [
      html.div([attribute.class("pfip-section-header")], [
        html.h2([attribute.id(id), attribute.class("type-section-title")], [
          element.text(title),
        ]),
      ]),
      ..body
    ],
  )
}

fn subsection(title: String, body: List(Element(Msg))) -> Element(Msg) {
  html.div([attribute.class("pfip-subsection")], [
    html.h3([attribute.class("type-ui-bold")], [element.text(title)]),
    ..body
  ])
}

fn meta(text: String) -> Element(msg) {
  html.p([attribute.class("type-meta")], [element.text(text)])
}

fn table(
  caption: String,
  head: List(Element(Msg)),
  rows: List(Element(Msg)),
) -> Element(Msg) {
  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [element.text(caption)]),
      html.thead([], [html.tr([], head)]),
      html.tbody([], rows),
    ]),
  ])
}

fn num_th(label: String) -> Element(msg) {
  html.th([attribute.scope("col"), attribute.class("pfip-num")], [
    element.text(label),
  ])
}

fn text_th(label: String) -> Element(msg) {
  html.th([attribute.scope("col")], [element.text(label)])
}

fn money_td(amount: String, discreet: Bool) -> Element(msg) {
  html.td([attribute.class("pfip-num")], [
    common.money_view(amount, "BRL", discreet),
  ])
}

/// A result: gain or loss keeps its sign, so color is never the only signal.
fn result_td(amount: String, discreet: Bool) -> Element(msg) {
  html.td([attribute.class("pfip-num")], [
    common.signed_money_view(amount, "BRL", discreet),
  ])
}

fn optional_money_td(amount: Option(String), discreet: Bool) -> Element(msg) {
  html.td([attribute.class("pfip-num")], [
    common.optional_brl_view(amount, discreet, "Sem valor declarado"),
  ])
}

fn pct_td(pct: String) -> Element(msg) {
  html.td([attribute.class("pfip-num")], [
    element.text(format.format_percent(pct)),
  ])
}

fn quantity_td(quantity: String, discreet: Bool) -> Element(msg) {
  html.td([attribute.class("pfip-num")], [
    common.quantity_view(quantity, discreet),
  ])
}

fn kv(label: String, value: Element(msg)) -> Element(msg) {
  html.div([attribute.class("pfip-kv-row")], [
    html.dt([attribute.class("type-meta-bold")], [element.text(label)]),
    html.dd([attribute.class("type-ui pfip-num")], [value]),
  ])
}

fn money_kv(label: String, amount: String, discreet: Bool) -> Element(msg) {
  kv(label, common.money_view(amount, "BRL", discreet))
}

fn kpi_card(label: String, value: Element(msg)) -> Element(msg) {
  controls.card("pfip-change-card", [], [
    html.span([attribute.class("type-meta-bold")], [element.text(label)]),
    html.span([attribute.class("type-metric pfip-num")], [value]),
  ])
}

pub fn review_badge() -> Element(msg) {
  badge.view(badge.Warning, "A conferir")
}

fn reason_text(reason: TaxReviewReason) -> String {
  case reason.refers_to {
    [] -> reason.message
    refs -> reason.message <> " (" <> string.join(refs, ", ") <> ")"
  }
}

/// The reasons of a category or item, listed next to it.
fn review_list(reasons: List(TaxReviewReason)) -> Element(msg) {
  case reasons {
    [] -> element.none()
    _ ->
      html.ul(
        [attribute.class("pfip-warning-list pfip-tax-review-list")],
        list.map(reasons, fn(reason) {
          html.li([attribute.class("type-meta")], [
            icons.warning(icons.Inline),
            html.span([], [element.text(reason_text(reason))]),
          ])
        }),
      )
  }
}

/// The reasons of a whole result (month, year, block), as a notice.
fn review_notice(reasons: List(TaxReviewReason)) -> Element(msg) {
  case reasons {
    [] -> element.none()
    _ ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--warning"),
          attribute.role("note"),
        ],
        [
          icons.warning(icons.Inline),
          html.div([], [
            html.p([attribute.class("type-meta-bold")], [
              element.text("A conferir"),
            ]),
            html.ul(
              [attribute.class("pfip-plain-list")],
              list.map(reasons, fn(reason) {
                html.li([attribute.class("type-meta")], [
                  element.text(reason_text(reason)),
                ])
              }),
            ),
          ]),
        ],
      )
  }
}

/// A row spanning the table, under the row it explains.
fn review_row(columns: Int, reasons: List(TaxReviewReason)) -> Element(Msg) {
  html.tr([attribute.class("pfip-tax-review-row")], [
    html.td([attribute.colspan(columns)], [review_list(reasons)]),
  ])
}

fn note_row(columns: Int, text: String) -> Element(Msg) {
  html.tr([attribute.class("pfip-tax-review-row")], [
    html.td([attribute.colspan(columns)], [meta(text)]),
  ])
}

/// A period without a tax rule set: the platform says since when it assesses.
fn rules_unavailable_notice(title: String, err: ApiError) -> Element(Msg) {
  html.div(
    [
      attribute.class("pfip-notice pfip-notice--warning"),
      attribute.role("note"),
    ],
    [
      icons.info(icons.Inline),
      html.div([], [
        html.p([attribute.class("type-ui-bold")], [element.text(title)]),
        html.p([attribute.class("type-ui")], [
          // The hint names a tool between backticks, for the model; the page
          // shows the name plain, as it does elsewhere.
          element.text(humanize_periods(string.replace(err.message, "`", ""))),
        ]),
      ]),
    ],
  )
}

fn is_rules_unavailable(err: ApiError) -> Bool {
  err.code == "rules_unavailable"
}

// ---------------------------------------------------------------------------
// 1. Mês
// ---------------------------------------------------------------------------

fn render_month_section(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  let title = case model.month {
    Some(month) -> "Apuração de " <> month_label(month)
    None -> "Apuração do mês"
  }
  let body = case model.month_data {
    NotAsked -> [meta("Escolha um mês para ver a apuração.")]
    Loading -> [common.loading_state("apuração do mês")]
    Failed(err) ->
      case is_rules_unavailable(err) {
        True -> [
          rules_unavailable_notice(
            "Sem apuração para "
              <> month_label(option.unwrap(model.month, "este mês")),
            err,
          ),
        ]
        False -> [
          common.error_state(
            "Não foi possível carregar a apuração do mês",
            err,
            RetryAll,
          ),
        ]
      }
    Loaded(data) -> month_body(data, discreet)
  }
  section("tax-month-title", title, highlight_class, body)
}

fn month_body(data: TaxMonthResponse, discreet: Bool) -> List(Element(Msg)) {
  [
    meta(case data.closed {
      True -> "Mês encerrado."
      False -> "Mês em andamento: a apuração ainda pode mudar."
    }),
    review_notice(data.review_reasons),
    html.div([attribute.class("pfip-kpi-grid")], [
      kpi_card(
        "Imposto da bolsa",
        common.money_view(data.exchange_tax_brl, "BRL", discreet),
      ),
      kpi_card(
        "A pagar na bolsa, depois do IRRF",
        common.money_view(data.exchange_tax_due_brl, "BRL", discreet),
      ),
      kpi_card(
        "A pagar em criptoativos",
        common.money_view(data.crypto_tax_due_brl, "BRL", discreet),
      ),
    ]),
    categories_table(data.categories, discreet),
    limits_list(data.categories, discreet),
    subsection("IRRF", [
      html.dl([attribute.class("pfip-kv-list")], [
        money_kv("Registrado nos lançamentos", data.irrf.recorded_brl, discreet),
        money_kv(
          "Esperado pela regra, só informativo",
          data.irrf.expected_brl,
          discreet,
        ),
        money_kv(
          "Saldo de meses anteriores",
          data.irrf.balance_before_brl,
          discreet,
        ),
        money_kv("Usado no mês", data.irrf.used_brl, discreet),
        money_kv(
          "Saldo para o mês seguinte",
          data.irrf.balance_after_brl,
          discreet,
        ),
      ]),
      meta("Só o IRRF registrado nos lançamentos abate o imposto."),
    ]),
    operations_block(data, discreet),
  ]
}

const category_columns = 8

fn categories_table(
  categories: List(TaxCategoryAssessment),
  discreet: Bool,
) -> Element(Msg) {
  case categories {
    [] -> meta("Nenhuma categoria apurada neste mês.")
    _ ->
      table(
        "Apuração por categoria",
        [
          text_th("Categoria"),
          num_th("Vendas"),
          num_th("Resultado"),
          num_th("Ganho isento"),
          num_th("Prejuízo compensado"),
          num_th("Base"),
          num_th("Alíquota"),
          num_th("Imposto"),
        ],
        list.flat_map(categories, fn(c) { category_rows(c, discreet) }),
      )
  }
}

fn category_rows(
  c: TaxCategoryAssessment,
  discreet: Bool,
) -> List(Element(Msg)) {
  let main =
    html.tr([], [
      html.th([attribute.scope("row")], [
        html.span([], [element.text(category_label(c.category))]),
        case c.needs_review {
          True -> html.span([], [element.text(" "), review_badge()])
          False -> element.none()
        },
      ]),
      money_td(c.sales_total_brl, discreet),
      result_td(c.result_brl, discreet),
      money_td(c.exempt_gain_brl, discreet),
      money_td(c.loss_used_brl, discreet),
      money_td(c.tax_base_brl, discreet),
      pct_td(c.rate_pct),
      money_td(c.tax_brl, discreet),
    ])
  let lines =
    list.map(c.lines, fn(line) {
      html.tr([attribute.class("pfip-tax-subrow")], [
        html.th([attribute.scope("row")], [
          html.span([attribute.class("type-meta")], [
            element.text(line_label(line.line)),
          ]),
          case line.exempt {
            True ->
              html.span([], [
                element.text(" "),
                badge.view(badge.Positive, "Isento"),
              ])
            False -> element.none()
          },
        ]),
        money_td(line.sales_total_brl, discreet),
        result_td(line.result_brl, discreet),
        html.td([attribute.colspan(category_columns - 3)], []),
      ])
    })
  let reasons = case c.review_reasons {
    [] -> []
    reasons -> [review_row(category_columns, reasons)]
  }
  [main, ..list.append(lines, reasons)]
}

/// The exemption limits and the crypto reporting of the month. The limits are
/// public rules, shown in discreet mode; the person's sales are not.
fn limits_list(
  categories: List(TaxCategoryAssessment),
  discreet: Bool,
) -> Element(Msg) {
  let items =
    list.flat_map(categories, fn(c) {
      let exemption = case c.exemption {
        Some(e) -> [
          html.li([attribute.class("type-meta")], [
            element.text(
              "Isenção em " <> category_label(c.category) <> ": vendas de ",
            ),
            common.money_view(e.sales_total_brl, "BRL", discreet),
            element.text(
              " no mês, para o limite de "
              <> format.format_money(e.limit_brl, "BRL", False)
              <> ". ",
            ),
            case e.applied {
              True -> badge.view(badge.Positive, "Isenção aplicada")
              False -> badge.view(badge.Neutral, "Sem isenção")
            },
          ]),
        ]
        None -> []
      }
      let reporting = case c.reporting {
        Some(r) -> [
          html.li([attribute.class("type-meta")], [
            element.text("Operações fora da custódia brasileira: "),
            common.money_view(r.operations_total_brl, "BRL", discreet),
            element.text(
              " no mês, para o limite de "
              <> format.format_money(r.limit_brl, "BRL", False)
              <> ". ",
            ),
            case r.exceeded {
              True -> badge.view(badge.Warning, "Acima do limite")
              False -> badge.view(badge.Neutral, "Dentro do limite")
            },
            case string.trim(r.note) {
              "" -> element.none()
              note -> html.span([], [element.text(" " <> note)])
            },
          ]),
        ]
        None -> []
      }
      list.append(exemption, reporting)
    })
  case items {
    [] -> element.none()
    _ -> html.ul([attribute.class("pfip-plain-list")], items)
  }
}

fn operations_block(data: TaxMonthResponse, discreet: Bool) -> Element(Msg) {
  let ops = data.operations
  let count_text = case ops.count {
    0 -> "Nenhuma venda apurada neste mês."
    1 -> "1 operação no mês."
    n -> int.to_string(n) <> " operações no mês."
  }
  subsection("Operações do mês", [
    meta(count_text),
    case ops.truncated {
      True ->
        meta(
          "A lista mostra as primeiras "
          <> int.to_string(list.length(ops.items))
          <> " de "
          <> int.to_string(ops.count)
          <> " operações.",
        )
      False -> element.none()
    },
    case ops.items {
      [] -> element.none()
      items ->
        table(
          "Vendas apuradas no mês",
          [
            text_th("Data"),
            text_th("Ativo"),
            text_th("Categoria"),
            num_th("Quantidade"),
            num_th("Venda"),
            num_th("Custos"),
            num_th("Custo de aquisição"),
            num_th("Resultado"),
          ],
          list.map(items, fn(op) { operation_row(op, discreet) }),
        )
    },
  ])
}

fn operation_row(op: TaxOperation, discreet: Bool) -> Element(Msg) {
  html.tr([], [
    html.td([], [element.text(format.format_date(op.date))]),
    html.th([attribute.scope("row")], [
      html.a(
        [
          attribute.class("pfip-link"),
          attribute.href(
            route.to_href(route.AssetDetail(
              asset_id: op.asset_id,
              account_id: Some(op.account_id),
              return_to: None,
            )),
          ),
        ],
        [element.text(op.asset)],
      ),
    ]),
    html.td([], [
      element.text(category_label(op.category)),
      case op.day_trade {
        True ->
          html.span([], [
            element.text(" "),
            badge.view(badge.Info, "Day trade"),
          ])
        False -> element.none()
      },
    ]),
    quantity_td(op.quantity, discreet),
    money_td(op.sale_brl, discreet),
    money_td(op.fees_brl, discreet),
    money_td(op.cost_brl, discreet),
    result_td(op.result_brl, discreet),
  ])
}

// ---------------------------------------------------------------------------
// 2. DARFs
// ---------------------------------------------------------------------------

fn render_darf_section(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  let scope_text = case model.year {
    Some(year) -> "DARFs de " <> int.to_string(year) <> "."
    None -> "DARFs do ano corrente e todos os que ainda estão a pagar."
  }
  let body = case model.darfs {
    NotAsked -> [meta("Aguardando consulta.")]
    Loading -> [common.loading_state("DARFs")]
    Failed(err) ->
      case is_rules_unavailable(err) {
        True -> [rules_unavailable_notice("Sem DARFs para este período", err)]
        False -> [
          common.error_state(
            "Não foi possível carregar os DARFs",
            err,
            RetryAll,
          ),
        ]
      }
    Loaded(data) -> darf_body(model, data, discreet)
  }
  section(
    "tax-darfs-title",
    "DARFs",
    highlight_class <> " pfip-region--delay-1",
    [meta(scope_text), ..body],
  )
}

fn darf_body(
  model: Model,
  data: TaxDarfListResponse,
  discreet: Bool,
) -> List(Element(Msg)) {
  let has = fn(check: fn(Darf) -> Bool) { list.any(data.items, check) }
  let prompt = payment_prompt(data.items)
  [
    case data.items {
      [] -> meta("Nenhum DARF neste período.")
      items ->
        table(
          "DARFs por período e tributo, em " <> format.format_date(data.as_of),
          [
            text_th("Período"),
            text_th("Tributo"),
            num_th("Código"),
            num_th("Valor do período"),
            num_th("Acumulado"),
            num_th("Pago"),
            num_th("Saldo"),
            text_th("Vencimento"),
            text_th("Situação"),
          ],
          list.map(items, fn(d) { darf_row(model, d, discreet) }),
        )
    },
    case has(fn(d) { d.overdue }) {
      True ->
        html.div(
          [
            attribute.class("pfip-notice pfip-notice--critical"),
            attribute.role("note"),
          ],
          [
            icons.warning(icons.Inline),
            html.span([], [
              element.text(
                "DARF vencido: o pagamento em atraso leva multa e juros, que a plataforma não calcula.",
              ),
            ]),
          ],
        )
      False -> element.none()
    },
    case has(fn(d) { d.status == "waived" }) {
      True ->
        meta(
          "Dispensado: abaixo do valor mínimo de um DARF. O valor passa ao período seguinte, na coluna Acumulado.",
        )
      False -> element.none()
    },
    html.dl([attribute.class("pfip-kv-list")], [
      money_kv("A pagar nos DARFs listados", data.totals.due_brl, discreet),
      money_kv("Pago nos DARFs listados", data.totals.paid_brl, discreet),
    ]),
    meta(
      "O pagamento é registrado pela IA, com tax_payment_record. A plataforma não emite nem paga DARF.",
    ),
    ai_prompt.view(
      prompt,
      clipboard.state(model.clipboard, "payment"),
      Clipboard(clipboard.Copy("payment", prompt)),
    ),
  ]
}

fn darf_row(model: Model, d: Darf, discreet: Bool) -> Element(Msg) {
  let paid_on = case d.payments {
    [] -> element.none()
    payments ->
      html.span([attribute.class("type-meta")], [
        element.text(
          " em "
          <> string.join(
            list.map(payments, fn(p) { format.format_date(p.paid_on) }),
            ", ",
          ),
        ),
      ])
  }
  html.tr(
    [
      case d.overdue {
        True -> attribute.class("pfip-row--overdue")
        False -> attribute.none()
      },
    ],
    [
      html.th([attribute.scope("row")], [
        html.a(
          [
            attribute.class("pfip-link"),
            attribute.href(
              route.to_href(route.Tax(month: Some(d.period), year: model.year)),
            ),
          ],
          [element.text(month_label(d.period))],
        ),
      ]),
      html.td([], [element.text(d.label)]),
      html.td([attribute.class("pfip-num")], [element.text(d.revenue_code)]),
      money_td(d.amount_brl, discreet),
      money_td(d.carried_in_brl, discreet),
      html.td([attribute.class("pfip-num")], [
        common.money_view(d.paid_brl, "BRL", discreet),
        paid_on,
      ]),
      money_td(d.balance_brl, discreet),
      html.td([], [element.text(format.format_date(d.due_date))]),
      html.td([], [darf_status_badge(d)]),
    ],
  )
}

// ---------------------------------------------------------------------------
// 3. Prejuízos a compensar
// ---------------------------------------------------------------------------

fn render_losses_section(model: Model, discreet: Bool) -> Element(Msg) {
  let prompt = carryforward_prompt()
  let carryforward = [
    meta(
      "Prejuízo de antes do histórico registrado entra como saldo inicial, informado pela IA com tax_carryforward_set.",
    ),
    ai_prompt.view(
      prompt,
      clipboard.state(model.clipboard, "carryforward"),
      Clipboard(clipboard.Copy("carryforward", prompt)),
    ),
  ]
  let body = case model.month_data {
    NotAsked -> [meta("Escolha um mês para ver os saldos.")]
    Loading -> [common.loading_state("prejuízos a compensar")]
    Failed(_) -> carryforward
    Loaded(data) -> [
      meta(
        "Saldo de cada categoria no fim de " <> month_label(data.month) <> ".",
      ),
      // Crypto losses are not carried forward: the platform sends no balance.
      table(
        "Prejuízos a compensar por categoria",
        [
          text_th("Categoria"),
          num_th("No início do mês"),
          num_th("Compensado no mês"),
          num_th("No fim do mês"),
        ],
        data.categories
          |> list.filter(fn(c) { c.category != "crypto" })
          |> list.map(fn(c) {
            html.tr([], [
              html.th([attribute.scope("row")], [
                element.text(category_label(c.category)),
              ]),
              money_td(c.loss_before_brl, discreet),
              money_td(c.loss_used_brl, discreet),
              money_td(c.loss_after_brl, discreet),
            ])
          }),
      ),
      meta(
        "O prejuízo no exterior é apurado por ano: veja o bloco Exterior, na visão anual.",
      ),
      ..carryforward
    ]
  }
  section(
    "tax-losses-title",
    "Prejuízos a compensar",
    " pfip-region--delay-2",
    body,
  )
}

// ---------------------------------------------------------------------------
// 4. Ano
// ---------------------------------------------------------------------------

fn render_year_section(
  model: Model,
  discreet: Bool,
  highlight_class: String,
) -> Element(Msg) {
  let title = case effective_year(model) {
    Some(year) -> "Ano de " <> int.to_string(year)
    None -> "Visão anual"
  }
  let body = case model.year_data {
    NotAsked -> [meta("Escolha um ano para ver os blocos da declaração.")]
    Loading -> [common.loading_state("visão anual")]
    Failed(err) ->
      case is_rules_unavailable(err) {
        True -> [
          rules_unavailable_notice(
            "Sem relatório anual para "
              <> case effective_year(model) {
              Some(year) -> int.to_string(year)
              None -> "este ano"
            },
            err,
          ),
        ]
        False -> [
          common.error_state(
            "Não foi possível carregar a visão anual",
            err,
            RetryAll,
          ),
        ]
      }
    Loaded(data) -> year_body(data, discreet)
  }
  section(
    "tax-year-title",
    title,
    highlight_class <> " pfip-region--delay-3",
    body,
  )
}

fn year_body(data: TaxYearResponse, discreet: Bool) -> List(Element(Msg)) {
  [
    meta(
      case data.closed {
        True -> "Ano encerrado."
        False -> "Ano em andamento: os blocos ainda são parciais."
      }
      <> case data.rule_set_id {
        "" -> ""
        id -> " Conjunto de regras " <> id <> "."
      },
    ),
    review_notice(data.review_reasons),
    html.div([attribute.class("pfip-tax-blocks")], [
      assets_block(data.assets, discreet),
      income_block(
        "exempt-income",
        "Rendimentos isentos",
        data.exempt_income,
        False,
        discreet,
      ),
      income_block(
        "exclusive-income",
        "Tributação exclusiva",
        data.exclusive_income,
        True,
        discreet,
      ),
      case data.review_income.items {
        [] -> element.none()
        _ ->
          income_block(
            "review-income",
            "Rendimentos a conferir",
            data.review_income,
            True,
            discreet,
          )
      },
      variable_income_block(data.variable_income, discreet),
      crypto_block(data.crypto, discreet),
      case data.foreign {
        Some(foreign) -> foreign_block(foreign, discreet)
        None -> element.none()
      },
      year_losses_block(data, discreet),
      withholding_block(data.withholding_checks, discreet),
      case data.come_cotas {
        [] -> element.none()
        items -> come_cotas_block(items, discreet)
      },
      balance_accounts_block(data.balance_accounts, discreet),
      case data.minimum_tax_components {
        Some(components) -> minimum_tax_block(components, discreet)
        None -> element.none()
      },
    ]),
  ]
}

/// A block of the annual report, in a section that opens and closes. The
/// summary carries "A conferir" when something inside needs a check.
fn block(
  key: String,
  title: String,
  flagged: Bool,
  body: List(Element(Msg)),
) -> Element(Msg) {
  html.details(
    [attribute.class("pfip-tax-block"), attribute.id("tax-block-" <> key)],
    [
      html.summary([attribute.class("pfip-tax-block-summary")], [
        html.span([attribute.class("type-ui-bold")], [element.text(title)]),
        case flagged {
          True -> review_badge()
          False -> element.none()
        },
      ]),
      html.div([attribute.class("pfip-tax-block-body")], body),
    ],
  )
}

const asset_columns = 7

fn assets_block(items: List(TaxAssetItem), discreet: Bool) -> Element(Msg) {
  block("assets", "Bens e Direitos", list.any(items, fn(i) { i.needs_review }), [
    case items {
      [] -> meta("Nenhum bem com posição no ano ou no ano anterior.")
      _ ->
        table(
          "Posição em 31 de dezembro do ano anterior e do ano, pelo custo de aquisição",
          [
            num_th("Grupo e código"),
            text_th("Ativo"),
            text_th("Conta"),
            num_th("Quantidade no início"),
            num_th("Custo no início"),
            num_th("Quantidade no fim"),
            num_th("Custo no fim"),
          ],
          list.flat_map(items, fn(i) { asset_rows(i, discreet) }),
        )
    },
    meta(
      "A plataforma lista todos os itens; os valores mínimos que obrigam a declarar cada um ficam com você.",
    ),
  ])
}

fn asset_rows(item: TaxAssetItem, discreet: Bool) -> List(Element(Msg)) {
  let main =
    html.tr([], [
      html.td([attribute.class("pfip-num")], [
        element.text(item.group <> "/" <> item.code),
        case code_status_label(item.code_status) {
          Some(label) ->
            html.span([], [
              element.text(" "),
              badge.view(badge.Warning, label),
            ])
          None -> element.none()
        },
      ]),
      html.th([attribute.scope("row")], [
        html.span([], [element.text(item.asset)]),
        case item.asset_name {
          "" -> element.none()
          name ->
            html.span([attribute.class("type-meta")], [
              element.text(" · " <> name),
            ])
        },
      ]),
      html.td([], [
        html.span([], [element.text(item.account)]),
        case item.institution {
          "" -> element.none()
          institution ->
            html.span([attribute.class("type-meta")], [
              element.text(" · " <> institution),
            ])
        },
      ]),
      quantity_td(item.quantity_start, discreet),
      money_td(item.cost_start_brl, discreet),
      quantity_td(item.quantity_end, discreet),
      money_td(item.cost_end_brl, discreet),
    ])
  let note = case item.note {
    Some(text) if text != "" -> [note_row(asset_columns, text)]
    _ -> []
  }
  let reasons = case item.review_reasons {
    [] -> []
    reasons -> [review_row(asset_columns, reasons)]
  }
  [main, ..list.append(note, reasons)]
}

fn income_block(
  key: String,
  title: String,
  income: TaxIncomeBlock,
  show_withholding: Bool,
  discreet: Bool,
) -> Element(Msg) {
  let head = case show_withholding {
    True -> [
      text_th("Rendimento"),
      text_th("Ativo"),
      num_th("Bruto"),
      num_th("Retido"),
      num_th("Líquido"),
    ]
    False -> [text_th("Rendimento"), text_th("Ativo"), num_th("Valor")]
  }
  let columns = list.length(head)
  block(key, title, list.any(income.items, fn(i) { i.needs_review }), [
    case income.items {
      [] -> meta("Nenhum rendimento neste bloco no ano.")
      items ->
        html.div([attribute.class("pfip-table-scroll")], [
          html.table([attribute.class("pfip-table")], [
            html.caption([], [element.text(title <> ", por ativo")]),
            html.thead([], [html.tr([], head)]),
            html.tbody(
              [],
              list.flat_map(items, fn(i) {
                income_rows(i, show_withholding, columns, discreet)
              }),
            ),
            html.tfoot([], [
              html.tr([], [
                html.th(
                  [attribute.scope("row"), attribute.colspan(columns - 1)],
                  [element.text("Total do bloco")],
                ),
                money_td(income.total_brl, discreet),
              ]),
            ]),
          ]),
        ])
    },
  ])
}

fn income_rows(
  item: TaxIncomeItem,
  show_withholding: Bool,
  columns: Int,
  discreet: Bool,
) -> List(Element(Msg)) {
  let label_cell =
    html.th([attribute.scope("row")], [
      element.text(item.label),
      case item.needs_review {
        True -> html.span([], [element.text(" "), review_badge()])
        False -> element.none()
      },
    ])
  let asset_cell = html.td([], [element.text(option.unwrap(item.asset, "—"))])
  let values = case show_withholding {
    True -> [
      money_td(item.gross_brl, discreet),
      money_td(item.withheld_brl, discreet),
      money_td(item.amount_brl, discreet),
    ]
    False -> [money_td(item.amount_brl, discreet)]
  }
  let note = case item.note {
    Some(text) if text != "" -> [note_row(columns, text)]
    _ -> []
  }
  [html.tr([], [label_cell, asset_cell, ..values]), ..note]
}

fn variable_income_block(
  rows: List(TaxVariableIncomeRow),
  discreet: Bool,
) -> Element(Msg) {
  block(
    "variable-income",
    "Renda variável",
    list.any(rows, fn(r) { r.needs_review }),
    [
      case rows {
        [] -> meta("Nenhum mês apurado no ano.")
        _ ->
          html.div([attribute.class("pfip-table-scroll")], [
            html.table([attribute.class("pfip-table")], [
              html.caption([], [
                element.text(
                  "Renda variável na bolsa, mês a mês e por categoria",
                ),
              ]),
              html.thead([], [
                html.tr([], [
                  text_th("Mês"),
                  text_th("Categoria"),
                  num_th("Resultado"),
                  num_th("Ganho isento"),
                  num_th("Prejuízo compensado"),
                  num_th("Base"),
                  num_th("Imposto"),
                  num_th("IRRF registrado"),
                  num_th("IRRF usado"),
                  num_th("Imposto devido"),
                  num_th("Pago"),
                ]),
              ]),
              ..list.map(rows, fn(row) { variable_income_month(row, discreet) })
            ]),
          ])
      },
    ],
  )
}

/// One month: a row per category, with the month's IRRF, tax due and payment
/// spanning them.
fn variable_income_month(
  row: TaxVariableIncomeRow,
  discreet: Bool,
) -> Element(Msg) {
  let span = int.max(1, list.length(row.categories))
  let month_cells = [
    html.th([attribute.scope("rowgroup"), attribute.rowspan(span)], [
      element.text(month_label(row.month)),
      case row.needs_review {
        True -> html.span([], [element.text(" "), review_badge()])
        False -> element.none()
      },
    ]),
  ]
  let totals_cells =
    list.map(
      [row.irrf_recorded_brl, row.irrf_used_brl, row.tax_due_brl, row.paid_brl],
      fn(amount) {
        html.td([attribute.class("pfip-num"), attribute.rowspan(span)], [
          common.money_view(amount, "BRL", discreet),
        ])
      },
    )
  let category_cells = fn(c: types.TaxVariableIncomeCategory) {
    [
      html.td([], [element.text(category_label(c.category))]),
      result_td(c.result_brl, discreet),
      money_td(c.exempt_gain_brl, discreet),
      money_td(c.loss_used_brl, discreet),
      money_td(c.tax_base_brl, discreet),
      money_td(c.tax_brl, discreet),
    ]
  }
  let rows = case row.categories {
    [] -> [
      html.tr(
        [],
        list.flatten([
          month_cells,
          [html.td([attribute.colspan(6)], [])],
          totals_cells,
        ]),
      ),
    ]
    [first, ..rest] -> [
      html.tr(
        [],
        list.flatten([month_cells, category_cells(first), totals_cells]),
      ),
      ..list.map(rest, fn(c) { html.tr([], category_cells(c)) })
    ]
  }
  html.tbody([], rows)
}

fn crypto_block(rows: List(TaxCryptoMonthRow), discreet: Bool) -> Element(Msg) {
  block("crypto", "Criptoativos", list.any(rows, fn(r) { r.needs_review }), [
    case rows {
      [] -> meta("Nenhum mês apurado no ano.")
      _ ->
        table(
          "Criptoativos em custódia brasileira, mês a mês",
          [
            text_th("Mês"),
            num_th("Vendas"),
            num_th("Resultado"),
            num_th("Ganho isento"),
            num_th("Base"),
            num_th("Imposto"),
            num_th("Pago"),
          ],
          list.map(rows, fn(r) {
            html.tr([], [
              html.th([attribute.scope("row")], [
                element.text(month_label(r.month)),
                case r.needs_review {
                  True -> html.span([], [element.text(" "), review_badge()])
                  False -> element.none()
                },
              ]),
              money_td(r.sales_total_brl, discreet),
              result_td(r.result_brl, discreet),
              money_td(r.exempt_gain_brl, discreet),
              money_td(r.tax_base_brl, discreet),
              money_td(r.tax_brl, discreet),
              money_td(r.paid_brl, discreet),
            ])
          }),
        )
    },
  ])
}

fn foreign_block(f: TaxForeignYear, discreet: Bool) -> Element(Msg) {
  block("foreign", "Exterior", f.needs_review, [
    review_list(f.review_reasons),
    html.dl([attribute.class("pfip-kv-list")], [
      money_kv("Vendas", f.sales_total_brl, discreet),
      money_kv("Rendimentos", f.income_brl, discreet),
      money_kv("Ganhos", f.gains_brl, discreet),
      money_kv("Perdas", f.losses_brl, discreet),
      kv(
        "Resultado do ano",
        common.signed_money_view(f.result_brl, "BRL", discreet),
      ),
      money_kv("Prejuízo no início do ano", f.loss_before_brl, discreet),
      money_kv("Prejuízo compensado", f.loss_used_brl, discreet),
      money_kv("Prejuízo no fim do ano", f.loss_after_brl, discreet),
      money_kv("Base", f.tax_base_brl, discreet),
      kv("Alíquota", element.text(format.format_percent(f.rate_pct))),
      money_kv("Imposto antes do abatimento", f.tax_before_credit_brl, discreet),
      money_kv("Imposto pago no exterior", f.foreign_tax_paid_brl, discreet),
      money_kv("Abatimento", f.foreign_tax_credit_brl, discreet),
      money_kv("Imposto estimado", f.tax_brl, discreet),
    ]),
    meta(
      "O imposto do exterior não vira DARF: é estimado aqui e pago na declaração anual.",
    ),
    case f.credits {
      [] -> element.none()
      credits ->
        table(
          "Abatimento do imposto pago no exterior, por rendimento",
          [
            text_th("Data"),
            text_th("Ativo"),
            num_th("Bruto"),
            num_th("Retido no exterior"),
            num_th("Teto do abatimento"),
            num_th("Abatimento"),
          ],
          list.map(credits, fn(c) {
            html.tr([], [
              html.td([], [element.text(format.format_date(c.date))]),
              html.th([attribute.scope("row")], [
                element.text(option.unwrap(c.asset, "—")),
                case c.fx_buy_rate_missing {
                  True ->
                    html.span([], [
                      element.text(" "),
                      badge.view(badge.Warning, "Sem câmbio de compra"),
                    ])
                  False -> element.none()
                },
              ]),
              money_td(c.gross_brl, discreet),
              money_td(c.withheld_brl, discreet),
              money_td(c.limit_brl, discreet),
              money_td(c.credit_brl, discreet),
            ])
          }),
        )
    },
  ])
}

fn year_losses_block(data: TaxYearResponse, discreet: Bool) -> Element(Msg) {
  block("loss-balances", "Prejuízos a compensar em 31 de dezembro", False, [
    case data.loss_balances {
      [] -> meta("Nenhum saldo de prejuízo.")
      items ->
        table(
          "Saldo de prejuízo por categoria no fim do ano",
          [text_th("Categoria"), num_th("Saldo")],
          list.map(items, fn(b) {
            html.tr([], [
              html.th([attribute.scope("row")], [
                element.text(category_label(b.category)),
              ]),
              money_td(b.loss_brl, discreet),
            ])
          }),
        )
    },
    html.dl([attribute.class("pfip-kv-list")], [
      money_kv("IRRF não usado no ano", data.irrf_unused_brl, discreet),
    ]),
  ])
}

const withholding_columns = 6

fn withholding_block(
  checks: List(TaxWithholdingCheck),
  discreet: Bool,
) -> Element(Msg) {
  block("withholding", "Conferência das retenções", checks != [], [
    case checks {
      [] -> meta("Nenhuma retenção registrada diferente da regra.")
      _ ->
        table(
          "Retenções registradas diferentes da regra",
          [
            text_th("Data ou mês"),
            text_th("Tipo"),
            text_th("Ativo"),
            num_th("Esperado"),
            num_th("Registrado"),
            num_th("Diferença"),
          ],
          list.flat_map(checks, fn(c) {
            [
              html.tr([], [
                html.td([], [element.text(period_label(c.period))]),
                html.th([attribute.scope("row")], [
                  element.text(withholding_kind_label(c.kind)),
                ]),
                html.td([], [element.text(option.unwrap(c.asset, "—"))]),
                money_td(c.expected_brl, discreet),
                money_td(c.recorded_brl, discreet),
                money_td(c.difference_brl, discreet),
              ]),
              case c.message {
                "" -> element.none()
                message -> note_row(withholding_columns, message)
              },
            ]
          }),
        )
    },
    meta(
      "A plataforma não corrige o lançamento: confira o informe e corrija pela IA, se for o caso.",
    ),
  ])
}

fn come_cotas_block(
  items: List(TaxComeCotasItem),
  discreet: Bool,
) -> Element(Msg) {
  block("come-cotas", "Imposto antecipado em cotas (come-cotas)", False, [
    table(
      "Cotas recolhidas pelos fundos",
      [text_th("Data"), text_th("Ativo"), num_th("Cotas recolhidas")],
      list.map(items, fn(i) {
        html.tr([], [
          html.td([], [element.text(format.format_date(i.date))]),
          html.th([attribute.scope("row")], [element.text(i.asset)]),
          quantity_td(i.quantity, discreet),
        ])
      }),
    ),
  ])
}

const balance_columns = 5

fn balance_accounts_block(
  items: List(TaxBalanceAccount),
  discreet: Bool,
) -> Element(Msg) {
  block(
    "balance-accounts",
    "Contas de saldo",
    list.any(items, fn(i) { i.needs_review }),
    [
      case items {
        [] -> meta("Nenhuma conta acompanhada por saldo.")
        _ ->
          table(
            "Resultado declarado das contas acompanhadas por saldo",
            [
              text_th("Conta"),
              num_th("Valor no início"),
              num_th("Valor no fim"),
              num_th("Depósitos líquidos"),
              num_th("Resultado declarado"),
            ],
            list.flat_map(items, fn(i) {
              [
                html.tr([], [
                  html.th([attribute.scope("row")], [
                    element.text(i.account),
                    case i.needs_review {
                      True -> html.span([], [element.text(" "), review_badge()])
                      False -> element.none()
                    },
                  ]),
                  optional_money_td(i.value_start_brl, discreet),
                  optional_money_td(i.value_end_brl, discreet),
                  money_td(i.net_deposits_brl, discreet),
                  html.td(
                    [attribute.class("pfip-num")],
                    case i.declared_result_brl {
                      Some(amount) -> [
                        common.signed_money_view(amount, "BRL", discreet),
                      ]
                      None -> [
                        html.span(
                          [attribute.aria_label("Sem os dois valores")],
                          [
                            element.text("—"),
                          ],
                        ),
                      ]
                    },
                  ),
                ]),
                case i.note {
                  "" -> element.none()
                  note -> note_row(balance_columns, note)
                },
              ]
            }),
          )
      },
    ],
  )
}

fn minimum_tax_block(c: TaxMinimumComponents, discreet: Bool) -> Element(Msg) {
  block("minimum-tax", "Componentes do imposto mínimo", False, [
    html.dl([attribute.class("pfip-kv-list")], [
      money_kv("Dividendos", c.dividends_brl, discreet),
      money_kv("Juros sobre capital próprio", c.jcp_brl, discreet),
      kv(
        "Resultado líquido na bolsa",
        common.signed_money_view(c.exchange_net_result_brl, "BRL", discreet),
      ),
      kv(
        "Resultado no exterior",
        common.signed_money_view(c.foreign_result_brl, "BRL", discreet),
      ),
      money_kv("Retido sobre dividendos", c.dividend_tax_withheld_brl, discreet),
    ]),
    case string.trim(c.note) {
      "" -> element.none()
      note -> meta(note)
    },
  ])
}
