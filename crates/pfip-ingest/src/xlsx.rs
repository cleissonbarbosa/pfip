use std::io::{Cursor, Write};
use std::str::FromStr;

use calamine::{Data, Reader, Xlsx};
use jiff::ToSpan;
use jiff::civil::Date;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::IngestError;

/// One worksheet loaded from an `.xlsx` workbook.
#[derive(Debug, Clone)]
pub struct XlsxSheet {
    pub name: String,
    pub rows: Vec<Vec<Data>>,
}

/// Isolates the sole `f64` -> `Decimal` conversion needed to read numeric Excel cells
/// (`calamine::Data::Float`), keeping the rest of `pfip-ingest` strictly free of floats.
fn float_cell_to_decimal(value: f64) -> Option<Decimal> {
    if !value.is_finite() {
        return None;
    }
    Decimal::try_from(value).ok().map(|d| d.normalize())
}

/// Returns `true` if `content` begins with a ZIP local file header (`PK\x03\x04`),
/// as required by OOXML `.xlsx` files.
pub fn is_xlsx_bytes(content: &[u8]) -> bool {
    content.starts_with(b"PK\x03\x04")
}

/// Opens an `.xlsx` workbook from raw bytes and returns all sheets and their rows.
pub fn read_xlsx_sheets(content: &[u8]) -> Result<Vec<XlsxSheet>, IngestError> {
    let cursor = Cursor::new(content);
    let mut workbook: Xlsx<_> = Xlsx::new(cursor).map_err(|err| {
        IngestError::CorruptFile(format!("Não foi possível abrir a planilha .xlsx: {err}"))
    })?;

    let names = workbook.sheet_names().to_vec();
    if names.is_empty() {
        return Err(IngestError::CorruptFile(
            "A planilha .xlsx não contém nenhuma aba.".to_string(),
        ));
    }

    let mut sheets = Vec::with_capacity(names.len());
    for name in names {
        let range = workbook.worksheet_range(&name).map_err(|err| {
            IngestError::CorruptFile(format!("Falha ao ler a aba '{name}' da planilha: {err}"))
        })?;
        let rows = range.rows().map(|r| r.to_vec()).collect();
        sheets.push(XlsxSheet { name, rows });
    }
    Ok(sheets)
}

/// Extracts readable text from all sheets of an `.xlsx` workbook for full-text search.
pub fn extract_xlsx_text(content: &[u8]) -> Option<String> {
    let sheets = read_xlsx_sheets(content).ok()?;
    let mut out = String::new();
    for sheet in &sheets {
        let mut sheet_lines = Vec::new();
        for row in &sheet.rows {
            if row_is_empty(row) {
                continue;
            }
            let cells: Vec<String> = row
                .iter()
                .map(cell_to_string)
                .filter(|s| !s.is_empty())
                .collect();
            if !cells.is_empty() {
                sheet_lines.push(cells.join("\t"));
            }
        }
        if !sheet_lines.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!("[Planilha: {}]\n", sheet.name));
            out.push_str(&sheet_lines.join("\n"));
            out.push('\n');
        }
    }
    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Renders an Excel cell to a trimmed string representation without using float arithmetic.
pub fn cell_to_string(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.trim().to_string(),
        Data::Int(v) => v.to_string(),
        Data::Float(v) => float_cell_to_decimal(*v)
            .map(|d| d.to_string())
            .unwrap_or_default(),
        Data::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Data::DateTime(dt) => {
            let (y, m, d, _, _, _, _) = dt.to_ymd_hms_milli();
            format!("{y:04}-{m:02}-{d:02}")
        }
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.trim().to_string(),
        Data::Error(e) => format!("{e:?}"),
    }
}

/// Returns `true` when every cell in the row is empty or whitespace.
pub fn row_is_empty(row: &[Data]) -> bool {
    row.iter().all(|c| cell_to_string(c).is_empty())
}

/// Renders a row into a single human-readable line for `UnparsedLine.raw`.
pub fn row_raw_text(row: &[Data]) -> String {
    row.iter()
        .map(cell_to_string)
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Parses a Brazilian-formatted (or plain decimal) numeric string into an exact `Decimal`.
///
/// Accepts values such as `"R$ 1.234,56"`, `"1.234,56"`, `"1234,56"`, `"1234.56"`,
/// `"(R$ 50,00)"`, and returns `Ok(None)` for blank cells or placeholders (`"-"`, `"--"`).
pub fn parse_br_decimal(raw: &str) -> Result<Option<Decimal>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed,
            "-" | "--" | "—" | "–" | "N/A" | "n/a" | "NA" | "na"
        )
    {
        return Ok(None);
    }

    let mut s = trimmed.replace('\u{00a0}', " ");
    let mut negative = false;

    if s.starts_with('(') && s.ends_with(')') && s.len() > 2 {
        negative = true;
        s = s[1..s.len() - 1].trim().to_string();
    }

    for token in ["R$", "US$", "USD", "BRL", "EUR", "$", "€", "£", "%"] {
        s = s.replace(token, "");
    }
    let s = s.trim();
    let s = if let Some(rest) = s.strip_prefix('-') {
        negative = !negative;
        rest.trim()
    } else if let Some(rest) = s.strip_prefix('+') {
        rest.trim()
    } else {
        s
    };

    if s.is_empty() || matches!(s, "-" | "--" | "—" | "–") {
        return Ok(None);
    }

    let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let normalized = normalize_br_numeric_separators(&compact);

    let parsed = parse_exact_or_scientific(&normalized)
        .ok_or_else(|| format!("Valor numérico inválido: '{trimmed}'."))?;

    let value = if negative { -parsed } else { parsed };
    Ok(Some(value.normalize()))
}

/// Parses a US-formatted numeric string (used in Coinbase CSV exports: `"$1,234.56"`,
/// `"-$45.20"`, `"0.00054321"`, `""`).
pub fn parse_us_decimal(raw: &str) -> Result<Option<Decimal>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed,
            "-" | "--" | "—" | "–" | "N/A" | "n/a" | "NA" | "na"
        )
    {
        return Ok(None);
    }

    let mut s = trimmed.replace('\u{00a0}', " ");
    let mut negative = false;

    if s.starts_with('(') && s.ends_with(')') && s.len() > 2 {
        negative = true;
        s = s[1..s.len() - 1].trim().to_string();
    }

    for token in ["US$", "R$", "USD", "BRL", "EUR", "$", "€", "£", "%"] {
        s = s.replace(token, "");
    }
    let s = s.trim();
    let s = if let Some(rest) = s.strip_prefix('-') {
        negative = !negative;
        rest.trim()
    } else if let Some(rest) = s.strip_prefix('+') {
        rest.trim()
    } else {
        s
    };

    if s.is_empty() {
        return Ok(None);
    }

    let compact: String = s
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',')
        .collect();

    let parsed = parse_exact_or_scientific(&compact)
        .ok_or_else(|| format!("Valor numérico inválido: '{trimmed}'."))?;

    let value = if negative { -parsed } else { parsed };
    Ok(Some(value.normalize()))
}

fn normalize_br_numeric_separators(compact: &str) -> String {
    let has_dot = compact.contains('.');
    let has_comma = compact.contains(',');
    match (has_dot, has_comma) {
        (true, true) => {
            let last_dot = compact.rfind('.').unwrap_or(0);
            let last_comma = compact.rfind(',').unwrap_or(0);
            if last_comma > last_dot {
                // Brazilian: 1.234,56 -> 1234.56
                compact.replace('.', "").replace(',', ".")
            } else {
                // US: 1,234.56 -> 1234.56
                compact.replace(',', "")
            }
        }
        (false, true) => {
            if compact.matches(',').count() > 1 {
                // Multiple commas -> thousands separator
                compact.replace(',', "")
            } else {
                // Single comma -> decimal separator
                compact.replace(',', ".")
            }
        }
        (true, false) => {
            if compact.matches('.').count() > 1 {
                // Multiple dots -> Brazilian thousands separator
                compact.replace('.', "")
            } else {
                compact.to_string()
            }
        }
        (false, false) => compact.to_string(),
    }
}

fn parse_exact_or_scientific(s: &str) -> Option<Decimal> {
    if let Ok(d) = Decimal::from_str_exact(s) {
        return Some(d);
    }
    if s.contains('e') || s.contains('E') {
        return Decimal::from_scientific(s).ok();
    }
    Decimal::from_str(s).ok()
}

/// Converts a `calamine::Data` cell into an exact `Decimal` using Brazilian number parsing
/// for string cells.
pub fn cell_to_decimal(cell: &Data) -> Result<Option<Decimal>, String> {
    match cell {
        Data::Empty => Ok(None),
        Data::Int(v) => Ok(Some(Decimal::from(*v))),
        Data::Float(v) => float_cell_to_decimal(*v)
            .map(Some)
            .ok_or_else(|| "Número de ponto flutuante inválido na célula.".to_string()),
        Data::String(s) => parse_br_decimal(s),
        other => Err(format!(
            "Tipo de célula não numérico encontrado: '{}'.",
            cell_to_string(other)
        )),
    }
}

/// Converts an Excel 1900-epoch serial day number into a `jiff::civil::Date`.
pub fn excel_serial_to_date(serial: i64) -> Result<Date, String> {
    if !(1..=2_958_465).contains(&serial) || serial == 60 {
        return Err(format!("Data serial do Excel inválida: {serial}."));
    }
    let base = if serial < 60 {
        Date::constant(1899, 12, 31)
    } else {
        Date::constant(1899, 12, 30)
    };
    base.checked_add(serial.days())
        .map_err(|_| format!("Data serial do Excel fora dos limites: {serial}."))
}

/// Parses a date string in `"DD/MM/YYYY"`, `"YYYY-MM-DD"`, or `"DD-MM-YYYY"` format
/// (ignoring an optional trailing time/timezone component).
pub fn parse_br_or_iso_date(raw: &str) -> Result<Date, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Data vazia.".to_string());
    }

    // Take only the date part before 'T' or space.
    let date_part = trimmed.split(['T', ' ']).next().unwrap_or(trimmed).trim();

    if date_part.len() == 10 && date_part.as_bytes()[2] == b'/' && date_part.as_bytes()[5] == b'/' {
        let day: i8 = date_part[0..2]
            .parse()
            .map_err(|_| format!("Dia inválido na data '{trimmed}'."))?;
        let month: i8 = date_part[3..5]
            .parse()
            .map_err(|_| format!("Mês inválido na data '{trimmed}'."))?;
        let year: i16 = date_part[6..10]
            .parse()
            .map_err(|_| format!("Ano inválido na data '{trimmed}'."))?;
        return Date::new(year, month, day)
            .map_err(|_| format!("Data calendário inválida: '{trimmed}'."));
    }

    if date_part.len() == 10 && date_part.as_bytes()[4] == b'-' && date_part.as_bytes()[7] == b'-' {
        let year: i16 = date_part[0..4]
            .parse()
            .map_err(|_| format!("Ano inválido na data '{trimmed}'."))?;
        let month: i8 = date_part[5..7]
            .parse()
            .map_err(|_| format!("Mês inválido na data '{trimmed}'."))?;
        let day: i8 = date_part[8..10]
            .parse()
            .map_err(|_| format!("Dia inválido na data '{trimmed}'."))?;
        return Date::new(year, month, day)
            .map_err(|_| format!("Data calendário inválida: '{trimmed}'."));
    }

    if date_part.len() == 10 && date_part.as_bytes()[2] == b'-' && date_part.as_bytes()[5] == b'-' {
        let day: i8 = date_part[0..2]
            .parse()
            .map_err(|_| format!("Dia inválido na data '{trimmed}'."))?;
        let month: i8 = date_part[3..5]
            .parse()
            .map_err(|_| format!("Mês inválido na data '{trimmed}'."))?;
        let year: i16 = date_part[6..10]
            .parse()
            .map_err(|_| format!("Ano inválido na data '{trimmed}'."))?;
        return Date::new(year, month, day)
            .map_err(|_| format!("Data calendário inválida: '{trimmed}'."));
    }

    Err(format!(
        "Formato de data não reconhecido: '{trimmed}'. Use DD/MM/AAAA ou AAAA-MM-DD."
    ))
}

/// Converts a `calamine::Data` cell into a `jiff::civil::Date`.
pub fn cell_to_date(cell: &Data) -> Result<Date, String> {
    match cell {
        Data::DateTime(dt) => {
            let (y, m, d, _, _, _, _) = dt.to_ymd_hms_milli();
            let year = i16::try_from(y).map_err(|_| format!("Ano inválido: {y}."))?;
            let month = i8::try_from(m).map_err(|_| format!("Mês inválido: {m}."))?;
            let day = i8::try_from(d).map_err(|_| format!("Dia inválido: {d}."))?;
            Date::new(year, month, day)
                .map_err(|_| format!("Data do Excel inválida: {y:04}-{m:02}-{d:02}."))
        }
        Data::DateTimeIso(s) | Data::String(s) => parse_br_or_iso_date(s),
        Data::Int(serial) => excel_serial_to_date(*serial),
        Data::Float(v) => {
            let dec = float_cell_to_decimal(*v)
                .ok_or_else(|| "Data serial do Excel inválida.".to_string())?;
            let serial = dec
                .trunc()
                .to_i64()
                .ok_or_else(|| "Data serial do Excel fora dos limites.".to_string())?;
            excel_serial_to_date(serial)
        }
        other => Err(format!(
            "Valor de data inválido na célula: '{}'.",
            cell_to_string(other)
        )),
    }
}

/// Builds a genuine, minimal OOXML `.xlsx` archive in memory from `(sheet_name, rows)` pairs.
///
/// The generated workbook is readable by `calamine` and standard spreadsheet applications,
/// making it suitable for unit tests and synthetic fixture generation.
pub fn build_synthetic_xlsx(sheets: &[(&str, Vec<Vec<&str>>)]) -> Vec<u8> {
    build_xlsx(sheets, false)
}

/// Same as [`build_synthetic_xlsx`], writing a cell that is a plain number ("55", "12.34",
/// "-3") as a numeric cell, as spreadsheet applications store quantities and amounts.
pub fn build_synthetic_xlsx_with_numbers(sheets: &[(&str, Vec<Vec<&str>>)]) -> Vec<u8> {
    build_xlsx(sheets, true)
}

/// A plain number: optional minus, digits, and an optional dot with digits.
fn is_plain_number(value: &str) -> bool {
    let digits = value.strip_prefix('-').unwrap_or(value);
    let mut parts = digits.splitn(2, '.');
    let int_ok = parts
        .next()
        .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let frac_ok = parts
        .next()
        .is_none_or(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    int_ok && frac_ok
}

fn build_xlsx(sheets: &[(&str, Vec<Vec<&str>>)], numbers: bool) -> Vec<u8> {
    let mut buffer = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut buffer);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        // 1. [Content_Types].xml
        let mut sheet_overrides = String::new();
        for idx in 1..=sheets.len() {
            sheet_overrides.push_str(&format!(
                r#"<Override PartName="/xl/worksheets/sheet{idx}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
            ));
        }
        let content_types = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
  {sheet_overrides}
</Types>"#
        );
        write_zip_entry(&mut zip, "[Content_Types].xml", &content_types, options);

        // 2. _rels/.rels
        let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
        write_zip_entry(&mut zip, "_rels/.rels", root_rels, options);

        // 3. xl/workbook.xml & xl/_rels/workbook.xml.rels
        let mut sheets_xml = String::new();
        let mut rels_xml = String::new();
        for (i, (name, _)) in sheets.iter().enumerate() {
            let idx = i + 1;
            let escaped = xml_escape(name);
            sheets_xml.push_str(&format!(
                r#"<sheet name="{escaped}" sheetId="{idx}" r:id="rId{idx}"/>"#
            ));
            rels_xml.push_str(&format!(
                r#"<Relationship Id="rId{idx}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{idx}.xml"/>"#
            ));
        }
        let style_rid = sheets.len() + 1;
        rels_xml.push_str(&format!(
            r#"<Relationship Id="rId{style_rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#
        ));

        let workbook_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>{sheets_xml}</sheets>
</workbook>"#
        );
        write_zip_entry(&mut zip, "xl/workbook.xml", &workbook_xml, options);

        let workbook_rels = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  {rels_xml}
</Relationships>"#
        );
        write_zip_entry(
            &mut zip,
            "xl/_rels/workbook.xml.rels",
            &workbook_rels,
            options,
        );

        // 4. xl/styles.xml (minimal valid stylesheet)
        let styles_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>
  <fills count="1"><fill><patternFill patternType="none"/></fill></fills>
  <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs>
</styleSheet>"#;
        write_zip_entry(&mut zip, "xl/styles.xml", styles_xml, options);

        // 5. xl/worksheets/sheet{idx}.xml
        for (i, (_, rows)) in sheets.iter().enumerate() {
            let idx = i + 1;
            let mut rows_xml = String::new();
            for (r_idx, row) in rows.iter().enumerate() {
                let row_num = r_idx + 1;
                rows_xml.push_str(&format!(r#"<row r="{row_num}">"#));
                for (c_idx, value) in row.iter().enumerate() {
                    if value.is_empty() {
                        continue;
                    }
                    let col_ref = format!("{}{row_num}", col_index_to_letters(c_idx));
                    if numbers && is_plain_number(value) {
                        rows_xml.push_str(&format!(r#"<c r="{col_ref}"><v>{value}</v></c>"#));
                        continue;
                    }
                    let escaped = xml_escape(value);
                    rows_xml.push_str(&format!(
                        r#"<c r="{col_ref}" t="inlineStr"><is><t>{escaped}</t></is></c>"#
                    ));
                }
                rows_xml.push_str("</row>");
            }
            let sheet_xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>{rows_xml}</sheetData>
</worksheet>"#
            );
            write_zip_entry(
                &mut zip,
                &format!("xl/worksheets/sheet{idx}.xml"),
                &sheet_xml,
                options,
            );
        }

        let _ = zip.finish();
    }
    buffer.into_inner()
}

fn write_zip_entry(
    zip: &mut ZipWriter<&mut Cursor<Vec<u8>>>,
    path: &str,
    content: &str,
    options: SimpleFileOptions,
) {
    if zip.start_file(path, options).is_ok() {
        let _ = zip.write_all(content.as_bytes());
    }
}

fn col_index_to_letters(mut index: usize) -> String {
    let mut letters = Vec::new();
    loop {
        let rem = (index % 26) as u8;
        letters.push((b'A' + rem) as char);
        if index < 26 {
            break;
        }
        index = (index / 26) - 1;
    }
    letters.into_iter().rev().collect()
}

fn xml_escape(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_cell_conversion_preserves_exact_decimal() {
        assert_eq!(
            float_cell_to_decimal(1234.56),
            Some(Decimal::from_str_exact("1234.56").unwrap())
        );
        assert_eq!(
            float_cell_to_decimal(0.1),
            Some(Decimal::from_str_exact("0.1").unwrap())
        );
        assert_eq!(float_cell_to_decimal(f64::NAN), None);
        assert_eq!(float_cell_to_decimal(f64::INFINITY), None);
    }

    #[test]
    fn parse_br_decimal_handles_currency_separators_and_dashes() {
        assert_eq!(
            parse_br_decimal("R$ 1.234,56").unwrap(),
            Some(Decimal::from_str_exact("1234.56").unwrap())
        );
        assert_eq!(
            parse_br_decimal("1.234,56").unwrap(),
            Some(Decimal::from_str_exact("1234.56").unwrap())
        );
        assert_eq!(
            parse_br_decimal("0,05").unwrap(),
            Some(Decimal::from_str_exact("0.05").unwrap())
        );
        assert_eq!(parse_br_decimal("-").unwrap(), None);
        assert_eq!(parse_br_decimal("").unwrap(), None);
        assert!(parse_br_decimal("invalido").is_err());
    }

    #[test]
    fn parse_dates_handles_br_iso_and_excel_serial() {
        assert_eq!(
            parse_br_or_iso_date("15/11/2026").unwrap(),
            Date::constant(2026, 11, 15)
        );
        assert_eq!(
            parse_br_or_iso_date("2026-11-15T14:30:00Z").unwrap(),
            Date::constant(2026, 11, 15)
        );
        // Excel serial 46341 = 2026-11-15
        assert_eq!(
            excel_serial_to_date(46341).unwrap(),
            Date::constant(2026, 11, 15)
        );
    }

    #[test]
    fn synthetic_xlsx_roundtrips_through_calamine() {
        let bytes = build_synthetic_xlsx(&[
            (
                "Acoes",
                vec![vec!["Produto", "Valor"], vec!["HRZN3", "R$ 25,40"]],
            ),
            (
                "FIIs",
                vec![vec!["Produto", "Valor"], vec!["VERT11", "R$ 102,10"]],
            ),
        ]);
        assert!(is_xlsx_bytes(&bytes));
        let sheets = read_xlsx_sheets(&bytes).unwrap();
        assert_eq!(sheets.len(), 2);
        assert_eq!(sheets[0].name, "Acoes");
        assert_eq!(cell_to_string(&sheets[0].rows[1][0]), "HRZN3");
        assert_eq!(cell_to_string(&sheets[1].rows[1][1]), "R$ 102,10");

        let extracted = extract_xlsx_text(&bytes).unwrap();
        assert!(extracted.contains("HRZN3"));
        assert!(extracted.contains("VERT11"));
    }
}
