#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub enum Notation {
    #[default]
    Numpad,
    Arrows,
    Words,
}

impl Notation {
    pub fn label(self) -> &'static str {
        match self {
            Self::Numpad => "Numpad",
            Self::Arrows => "Arrows",
            Self::Words => "Words",
        }
    }

    pub fn observed(self, mask: u16) -> String {
        let digit = match mask & 15 {
            0 => 5,
            1 => 8,
            2 => 2,
            4 => 4,
            5 => 7,
            6 => 1,
            8 => 6,
            9 => 9,
            10 => 3,
            _ => return format!("0x{mask:04X}"),
        };
        self.describe((mask & !15) | digit)
    }

    pub fn describe(self, mask: u16) -> String {
        let digit = (mask & 15) as usize;
        let arrow = ["–", "↙", "↓", "↘", "←", "N", "→", "↖", "↑", "↗"];
        let words = [
            "None",
            "Down-left",
            "Down",
            "Down-right",
            "Left",
            "Neutral",
            "Right",
            "Up-left",
            "Up",
            "Up-right",
        ];
        let mut label = match self {
            _ if digit > 9 => format!("?{digit}"),
            Self::Numpad if digit != 0 => digit.to_string(),
            Self::Words => words[digit].into(),
            _ => arrow[digit].into(),
        };
        for (bit, short, long) in [
            (0x10, "P", "Punch"),
            (0x20, "K", "Kick"),
            (0x40, "S", "Slash"),
            (0x80, "H", "Heavy Slash"),
            (0x100, "D", "Dust"),
            (0x200, "Respect", "Respect"),
            (0x400, "Dash", "Dash"),
            (0x800, "RC", "Roman Cancel"),
            (0x8000, "FD", "Faultless Defense"),
        ] {
            if mask & bit != 0 {
                if self == Self::Numpad && label.len() == 1 && short.len() == 1 {
                    label.push_str(short);
                } else {
                    label.push_str(if self == Self::Numpad { "+" } else { " + " });
                    label.push_str(if self == Self::Words { long } else { short });
                }
            }
        }
        if mask & 0x7000 != 0 {
            label.push_str(&format!(" + 0x{:04X}", mask & 0x7000));
        }
        label
    }
}
