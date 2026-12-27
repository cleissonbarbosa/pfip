use std::collections::{BTreeMap, BTreeSet};

use pfip_app::{
    AppError, BatchIssue, BatchIssueSeverity, DocumentWithContent, EVENT_PAYLOAD_KEY, ImporterPort,
    ImporterProposedEntry, ImporterRunOutput, NewImportDeclaredPosition, ProposedNewAsset,
};
use pfip_domain::{
    Account, Asset, AssetKind, BusinessCalendar, Currency, EntrySource, EntryType, FxRate,
    NewLedgerEntry, Price, TrackingMode, resolve_ptax_sell,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use crate::error::IngestError;
use crate::importers::known_coingecko_id;
use crate::importers::pluggy_api::investment_asset_map;
use crate::registry::ImporterRegistry;
use crate::text::{extract_document_text, normalize_pt_text};
use crate::types::{IngestInput, ParsedEntry, ParsedNewAsset};

/// Adapter connecting `pfip-ingest` deterministic importers and text extraction to
/// `pfip-app`'s [`ImporterPort`].
pub struct IngestImporterAdapter {
    registry: ImporterRegistry,
}

impl Default for IngestImporterAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl IngestImporterAdapter {
    /// Creates an adapter backed by all built-in deterministic importers
    /// (`b3_position`, `b3_trades`, `b3_movement`, `coinbase_csv`, `coinbase_api`,
    /// `pluggy_api`).
    pub fn new() -> Self {
        Self {
            registry: ImporterRegistry::with_builtin(),
        }
    }

    /// Creates an adapter wrapping a custom [`ImporterRegistry`].
    pub fn with_registry(registry: ImporterRegistry) -> Self {
        Self { registry }
    }

    /// Returns a reference to the underlying [`ImporterRegistry`].
    pub fn registry(&self) -> &ImporterRegistry {
        &self.registry
    }
}

impl ImporterPort for IngestImporterAdapter {
    fn recognize_importer(&self, filename: &str, mime: &str, content: &[u8]) -> Option<String> {
        let input = IngestInput {
            filename: filename.to_string(),
            mime: mime.to_string(),
            content: content.to_vec(),
        };
        self.registry.recognize_name(&input).map(str::to_string)
    }

    fn extract_text(&self, filename: &str, mime: &str, content: &[u8]) -> Option<String> {
        extract_document_text(filename, mime, content)
    }

    fn run_importer(
        &self,
        importer_name: Option<&str>,
        doc: &DocumentWithContent,
        accounts: &[Account],
        assets: &[Asset],
        institution_map: &BTreeMap<String, i64>,
        prices: &[Price],
        fx_rates: &[FxRate],
    ) -> Result<ImporterRunOutput, AppError> {
        let input = IngestInput {
            filename: doc.record.filename.clone(),
            mime: doc.record.mime.clone(),
            content: doc.content.clone(),
        };

        let requested = importer_name.map(str::trim).filter(|s| !s.is_empty());
        // The importer is chosen once, so that the one that recognized the document reads it.
        let chosen = requested.or_else(|| self.registry.recognize_name(&input));
        let mut effective_map = build_effective_institution_map(institution_map, accounts);
        // `pluggy_api` does not see the catalog: the asset of each investment reaches it in the
        // map, as `pluggy_investment:<investment id>` -> asset id (`investment_asset_map`).
        if chosen == Some(pfip_app::pluggy::PLUGGY_API_IMPORTER) {
            effective_map = investment_asset_map(&input.content, assets, &effective_map);
        }
        // Explicit default: the account the document was registered for. It applies to
        // every row the map does not resolve, whatever the account's tracking mode.
        let document_account_id = doc.record.account_id;
        // Implicit default: the only registered account, used per row and only when it
        // accepts the row's entry type (never a `balance` account for a dividend).
        let single_account: Option<&Account> = match accounts {
            [only] if document_account_id.is_none() => Some(only),
            _ => None,
        };
        let account_names: BTreeMap<i64, &str> =
            accounts.iter().map(|a| (a.id, a.name.as_str())).collect();

        let parsed = match chosen {
            Some(name) => {
                self.registry
                    .parse_by_name(name, &input, &effective_map, document_account_id)
            }
            None => self
                .registry
                .parse(&input, &effective_map, document_account_id),
        }
        .map_err(map_ingest_error)?;

        let calendar = build_calendar_for_dates(
            parsed
                .entries
                .iter()
                .map(|e| e.date.year())
                .chain(fx_rates.iter().map(|r| r.date.year())),
        );

        // Index parsed new asset hints by uppercase symbol.
        let parsed_new_asset_map: BTreeMap<String, &ParsedNewAsset> = parsed
            .new_assets
            .iter()
            .map(|a| (a.symbol.trim().to_ascii_uppercase(), a))
            .collect();

        let mut proposed_new_assets: Vec<ProposedNewAsset> = Vec::new();
        let mut seen_new_refs: BTreeSet<String> = BTreeSet::new();

        // Pre-register any parsed new_assets that do not already exist in catalog `assets`.
        for na in &parsed.new_assets {
            if find_existing_asset(assets, &na.symbol, Some(na.kind)).is_none() {
                register_parsed_new_asset(&mut proposed_new_assets, &mut seen_new_refs, na);
            }
        }

        // Index stored prices by (asset_id, date) for optional fallback on missing unit prices.
        let price_by_asset_date: BTreeMap<(i64, jiff::civil::Date), Decimal> = prices
            .iter()
            .filter(|p| p.close > Decimal::ZERO)
            .map(|p| ((p.asset_id, p.date), p.close))
            .collect();

        let mut entries: Vec<ImporterProposedEntry> = Vec::with_capacity(parsed.entries.len());
        let mut extra_unmapped_entry = false;
        let mut routing = UnmappedRouting::default();

        for item in &parsed.entries {
            let institution = item
                .institution_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mapped_account_id =
                institution.and_then(|name| lookup_account_in_map(name, &effective_map));
            let mut rejected_single = false;
            let resolved_account_id = item.account_id.or(mapped_account_id).or_else(|| {
                let single = single_account?;
                if account_accepts(single, item.entry_type) {
                    Some(single.id)
                } else {
                    rejected_single = true;
                    None
                }
            });

            if let Some(name) = institution
                && mapped_account_id.is_none()
            {
                routing.record(name, resolved_account_id, rejected_single);
            }

            let account_id = match resolved_account_id {
                Some(id) => id,
                None => {
                    if institution.is_none() {
                        extra_unmapped_entry = true;
                    }
                    0
                }
            };

            let counterpart_account_id = item
                .counterpart_account_name
                .as_deref()
                .and_then(|name| lookup_account_in_map(name, &effective_map));

            // An asset the importer already resolved wins, when the catalog has it.
            let known_asset_id = item
                .asset_id
                .filter(|id| assets.iter().any(|a| a.id == *id));
            let (asset_id, asset_ref) = if let Some(id) = known_asset_id {
                (Some(id), None)
            } else if let Some(sym) = item.asset_symbol.as_deref() {
                if let Some(existing) = find_existing_asset(assets, sym, item.asset_kind_hint) {
                    (Some(existing.id), None)
                } else {
                    let ref_upper = sym.trim().to_ascii_uppercase();
                    if let Some(meta) = parsed_new_asset_map.get(&ref_upper) {
                        register_parsed_new_asset(
                            &mut proposed_new_assets,
                            &mut seen_new_refs,
                            meta,
                        );
                    } else {
                        let name = item.asset_name_hint.as_deref().unwrap_or(&ref_upper);
                        let kind = item.asset_kind_hint.unwrap_or(AssetKind::StockBr);
                        register_proposed_asset(
                            &mut proposed_new_assets,
                            &mut seen_new_refs,
                            &ref_upper,
                            name,
                            kind,
                            item.currency.clone(),
                            false,
                        );
                    }
                    (None, Some(ref_upper))
                }
            } else {
                (None, None)
            };

            // Fallback unit price from stored market prices when omitted on Reward/OpeningPosition.
            let unit_price = item.unit_price.or_else(|| {
                if matches!(
                    item.entry_type,
                    EntryType::Reward | EntryType::OpeningPosition
                ) {
                    asset_id.and_then(|aid| price_by_asset_date.get(&(aid, item.date)).copied())
                } else {
                    None
                }
            });

            // Auto-fill PTAX sell FX rate when foreign currency lacks `fx_rate`.
            let fx_rate = if !item.currency.is_brl() && item.fx_rate.is_none() {
                resolve_ptax_sell(&item.currency, item.date, fx_rates, &calendar)
                    .map(|(rate, _)| rate)
            } else {
                item.fx_rate
            };

            let new_entry = NewLedgerEntry {
                account_id,
                date: item.date,
                settlement_date: None,
                entry_type: item.entry_type,
                asset_id,
                quantity: item.quantity,
                unit_price,
                gross_amount: item.gross_amount,
                fees: item.fees,
                tax_withheld: item.tax_withheld,
                net_amount: item.net_amount,
                currency: item.currency.clone(),
                fx_rate,
                counterpart_account_id,
                related_entry_id: None,
                external_id: item.external_id.clone(),
                source: EntrySource::Import,
                notes: item.notes.clone(),
            };

            let mut payload = serde_json::to_value(&new_entry).map_err(|err| {
                AppError::internal(
                    "ingest-serialize-entry",
                    format!(
                        "Falha ao serializar lançamento proposto na linha {}: {err}",
                        item.line_no
                    ),
                )
            })?;

            if let Value::Object(ref mut map) = payload {
                if let Some(ref_str) = asset_ref {
                    map.insert("asset_ref".to_string(), Value::String(ref_str));
                }
                if let Some(group) = item.link_group.as_deref() {
                    map.insert("link_group".to_string(), Value::String(group.to_string()));
                }
                // Lets the validation settle the event against the position, or ask the user.
                if let Some(event) = item.event {
                    map.insert(
                        EVENT_PAYLOAD_KEY.to_string(),
                        Value::String(event.as_str().to_string()),
                    );
                }
                // Lets the validator name the institution of a row without an account and
                // lets `import_batch_commit` save the confirmed institution -> account pair.
                if let Some(name) = institution {
                    map.insert(
                        INSTITUTION_NAME_PAYLOAD_KEY.to_string(),
                        Value::String(name.to_string()),
                    );
                }
            }

            entries.push(ImporterProposedEntry {
                line_no: item.line_no,
                payload,
                source_ref: Some(item.source_ref.clone()),
            });
        }

        // Each leg of a transfer pair names the other leg's account as counterpart; a pair
        // whose legs land in the same account cancels out and leaves the batch.
        let transfer_skipped = link_transfer_pairs(&parsed.entries, &mut entries);

        let mut declared_positions: Vec<NewImportDeclaredPosition> =
            Vec::with_capacity(parsed.declared_positions.len());

        for dp in &parsed.declared_positions {
            // An asset the importer already resolved wins, when the catalog has it.
            let known_asset = dp
                .asset_id
                .and_then(|id| assets.iter().find(|a| a.id == id));
            let existing_asset = known_asset
                .or_else(|| find_existing_asset(assets, &dp.asset_symbol, dp.asset_kind_hint));
            // A zero position of an asset that neither the catalog nor the batch knows matches
            // by definition; declaring it would only add the asset to the catalog. The Coinbase
            // API lists an account, often empty, for every currency it supports.
            if dp.quantity.is_zero()
                && existing_asset.is_none()
                && !seen_new_refs.contains(&dp.asset_symbol.trim().to_ascii_uppercase())
            {
                continue;
            }

            let institution = dp
                .institution_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mapped_account_id =
                institution.and_then(|name| lookup_account_in_map(name, &effective_map));
            let mut rejected_single = false;
            let resolved_account_id = dp.account_id.or(mapped_account_id).or_else(|| {
                let single = single_account?;
                // Asset positions only exist in `ledger` accounts.
                if single.tracking_mode == TrackingMode::Ledger {
                    Some(single.id)
                } else {
                    rejected_single = true;
                    None
                }
            });
            if let Some(name) = institution
                && mapped_account_id.is_none()
            {
                routing.record(name, resolved_account_id, rejected_single);
            }
            let account_id = resolved_account_id.unwrap_or(0);

            let asset_ref = if let Some(known) = known_asset {
                // The id names the asset without doubt, even when another shares its symbol.
                known.id.to_string()
            } else if let Some(existing) = existing_asset {
                existing
                    .symbol
                    .clone()
                    .unwrap_or_else(|| existing.id.to_string())
            } else {
                let ref_upper = dp.asset_symbol.trim().to_ascii_uppercase();
                if !seen_new_refs.contains(&ref_upper) {
                    if let Some(meta) = parsed_new_asset_map.get(&ref_upper) {
                        register_parsed_new_asset(
                            &mut proposed_new_assets,
                            &mut seen_new_refs,
                            meta,
                        );
                    } else {
                        register_proposed_asset(
                            &mut proposed_new_assets,
                            &mut seen_new_refs,
                            &ref_upper,
                            &ref_upper,
                            dp.asset_kind_hint.unwrap_or(AssetKind::StockBr),
                            Currency::brl(),
                            false,
                        );
                    }
                }
                ref_upper
            };

            declared_positions.push(NewImportDeclaredPosition {
                account_id,
                asset_ref,
                date: dp.date,
                quantity: dp.quantity,
            });
        }

        // Convert every unparsed line, unmapped institution and skipped row into explicit
        // BatchIssue warnings.
        let mut warnings: Vec<BatchIssue> =
            Vec::with_capacity(parsed.unparsed_lines.len() + parsed.unmapped_institutions.len());

        for unparsed in &parsed.unparsed_lines {
            warnings.push(BatchIssue {
                code: "unparsed_line".to_string(),
                severity: BatchIssueSeverity::Warning,
                message: format!(
                    "Linha {} não interpretada ({}): {}",
                    unparsed.line_no, unparsed.reason, unparsed.raw
                ),
                line_no: Some(unparsed.line_no),
                field: None,
            });
        }

        // One warning per institution outside the map, saying where its rows went and why.
        let mut unmapped_names: Vec<&str> = parsed
            .unmapped_institutions
            .iter()
            .map(String::as_str)
            .collect();
        for name in routing.names() {
            if !unmapped_names
                .iter()
                .any(|n| normalize_pt_text(n) == normalize_pt_text(name))
            {
                unmapped_names.push(name);
            }
        }
        for inst in unmapped_names {
            warnings.push(BatchIssue {
                code: "unmapped_institution".to_string(),
                severity: BatchIssueSeverity::Warning,
                message: unmapped_institution_message(
                    inst,
                    routing.get(inst),
                    &account_names,
                    document_account_id,
                    single_account,
                ),
                line_no: None,
                field: Some("institution_map".to_string()),
            });
        }

        // Rows deliberately left out: one warning per reason, with the line numbers.
        let mut skipped_by_reason: Vec<(&str, Vec<i64>)> = Vec::new();
        let all_skipped = parsed
            .skipped_lines
            .iter()
            .map(|s| (s.reason.as_str(), s.line_no))
            .chain(
                transfer_skipped
                    .iter()
                    .map(|&line| (SAME_ACCOUNT_TRANSFER_REASON, line)),
            );
        for (skipped_reason, line_no) in all_skipped {
            match skipped_by_reason
                .iter_mut()
                .find(|(reason, _)| *reason == skipped_reason)
            {
                Some((_, lines)) => lines.push(line_no),
                None => skipped_by_reason.push((skipped_reason, vec![line_no])),
            }
        }
        for (reason, lines) in skipped_by_reason {
            warnings.push(BatchIssue {
                code: "skipped_line".to_string(),
                severity: BatchIssueSeverity::Warning,
                message: format!(
                    "{} linha(s) deixada(s) de fora do lote: {reason}. Linhas: {}.",
                    lines.len(),
                    format_line_list(&lines)
                ),
                line_no: lines.first().copied(),
                field: None,
            });
        }

        if extra_unmapped_entry && parsed.unmapped_institutions.is_empty() {
            warnings.push(BatchIssue {
                code: "unmapped_institution".to_string(),
                severity: BatchIssueSeverity::Warning,
                message: "Um ou mais lançamentos não tiveram conta identificada; associe uma conta ao documento ou informe `institution_map`.".to_string(),
                line_no: None,
                field: Some("account_id".to_string()),
            });
        }

        Ok(ImporterRunOutput {
            importer_name: parsed.importer,
            period_start: parsed.period_start,
            period_end: parsed.period_end,
            entries,
            declared_positions,
            new_assets: proposed_new_assets,
            warnings,
        })
    }
}

const SAME_ACCOUNT_TRANSFER_REASON: &str =
    "Transferência entre instituições que caem na mesma conta: os dois lados se anulam";

/// Resolves the counterpart of each paired transfer leg (`link_group` set by the importer)
/// from the account the other leg was routed to, and drops pairs whose legs share one
/// account. Returns the line numbers of the dropped legs. `parsed` and `entries` are
/// parallel: the routing loop pushes exactly one proposed entry per parsed entry.
fn link_transfer_pairs(
    parsed: &[ParsedEntry],
    entries: &mut Vec<ImporterProposedEntry>,
) -> Vec<i64> {
    let account_of = |entry: &ImporterProposedEntry| {
        entry
            .payload
            .get("account_id")
            .and_then(Value::as_i64)
            .filter(|id| *id > 0)
    };
    let mut legs_by_group: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (idx, item) in parsed.iter().enumerate() {
        if matches!(
            item.entry_type,
            EntryType::TransferOut | EntryType::TransferIn
        ) && let Some(group) = item.link_group.as_deref()
        {
            legs_by_group.entry(group).or_default().push(idx);
        }
    }

    let mut dropped: BTreeSet<usize> = BTreeSet::new();
    for legs in legs_by_group.values() {
        let [first, second] = legs.as_slice() else {
            continue;
        };
        let (first_account, second_account) =
            (account_of(&entries[*first]), account_of(&entries[*second]));
        if first_account.is_some() && first_account == second_account {
            dropped.insert(*first);
            dropped.insert(*second);
            continue;
        }
        for (leg, other_account) in [(*first, second_account), (*second, first_account)] {
            if let Value::Object(ref mut map) = entries[leg].payload {
                map.insert(
                    "counterpart_account_id".to_string(),
                    other_account.map_or(Value::Null, Value::from),
                );
            }
        }
    }

    let dropped_lines: Vec<i64> = dropped.iter().map(|&idx| parsed[idx].line_no).collect();
    let mut idx = 0usize;
    entries.retain(|_| {
        let keep = !dropped.contains(&idx);
        idx += 1;
        keep
    });
    dropped_lines
}

/// Payload key carrying the statement's institution name on proposed entries. Read by
/// `pfip-app` (`INSTITUTION_NAME_PAYLOAD_KEY`) when validating and committing a batch.
const INSTITUTION_NAME_PAYLOAD_KEY: &str = pfip_app::INSTITUTION_NAME_PAYLOAD_KEY;

/// How many line numbers a `skipped_line` warning lists before summarizing the rest.
const MAX_LISTED_LINES: usize = 30;

/// Where the rows of each institution outside the map went.
#[derive(Default)]
struct UnmappedRouting {
    /// Keyed by normalized institution name; keeps the first spelling seen.
    by_name: BTreeMap<String, InstitutionRouting>,
    order: Vec<String>,
}

#[derive(Default)]
struct InstitutionRouting {
    display: String,
    routed: BTreeMap<i64, usize>,
    without_account: usize,
    rejected_single: usize,
}

impl UnmappedRouting {
    fn record(&mut self, name: &str, account_id: Option<i64>, rejected_single: bool) {
        let key = normalize_pt_text(name);
        let entry = self.by_name.entry(key.clone()).or_insert_with(|| {
            self.order.push(key.clone());
            InstitutionRouting {
                display: name.to_string(),
                ..InstitutionRouting::default()
            }
        });
        match account_id {
            Some(id) => *entry.routed.entry(id).or_insert(0) += 1,
            None => {
                entry.without_account += 1;
                if rejected_single {
                    entry.rejected_single += 1;
                }
            }
        }
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        self.order
            .iter()
            .filter_map(|k| self.by_name.get(k).map(|r| r.display.as_str()))
    }

    fn get(&self, name: &str) -> Option<&InstitutionRouting> {
        self.by_name.get(&normalize_pt_text(name))
    }
}

fn account_accepts(account: &Account, entry_type: EntryType) -> bool {
    account.tracking_mode == TrackingMode::Ledger || entry_type.allowed_in_balance_account()
}

fn unmapped_institution_message(
    inst: &str,
    routing: Option<&InstitutionRouting>,
    account_names: &BTreeMap<i64, &str>,
    document_account_id: Option<i64>,
    single_account: Option<&Account>,
) -> String {
    let mut msg = format!("Instituição '{inst}' não está no mapeamento de instituições.");
    if let Some(r) = routing {
        for (account_id, count) in &r.routed {
            let name = account_names.get(account_id).copied().unwrap_or("?");
            let origin = if Some(*account_id) == document_account_id {
                "a conta associada ao documento"
            } else {
                "a única conta cadastrada"
            };
            msg.push_str(&format!(
                " {count} linha(s) foram para '{name}', {origin}; confira."
            ));
        }
        if r.without_account > 0 {
            msg.push_str(&format!(
                " {} linha(s) ficaram sem conta e estão bloqueadas",
                r.without_account
            ));
            match single_account {
                Some(single) if r.rejected_single > 0 => msg.push_str(&format!(
                    ": a única conta cadastrada, '{}', está em modo saldo e não aceita esses lançamentos.",
                    single.name
                )),
                _ => msg.push('.'),
            }
        }
    }
    msg.push_str(
        " Informe `institution_map` em `import_run` (nome da instituição → conta). O mapeamento fica salvo quando o lote é confirmado.",
    );
    msg
}

fn format_line_list(lines: &[i64]) -> String {
    let listed: Vec<String> = lines
        .iter()
        .take(MAX_LISTED_LINES)
        .map(i64::to_string)
        .collect();
    let mut out = listed.join(", ");
    if lines.len() > MAX_LISTED_LINES {
        out.push_str(&format!(" e mais {}", lines.len() - MAX_LISTED_LINES));
    }
    out
}

fn build_effective_institution_map(
    institution_map: &BTreeMap<String, i64>,
    accounts: &[Account],
) -> BTreeMap<String, i64> {
    let mut effective = institution_map.clone();
    let existing_normalized: BTreeSet<String> =
        effective.keys().map(|k| normalize_pt_text(k)).collect();

    let mut name_counts: BTreeMap<String, usize> = BTreeMap::new();
    for acct in accounts {
        *name_counts
            .entry(normalize_pt_text(&acct.name))
            .or_insert(0) += 1;
    }

    for acct in accounts {
        let norm = normalize_pt_text(&acct.name);
        if !norm.is_empty()
            && !existing_normalized.contains(&norm)
            && name_counts.get(&norm).copied().unwrap_or(0) == 1
        {
            effective.insert(acct.name.clone(), acct.id);
        }
    }

    effective
}

fn lookup_account_in_map(name: &str, map: &BTreeMap<String, i64>) -> Option<i64> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(&id) = map.get(trimmed) {
        return Some(id);
    }
    let norm_target = normalize_pt_text(trimmed);
    map.iter()
        .find(|(k, _)| normalize_pt_text(k) == norm_target)
        .map(|(_, &id)| id)
}

fn find_existing_asset<'a>(
    assets: &'a [Asset],
    symbol: &str,
    kind_hint: Option<AssetKind>,
) -> Option<&'a Asset> {
    let trimmed = symbol.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(kind) = kind_hint
        && let Some(found) = assets.iter().find(|a| {
            a.kind == kind
                && a.symbol
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(trimmed))
        })
    {
        return Some(found);
    }
    assets.iter().find(|a| {
        a.symbol
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case(trimmed))
    })
}

/// Proposes a new asset named only by a symbol, without identifiers or terms.
fn register_proposed_asset(
    proposed: &mut Vec<ProposedNewAsset>,
    seen: &mut BTreeSet<String>,
    symbol: &str,
    name: &str,
    kind: AssetKind,
    currency: Currency,
    kind_uncertain: bool,
) {
    register_parsed_new_asset(
        proposed,
        seen,
        &ParsedNewAsset {
            symbol: symbol.to_string(),
            name: name.to_string(),
            kind,
            currency,
            kind_uncertain,
            identifiers: json!({}),
            terms: json!({}),
            ref_only: false,
        },
    );
}

/// Proposes the new asset an importer described, once per reference (the symbol in upper
/// case). An asset with `ref_only` has no trading code and gets no symbol.
fn register_parsed_new_asset(
    proposed: &mut Vec<ProposedNewAsset>,
    seen: &mut BTreeSet<String>,
    asset: &ParsedNewAsset,
) {
    let ref_upper = asset.symbol.trim().to_ascii_uppercase();
    if ref_upper.is_empty() || !seen.insert(ref_upper.clone()) {
        return;
    }
    proposed.push(ProposedNewAsset {
        asset_ref: ref_upper.clone(),
        kind: asset.kind,
        symbol: (!asset.ref_only).then_some(ref_upper),
        name: asset.name.trim().to_string(),
        currency: asset.currency.clone(),
        identifiers: proposed_identifiers(asset),
        terms: asset.terms.clone(),
        reserved: false,
        price_source: None,
        kind_uncertain: asset.kind_uncertain,
    });
}

/// Identifiers of a proposed asset: those the importer gave, plus the CoinGecko id of a known
/// crypto code when it gave none, so the position has a price once committed (phase 8,
/// section 2.16). Without it, the batch validation warns with `missing_coingecko_id`.
fn proposed_identifiers(asset: &ParsedNewAsset) -> Value {
    let mut identifiers = asset.identifiers.clone();
    if !matches!(asset.kind, AssetKind::Crypto | AssetKind::Stablecoin) || asset.ref_only {
        return identifiers;
    }
    if let (Some(map), Some(id)) = (
        identifiers.as_object_mut(),
        known_coingecko_id(&asset.symbol),
    ) {
        map.entry("coingecko_id").or_insert_with(|| json!(id));
    }
    identifiers
}

fn build_calendar_for_dates(years: impl Iterator<Item = i16>) -> BusinessCalendar {
    let mut min_year: Option<i16> = None;
    let mut max_year: Option<i16> = None;
    for y in years {
        min_year = Some(min_year.map_or(y, |cur| cur.min(y)));
        max_year = Some(max_year.map_or(y, |cur| cur.max(y)));
    }
    match (min_year, max_year) {
        (Some(lo), Some(hi)) => BusinessCalendar::br_national(lo.saturating_sub(1), hi),
        _ => BusinessCalendar::default(),
    }
}

fn map_ingest_error(err: IngestError) -> AppError {
    match err {
        IngestError::UnsupportedFormat(msg) => AppError::not_supported(
            Some("importer"),
            msg,
            "Use `import_batch_create` e `import_batch_add_entries` para leitura pela IA.",
        ),
        err @ IngestError::UnrecognizedHeader { .. } => AppError::validation(
            "document_id",
            err.to_string(),
            "Verifique se o layout do documento corresponde ao importador selecionado ou use `import_batch_create` para leitura pela IA.",
        ),
        IngestError::CorruptFile(msg) => AppError::validation(
            "document_id",
            msg,
            "Verifique se o arquivo não está corrompido ou truncado.",
        ),
        IngestError::ParseFailed(msg) => AppError::validation(
            "document_id",
            msg,
            "Revise o conteúdo do arquivo ou use o fluxo assistido pela IA (`import_batch_create`).",
        ),
        IngestError::UnknownInstitution(name) => AppError::validation(
            "institution_map",
            format!("Instituição não mapeada para nenhuma conta: '{name}'."),
            "Informe o mapeamento da instituição para `account_id` em `institution_map`.",
        ),
        IngestError::MissingAccount(msg) => AppError::validation(
            "account_id",
            msg,
            "Associe uma conta ao documento ou informe `institution_map`.",
        ),
    }
}
