//! Explicit disposition for fields in the checked-in original vehicle
//! parameter snapshots. The bootstrap has a matching typed runtime row whose
//! full destructure makes updates compile-time visible.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldDisposition {
    /// Covered by the host's driving sensitivity scenarios.
    Parsed,
    /// Consumed by the named item-race endpoint, ignored in speed modes.
    ItemOnly(&'static str),
    /// Decoded into the spec with no verified gameplay consumer.
    ParsedOnly,
    Ignored(&'static str),
    RepairPending(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldCoverage {
    pub name: &'static str,
    pub disposition: FieldDisposition,
}

/// Fields observed in the checked-in P872 through P2626 vehicle tables.
/// Entries outside the seven stock tables are included when the
/// audit report found a related desktop driving parameter.
pub const BODY_PARAM_FIELD_COVERAGE: &[FieldCoverage] = &[
    FieldCoverage {
        name: "airFriction",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "animalBoosterTime",
        disposition: FieldDisposition::ItemOnly("ItemParameters::animal_ms"),
    },
    FieldCoverage {
        name: "antiCollideBalance",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "backwardAccel",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "boostAccelFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "boostAccelFactorOnlyItem",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeBoostBySpeed",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "cornerDrawFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "draftMulAccelFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "draftTick",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "dragFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftBoostMulAccelFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftBoostTick",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftEscapeForce",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftGaguePreservePercent",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftLeanFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftMaxGauge",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftSlipFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftTrigFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftTrigTime",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "dualBoosterTickMax",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "dualBoosterSetAuto",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "dualBoosterTickMin",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "dualMulAccelFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "dualTransLowSpeed",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "forwardAccel",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "frontGripFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "gripBrake",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "itemBoosterTime",
        disposition: FieldDisposition::ItemOnly("ItemParameters::boost_ms"),
    },
    FieldCoverage {
        name: "itemSlotCapacity",
        disposition: FieldDisposition::ItemOnly("ItemParameters::capacity"),
    },
    FieldCoverage {
        name: "mass",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "maxSteerDeg",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "motorcycleType",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "normalBoosterTime",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "rearGripFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "slipBrake",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "specialSlotCapacity",
        disposition: FieldDisposition::ParsedOnly,
    },
    FieldCoverage {
        name: "speedSlotCapacity",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "startBoosterTimeItem",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "startBoosterTimeSpeed",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "startForwardAccelItem",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "startForwardAccelSpeed",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "steerConstraint",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "steerLeanFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "superBoosterTime",
        disposition: FieldDisposition::ParsedOnly,
    },
    FieldCoverage {
        name: "teamBoosterTime",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "transAccelFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "useExtendedAfterBooster",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "useTransformBooster",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeAntiCollideBalance",
        disposition: FieldDisposition::Parsed,
    },
];

/// Driving inputs in the audit report that are outside the checked-in
/// BodyParam field-name snapshots. The stacked wiring repair supplies the
/// P3563 ModelMax extents from its clean-room table.
pub const EXTRA_DRIVING_FIELD_COVERAGE: &[FieldCoverage] = &[
    FieldCoverage {
        name: "autoChargeLowSpeed",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeBoostBySpeedAdded",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeInstAccelGaugeByBoost",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeInstAccelGaugeByBoostAdded",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeInstAccelGaugeByGrip",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeInstAccelGaugeByWall",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargeInstAccelGaugeByWallAdded",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargerSystemBoosterUseCount",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "chargerSystemUseTime",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftGaugeFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "driftGaugeReset",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "footprintExtent0",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "footprintExtent1",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelFactor",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelGaugeCooldownTime",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelGaugeLength",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelGaugeMinUsable",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelGaugeMinVelBound",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "instAccelGaugeMinVelLoss",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "wallCollGaugeCooldownTime",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "wallCollGaugeMaxVelLoss",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "wallCollGaugeMinVelBound",
        disposition: FieldDisposition::Parsed,
    },
    FieldCoverage {
        name: "wallCollGaugeMinVelLoss",
        disposition: FieldDisposition::Parsed,
    },
];

/// Raw BodyParam spelling used by original packs where a normalized table key
/// differs only by case. Keep aliases in the coverage gate as well.
pub const BODY_PARAM_ATTRIBUTE_ALIASES: &[(&str, &str)] = &[
    ("DriftGaguePreservePercent", "driftGaguePreservePercent"),
    ("DriftGaugeReset", "driftGaugeReset"),
];

/// Speed baseline columns read by `body_spec`. The three `add*` columns are
/// present in the checked-in table but no desktop Time Attack consumer is
/// established; they must remain named, reasoned exclusions until proven.
pub const IGNORED_SPEED_BASELINE_FIELDS: &[FieldCoverage] = &[
    FieldCoverage {
        name: "addDriftEscapeForce",
        disposition: FieldDisposition::Ignored(
            "not consumed by the supported desktop Time Attack or Infinite Boost assembly",
        ),
    },
    FieldCoverage {
        name: "addSteerConstraint",
        disposition: FieldDisposition::Ignored(
            "not consumed by the supported desktop Time Attack or Infinite Boost assembly",
        ),
    },
    FieldCoverage {
        name: "addTransAccelFactor",
        disposition: FieldDisposition::Ignored(
            "not consumed by the supported desktop Time Attack or Infinite Boost assembly",
        ),
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet};

    const SERIES: &str = include_str!("parameters/legacy_time_attack.json");
    // Label, file, JSON pointer to the stock table, expected distinct columns.
    const ORIGINAL_PARAMETER_SNAPSHOTS: &[(&str, &str, &str, usize)] = &[
        (
            "P872",
            include_str!("parameters/p872_time_attack_stock.json"),
            "",
            25,
        ),
        (
            "P1141 early",
            include_str!("parameters/p1141_early_stock.json"),
            "",
            30,
        ),
        ("P1141", SERIES, "/p1141", 30),
        ("P1243", include_str!("parameters/p1243_stock.json"), "", 29),
        (
            "P1616 early",
            include_str!("parameters/p1616_early_stock.json"),
            "",
            32,
        ),
        ("P1616", SERIES, "/p1616", 32),
        ("P2626", include_str!("parameters/p2626_stock.json"), "", 47),
    ];

    fn dispositions<'a>(
        entries: &'a [FieldCoverage],
    ) -> impl Iterator<Item = (&'a str, FieldDisposition)> + 'a {
        entries.iter().map(|entry| (entry.name, entry.disposition))
    }

    #[test]
    fn checked_in_original_body_fields_have_a_disposition() {
        let mut observed = BTreeSet::new();
        for &(version, source, pointer, width) in ORIGINAL_PARAMETER_SNAPSHOTS {
            let file: Value = serde_json::from_str(source).unwrap();
            let fields = file
                .pointer(&format!("{pointer}/fields"))
                .and_then(Value::as_array)
                .unwrap_or_else(|| panic!("{version} has no field inventory"));
            assert_eq!(fields.len(), width, "{version} column count");
            let names = fields
                .iter()
                .filter_map(Value::as_str)
                .collect::<BTreeSet<_>>();
            assert_eq!(names.len(), width, "{version} duplicate or invalid field");
            observed.extend(names.into_iter().map(str::to_owned));
        }
        assert_eq!(observed.len(), 48, "review the source snapshot inventory");

        let owners = dispositions(BODY_PARAM_FIELD_COVERAGE).collect::<BTreeMap<_, _>>();
        assert_eq!(
            owners.len(),
            BODY_PARAM_FIELD_COVERAGE.len(),
            "duplicate coverage key"
        );
        let unknown = observed
            .difference(&owners.keys().map(|name| (*name).to_owned()).collect())
            .cloned()
            .collect::<Vec<_>>();
        assert!(
            unknown.is_empty(),
            "unclassified original fields: {unknown:?}"
        );

        let pending = owners
            .values()
            .filter(|status| matches!(status, FieldDisposition::RepairPending(_)))
            .count()
            + EXTRA_DRIVING_FIELD_COVERAGE
                .iter()
                .filter(|entry| matches!(entry.disposition, FieldDisposition::RepairPending(_)))
                .count();
        assert_eq!(pending, 0, "unexpected pending driving field repairs");
    }

    #[test]
    fn item_race_endpoints_are_distinct_from_parsed_only_fields() {
        let owners = dispositions(BODY_PARAM_FIELD_COVERAGE).collect::<BTreeMap<_, _>>();
        for (field, endpoint) in [
            ("animalBoosterTime", "ItemParameters::animal_ms"),
            ("itemBoosterTime", "ItemParameters::boost_ms"),
            ("itemSlotCapacity", "ItemParameters::capacity"),
        ] {
            assert_eq!(
                owners[field],
                FieldDisposition::ItemOnly(endpoint),
                "{field}"
            );
        }
        for field in ["specialSlotCapacity", "superBoosterTime"] {
            assert_eq!(owners[field], FieldDisposition::ParsedOnly, "{field}");
        }
        assert_eq!(owners["speedSlotCapacity"], FieldDisposition::Parsed);
    }

    #[test]
    fn speed_baseline_columns_are_known_or_reasoned_exclusions() {
        let excluded = dispositions(IGNORED_SPEED_BASELINE_FIELDS).collect::<BTreeMap<_, _>>();
        for field in [
            "addDriftEscapeForce",
            "addSteerConstraint",
            "addTransAccelFactor",
        ] {
            assert!(
                matches!(excluded[field], FieldDisposition::Ignored(reason) if !reason.is_empty())
            );
        }
        let actual = crate::static_tables::speed_baselines::field_names()
            .into_iter()
            .collect::<BTreeSet<_>>();
        let known = BODY_PARAM_FIELD_COVERAGE
            .iter()
            .map(|entry| entry.name)
            .chain(EXTRA_DRIVING_FIELD_COVERAGE.iter().map(|entry| entry.name))
            .chain(IGNORED_SPEED_BASELINE_FIELDS.iter().map(|entry| entry.name))
            .collect::<BTreeSet<_>>();
        let unknown = actual.difference(&known).copied().collect::<Vec<_>>();
        assert!(
            unknown.is_empty(),
            "unclassified baseline fields: {unknown:?}"
        );
    }

    #[test]
    fn raw_attribute_aliases_are_covered_by_the_parser() {
        let aliases = BODY_PARAM_ATTRIBUTE_ALIASES
            .iter()
            .copied()
            .collect::<BTreeMap<_, _>>();
        assert_eq!(aliases.len(), BODY_PARAM_ATTRIBUTE_ALIASES.len());
        for (raw, normalized) in aliases {
            assert!(
                BODY_PARAM_FIELD_COVERAGE
                    .iter()
                    .chain(EXTRA_DRIVING_FIELD_COVERAGE.iter())
                    .any(|field| {
                        field.name == normalized && field.disposition == FieldDisposition::Parsed
                    }),
                "raw attribute {raw} has no parsed owner for {normalized}"
            );
        }
    }
}
