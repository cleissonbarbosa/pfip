import design_tokens.{type Palette}
import gleam/list

const min_text_aa = 4.5

const min_ui_aa = 3.0

fn check_palette_opaque_text_aa(palette: Palette) -> Nil {
  let surfaces = [
    palette.background,
    palette.surface,
    palette.navigation,
    palette.selected,
  ]
  let text_tokens = [
    palette.text,
    palette.text_muted,
    palette.accent,
    palette.info,
    palette.warning,
    palette.critical,
    palette.positive,
  ]

  list.each(surfaces, fn(bg) {
    list.each(text_tokens, fn(fg) {
      let ratio = design_tokens.contrast_ratio(fg, bg)
      assert ratio >=. min_text_aa
    })
  })
}

fn check_palette_accent_and_state_surfaces_aa(palette: Palette) -> Nil {
  assert design_tokens.contrast_ratio(palette.on_accent, palette.accent)
    >=. min_text_aa
  assert design_tokens.contrast_ratio(palette.info, palette.info_surface)
    >=. min_text_aa
  assert design_tokens.contrast_ratio(palette.warning, palette.warning_surface)
    >=. min_text_aa
  assert design_tokens.contrast_ratio(
      palette.critical,
      palette.critical_surface,
    )
    >=. min_text_aa
  assert design_tokens.contrast_ratio(
      palette.positive,
      palette.positive_surface,
    )
    >=. min_text_aa
}

fn check_palette_controls_focus_and_charts_aa(palette: Palette) -> Nil {
  let surfaces = [
    palette.background,
    palette.surface,
    palette.navigation,
    palette.selected,
  ]

  // control_border and focus >= 3.0:1 across all interactive surfaces
  list.each(surfaces, fn(bg) {
    assert design_tokens.contrast_ratio(palette.control_border, bg)
      >=. min_ui_aa
    assert design_tokens.contrast_ratio(palette.focus, bg) >=. min_ui_aa
  })

  // Chart series lines/bars >= 3.0:1 on background and surface
  let chart_colors = [
    palette.chart_primary,
    palette.chart_ref_1,
    palette.chart_ref_2,
    palette.chart_ref_3,
  ]
  list.each([palette.background, palette.surface], fn(bg) {
    list.each(chart_colors, fn(series) {
      assert design_tokens.contrast_ratio(series, bg) >=. min_ui_aa
    })
  })
}

fn check_palette_glass_worst_case_aa(palette: Palette) -> Nil {
  let text_tokens = [
    palette.text,
    palette.text_muted,
    palette.accent,
    palette.info,
    palette.warning,
    palette.critical,
    palette.positive,
  ]

  list.each(text_tokens, fn(fg) {
    let #(_underlay, ratio) =
      design_tokens.min_contrast_on_glass(
        fg,
        palette,
        design_tokens.glass_tint_alpha,
      )
    assert ratio >=. min_text_aa
  })

  let #(_underlay, border_ratio) =
    design_tokens.min_contrast_on_glass(
      palette.control_border,
      palette,
      design_tokens.glass_tint_alpha,
    )
  assert border_ratio >=. min_ui_aa

  let #(_underlay, focus_ratio) =
    design_tokens.min_contrast_on_glass(
      palette.focus,
      palette,
      design_tokens.glass_tint_alpha,
    )
  assert focus_ratio >=. min_ui_aa
}

pub fn wcag_reference_endpoints_test() {
  // Black on white is exactly 21:1; identical colors are 1:1
  let bw = design_tokens.contrast_ratio("#000000", "#FFFFFF")
  assert bw >=. 20.99 && bw <=. 21.01
  assert design_tokens.contrast_ratio("#0053B3", "#0053B3") == 1.0
}

pub fn light_palette_opaque_text_aa_test() {
  check_palette_opaque_text_aa(design_tokens.light_palette())
}

pub fn dark_palette_opaque_text_aa_test() {
  check_palette_opaque_text_aa(design_tokens.dark_palette())
}

pub fn light_palette_accent_and_state_surfaces_aa_test() {
  check_palette_accent_and_state_surfaces_aa(design_tokens.light_palette())
}

pub fn dark_palette_accent_and_state_surfaces_aa_test() {
  check_palette_accent_and_state_surfaces_aa(design_tokens.dark_palette())
}

pub fn light_palette_controls_focus_and_charts_aa_test() {
  check_palette_controls_focus_and_charts_aa(design_tokens.light_palette())
}

pub fn dark_palette_controls_focus_and_charts_aa_test() {
  check_palette_controls_focus_and_charts_aa(design_tokens.dark_palette())
}

pub fn light_palette_glass_worst_case_aa_test() {
  check_palette_glass_worst_case_aa(design_tokens.light_palette())
}

pub fn dark_palette_glass_worst_case_aa_test() {
  check_palette_glass_worst_case_aa(design_tokens.dark_palette())
}

pub fn glass_full_range_test() {
  let light = design_tokens.light_palette()
  let dark = design_tokens.dark_palette()
  let #(light_worst, _) =
    design_tokens.min_contrast_on_glass(
      light.accent,
      light,
      design_tokens.glass_tint_alpha,
    )
  let #(dark_worst, _) =
    design_tokens.min_contrast_on_glass(
      dark.control_border,
      dark,
      design_tokens.glass_tint_alpha,
    )
  assert light_worst == "black"
  assert dark_worst == "white"
}
