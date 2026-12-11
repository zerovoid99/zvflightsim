//! METAR decoding: the subset that drives the simulation (wind, visibility,
//! cloud layers, temperature, dew point, altimeter setting).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    Few,
    Scattered,
    Broken,
    Overcast,
}

impl Cover {
    /// Sky fraction covered (oktas / 8), mid-range of the category.
    pub fn fraction(self) -> f32 {
        match self {
            Cover::Few => 1.5 / 8.0,
            Cover::Scattered => 3.5 / 8.0,
            Cover::Broken => 6.0 / 8.0,
            Cover::Overcast => 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudLayer {
    pub cover: Cover,
    /// Base above the station, metres.
    pub base_agl: f32,
    pub cumulonimbus: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Metar {
    pub raw: String,
    pub station: String,
    /// Direction the wind blows from, degrees true; None = variable.
    pub wind_from_deg: Option<f32>,
    pub wind_kt: f32,
    pub gust_kt: Option<f32>,
    /// Prevailing visibility, metres (9999 / 10SM / CAVOK → 10 km+).
    pub visibility_m: f32,
    pub clouds: Vec<CloudLayer>,
    pub temperature_c: Option<f32>,
    pub dewpoint_c: Option<f32>,
    pub qnh_hpa: Option<f32>,
    /// Present-weather groups (e.g. "HZ", "-RA", "TSRA").
    pub weather: Vec<String>,
}

const KT_PER_MPS: f32 = 1.943_844;

impl Metar {
    /// Standard-day, calm, clear sky.
    pub fn clear() -> Self {
        Self {
            raw: "CLEAR (built-in)".into(),
            station: String::new(),
            wind_from_deg: None,
            wind_kt: 0.0,
            gust_kt: None,
            visibility_m: 40_000.0,
            clouds: Vec::new(),
            temperature_c: None,
            dewpoint_c: None,
            qnh_hpa: None,
            weather: Vec::new(),
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        let mut m = Self { raw: raw.to_string(), ..Self::clear() };
        m.visibility_m = 10_000.0;
        let mut tokens = raw.split_whitespace().peekable();
        // Header: [METAR|SPECI] [COR] STATION DDHHMMZ
        while let Some(t) = tokens.peek() {
            if matches!(*t, "METAR" | "SPECI" | "COR") {
                tokens.next();
            } else {
                break;
            }
        }
        m.station = tokens.next()?.to_string();
        if !m.station.chars().all(|c| c.is_ascii_alphanumeric()) || m.station.len() != 4 {
            return None;
        }
        let mut sm_whole: Option<f32> = None;
        for t in tokens {
            if t == "RMK" || t == "TEMPO" || t == "BECMG" || t == "NOSIG" {
                break;
            }
            if t.len() == 7 && t.ends_with('Z') && t[..6].bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            if matches!(t, "AUTO" | "COR" | "NIL") {
                continue;
            }
            if let Some(w) = parse_wind(t) {
                (m.wind_from_deg, m.wind_kt, m.gust_kt) = w;
                continue;
            }
            // Variable direction range, e.g. 350V040.
            if t.len() == 7 && t.as_bytes()[3] == b'V' && t.bytes().filter(u8::is_ascii_digit).count() == 6 {
                continue;
            }
            if t == "CAVOK" {
                m.visibility_m = 10_000.0;
                continue;
            }
            if t.len() == 4 && t.bytes().all(|b| b.is_ascii_digit()) {
                let v: f32 = t.parse().ok()?;
                m.visibility_m = if v >= 9999.0 { 10_000.0 } else { v };
                continue;
            }
            if let Some(sm) = t.strip_suffix("SM") {
                let sm = sm.trim_start_matches(['M', 'P']);
                let miles = if let Some((a, b)) = sm.split_once('/') {
                    a.parse::<f32>().ok().zip(b.parse::<f32>().ok()).map(|(a, b)| a / b)
                } else {
                    sm.parse::<f32>().ok()
                };
                if let Some(mi) = miles {
                    let total = mi + sm_whole.take().unwrap_or(0.0);
                    m.visibility_m = if total >= 10.0 { 16_000.0 } else { total * 1609.34 };
                }
                continue;
            }
            // "1 1/2SM": remember the whole part for the next token.
            if t.len() == 1 && t.bytes().all(|b| b.is_ascii_digit()) {
                sm_whole = t.parse().ok();
                continue;
            }
            if let Some(layer) = parse_cloud(t) {
                m.clouds.push(layer);
                continue;
            }
            if matches!(t, "SKC" | "CLR" | "NSC" | "NCD") || t.starts_with("VV") {
                if let Some(vv) = t.strip_prefix("VV").and_then(|h| h.parse::<f32>().ok()) {
                    // Vertical visibility: treat as overcast at that height.
                    m.clouds.push(CloudLayer { cover: Cover::Overcast, base_agl: vv * 100.0 * 0.3048, cumulonimbus: false });
                }
                continue;
            }
            if let Some((tc, dc)) = parse_temps(t) {
                m.temperature_c = Some(tc);
                m.dewpoint_c = dc;
                continue;
            }
            if let Some(q) = t.strip_prefix('Q').and_then(|v| v.parse::<f32>().ok()) {
                m.qnh_hpa = Some(q);
                continue;
            }
            if let Some(a) = t.strip_prefix('A').and_then(|v| v.parse::<f32>().ok()) {
                if t.len() == 5 {
                    m.qnh_hpa = Some(a / 100.0 * 33.863_89);
                }
                continue;
            }
            if is_weather(t) {
                m.weather.push(t.to_string());
            }
        }
        Some(m)
    }

    /// Wind speed in m/s at 10 m.
    pub fn wind_mps(&self) -> f32 {
        self.wind_kt / KT_PER_MPS
    }

    /// MIL-F-8785C severity index for JSBSim (0 none … 3 moderate … 6 severe).
    pub fn turbulence_severity(&self) -> u8 {
        let gust_spread = self.gust_kt.map_or(0.0, |g| g - self.wind_kt);
        let storm = self.clouds.iter().any(|c| c.cumulonimbus) || self.weather.iter().any(|w| w.contains("TS"));
        if storm || gust_spread >= 20.0 {
            4
        } else if gust_spread >= 10.0 || self.wind_kt >= 25.0 {
            3
        } else if self.wind_kt >= 15.0 || self.gust_kt.is_some() {
            2
        } else if self.wind_kt >= 5.0 {
            1
        } else {
            0
        }
    }

    /// Short human-readable summary for the HUD.
    pub fn summary(&self) -> String {
        let wind = match (self.wind_from_deg, self.wind_kt) {
            (_, k) if k < 1.0 => "calm".to_string(),
            (Some(d), k) => format!("{d:03.0}/{k:.0}kt"),
            (None, k) => format!("VRB/{k:.0}kt"),
        } + &self.gust_kt.map(|g| format!(" G{g:.0}")).unwrap_or_default();
        let vis = if self.visibility_m >= 10_000.0 { "10km+".to_string() } else { format!("{:.0}m", self.visibility_m) };
        let clouds = if self.clouds.is_empty() {
            "clear".to_string()
        } else {
            self.clouds
                .iter()
                .map(|c| {
                    let k = match c.cover {
                        Cover::Few => "FEW",
                        Cover::Scattered => "SCT",
                        Cover::Broken => "BKN",
                        Cover::Overcast => "OVC",
                    };
                    format!("{k}{:.0}", c.base_agl / 0.3048)
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let temp = self.temperature_c.map(|t| format!(" {t:.0}C")).unwrap_or_default();
        let qnh = self.qnh_hpa.map(|q| format!(" QNH {q:.0}")).unwrap_or_default();
        format!("wind {wind}  vis {vis}  {clouds}{temp}{qnh}")
    }
}

fn parse_wind(t: &str) -> Option<(Option<f32>, f32, Option<f32>)> {
    let (body, unit) = if let Some(b) = t.strip_suffix("KT") {
        (b, 1.0)
    } else if let Some(b) = t.strip_suffix("MPS") {
        (b, KT_PER_MPS)
    } else {
        (t.strip_suffix("KMH")?, 0.539_957)
    };
    if body.len() < 5 {
        return None;
    }
    let (dir, rest) = body.split_at(3);
    let dir = if dir == "VRB" { None } else { Some(dir.parse::<f32>().ok()?) };
    let (speed, gust) = match rest.split_once('G') {
        Some((s, g)) => (s.parse::<f32>().ok()?, Some(g.parse::<f32>().ok()? * unit)),
        None => (rest.parse::<f32>().ok()?, None),
    };
    Some((dir, speed * unit, gust))
}

fn parse_cloud(t: &str) -> Option<CloudLayer> {
    let cover = match t.get(..3)? {
        "FEW" => Cover::Few,
        "SCT" => Cover::Scattered,
        "BKN" => Cover::Broken,
        "OVC" => Cover::Overcast,
        _ => return None,
    };
    let height = t.get(3..6)?;
    let base = height.parse::<f32>().ok()? * 100.0 * 0.3048;
    let suffix = t.get(6..).unwrap_or("");
    Some(CloudLayer { cover, base_agl: base, cumulonimbus: suffix == "CB" })
}

fn parse_temps(t: &str) -> Option<(f32, Option<f32>)> {
    let (a, b) = t.split_once('/')?;
    let temp = |s: &str| -> Option<f32> {
        let (neg, digits) = s.strip_prefix('M').map_or((false, s), |d| (true, d));
        if digits.len() != 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let v: f32 = digits.parse().ok()?;
        Some(if neg { -v } else { v })
    };
    Some((temp(a)?, if b.is_empty() { None } else { temp(b) }))
}

fn is_weather(t: &str) -> bool {
    let core = t.trim_start_matches(['+', '-']).trim_start_matches("VC");
    const CODES: [&str; 24] = [
        "DZ", "RA", "SN", "SG", "IC", "PL", "GR", "GS", "BR", "FG", "FU", "VA", "DU", "SA", "HZ", "PO", "SQ", "FC", "SS",
        "DS", "TS", "SH", "FZ", "MI",
    ];
    !core.is_empty() && core.len().is_multiple_of(2) && core.as_bytes().chunks(2).all(|c| CODES.contains(&std::str::from_utf8(c).unwrap_or("")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icao_metar_with_haze() {
        let m = Metar::parse("METAR WIHH 111730Z 00000KT 4000 HZ SCT018 27/26 Q1010 NOSIG").unwrap();
        assert_eq!(m.station, "WIHH");
        assert_eq!(m.wind_kt, 0.0);
        assert_eq!(m.visibility_m, 4000.0);
        assert_eq!(m.weather, vec!["HZ"]);
        assert_eq!(m.clouds, vec![CloudLayer { cover: Cover::Scattered, base_agl: 1800.0 * 0.3048, cumulonimbus: false }]);
        assert_eq!((m.temperature_c, m.dewpoint_c, m.qnh_hpa), (Some(27.0), Some(26.0), Some(1010.0)));
    }

    #[test]
    fn us_metar_with_gusts_statute_miles_and_inches() {
        let m = Metar::parse("METAR KSFO 111756Z 28015G27KT 1 1/2SM -RA BR FEW035 BKN200CB M02/M05 A3024 RMK AO2").unwrap();
        assert_eq!(m.wind_from_deg, Some(280.0));
        assert_eq!((m.wind_kt, m.gust_kt), (15.0, Some(27.0)));
        assert!((m.visibility_m - 1.5 * 1609.34).abs() < 1.0);
        assert_eq!(m.weather, vec!["-RA", "BR"]);
        assert!(m.clouds[1].cumulonimbus && m.clouds[1].cover == Cover::Broken);
        assert_eq!((m.temperature_c, m.dewpoint_c), (Some(-2.0), Some(-5.0)));
        assert!((m.qnh_hpa.unwrap() - 1024.06).abs() < 0.05);
        assert_eq!(m.turbulence_severity(), 4);
    }

    #[test]
    fn variable_wind_cavok_and_mps() {
        let m = Metar::parse("METAR EGLL 111750Z COR AUTO VRB02KT CAVOK 05/01 Q1022").unwrap();
        assert_eq!((m.wind_from_deg, m.wind_kt), (None, 2.0));
        assert_eq!(m.visibility_m, 10_000.0);
        let m = Metar::parse("UUEE 111800Z 27005MPS 9999 OVC008 M05/M07 Q1001").unwrap();
        assert!((m.wind_kt - 9.72).abs() < 0.01);
        assert_eq!(m.clouds[0].cover, Cover::Overcast);
        assert_eq!(m.temperature_c, Some(-5.0));
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(Metar::parse("").is_none());
        assert!(Metar::parse("hello world").is_none());
    }
}
