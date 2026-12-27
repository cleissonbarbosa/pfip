use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::asset::{Asset, AssetKind};

/// User-defined allocation class (e.g. `caixa`, `renda_fixa`, `acoes_br`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AllocationClass {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub sort_order: i64,
    #[serde(default)]
    pub archived: bool,
}

/// Default mapping from a fixed system [`AssetKind`] to an [`AllocationClass`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetKindClass {
    pub asset_kind: AssetKind,
    pub allocation_class_id: i64,
}

/// Resolves the effective [`AllocationClass`] for an [`Asset`]:
/// 1. Explicit per-asset override (`explicit_class_id`), when present and found in `classes`.
/// 2. Default mapping for `asset.kind` in `kind_defaults`, when found in `classes`.
/// 3. `None` otherwise.
pub fn resolve_allocation_class<'a>(
    asset: &Asset,
    explicit_class_id: Option<i64>,
    kind_defaults: &[AssetKindClass],
    classes: &'a BTreeMap<i64, AllocationClass>,
) -> Option<&'a AllocationClass> {
    if let Some(id) = explicit_class_id
        && let Some(class) = classes.get(&id)
    {
        return Some(class);
    }

    kind_defaults
        .iter()
        .find(|mapping| mapping.asset_kind == asset.kind)
        .and_then(|mapping| classes.get(&mapping.allocation_class_id))
}
