use super::*;

impl Item {
    /// Cola, guided and random projectiles report a regular rocket to the recipient's
    /// reward table, including on a balloon-reduced hit.
    pub fn recipient_key(self) -> &'static str {
        match self {
            Self::CokeRocket
            | Self::CokeRocketWorldCup
            | Self::GuideRocket
            | Self::RandomRocket => Self::Rocket.name(),
            _ => self.name(),
        }
    }

    /// Both variants arm an EMP field after the projectile reaches its target.
    pub fn lockdown(self) -> bool {
        matches!(self, Self::LockdownRocket | Self::BlockRocket)
    }

    pub(super) fn balloon_rocket(self) -> bool {
        self.lockdown()
            || matches!(
                self,
                Self::Rocket
                    | Self::GuideRocket
                    | Self::CokeRocket
                    | Self::CokeRocketWorldCup
                    | Self::RandomRocket
            )
    }
    pub(super) fn persistent(self) -> bool {
        matches!(self, Self::Angel | Self::GoldShield | Self::ProtectShield)
    }
    pub(super) fn defense(self) -> bool {
        matches!(
            self,
            Self::Shield | Self::Angel | Self::GoldShield | Self::SuperShield | Self::ProtectShield
        )
    }
    pub(super) fn siren(self) -> bool {
        matches!(self, Self::Siren | Self::SirenShield)
    }
    pub(super) fn magnet(self) -> bool {
        matches!(self, Self::Magnet | Self::SuperMagnet)
    }
    pub fn booster(self) -> bool {
        matches!(self, Self::Booster | Self::AnimalBooster)
    }
    pub fn timer(self) -> bool {
        self.name().starts_with("time")
    }
    pub fn bomb(self) -> bool {
        self.name().ends_with("Bomb") && !self.timer()
    }
    pub fn barrier(self) -> bool {
        matches!(self, Self::Barricade | Self::AbyssBarricade)
    }
    pub fn cloud(self) -> bool {
        matches!(
            self,
            Self::Cloud2
                | Self::DarkCloud2
                | Self::RainbowCloud2
                | Self::DarkCloud
                | Self::Cloud
                | Self::RainbowCloud
        )
    }
    /// Water Angel releases the kart before the bomb's EscapeAffect expires.
    /// Other water attacks have independent state machines.
    pub fn hit_motion_ms(self, phase: &str, life: u32) -> u32 {
        if phase == "escape" && matches!(self, Self::WaterBomb | Self::PrisonBomb) {
            life.min(600)
        } else {
            life
        }
    }
    pub(super) fn allows_water_angel(self) -> bool {
        matches!(
            self,
            Self::WaterBomb | Self::PrisonBomb | Self::WaterFly | Self::WaterMine
        )
    }
    // These traps still check active shields and configured hit rewards.
    // Neither uses ordinary banana resistance or a rolled impact modifier.
    pub(super) fn skips_defense_rolls(self) -> bool {
        matches!(self, Self::BigBanana | Self::Oil)
    }
    /// The six ground mines that share contact and eating rules. Water mines explode separately.
    pub fn placed_mine(self) -> bool {
        matches!(
            self,
            Self::Mine
                | Self::DuckMine
                | Self::EggMine
                | Self::GoldEggMine
                | Self::SpringMine
                | Self::CogWheelMine
        )
    }
    /// Single traps projected straight down from the kart's release position.
    pub fn projected_trap(self) -> bool {
        matches!(
            self,
            Self::Oil | Self::ForceZone | Self::Banana | Self::BigBanana
        )
    }
    pub fn ground(self) -> bool {
        self.placed_mine()
            || self == Self::WaterMine
            || self.cloud()
            || self.barrier()
            || self.projected_trap()
    }
    pub(super) fn allies(self) -> bool {
        matches!(self, Self::Angel | Self::Emp | Self::Scanning)
    }
    pub(super) fn fly(self) -> bool {
        self.name().ends_with("Fly") || self == Self::HoneyBee
    }
    pub(super) fn aimed(self) -> bool {
        self.magnet()
            || self == Self::Snowman
            || (self.flight() == Some(FlightKind::Rocket)
                && !matches!(self, Self::GuideRocket | Self::RandomRocket))
    }
    pub(super) fn destination(
        self,
        owner: usize,
        field: &[Racer],
        use_size: f64,
    ) -> Result<Option<(usize, f64)>, &'static str> {
        if self.bomb() {
            Ok(Some((owner, 200.)))
        } else if self.barrier() {
            let (index, _) = Racer::leader(field).ok_or("Missing active race leader")?;
            Ok(Some((index, use_size)))
        } else {
            Ok(None)
        }
    }
    pub fn flight(self) -> Option<FlightKind> {
        if self.bomb() {
            Some(FlightKind::WaterBomb)
        } else if self.fly() {
            Some(FlightKind::WaterFly)
        } else if self.name().ends_with("Rocket")
            || matches!(self, Self::Rocket | Self::CokeRocketWorldCup)
        {
            Some(FlightKind::Rocket)
        } else {
            None
        }
    }
}
