#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Quality {
    Compact,
    #[default]
    High,
    Max,
}

#[derive(Clone, Copy)]
pub struct Rates {
    pub av1: u32,
    pub h264: u32,
    pub x264: u32,
}

impl Quality {
    pub const ALL: [Self; 3] = [Self::Compact, Self::High, Self::Max];

    pub fn name(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::High => "high",
            Self::Max => "max",
        }
    }

    pub fn rates(self, height: u32, fps: u32) -> Option<Rates> {
        let (compact, high) = match (height, fps) {
            (480, 30) => (380, 1500),
            (480, 60) => (650, 2500),
            (720, 30) => (800, 3600),
            (720, 60) => (1200, 6000),
            (1080, 30) => (2200, 6600),
            (1080, 60) => (3600, 11000),
            _ => return None,
        };
        let av1 = match self {
            Self::Compact => compact,
            Self::High => high,
            Self::Max => high * 2,
        };
        Some(Rates {
            av1,
            h264: av1 * 2,
            x264: av1 * 5 / 3,
        })
    }
}

impl std::str::FromStr for Quality {
    type Err = &'static str;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|quality| quality.name() == name)
            .ok_or("Use --quality compact, high or max.")
    }
}
