//! Offline reverse geocoding from the bundled GeoNames extract.

use flate2::read::GzDecoder;
use std::io::{BufRead, BufReader};
use std::sync::OnceLock;

const DATA: &[u8] = include_bytes!("../data/cities15000.tsv.gz");
const MAX_KM: f64 = 80.0;

#[derive(Clone, Debug)]
struct City {
    name: String,
    lat: f64,
    lon: f64,
    region: String,
    country: String,
    cc: String,
    pop: i64,
}

fn cities() -> &'static [City] {
    static C: OnceLock<Vec<City>> = OnceLock::new();
    C.get_or_init(|| {
        let gz = GzDecoder::new(DATA);
        let reader = BufReader::new(gz);
        let mut rows = Vec::new();
        for (i, line) in reader.lines().enumerate() {
            let Ok(line) = line else { continue };
            if i == 0 {
                continue;
            }
            let p: Vec<&str> = line.split('\t').collect();
            if p.len() < 7 {
                continue;
            }
            rows.push(City {
                name: p[0].into(),
                lat: p[1].parse().unwrap_or(0.0),
                lon: p[2].parse().unwrap_or(0.0),
                region: p[3].into(),
                country: p[4].into(),
                cc: p[5].into(),
                pop: p[6].parse().unwrap_or(0),
            });
        }
        rows.sort_by(|a, b| a.lat.partial_cmp(&b.lat).unwrap());
        rows
    })
}

fn haversine(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = 6371.0;
    let p1 = lat1.to_radians();
    let p2 = lat2.to_radians();
    let dp = (lat2 - lat1).to_radians();
    let dl = (lon2 - lon1).to_radians();
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * r * a.sqrt().min(1.0).asin()
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Place {
    pub city: String,
    pub region: String,
    pub country: String,
    pub cc: String,
    pub km: f64,
}

pub fn lookup(lat: Option<f64>, lon: Option<f64>) -> Option<Place> {
    let (lat, lon) = (lat?, lon?);
    let cities = cities();
    let lo = lat - 1.2;
    let hi = lat + 1.2;
    let start = cities.partition_point(|c| c.lat < lo);
    let mut nearby = Vec::new();
    for row in &cities[start..] {
        if row.lat > hi {
            break;
        }
        let d = haversine(lat, lon, row.lat, row.lon);
        if d <= MAX_KM {
            nearby.push((d, row.pop, row));
        }
    }
    if nearby.is_empty() {
        return None;
    }
    nearby.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let nearest = nearby[0];
    let big: Vec<_> = nearby.iter().filter(|x| x.0 <= 6.0 && x.1 >= 100_000).collect();
    let chosen = if big.is_empty() {
        nearest
    } else {
        **big.iter().max_by_key(|x| x.1).unwrap()
    };
    Some(Place {
        city: chosen.2.name.clone(),
        region: chosen.2.region.clone(),
        country: chosen.2.country.clone(),
        cc: chosen.2.cc.clone(),
        km: (chosen.0 * 100.0).round() / 100.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn san_diego_tokyo_paris() {
        let sd = lookup(Some(32.7157), Some(-117.1647)).unwrap();
        assert_eq!(sd.city, "San Diego");
        assert_eq!(sd.region, "California");
        let tokyo = lookup(Some(35.6895), Some(139.69171)).unwrap();
        assert_eq!(tokyo.city, "Tokyo");
        assert_eq!(tokyo.country, "Japan");
        let paris = lookup(Some(48.8606), Some(2.3376)).unwrap();
        assert_eq!(paris.city, "Paris");
        assert!(lookup(None, None).is_none());
        assert!(lookup(Some(0.0), Some(-160.0)).is_none());
    }
}
