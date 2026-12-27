//// Accessible chart wrapper over the `<pfip-chart>` custom element with an
//// equivalent keyboard-accessible HTML `<table>` toggle ("Ver tabela" / "Ver gráfico").
////
//// Per `docs/interface/design/dados-e-graficos.md` and `componentes-e-estados.md`:
//// - Every chart exposes "Ver tabela" (and "Ver gráfico" to return) preserving
////   period, recorte, units, point order, quality warnings, and discreet mode.
//// - In discreet mode (`discreet == True`), ZERO raw absolute values are placed
////   in HTML text, attributes, or serialized `<pfip-chart>` JSON payloads.

import format
import gleam/json.{type Json}
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/string
import lustre/attribute
import lustre/element.{type Element}
import lustre/element/html
import lustre/event
import ui/controls
import ui/icons

/// Presentation mode toggled by the user.
pub type ViewMode {
  ChartView
  TableView
}

/// A single observation in a line chart series (e.g. net worth evolution).
/// `value` is `None` for a gap in the series (which breaks the plotted line).
/// `formatted_value` is pre-formatted via `format.gleam` from exact decimal text.
pub type LinePoint {
  LinePoint(
    date: String,
    label: String,
    value: Option(Float),
    formatted_value: String,
    partial_coverage: Bool,
  )
}

/// Configuration for a line chart (e.g. "Evolução do patrimônio").
pub type LineSeries {
  LineSeries(
    id: String,
    title: String,
    subtitle: String,
    period_label: String,
    currency: String,
    points: List(LinePoint),
    quality_notice: Option(String),
  )
}

/// A single item in a horizontal bar chart (e.g. composition by allocation class).
pub type BarItem {
  BarItem(
    label: String,
    share_pct: Float,
    formatted_pct: String,
    formatted_value: String,
    has_value: Bool,
  )
}

/// Configuration for a horizontal bar chart (e.g. "Composição por classe").
pub type HorizontalBarSeries {
  HorizontalBarSeries(
    id: String,
    title: String,
    subtitle: String,
    denominator_label: String,
    items: List(BarItem),
    quality_notice: Option(String),
  )
}

/// One line of a multi-series chart: the portfolio (`primary`) or a reference.
pub type SeriesLine {
  SeriesLine(key: String, label: String, primary: Bool, points: List(LinePoint))
}

/// Several lines over a common period, in percent (e.g. "Rentabilidade e
/// referências"). Relative values: the chart stays visible in discreet mode.
pub type MultiLineSeries {
  MultiLineSeries(
    id: String,
    title: String,
    subtitle: String,
    period_label: String,
    lines: List(SeriesLine),
    quality_notice: Option(String),
  )
}

/// One stacked segment (e.g. one income type in a month).
pub type StackSegment {
  StackSegment(key: String, value: Float, formatted_value: String)
}

/// One bar of a stacked bar chart; `formatted_total` comes from the domain.
pub type StackGroup {
  StackGroup(
    label: String,
    axis_label: String,
    total: Float,
    formatted_total: String,
    segments: List(StackSegment),
  )
}

/// Vertical stacked bars with a legend by segment key (e.g. "Proventos por mês e tipo").
pub type StackedBarSeries {
  StackedBarSeries(
    id: String,
    title: String,
    subtitle: String,
    period_label: String,
    currency: String,
    legend: List(#(String, String)),
    groups: List(StackGroup),
    quality_notice: Option(String),
  )
}

/// Opening and closing totals, or a signed component between them.
pub type WaterfallKind {
  WaterfallTotal
  WaterfallDelta
}

pub type WaterfallStep {
  WaterfallStep(
    label: String,
    kind: WaterfallKind,
    value: Float,
    formatted_value: String,
  )
}

/// Waterfall from an opening total to a closing total, through components
/// delivered by the domain (e.g. "Decomposição da variação do patrimônio").
pub type WaterfallSeries {
  WaterfallSeries(
    id: String,
    title: String,
    subtitle: String,
    period_label: String,
    currency: String,
    steps: List(WaterfallStep),
    quality_notice: Option(String),
  )
}

/// The range between two percentiles at one date (e.g. 10th and 90th of the
/// simulation runs). `formatted` comes from `format.gleam`.
pub type BandPoint {
  BandPoint(date: String, low: Float, high: Float, formatted: String)
}

/// Projected net worth, one line per assumption scenario (the `primary` one
/// first), in money, with the optional percentile band (e.g. "Projeção").
pub type ProjectionSeries {
  ProjectionSeries(
    id: String,
    title: String,
    subtitle: String,
    period_label: String,
    currency: String,
    lines: List(SeriesLine),
    band: List(BandPoint),
    band_label: String,
    quality_notice: Option(String),
  )
}

/// Typed chart specification owned in Gleam; JS `<pfip-chart>` knows nothing of domain rules.
pub type ChartSpec {
  Line(LineSeries)
  HorizontalBar(HorizontalBarSeries)
  MultiLine(MultiLineSeries)
  StackedBar(StackedBarSeries)
  Waterfall(WaterfallSeries)
  Projection(ProjectionSeries)
}

/// Encodes a `ChartSpec` to JSON for `<pfip-chart>`, stripping all absolute
/// monetary amounts whenever `discreet` is True.
pub fn encode_spec(spec: ChartSpec, discreet: Bool) -> Json {
  case spec {
    Line(series) ->
      json.object([
        #("kind", json.string("line")),
        #("id", json.string(series.id)),
        #("title", json.string(series.title)),
        #("currency", json.string(series.currency)),
        #("discreet", json.bool(discreet)),
        #("only_absolute", json.bool(True)),
        #("points", case discreet {
          True -> json.array([], of: fn(x) { x })
          False ->
            json.array(series.points, of: fn(pt) {
              json.object([
                #("date", json.string(format.format_date(pt.date))),
                #("label", json.string(pt.label)),
                #("value", json.nullable(pt.value, of: json.float)),
                #("formatted_value", json.string(pt.formatted_value)),
                #("partial_coverage", json.bool(pt.partial_coverage)),
              ])
            })
        }),
      ])

    HorizontalBar(series) ->
      json.object([
        #("kind", json.string("horizontal_bar")),
        #("id", json.string(series.id)),
        #("title", json.string(series.title)),
        #("denominator_label", json.string(series.denominator_label)),
        #("discreet", json.bool(discreet)),
        #("only_absolute", json.bool(False)),
        #(
          "items",
          json.array(series.items, of: fn(item) {
            let safe_value = case discreet, item.has_value {
              True, _ -> "•••"
              False, False -> "—"
              False, True -> item.formatted_value
            }
            json.object([
              #("label", json.string(item.label)),
              #("share_pct", json.float(item.share_pct)),
              #("formatted_pct", json.string(item.formatted_pct)),
              #("formatted_value", json.string(safe_value)),
            ])
          }),
        ),
      ])

    MultiLine(series) ->
      json.object([
        #("kind", json.string("multi_line")),
        #("id", json.string(series.id)),
        #("title", json.string(series.title)),
        #("unit", json.string("pct")),
        #("discreet", json.bool(discreet)),
        #("only_absolute", json.bool(False)),
        #(
          "lines",
          json.array(series.lines, of: fn(line) {
            json.object([
              #("key", json.string(line.key)),
              #("label", json.string(line.label)),
              #("primary", json.bool(line.primary)),
              #(
                "points",
                json.array(line.points, of: fn(pt) {
                  json.object([
                    #("date", json.string(format.format_date(pt.date))),
                    #("iso", json.string(pt.date)),
                    #("label", json.string(pt.label)),
                    #("value", json.nullable(pt.value, of: json.float)),
                    #("formatted_value", json.string(pt.formatted_value)),
                  ])
                }),
              ),
            ])
          }),
        ),
      ])

    Projection(series) ->
      json.object([
        #("kind", json.string("multi_line")),
        #("id", json.string(series.id)),
        #("title", json.string(series.title)),
        #("unit", json.string("money")),
        #("currency", json.string(series.currency)),
        #("discreet", json.bool(discreet)),
        #("only_absolute", json.bool(True)),
        #("band_label", json.string(series.band_label)),
        #("lines", case discreet {
          True -> json.array([], of: fn(x) { x })
          False ->
            json.array(series.lines, of: fn(line) {
              json.object([
                #("key", json.string(line.key)),
                #("label", json.string(line.label)),
                #("primary", json.bool(line.primary)),
                #(
                  "points",
                  json.array(line.points, of: fn(pt) {
                    json.object([
                      #("date", json.string(format.format_date(pt.date))),
                      #("iso", json.string(pt.date)),
                      #("label", json.string(pt.label)),
                      #("value", json.nullable(pt.value, of: json.float)),
                      #("formatted_value", json.string(pt.formatted_value)),
                    ])
                  }),
                ),
              ])
            })
        }),
        #("band", case discreet {
          True -> json.array([], of: fn(x) { x })
          False ->
            json.array(series.band, of: fn(b) {
              json.object([
                #("iso", json.string(b.date)),
                #("low", json.float(b.low)),
                #("high", json.float(b.high)),
                #("formatted", json.string(b.formatted)),
              ])
            })
        }),
      ])

    StackedBar(series) ->
      json.object([
        #("kind", json.string("stacked_bar")),
        #("id", json.string(series.id)),
        #("title", json.string(series.title)),
        #("currency", json.string(series.currency)),
        #("discreet", json.bool(discreet)),
        #("only_absolute", json.bool(True)),
        #(
          "legend",
          json.array(series.legend, of: fn(pair) {
            json.object([
              #("key", json.string(pair.0)),
              #("label", json.string(pair.1)),
            ])
          }),
        ),
        #("groups", case discreet {
          True -> json.array([], of: fn(x) { x })
          False ->
            json.array(series.groups, of: fn(group) {
              json.object([
                #("label", json.string(group.label)),
                #("axis_label", json.string(group.axis_label)),
                #("total", json.float(group.total)),
                #("formatted_total", json.string(group.formatted_total)),
                #(
                  "segments",
                  json.array(group.segments, of: fn(seg) {
                    json.object([
                      #("key", json.string(seg.key)),
                      #("value", json.float(seg.value)),
                      #("formatted_value", json.string(seg.formatted_value)),
                    ])
                  }),
                ),
              ])
            })
        }),
      ])

    Waterfall(series) ->
      json.object([
        #("kind", json.string("waterfall")),
        #("id", json.string(series.id)),
        #("title", json.string(series.title)),
        #("currency", json.string(series.currency)),
        #("discreet", json.bool(discreet)),
        #("only_absolute", json.bool(True)),
        #("steps", case discreet {
          True -> json.array([], of: fn(x) { x })
          False ->
            json.array(series.steps, of: fn(step) {
              json.object([
                #("label", json.string(step.label)),
                #(
                  "kind",
                  json.string(case step.kind {
                    WaterfallTotal -> "total"
                    WaterfallDelta -> "delta"
                  }),
                ),
                #("value", json.float(step.value)),
                #("formatted_value", json.string(step.formatted_value)),
              ])
            })
        }),
      ])
  }
}

/// Renders the complete chart block with header, optional extra controls
/// (e.g. period selector), quality notice, toggle button ("Ver tabela" / "Ver gráfico"),
/// and either `<pfip-chart>` or the equivalent accessible `<table>`.
pub fn view(
  spec: ChartSpec,
  mode: ViewMode,
  discreet: Bool,
  on_toggle: msg,
  header_extra: List(Element(msg)),
) -> Element(msg) {
  view_with_summary(spec, mode, discreet, on_toggle, header_extra, [])
}

/// Keeps context and key figures visible in both chart and table modes.
pub fn view_with_summary(
  spec: ChartSpec,
  mode: ViewMode,
  discreet: Bool,
  on_toggle: msg,
  header_extra: List(Element(msg)),
  summary: List(Element(msg)),
) -> Element(msg) {
  let #(chart_id, title, subtitle, quality_notice) = case spec {
    Line(s) -> #(s.id, s.title, s.subtitle, s.quality_notice)
    HorizontalBar(s) -> #(s.id, s.title, s.subtitle, s.quality_notice)
    MultiLine(s) -> #(s.id, s.title, s.subtitle, s.quality_notice)
    Projection(s) -> #(s.id, s.title, s.subtitle, s.quality_notice)
    StackedBar(s) -> #(s.id, s.title, s.subtitle, s.quality_notice)
    Waterfall(s) -> #(s.id, s.title, s.subtitle, s.quality_notice)
  }

  let notice_node = case quality_notice {
    Some(notice) if notice != "" ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--warning"),
          attribute.role("note"),
        ],
        [icons.warning(icons.Inline), html.span([], [element.text(notice)])],
      )
    _ -> element.none()
  }

  let body_node = case mode {
    ChartView -> render_chart_stage(spec, discreet)
    TableView -> render_equivalent_table(spec, discreet)
  }

  frame(
    chart_id,
    title,
    subtitle,
    list.append(header_extra, [
      toggle_button(mode, [
        attribute.type_("button"),
        event.on_click(on_toggle),
      ]),
    ]),
    list.append(summary, [notice_node, body_node]),
  )
}

fn toggle_button(
  mode: ViewMode,
  attributes: List(attribute.Attribute(msg)),
) -> Element(msg) {
  let #(toggle_icon, toggle_label) = case mode {
    ChartView -> #(icons.table(icons.Inline), "Ver tabela")
    TableView -> #(icons.chart(icons.Inline), "Ver gráfico")
  }
  controls.button(controls.Secondary)
  |> controls.compact
  |> controls.view(attributes, [
    toggle_icon,
    html.span([], [element.text(toggle_label)]),
  ])
}

/// Holds the room of the "Ver tabela" / "Ver gráfico" button while the data
/// is on its way, so the controls beside it do not move when the chart
/// arrives. Hidden from sight, from the keyboard and from screen readers.
pub fn toggle_placeholder(mode: ViewMode) -> Element(msg) {
  html.span(
    [
      attribute.class("pfip-chart-toggle-pending"),
      attribute.attribute("aria-hidden", "true"),
      attribute.attribute("inert", ""),
    ],
    [toggle_button(mode, [attribute.type_("button"), attribute.tabindex(-1)])],
  )
}

/// Keeps a chart's title and controls in place while its data changes.
pub fn frame(
  chart_id: String,
  title: String,
  subtitle: String,
  tools: List(Element(msg)),
  body: List(Element(msg)),
) -> Element(msg) {
  controls.card_as(
    html.section,
    "pfip-chart-block",
    [
      attribute.id("chart-block-" <> chart_id),
      attribute.aria_labelledby("chart-title-" <> chart_id),
    ],
    [
      html.div([attribute.class("pfip-chart-header")], [
        html.div([attribute.class("pfip-chart-titles")], [
          html.h2(
            [
              attribute.id("chart-title-" <> chart_id),
              attribute.class("type-section-title"),
            ],
            [element.text(title)],
          ),
          case subtitle {
            "" -> element.none()
            text -> html.p([attribute.class("type-meta")], [element.text(text)])
          },
        ]),
        html.div([attribute.class("pfip-chart-controls")], tools),
      ]),
      ..body
    ],
  )
}

/// Charts whose marks encode absolute amounts are hidden in discreet mode:
/// returns their title and period label.
fn absolute_chart_label(spec: ChartSpec) -> Option(#(String, String)) {
  case spec {
    Line(s) -> Some(#(s.title, s.period_label))
    StackedBar(s) -> Some(#(s.title, s.period_label))
    Waterfall(s) -> Some(#(s.title, s.period_label))
    Projection(s) -> Some(#(s.title, s.period_label))
    HorizontalBar(_) | MultiLine(_) -> None
  }
}

fn render_chart_stage(spec: ChartSpec, discreet: Bool) -> Element(msg) {
  case absolute_chart_label(spec), discreet {
    Some(#(title, period_label)), True ->
      html.div(
        [attribute.class("pfip-chart-discreet"), attribute.role("status")],
        [
          icons.eye_off(icons.Nav),
          html.p([attribute.class("type-ui-bold")], [
            element.text("Gráfico oculto no modo discreto"),
          ]),
          html.p([attribute.class("type-meta")], [
            element.text(title <> " (" <> period_label <> ") — "),
            element.text("desative o modo discreto para exibir valores."),
          ]),
        ],
      )

    _, _ -> {
      let spec_json = encode_spec(spec, discreet)
      let summary = accessible_summary(spec, discreet)
      html.div([attribute.class("pfip-chart-stage")], [
        element.element(
          "pfip-chart",
          [
            attribute.attribute("data-spec", json.to_string(spec_json)),
            attribute.property("spec", spec_json),
            attribute.aria_label(summary),
          ],
          [],
        ),
      ])
    }
  }
}

fn render_equivalent_table(spec: ChartSpec, discreet: Bool) -> Element(msg) {
  case spec {
    Line(series) -> {
      let caption_text =
        series.title
        <> " — "
        <> series.period_label
        <> " ("
        <> series.currency
        <> ")"

      let rows =
        list.map(series.points, fn(pt) {
          let value_cell = case discreet, pt.value {
            True, _ -> masked_value_cell()
            False, None ->
              html.td(
                [
                  attribute.class("pfip-num"),
                  attribute.aria_label("Valor ausente"),
                ],
                [element.text("—")],
              )
            False, Some(_) ->
              html.td([attribute.class("pfip-num")], [
                element.text(pt.formatted_value),
              ])
          }

          let coverage_text = case pt.value, pt.partial_coverage {
            None, _ -> "Sem retrato"
            Some(_), True -> "Cobertura parcial"
            Some(_), False -> "Completo"
          }

          html.tr([], [
            html.td([], [element.text(format.format_date(pt.date))]),
            value_cell,
            html.td([], [element.text(coverage_text)]),
          ])
        })

      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [element.text(caption_text)]),
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [element.text("Data")]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Valor (" <> series.currency <> ")"),
              ]),
              html.th([attribute.scope("col")], [element.text("Cobertura")]),
            ]),
          ]),
          html.tbody([], rows),
        ]),
      ])
    }

    HorizontalBar(series) -> {
      let caption_text = series.title <> " — " <> series.denominator_label

      let rows =
        list.map(series.items, fn(item) {
          let value_cell = case discreet, item.has_value {
            True, _ -> masked_value_cell()
            False, False ->
              html.td(
                [
                  attribute.class("pfip-num"),
                  attribute.aria_label("Valor ausente"),
                ],
                [element.text("—")],
              )
            False, True ->
              html.td([attribute.class("pfip-num")], [
                element.text(item.formatted_value),
              ])
          }

          html.tr([], [
            html.td([], [element.text(item.label)]),
            html.td([attribute.class("pfip-num")], [
              element.text(item.formatted_pct),
            ]),
            value_cell,
          ])
        })

      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [element.text(caption_text)]),
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [element.text("Classe")]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Participação"),
              ]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Valor"),
              ]),
            ]),
          ]),
          html.tbody([], rows),
        ]),
      ])
    }

    MultiLine(_) | StackedBar(_) | Waterfall(_) ->
      render_extra_table(spec, discreet)

    Projection(series) -> projection_table(series, discreet)
  }
}

fn render_extra_table(spec: ChartSpec, discreet: Bool) -> Element(msg) {
  case spec {
    MultiLine(series) -> {
      let dates = case series.lines {
        [first, ..] -> list.map(first.points, fn(pt) { pt.date })
        [] -> []
      }
      let rows =
        list.map(dates, fn(date) {
          html.tr(
            [],
            list.flatten([
              [html.td([], [element.text(format.format_date(date))])],
              list.map(series.lines, fn(line) {
                case list.find(line.points, fn(pt) { pt.date == date }) {
                  Ok(pt) if pt.value != None ->
                    html.td([attribute.class("pfip-num")], [
                      element.text(pt.formatted_value),
                    ])
                  _ -> missing_value_cell()
                }
              }),
            ]),
          )
        })
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [
            element.text(
              series.title <> " — " <> series.period_label <> " (acumulado, %)",
            ),
          ]),
          html.thead([], [
            html.tr(
              [],
              list.flatten([
                [html.th([attribute.scope("col")], [element.text("Data")])],
                list.map(series.lines, fn(line) {
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [element.text(line.label)],
                  )
                }),
              ]),
            ),
          ]),
          html.tbody([], rows),
        ]),
      ])
    }

    Projection(series) -> projection_table(series, discreet)

    StackedBar(series) -> {
      let rows =
        list.map(series.groups, fn(group) {
          html.tr(
            [],
            list.flatten([
              [html.td([], [element.text(group.label)])],
              list.map(series.legend, fn(pair) {
                case list.find(group.segments, fn(seg) { seg.key == pair.0 }) {
                  Ok(seg) ->
                    case discreet {
                      True -> masked_value_cell()
                      False ->
                        html.td([attribute.class("pfip-num")], [
                          element.text(seg.formatted_value),
                        ])
                    }
                  Error(Nil) -> missing_value_cell()
                }
              }),
              [
                case discreet {
                  True -> masked_value_cell()
                  False ->
                    html.td([attribute.class("pfip-num type-ui-bold")], [
                      element.text(group.formatted_total),
                    ])
                },
              ],
            ]),
          )
        })
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [
            element.text(
              series.title
              <> " — "
              <> series.period_label
              <> " ("
              <> series.currency
              <> ")",
            ),
          ]),
          html.thead([], [
            html.tr(
              [],
              list.flatten([
                [html.th([attribute.scope("col")], [element.text("Mês")])],
                list.map(series.legend, fn(pair) {
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [element.text(pair.1)],
                  )
                }),
                [
                  html.th(
                    [attribute.scope("col"), attribute.class("pfip-num")],
                    [element.text("Total")],
                  ),
                ],
              ]),
            ),
          ]),
          html.tbody([], rows),
        ]),
      ])
    }

    Waterfall(series) -> {
      let rows =
        list.map(series.steps, fn(step) {
          let label_cell = case step.kind {
            WaterfallTotal ->
              html.th([attribute.scope("row")], [element.text(step.label)])
            WaterfallDelta -> html.td([], [element.text(step.label)])
          }
          html.tr([], [
            label_cell,
            case discreet {
              True -> masked_value_cell()
              False ->
                html.td([attribute.class("pfip-num")], [
                  element.text(step.formatted_value),
                ])
            },
          ])
        })
      html.div([attribute.class("pfip-table-scroll")], [
        html.table([attribute.class("pfip-table")], [
          html.caption([], [
            element.text(
              series.title
              <> " — "
              <> series.period_label
              <> " ("
              <> series.currency
              <> ")",
            ),
          ]),
          html.thead([], [
            html.tr([], [
              html.th([attribute.scope("col")], [element.text("Parcela")]),
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text("Valor"),
              ]),
            ]),
          ]),
          html.tbody([], rows),
        ]),
      ])
    }

    Line(_) | HorizontalBar(_) -> element.none()
  }
}

fn missing_value_cell() -> Element(msg) {
  html.td([attribute.class("pfip-num"), attribute.aria_label("Valor ausente")], [
    element.text("—"),
  ])
}

fn masked_value_cell() -> Element(msg) {
  html.td([attribute.class("pfip-num")], [
    html.span(
      [
        attribute.class("pfip-discreet-mask"),
        attribute.aria_label("Valor oculto"),
      ],
      [element.text("•••")],
    ),
  ])
}

fn accessible_summary(spec: ChartSpec, discreet: Bool) -> String {
  case spec {
    Line(series) ->
      case discreet {
        True -> series.title <> ": gráfico oculto no modo discreto"
        False ->
          series.title
          <> " ("
          <> series.period_label
          <> ", "
          <> series.currency
          <> ")"
      }

    HorizontalBar(series) ->
      case discreet {
        True ->
          series.title
          <> " — "
          <> series.denominator_label
          <> " (valores absolutos ocultos no modo discreto)"
        False -> series.title <> " — " <> series.denominator_label
      }

    MultiLine(series) ->
      series.title
      <> " ("
      <> series.period_label
      <> "): "
      <> string.join(list.map(series.lines, fn(l) { l.label }), ", ")

    StackedBar(series) ->
      case discreet {
        True -> series.title <> ": gráfico oculto no modo discreto"
        False -> series.title <> " (" <> series.period_label <> ")"
      }

    Projection(series) ->
      case discreet {
        True -> series.title <> ": gráfico oculto no modo discreto"
        False ->
          series.title
          <> " ("
          <> series.period_label
          <> "): "
          <> string.join(list.map(series.lines, fn(l) { l.label }), ", ")
      }

    Waterfall(series) ->
      case discreet {
        True -> series.title <> ": gráfico oculto no modo discreto"
        False -> series.title <> " (" <> series.period_label <> ")"
      }
  }
}

/// The equivalent table of a projection: one row per date, one column per
/// scenario, and the band. Absolute values are masked in discreet mode.
fn projection_table(series: ProjectionSeries, discreet: Bool) -> Element(msg) {
  let dates = case series.lines {
    [first, ..] -> list.map(first.points, fn(pt) { pt.date })
    [] -> []
  }
  let has_band = series.band != []
  let value_cell = fn(text: String) {
    case discreet {
      True -> masked_value_cell()
      False -> html.td([attribute.class("pfip-num")], [element.text(text)])
    }
  }
  let rows =
    list.map(dates, fn(date) {
      html.tr(
        [],
        list.flatten([
          [html.td([], [element.text(format.format_date(date))])],
          list.map(series.lines, fn(line) {
            case list.find(line.points, fn(pt) { pt.date == date }) {
              Ok(pt) if pt.value != None -> value_cell(pt.formatted_value)
              _ -> missing_value_cell()
            }
          }),
          case has_band {
            False -> []
            True ->
              case list.find(series.band, fn(b) { b.date == date }) {
                Ok(b) -> [value_cell(b.formatted)]
                Error(Nil) -> [missing_value_cell()]
              }
          },
        ]),
      )
    })
  html.div([attribute.class("pfip-table-scroll")], [
    html.table([attribute.class("pfip-table")], [
      html.caption([], [
        element.text(
          series.title
          <> " — "
          <> series.period_label
          <> " ("
          <> series.currency
          <> ")",
        ),
      ]),
      html.thead([], [
        html.tr(
          [],
          list.flatten([
            [html.th([attribute.scope("col")], [element.text("Data")])],
            list.map(series.lines, fn(line) {
              html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                element.text(line.label),
              ])
            }),
            case has_band {
              True -> [
                html.th([attribute.scope("col"), attribute.class("pfip-num")], [
                  element.text(series.band_label),
                ]),
              ]
              False -> []
            },
          ]),
        ),
      ]),
      html.tbody([], rows),
    ]),
  ])
}
