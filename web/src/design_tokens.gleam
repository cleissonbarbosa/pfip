//// Approved visual design tokens (Light & Dark themes) and WCAG 2.2 AA
//// luminance, alpha compositing, and contrast calculations.
////
//// Source of truth:
//// - `docs/interface/design/fundamentos-visuais.md`
//// - `docs/interface/design/dados-e-graficos.md`
//// - `docs/interface/design/acessibilidade-e-validacao.md`

import gleam/float
import gleam/int
import gleam/list
import gleam/result
import gleam/string

/// All color tokens for a PFIP theme.
pub type Palette {
  Palette(
    background: String,
    surface: String,
    navigation: String,
    text: String,
    text_muted: String,
    divider: String,
    control_border: String,
    accent: String,
    on_accent: String,
    selected: String,
    focus: String,
    info: String,
    info_surface: String,
    warning: String,
    warning_surface: String,
    critical: String,
    critical_surface: String,
    positive: String,
    positive_surface: String,
    chart_band: String,
    chart_primary: String,
    chart_ref_1: String,
    chart_ref_2: String,
    chart_ref_3: String,
  )
}

/// Encoded sRGB color channels in the `[0.0, 255.0]` range.
pub type Rgb {
  Rgb(r: Float, g: Float, b: Float)
}

/// Navigation tint over the full sRGB range (ADR 0027).
pub const glass_tint_alpha = 0.84

/// Approved Light theme palette (`fundamentos-visuais.md` & `dados-e-graficos.md`).
pub fn light_palette() -> Palette {
  Palette(
    background: "#F3F5FA",
    surface: "#FFFFFF",
    navigation: "#E6ECF6",
    text: "#14171D",
    text_muted: "#454C59",
    divider: "#DCE1EA",
    control_border: "#666E7D",
    accent: "#0053B3",
    on_accent: "#FFFFFF",
    selected: "#DBEAFE",
    focus: "#005EC9",
    info: "#284F87",
    info_surface: "#E5F0FF",
    warning: "#844000",
    warning_surface: "#FFF0D8",
    critical: "#A51D32",
    critical_surface: "#FFE7EB",
    positive: "#00613D",
    positive_surface: "#DFF7EB",
    chart_band: "#DAE8FC",
    chart_primary: "#0053B3",
    chart_ref_1: "#7043AC",
    chart_ref_2: "#00696F",
    chart_ref_3: "#A12C66",
  )
}

/// Approved Dark theme palette (`fundamentos-visuais.md` & `dados-e-graficos.md`).
pub fn dark_palette() -> Palette {
  Palette(
    background: "#101216",
    surface: "#1C1F25",
    navigation: "#242932",
    text: "#F6F8FC",
    text_muted: "#BCC5D3",
    divider: "#373D47",
    control_border: "#939DAC",
    accent: "#72B7FF",
    on_accent: "#061B32",
    selected: "#19375A",
    focus: "#88C4FF",
    info: "#A6CCFF",
    info_surface: "#192E49",
    warning: "#FFC16B",
    warning_surface: "#392B19",
    critical: "#FF98A2",
    critical_surface: "#40212B",
    positive: "#69DEAB",
    positive_surface: "#123629",
    chart_band: "#253F63",
    chart_primary: "#72B7FF",
    chart_ref_1: "#C6A8FF",
    chart_ref_2: "#65D9DE",
    chart_ref_3: "#FF99C5",
  )
}

/// Parses a `#RRGGBB` (or `RRGGBB`) hex string into `Rgb`.
pub fn parse_hex(hex: String) -> Result(Rgb, Nil) {
  let clean = string.remove_prefix(string.trim(hex), matching: "#")
  case string.length(clean) == 6 {
    False -> Error(Nil)
    True -> {
      let r_hex = string.slice(clean, at_index: 0, length: 2)
      let g_hex = string.slice(clean, at_index: 2, length: 2)
      let b_hex = string.slice(clean, at_index: 4, length: 2)
      use r <- result.try(int.base_parse(r_hex, 16))
      use g <- result.try(int.base_parse(g_hex, 16))
      use b <- result.try(int.base_parse(b_hex, 16))
      Ok(Rgb(r: int.to_float(r), g: int.to_float(g), b: int.to_float(b)))
    }
  }
}

/// Porter-Duff source-over alpha compositing of `fg` with `alpha` in `[0.0, 1.0]`
/// over an opaque `bg`.
pub fn blend(fg: Rgb, bg: Rgb, alpha: Float) -> Rgb {
  let inv = 1.0 -. alpha
  Rgb(
    r: fg.r *. alpha +. bg.r *. inv,
    g: fg.g *. alpha +. bg.g *. inv,
    b: fg.b *. alpha +. bg.b *. inv,
  )
}

/// WCAG 2.2 relative luminance for an sRGB color.
pub fn relative_luminance(rgb: Rgb) -> Float {
  let r = linearize_channel(rgb.r /. 255.0)
  let g = linearize_channel(rgb.g /. 255.0)
  let b = linearize_channel(rgb.b /. 255.0)
  0.2126 *. r +. 0.7152 *. g +. 0.0722 *. b
}

fn linearize_channel(csrgb: Float) -> Float {
  case csrgb <=. 0.04045 {
    True -> csrgb /. 12.92
    False ->
      { { csrgb +. 0.055 } /. 1.055 }
      |> float.power(of: 2.4)
      |> result.unwrap(0.0)
  }
}

/// WCAG 2.2 contrast ratio between two `Rgb` colors (range `[1.0, 21.0]`).
pub fn contrast_ratio_rgb(fg: Rgb, bg: Rgb) -> Float {
  let l_fg = relative_luminance(fg)
  let l_bg = relative_luminance(bg)
  let lighter = float.max(l_fg, l_bg)
  let darker = float.min(l_fg, l_bg)
  { lighter +. 0.05 } /. { darker +. 0.05 }
}

/// WCAG 2.2 contrast ratio between two `#RRGGBB` hex colors.
/// Returns `0.0` if either hex string is malformed.
pub fn contrast_ratio(fg_hex: String, bg_hex: String) -> Float {
  case parse_hex(fg_hex), parse_hex(bg_hex) {
    Ok(fg), Ok(bg) -> contrast_ratio_rgb(fg, bg)
    _, _ -> 0.0
  }
}

/// Black and white bound every composited channel, independent of blur.
pub fn glass_worst_case_backgrounds(
  palette: Palette,
  tint_alpha: Float,
) -> List(#(String, Rgb)) {
  let assert Ok(tint) = parse_hex(palette.background)
  [
    #("black", blend(tint, Rgb(0.0, 0.0, 0.0), tint_alpha)),
    #("white", blend(tint, Rgb(255.0, 255.0, 255.0), tint_alpha)),
  ]
}

/// Finds the lowest contrast ratio (and the responsible underlay token name)
/// for `fg_hex` rendered on top of the glass layer across all valid underlays.
pub fn min_contrast_on_glass(
  fg_hex: String,
  palette: Palette,
  tint_alpha: Float,
) -> #(String, Float) {
  let assert Ok(fg_rgb) = parse_hex(fg_hex)
  let candidates = glass_worst_case_backgrounds(palette, tint_alpha)
  list.fold(candidates, #("", 22.0), fn(best, candidate) {
    let #(name, glass_bg) = candidate
    let ratio = contrast_ratio_rgb(fg_rgb, glass_bg)
    case ratio <. best.1 {
      True -> #(name, ratio)
      False -> best
    }
  })
}
