use super::{named, rows, Client, Value};
use openkart_native_ui::host_tree::{set_xml_attr, xml_attr};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Layout {
    P872,
    P1141,
    P1243,
    P1616,
    P2626,
    P3563,
}

impl Layout {
    pub(super) fn identify(client: &Client<'_>) -> Result<Self, String> {
        if client.is_p872() {
            return Ok(Self::P872);
        }
        if client.is_p2626() {
            return Ok(Self::P2626);
        }
        if client.is_p3563() {
            return Ok(Self::P3563);
        }
        // The three later classic indices share the same resource family.
        match client.legacy_time_attack().map(|pack| pack.era) {
            Some(crate::Era::Classic) => Ok(Self::P1141),
            Some(crate::Era::Peak) => Ok(Self::P1243),
            Some(crate::Era::Wide) => Ok(Self::P1616),
            _ => Err("Unsupported story HUD pack".into()),
        }
    }

    pub(super) fn classic(self) -> bool {
        !matches!(self, Self::P2626 | Self::P3563)
    }

    pub(super) fn warning(self, kind: &str, remaining: u32, latched: bool) -> bool {
        let checkpoint = matches!(kind, "CheckpointTimeAttack" | "CheckpointMaxSpeed");
        let threshold = match self {
            _ if kind == "AiKart" => 5000,
            Self::P3563 => 11000,
            _ if checkpoint => 5000,
            _ => 10000,
        };
        remaining <= threshold || (latched && !checkpoint && kind != "AiKart")
    }

    pub(super) fn dots(self) -> usize {
        if self == Self::P1616 {
            2
        } else {
            4
        }
    }

    // Keep the authored siblings, including the backing and both punctuation
    // layers. Renaming prevents the solo elapsed-time bindings from owning them.
    pub(super) fn prepare(self, clock: &mut Value, pursuit: bool) -> Result<(), String> {
        set_xml_attr(clock, "name", "storyClock");
        set_xml_attr(clock, "visible", "true");
        if self == Self::P2626 && xml_attr(clock, "texture") != Some("box") {
            return Err("Missing story clock backing".into());
        }
        if !self.classic() {
            for name in ["lefttime", "lefttimered"] {
                let face = named(clock, name)?;
                if rows(face, "Panel").count() != 2 {
                    return Err(format!("Missing story clock separators in {name}"));
                }
                for part in ["min", "sec", "mil"] {
                    set_xml_attr(named(face, part)?, "name", &format!("story{name}{part}"));
                }
                set_xml_attr(face, "name", &format!("story{name}"));
                set_xml_attr(
                    face,
                    "visible",
                    if name == "lefttime" { "true" } else { "false" },
                );
            }
            return Ok(());
        }

        if !rows(clock, "Panel").any(|n| xml_attr(n, "texture") == Some("scenarioBox")) {
            return Err("Missing story clock backing".into());
        }
        for (suffix, face) in [("", "storylefttime"), ("Red", "storylefttimered")] {
            for (key, part) in [("Min", "min"), ("Sec", "sec"), ("Mil", "mil")] {
                let node = named(clock, &format!("LeftTime{key}{suffix}"))?;
                set_xml_attr(node, "name", &format!("{face}{part}"));
            }
            for i in 0..self.dots() {
                let node = named(clock, &format!("LeftTimeDot{i}{suffix}"))?;
                if self == Self::P1616 && rows(node, "Panel").count() != 2 {
                    return Err(format!("Missing story clock dot pair {i}{suffix}"));
                }
                set_xml_attr(node, "name", &format!("{face}dot{i}"));
            }
        }
        if pursuit {
            for key in ["tracingLeft", "tracingM", "tracingText"] {
                named(clock, key)?;
            }
        }
        Ok(())
    }
}
