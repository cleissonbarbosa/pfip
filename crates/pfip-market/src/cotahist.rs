//! Reader of the B3 annual historical quotes file (`COTAHIST.AAAA.TXT`, or a `.ZIP` holding it).
//!
//! Layout: B3, *Layout do arquivo — Cotações históricas*, revision 02 of 2020-10-05, checked on
//! 2026-12-08 (`docs/integracoes/dados-de-mercado.md`). Fixed-width records of 245 positions;
//! positions below are 1-based and inclusive, as in the official document.
//!
//! Only the fields needed by `price_history_import` are read: trading date, trading code, market
//! type, last price (`PREULT`, two implied decimals) and quotation factor (`FATCOT`).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::error::MarketError;

/// Source name stored in `price.source` for quotes read from the file.
pub const COTAHIST_SOURCE: &str = "b3_cotahist";
/// Market type of the spot market (`TPMERC = 010`).
pub const COTAHIST_SPOT_MARKET: u16 = 10;
/// Largest uncompressed text accepted from a ZIP (guards against oversized archives).
pub const COTAHIST_MAX_TEXT_BYTES: u64 = 1024 * 1024 * 1024;

const MIN_QUOTE_RECORD_LEN: usize = 217;
const MIN_HEADER_LEN: usize = 31;
const MIN_TRAILER_LEN: usize = 42;

/// One closing quote read from a `01` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CotahistQuote {
    pub date: Date,
    /// Trading code (`CODNEG`), trimmed and upper case.
    pub symbol: String,
    /// `PREULT ÷ FATCOT`, in reais.
    pub close: Decimal,
}

/// Result of reading one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CotahistFile {
    /// Year in the header name (`COTAHIST.AAAA`).
    pub year: i16,
    /// Quote records (`01`) in the file, of any market and code.
    pub records_read: usize,
    /// Spot market quotes whose code is in the requested set, by date and code.
    pub quotes: Vec<CotahistQuote>,
}

fn err(message: impl Into<String>) -> MarketError {
    MarketError::parse_generic(COTAHIST_SOURCE, message)
}

/// Bytes of the 1-based inclusive range `[from, to]` of `line`.
fn field(line: &[u8], from: usize, to: usize) -> &[u8] {
    &line[from - 1..to]
}

fn text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| char::from(*b))
        .collect::<String>()
        .trim()
        .to_string()
}

fn digits(bytes: &[u8], what: &str, line_no: usize) -> Result<u64, MarketError> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(err(format!(
            "Linha {line_no}: campo {what} não numérico no arquivo da B3."
        )));
    }
    let mut value: u64 = 0;
    for b in bytes {
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(u64::from(b - b'0')))
            .ok_or_else(|| err(format!("Linha {line_no}: campo {what} grande demais.")))?;
    }
    Ok(value)
}

fn date_field(bytes: &[u8], line_no: usize) -> Result<Date, MarketError> {
    let raw = digits(bytes, "data", line_no)?;
    let year = i16::try_from(raw / 10_000).map_err(|_| err("Data fora do intervalo."))?;
    let month = i8::try_from((raw / 100) % 100).map_err(|_| err("Data fora do intervalo."))?;
    let day = i8::try_from(raw % 100).map_err(|_| err("Data fora do intervalo."))?;
    Date::new(year, month, day)
        .map_err(|_| err(format!("Linha {line_no}: data inválida no arquivo da B3.")))
}

fn split_lines(content: &[u8]) -> Vec<&[u8]> {
    content
        .split(|b| *b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .filter(|l| !l.iter().all(|b| b.is_ascii_whitespace()))
        .collect()
}

/// Reads the text of a COTAHIST file, keeping spot quotes of the codes in `symbols`
/// (upper case). Checks the header name and the record count in the trailer.
pub fn parse_cotahist_txt(
    content: &[u8],
    symbols: &BTreeSet<String>,
) -> Result<CotahistFile, MarketError> {
    let lines = split_lines(content);
    let Some(header) = lines.first() else {
        return Err(err("Arquivo da B3 vazio."));
    };
    if header.len() < MIN_HEADER_LEN || field(header, 1, 2) != b"00" {
        return Err(err(
            "O arquivo não começa pelo cabeçalho do COTAHIST (registro 00).",
        ));
    }
    let name = text(field(header, 3, 15));
    let year = name
        .strip_prefix("COTAHIST.")
        .filter(|y| y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|y| y.parse::<i16>().ok())
        .ok_or_else(|| {
            err(format!(
                "Cabeçalho com nome '{name}'; esperado COTAHIST.AAAA (arquivo anual)."
            ))
        })?;

    let Some(trailer) = lines
        .last()
        .filter(|l| lines.len() > 1 && l.len() >= 2 && field(l, 1, 2) == b"99")
    else {
        return Err(err(
            "O arquivo não termina pelo registro 99: pode estar incompleto.",
        ));
    };
    if trailer.len() < MIN_TRAILER_LEN {
        return Err(err("Registro 99 curto demais."));
    }
    let declared_total = digits(field(trailer, 32, 42), "total de registros", lines.len())?;
    let actual_total = u64::try_from(lines.len()).unwrap_or(u64::MAX);
    if declared_total != actual_total {
        return Err(err(format!(
            "O registro 99 declara {declared_total} registros e o arquivo tem {actual_total}: pode estar incompleto."
        )));
    }

    let mut records_read = 0;
    let mut by_key: BTreeMap<(Date, String), Decimal> = BTreeMap::new();
    for (index, line) in lines[1..lines.len() - 1].iter().enumerate() {
        let line_no = index + 2;
        if line.len() < 2 || field(line, 1, 2) != b"01" {
            return Err(err(format!(
                "Linha {line_no}: tipo de registro inesperado no arquivo da B3."
            )));
        }
        records_read += 1;
        if line.len() < MIN_QUOTE_RECORD_LEN {
            return Err(err(format!(
                "Linha {line_no}: registro 01 com {} posições; esperado 245.",
                line.len()
            )));
        }
        let symbol = text(field(line, 13, 24)).to_ascii_uppercase();
        if !symbols.contains(&symbol) {
            continue;
        }
        let market = digits(field(line, 25, 27), "TPMERC", line_no)?;
        if market != u64::from(COTAHIST_SPOT_MARKET) {
            continue;
        }
        let date = date_field(field(line, 3, 10), line_no)?;
        let last_price = digits(field(line, 109, 121), "PREULT", line_no)?;
        let factor = digits(field(line, 211, 217), "FATCOT", line_no)?;
        if factor == 0 {
            return Err(err(format!("Linha {line_no}: FATCOT igual a zero.")));
        }
        let price = Decimal::from_i128_with_scale(i128::from(last_price), 2);
        let close = price
            .checked_div(Decimal::from(factor))
            .ok_or_else(|| err(format!("Linha {line_no}: preço inválido.")))?;
        by_key.entry((date, symbol)).or_insert(close);
    }

    Ok(CotahistFile {
        year,
        records_read,
        quotes: by_key
            .into_iter()
            .map(|((date, symbol), close)| CotahistQuote {
                date,
                symbol,
                close,
            })
            .collect(),
    })
}

/// Reads a COTAHIST file given as text or as a ZIP holding a single text file.
pub fn parse_cotahist(
    content: &[u8],
    symbols: &BTreeSet<String>,
) -> Result<CotahistFile, MarketError> {
    if content.starts_with(b"PK\x03\x04") {
        let text = unzip_single(content)?;
        parse_cotahist_txt(&text, symbols)
    } else {
        parse_cotahist_txt(content, symbols)
    }
}

fn unzip_single(content: &[u8]) -> Result<Vec<u8>, MarketError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(content))
        .map_err(|e| err(format!("ZIP inválido: {e}")))?;
    let mut file_index = None;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| err(format!("ZIP inválido: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        if file_index.is_some() {
            return Err(err("O ZIP tem mais de um arquivo; esperado só o COTAHIST."));
        }
        file_index = Some(i);
    }
    let index = file_index.ok_or_else(|| err("O ZIP não tem arquivo."))?;
    let entry = archive
        .by_index(index)
        .map_err(|e| err(format!("ZIP inválido: {e}")))?;
    if entry.size() > COTAHIST_MAX_TEXT_BYTES {
        return Err(err("O arquivo dentro do ZIP é grande demais."));
    }
    let mut out = Vec::new();
    entry
        .take(COTAHIST_MAX_TEXT_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|e| err(format!("Falha ao ler o ZIP: {e}")))?;
    if u64::try_from(out.len()).unwrap_or(u64::MAX) > COTAHIST_MAX_TEXT_BYTES {
        return Err(err("O arquivo dentro do ZIP é grande demais."));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Builds a synthetic `01` record of 245 positions.
    fn quote_line(date: &str, code: &str, market: &str, preult: &str, fatcot: &str) -> String {
        let mut line = vec![b' '; 245];
        let mut put = |from: usize, value: &str| {
            line[from - 1..from - 1 + value.len()].copy_from_slice(value.as_bytes());
        };
        put(1, "01");
        put(3, date);
        put(11, "02");
        put(13, &format!("{code:<12}"));
        put(25, market);
        put(28, "EMPRESA FICT");
        put(109, preult);
        put(211, fatcot);
        String::from_utf8(line).unwrap()
    }

    fn header(name: &str) -> String {
        format!("00{name:<13}BOVESPA 20261208{}", " ".repeat(214))
    }

    fn trailer(name: &str, total: usize) -> String {
        format!("99{name:<13}BOVESPA 20261208{total:011}{}", " ".repeat(203))
    }

    fn file(lines: &[String], name: &str) -> Vec<u8> {
        let mut all = vec![header(name)];
        all.extend_from_slice(lines);
        all.push(trailer(name, lines.len() + 2));
        all.join("\r\n").into_bytes()
    }

    fn symbols(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn hand_checked_price_and_factor() {
        let content = file(
            &[
                quote_line("20250102", "FICT3", "010", "0000000002345", "0000001"),
                quote_line("20250103", "FICT3", "010", "0000000002345", "0001000"),
            ],
            "COTAHIST.2025",
        );
        let parsed = parse_cotahist(&content, &symbols(&["FICT3"])).unwrap();
        assert_eq!(parsed.year, 2025);
        assert_eq!(parsed.records_read, 2);
        assert_eq!(parsed.quotes.len(), 2);
        assert_eq!(parsed.quotes[0].close, Decimal::new(2345, 2));
        assert_eq!(parsed.quotes[1].close, Decimal::new(2345, 5));
        assert_eq!(parsed.quotes[0].date, Date::new(2025, 1, 2).unwrap());
    }

    #[test]
    fn keeps_only_spot_market_and_requested_codes() {
        let content = file(
            &[
                quote_line("20250102", "FICT3", "010", "0000000001000", "0000001"),
                quote_line("20250102", "FICT3F", "020", "0000000001001", "0000001"),
                quote_line("20250102", "FICT3", "070", "0000000000050", "0000001"),
                quote_line("20250102", "OUTR11", "010", "0000000009000", "0000001"),
            ],
            "COTAHIST.2025",
        );
        let parsed = parse_cotahist(&content, &symbols(&["FICT3", "FICT3F"])).unwrap();
        assert_eq!(parsed.records_read, 4);
        assert_eq!(parsed.quotes.len(), 1);
        assert_eq!(parsed.quotes[0].symbol, "FICT3");
        assert_eq!(parsed.quotes[0].close, Decimal::new(10, 0));
    }

    #[test]
    fn rejects_truncated_file_and_wrong_header() {
        let mut content = file(
            &[quote_line(
                "20250102",
                "FICT3",
                "010",
                "0000000001000",
                "0000001",
            )],
            "COTAHIST.2025",
        );
        let text = String::from_utf8(content.clone()).unwrap();
        let without_trailer: Vec<&str> = text.split("\r\n").take(2).collect();
        let error = parse_cotahist(without_trailer.join("\r\n").as_bytes(), &symbols(&[]))
            .unwrap_err()
            .to_string();
        assert!(error.contains("99"), "{error}");

        let bad_count = text.replace("00000000003", "00000000009");
        let error = parse_cotahist(bad_count.as_bytes(), &symbols(&[]))
            .unwrap_err()
            .to_string();
        assert!(error.contains("declara 9"), "{error}");

        content.splice(0..2, *b"01");
        assert!(parse_cotahist(&content, &symbols(&[])).is_err());

        let monthly = file(&[], "COTAHIST.M0125");
        assert!(parse_cotahist(&monthly, &symbols(&[])).is_err());
    }

    #[test]
    fn reads_single_file_zip_and_rejects_two_files() {
        let content = file(
            &[quote_line(
                "20250102",
                "FICT3",
                "010",
                "0000000001234",
                "0000001",
            )],
            "COTAHIST.2025",
        );
        let mut buffer = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buffer);
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("COTAHIST_A2025.TXT", options).unwrap();
            writer.write_all(&content).unwrap();
            writer.finish().unwrap();
        }
        let parsed = parse_cotahist(buffer.get_ref(), &symbols(&["FICT3"])).unwrap();
        assert_eq!(parsed.quotes[0].close, Decimal::new(1234, 2));

        let mut two = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut two);
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("A.TXT", options).unwrap();
            writer.write_all(&content).unwrap();
            writer.start_file("B.TXT", options).unwrap();
            writer.write_all(&content).unwrap();
            writer.finish().unwrap();
        }
        let error = parse_cotahist(two.get_ref(), &symbols(&["FICT3"]))
            .unwrap_err()
            .to_string();
        assert!(error.contains("mais de um"), "{error}");
    }

    #[test]
    fn duplicate_code_and_date_keeps_first() {
        let content = file(
            &[
                quote_line("20250102", "FICT3", "010", "0000000001000", "0000001"),
                quote_line("20250102", "FICT3", "010", "0000000002000", "0000001"),
            ],
            "COTAHIST.2025",
        );
        let parsed = parse_cotahist(&content, &symbols(&["FICT3"])).unwrap();
        assert_eq!(parsed.quotes.len(), 1);
        assert_eq!(parsed.quotes[0].close, Decimal::new(10, 0));
    }
}
