//// Application shell for PFIP Phase 1: Patrimônio consolidado.
////
//// Implements:
//// - Skip-to-content link ("Ir para o conteúdo")
//// - Fixed glass top bar with PFIP brand mark, global "Dado mais antigo",
////   pending count badge linking to /system, separate Tema popover trigger,
////   and separate Modo discreto toggle (`aria-pressed`)
//// - Theme menu with Sistema / Claro / Escuro + Reduzir transparência
//// - Phases 1–9 16-item sidebar in three titled groups, always open (Q-80):
////   Patrimônio (Visão geral, Contas, Posições, Lançamentos, Rentabilidade,
////   Proventos), Planejamento (Alocação, Fluxo de caixa, Risco, Metas, Impostos) and
////   Operação (Importações, Relatórios, Alertas, Auditoria, Sistema)
//// - Narrow-screen drawer sidebar over `scrim`
//// - SSE live-connection status banner on disconnect/reconnecting

import api/types.{type AlertCounts, AlertCounts}
import format
import gleam/int
import gleam/list
import gleam/option.{type Option, None, Some}
import gleass/menu
import gleass/popup
import lustre/attribute
import lustre/element.{type Element}
import lustre/element/html
import lustre/event
import route.{type Route}
import ui/controls
import ui/icons

/// Local theme preference persisted in browser storage.
pub type ThemePref {
  System
  Light
  Dark
}

/// Server-Sent Events (`/api/v1/events`) connection state.
pub type SseStatus {
  Connected
  Reconnecting
  Disconnected
}

/// What the top bar knows about data quality.
pub type QualityStatus {
  /// The first `data_quality_get` has not answered yet: the top bar keeps the
  /// room of the date and the status so nothing moves when it answers.
  QualityLoading
  /// Number of open data-quality issues; zero is shown as "Em dia".
  QualityKnown(pending: Int)
  /// The request failed before any answer: no status is claimed.
  QualityUnavailable
}

/// Configuration for rendering the global application shell.
pub type ShellConfig(msg) {
  ShellConfig(
    current_route: Route,
    oldest_data: Option(String),
    /// Data-quality issues (`data_quality_get`), for the status beside the
    /// freshness date.
    quality: QualityStatus,
    pending_imports_count: Int,
    /// Open alerts for the bell (`alert_list` with `status: ["open"]`); `None`
    /// until loaded.
    open_alerts: Option(AlertCounts),
    alert_preview: Element(msg),
    theme: ThemePref,
    reduced_transparency: Bool,
    discreet: Bool,
    /// Popups drop their glass for opaque surfaces.
    solid_glass: Bool,
    theme_menu_open: Bool,
    mobile_nav_open: Bool,
    sse_status: SseStatus,
    on_select_theme: fn(ThemePref) -> msg,
    on_toggle_reduced_transparency: msg,
    on_theme_menu_open: fn(Bool) -> msg,
    on_toggle_discreet: msg,
    on_toggle_mobile_nav: msg,
    on_close_mobile_nav: msg,
  )
}

type NavSection {
  NavOverview
  NavPositions
  NavAccounts
  NavEntries
  NavImports
  NavAllocation
  NavPerformance
  NavIncome
  NavCashflow
  NavRisk
  NavGoals
  NavTax
  NavReports
  NavAlerts
  NavAudit
  NavSystem
}

/// Converts a `ThemePref` to its canonical `data-theme` string.
pub fn theme_to_string(theme: ThemePref) -> String {
  case theme {
    System -> "system"
    Light -> "light"
    Dark -> "dark"
  }
}

/// Parses a persisted theme string into `ThemePref`.
pub fn theme_from_string(value: String) -> ThemePref {
  case value {
    "light" -> Light
    "dark" -> Dark
    _ -> System
  }
}

/// Portuguese label for the current theme choice.
pub fn theme_label(theme: ThemePref) -> String {
  case theme {
    System -> "Sistema"
    Light -> "Claro"
    Dark -> "Escuro"
  }
}

/// Renders the complete PFIP Phase 1 shell around `content`.
pub fn view(config: ShellConfig(msg), content: Element(msg)) -> Element(msg) {
  let active_section = route_section(config.current_route)

  html.div([attribute.class("pfip-app")], [
    // Skip-to-content link (first focusable element)
    html.a(
      [
        attribute.class("pfip-skip-link"),
        attribute.href("#main-content"),
      ],
      [element.text("Ir para o conteúdo")],
    ),
    // Fixed glass top bar
    render_topbar(config),
    // Narrow-screen drawer sidebar + scrim
    render_mobile_drawer(config, active_section),
    // Body layout: fixed sidebar + main content
    html.div([attribute.class("pfip-body")], [
      html.nav(
        [
          attribute.class("pfip-sidebar"),
          attribute.aria_label("Navegação principal"),
        ],
        [render_nav_list(active_section, config.pending_imports_count, None)],
      ),
      html.main(
        [
          attribute.id("main-content"),
          attribute.class("pfip-main"),
          attribute.tabindex(-1),
        ],
        [render_sse_banner(config.sse_status, config.oldest_data), content],
      ),
    ]),
  ])
}

fn render_topbar(config: ShellConfig(msg)) -> Element(msg) {
  let freshness_node = case config.oldest_data, config.quality {
    Some(iso), _ if iso != "" ->
      html.span([attribute.class("pfip-topbar-freshness")], [
        element.text("Dado mais antigo " <> format.format_date(iso)),
      ])
    _, QualityLoading ->
      // Same text shape as the answer, so the status beside it stays put.
      html.span(
        [
          attribute.class(
            "pfip-topbar-freshness pfip-shimmer pfip-skeleton-text",
          ),
          attribute.attribute("aria-hidden", "true"),
        ],
        [element.text("Dado mais antigo 00/00/0000")],
      )
    _, _ ->
      html.span([attribute.class("pfip-topbar-freshness")], [
        element.text("Dado mais antigo: Data indisponível"),
      ])
  }

  let pending_node = case config.quality {
    QualityLoading ->
      html.span(
        [
          attribute.class("pfip-pending-link pfip-pending-link--pending"),
          attribute.attribute("aria-hidden", "true"),
        ],
        [
          icons.check(icons.Inline),
          html.span([attribute.class("pfip-compact-label")], [
            element.text("Em dia"),
          ]),
        ],
      )
    QualityUnavailable -> element.none()
    QualityKnown(0) ->
      html.a(
        [
          attribute.href("/system"),
          attribute.class("pfip-pending-link pfip-pending-link--ok"),
          attribute.aria_label("Qualidade dos dados: Em dia"),
        ],
        [
          icons.check(icons.Inline),
          html.span([attribute.class("pfip-compact-label")], [
            element.text("Em dia"),
          ]),
        ],
      )
    QualityKnown(n) -> {
      let count = int.to_string(n)
      let suffix = case n {
        1 -> "pendência"
        _ -> "pendências"
      }
      html.a(
        [
          attribute.href("/system"),
          attribute.class("pfip-pending-link pfip-pending-link--warning"),
          attribute.aria_label(
            count <> " " <> suffix <> " de qualidade de dados",
          ),
        ],
        [
          icons.warning(icons.Inline),
          html.span([attribute.class("pfip-count-badge")], [
            element.text(count),
            html.span([attribute.class("pfip-compact-label")], [
              element.text(suffix),
            ]),
          ]),
        ],
      )
    }
  }

  let discreet_icon = case config.discreet {
    True -> icons.eye_off(icons.Nav)
    False -> icons.eye(icons.Nav)
  }

  html.header([attribute.class("pfip-topbar"), attribute.role("banner")], [
    html.div([attribute.class("pfip-topbar-left")], [
      controls.button(controls.Secondary)
        |> controls.compact
        |> controls.class("pfip-menu-toggle")
        |> controls.view(
          [
            attribute.type_("button"),
            attribute.id("pfip-menu-toggle"),
            attribute.aria_label("Menu"),
            attribute.aria_expanded(config.mobile_nav_open),
            attribute.aria_controls("pfip-mobile-drawer"),
            event.on_click(config.on_toggle_mobile_nav),
          ],
          [
            icons.menu(icons.Nav),
            html.span([attribute.class("pfip-compact-label")], [
              element.text("Menu"),
            ]),
          ],
        ),
      html.a(
        [
          attribute.href("/"),
          attribute.class("pfip-brand"),
          attribute.aria_label("PFIP — Ir para Visão geral"),
        ],
        [
          icons.brand_mark(),
          html.span([attribute.class("pfip-brand-name")], [element.text("PFIP")]),
        ],
      ),
      html.div([attribute.class("pfip-topbar-meta")], [
        freshness_node,
        pending_node,
      ]),
    ]),
    html.div([attribute.class("pfip-topbar-right")], [
      element.element("pfip-alert-preview", [], [
        render_alert_bell(config.open_alerts),
        html.div(
          [
            attribute.id("alert-preview"),
            attribute.attribute("popover", "manual"),
            attribute.class("pfip-alert-preview"),
          ],
          [config.alert_preview],
        ),
      ]),
      render_theme_menu(config),
      // Separate Discreet Mode toggle button with its own border
      controls.button(controls.Secondary)
        |> controls.compact
        |> controls.pressed(config.discreet)
        |> controls.view(
          [
            attribute.type_("button"),
            attribute.aria_label("Modo discreto"),
            event.on_click(config.on_toggle_discreet),
          ],
          [
            discreet_icon,
            html.span([attribute.class("pfip-compact-label")], [
              element.text("Modo discreto"),
            ]),
          ],
        ),
    ]),
  ])
}

/// Bell with the count of `open` alerts, in the colour of the highest severity
/// and with the number written out (`fase-5-rotinas-e-avisos.md`, 3.4).
pub fn render_alert_bell(open_alerts: Option(AlertCounts)) -> Element(msg) {
  let href = route.to_href(route.Alerts(route.default_alerts_tab, None, None))
  let #(tone, label) = case open_alerts {
    None -> #("neutral", "Alertas")
    Some(AlertCounts(total: 0, ..)) -> #("neutral", "Nenhum alerta aberto")
    Some(counts) -> {
      let tone = case counts.urgent > 0, counts.attention > 0 {
        True, _ -> "critical"
        False, True -> "warning"
        False, False -> "info"
      }
      let label = case counts.total {
        1 -> "1 alerta aberto"
        n -> int.to_string(n) <> " alertas abertos"
      }
      #(tone, label)
    }
  }
  let count_node = case open_alerts {
    Some(AlertCounts(total: n, ..)) if n > 0 ->
      html.span([attribute.class("pfip-bell-count")], [
        element.text(int.to_string(n)),
      ])
    // While the count is on its way, its slot is held so the bell, the
    // theme and discreet buttons beside it do not move when it arrives.
    None ->
      html.span(
        [
          attribute.class("pfip-bell-count pfip-bell-count--pending"),
          attribute.attribute("aria-hidden", "true"),
        ],
        [element.text("0")],
      )
    _ -> element.none()
  }
  controls.button(controls.Secondary)
  |> controls.compact
  |> controls.class("pfip-bell pfip-bell--" <> tone)
  |> controls.view_link(
    [
      attribute.href(href),
      attribute.aria_label(label),
      attribute.attribute("aria-controls", "alert-preview"),
      attribute.aria_expanded(False),
    ],
    [icons.bell(icons.Nav), count_node],
  )
}

fn render_theme_menu(config: ShellConfig(msg)) -> Element(msg) {
  menu.new([
    icons.theme(icons.Nav),
    html.span([attribute.class("pfip-compact-label")], [element.text("Tema")]),
  ])
  |> menu.aria_label("Tema: " <> theme_label(config.theme))
  |> menu.align(popup.End)
  |> menu.trigger_class("pfip-gleass-theme-trigger")
  |> menu.class("pfip-gleass-theme-menu")
  |> menu.open(config.theme_menu_open)
  |> menu.on_open_change(config.on_theme_menu_open)
  |> menu.solid(config.solid_glass)
  |> menu.view([
    menu.radios(
      value: theme_to_string(config.theme),
      on_change: fn(value) { config.on_select_theme(theme_from_string(value)) },
      choices: [
        #("system", "Sistema"),
        #("light", "Claro"),
        #("dark", "Escuro"),
      ],
    ),
    menu.separator(),
    menu.checkbox(
      "reduced-transparency",
      "Reduzir transparência",
      checked: config.reduced_transparency,
      on_change: fn(_) { config.on_toggle_reduced_transparency },
    ),
  ])
}

fn render_mobile_drawer(
  config: ShellConfig(msg),
  active_section: Option(NavSection),
) -> Element(msg) {
  case config.mobile_nav_open {
    False -> element.none()
    True ->
      html.dialog(
        [
          attribute.id("pfip-mobile-drawer"),
          attribute.class("pfip-drawer-dialog"),
          attribute.aria_label("Menu de navegação"),
        ],
        [
          html.div([attribute.class("pfip-drawer")], [
            html.div([attribute.class("pfip-drawer-header")], [
              html.span([attribute.class("type-ui-bold")], [
                element.text("Navegação"),
              ]),
              controls.button(controls.Ghost)
                |> controls.compact
                |> controls.view(
                  [
                    attribute.type_("button"),
                    attribute.aria_label("Fechar menu"),
                    attribute.autofocus(True),
                    event.on_click(config.on_close_mobile_nav),
                  ],
                  [icons.close(icons.Nav)],
                ),
            ]),
            html.nav([attribute.aria_label("Navegação principal")], [
              render_nav_list(
                active_section,
                config.pending_imports_count,
                None,
              ),
            ]),
          ]),
        ],
      )
  }
}

fn render_nav_list(
  active_section: Option(NavSection),
  pending_imports_count: Int,
  on_item_click: Option(msg),
) -> Element(msg) {
  html.div(
    [attribute.class("pfip-nav-groups")],
    list.map(nav_groups(), fn(group) {
      let #(title, items) = group
      html.div([attribute.class("pfip-nav-group")], [
        html.p(
          [attribute.class("pfip-nav-group-title"), attribute.aria_hidden(True)],
          [
            element.text(title),
          ],
        ),
        render_nav_items(
          title,
          items,
          active_section,
          pending_imports_count,
          on_item_click,
        ),
      ])
    }),
  )
}

/// The 15 Phases 1–6 menu items in three titled groups (`docs/interface/dashboard.md`, Q-80).
pub fn nav_group_labels() -> List(#(String, List(#(String, String)))) {
  list.map(nav_groups(), fn(group) {
    #(group.0, list.map(group.1, fn(item) { #(item.1, item.2) }))
  })
}

fn nav_groups() -> List(#(String, List(#(NavSection, String, String)))) {
  [
    #("Patrimônio", [
      #(NavOverview, "/", "Visão geral"),
      #(NavAccounts, "/accounts", "Contas"),
      #(NavPositions, "/positions", "Posições"),
      #(NavEntries, "/entries", "Lançamentos"),
      #(NavPerformance, "/performance", "Rentabilidade"),
      #(NavIncome, "/income", "Proventos"),
    ]),
    #("Planejamento", [
      #(NavAllocation, "/allocation", "Alocação"),
      #(NavCashflow, "/cashflow", "Fluxo de caixa"),
      #(NavRisk, "/risk", "Risco"),
      #(NavGoals, "/goals", "Metas"),
      #(NavTax, "/tax", "Impostos"),
    ]),
    #("Operação", [
      #(NavImports, "/imports", "Importações"),
      #(NavReports, "/reports", "Relatórios"),
      #(NavAlerts, "/alerts", "Alertas"),
      #(NavAudit, "/audit", "Auditoria"),
      #(NavSystem, "/system", "Sistema"),
    ]),
  ]
}

fn nav_symbol(section: NavSection) -> Element(msg) {
  icons.navigation(case section {
    NavOverview -> "M3 4h7v7H3z M14 4h7v4h-7z M3 15h7v5H3z M14 12h7v8h-7z"
    NavAccounts ->
      "M19 8V4L5 6a3 3 0 0 0-2 3v9q0 2 2 2h16V8H5 M21 12h-5a2 2 0 0 0 0 4h5"
    NavPositions -> "M10 3a9 9 0 1 0 11 11H10z M14 3v7h7a9 9 0 0 0-7-7"
    NavEntries -> "M3 7h17l-4-4 M21 17H4l4 4"
    NavPerformance -> "M3 18l6-7 4 4 8-10 M15 5h6v6"
    NavIncome ->
      "M4 4v12q8-3 16 0V4q-8-3-16 0z M4 20q8-3 16 0 M15 9a3 3 0 1 1-6 0 3 3 0 1 1 6 0"
    NavAllocation -> "M4 20V10h3v10z M11 20V4h3v16z M18 20v-7h3v7z"
    NavCashflow ->
      "M3 9a9 9 0 0 1 16-3l2 3 M21 4v5h-5 M21 15a9 9 0 0 1-16 3l-2-3 M3 20v-5h5"
    NavRisk -> "M12 2l8 3v6q0 7-8 11-8-4-8-11V5z M9 12l2 2 4-5"
    NavGoals -> "M21 12a9 9 0 1 1-9-9 M17 12a5 5 0 1 1-5-5 M12 12l9-9 M17 3v4h4"
    NavTax -> "M5 3h14v18l-3-2-4 2-4-2-3 2z M9 7h6 M9 11h6 M9 15h3"
    NavImports -> "M12 15V3 M7 8l5-5 5 5 M4 14v5q0 2 2 2h12q2 0 2-2v-5"
    NavReports -> "M5 3h9l5 5v13H5z M14 3v6h5 M9 13h6 M9 17h4"
    NavAlerts -> "M4 17h16l-2-4V9a6 6 0 1 0-12 0v4z M10 20q2 2 4 0"
    NavAudit -> "M3 11a9 9 0 1 1 2 7 M3 6v5h5 M12 7v5l3 2"
    NavSystem ->
      "M3 6h4m4 0h10 M3 12h10m4 0h4 M3 18h4m4 0h10 M11 6a2 2 0 1 1-4 0 2 2 0 1 1 4 0 M17 12a2 2 0 1 1-4 0 2 2 0 1 1 4 0 M11 18a2 2 0 1 1-4 0 2 2 0 1 1 4 0"
  })
}

fn render_nav_items(
  group_title: String,
  items: List(#(NavSection, String, String)),
  active_section: Option(NavSection),
  pending_imports_count: Int,
  on_item_click: Option(msg),
) -> Element(msg) {
  html.ul(
    [attribute.class("pfip-nav-list"), attribute.aria_label(group_title)],
    list.map(items, fn(item) {
      let #(section, href, label) = item
      let is_active = active_section == Some(section)
      let base_attrs = [
        attribute.href(href),
        attribute.class(case is_active {
          True -> "pfip-nav-link pfip-nav-link--active"
          False -> "pfip-nav-link"
        }),
        case is_active {
          True -> attribute.aria_current("page")
          False -> attribute.none()
        },
        case on_item_click {
          Some(msg) -> event.on_click(msg)
          None -> attribute.none()
        },
      ]
      let nav_badge = case section, pending_imports_count {
        NavImports, n if n > 0 -> {
          let aria = case n {
            1 -> "1 lote em conferência"
            _ -> int.to_string(n) <> " lotes em conferência"
          }
          html.span(
            [
              attribute.class("pfip-nav-badge"),
              attribute.aria_label(aria),
            ],
            [element.text(int.to_string(n))],
          )
        }
        _, _ -> element.none()
      }
      html.li([], [
        html.a(base_attrs, [
          nav_symbol(section),
          html.span([attribute.class("pfip-nav-label")], [element.text(label)]),
          nav_badge,
        ]),
      ])
    }),
  )
}

fn render_sse_banner(
  status: SseStatus,
  oldest_data: Option(String),
) -> Element(msg) {
  case status {
    Connected -> element.none()
    Reconnecting ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--warning pfip-sse-banner"),
          attribute.role("status"),
          attribute.aria_live("polite"),
        ],
        [
          html.span([icons.spinner_class()], [icons.refresh(icons.Inline)]),
          html.span([], [
            element.text(
              "Conexão de atualização ao vivo interrompida. Reconectando…"
              <> last_date_suffix(oldest_data),
            ),
          ]),
        ],
      )
    Disconnected ->
      html.div(
        [
          attribute.class("pfip-notice pfip-notice--warning pfip-sse-banner"),
          attribute.role("status"),
          attribute.aria_live("polite"),
        ],
        [
          icons.warning(icons.Inline),
          html.span([], [
            element.text(
              "Atualização ao vivo indisponível no momento."
              <> last_date_suffix(oldest_data),
            ),
          ]),
        ],
      )
  }
}

fn last_date_suffix(oldest_data: Option(String)) -> String {
  case oldest_data {
    Some(iso) if iso != "" ->
      " Exibindo dados anteriores (dado mais antigo "
      <> format.format_date(iso)
      <> ")."
    _ -> ""
  }
}

fn route_section(current: Route) -> Option(NavSection) {
  case current {
    route.Overview(_, _, _) -> Some(NavOverview)
    route.Positions(_, _, _, _) | route.AssetDetail(_, _, _) ->
      Some(NavPositions)
    route.Accounts(_) | route.AccountDetail(_, _) -> Some(NavAccounts)
    route.Entries(_, _, _, _) -> Some(NavEntries)
    route.Imports(_) | route.ImportBatchDetail(_) -> Some(NavImports)
    route.Allocation -> Some(NavAllocation)
    route.Performance(_) -> Some(NavPerformance)
    route.Income -> Some(NavIncome)
    route.Cashflow(_) -> Some(NavCashflow)
    route.Risk(_, _) -> Some(NavRisk)
    route.Goals -> Some(NavGoals)
    route.Tax(_, _) -> Some(NavTax)
    route.Reports(_, _, _) -> Some(NavReports)
    route.Alerts(_, _, _) -> Some(NavAlerts)
    route.Audit(_, _, _) -> Some(NavAudit)
    route.System -> Some(NavSystem)
    route.Login | route.NotFound(_) -> None
  }
}
