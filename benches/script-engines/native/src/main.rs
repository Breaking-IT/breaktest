//! The floor: the same two scripts written directly in Rust. Shows what the harness itself
//! costs and how far each engine is from native code.

use bench_common::{Config, Script, SharedHost, Worker};
use std::fmt::Write as _;

struct Native {
    script: Script,
    host: SharedHost,
    rng: fastrand::Rng,
    scratch: String,
}

const BANK_CODES: [&str; 9] = ["NLOB", "INGB", "RABO", "ABNA", "ASNB", "BUNQ", "KNAB", "SNSB", "TRIO"];

impl Native {
    fn generate_reknr(&mut self) -> String {
        loop {
            let n1 = 0u32;
            let n2 = self.rng.u32(1..=9);
            let n: [u32; 7] = std::array::from_fn(|_| self.rng.u32(0..=9));
            let mut n10 = 0;
            let part = n1 * 10 + n2 * 9 + n[0] * 8 + n[1] * 7 + n[2] * 6 + n[3] * 5 + n[4] * 4 + n[5] * 3 + n[6] * 2;
            let modulo = part % 11;
            if modulo != 1 {
                if modulo > 0 {
                    n10 = 11 - modulo;
                }
                let mut s = String::with_capacity(10);
                write!(s, "{n1}{n2}").unwrap();
                for d in n {
                    write!(s, "{d}").unwrap();
                }
                write!(s, "{n10}").unwrap();
                return s;
            }
        }
    }

    fn iban(&mut self) {
        let bic = BANK_CODES[self.rng.usize(0..BANK_CODES.len())];
        let mut control = String::with_capacity(24);
        for ch in bic.bytes() {
            write!(control, "{}", ch as u32 - 55).unwrap();
        }
        let reknr = self.generate_reknr();
        control.push_str(&reknr);
        control.push_str("232100");
        let rest = control.bytes().fold(0u32, |rest, b| (rest * 10 + (b - b'0') as u32) % 97);
        let iban = format!("NL{:02}{bic}{reknr}", 98 - rest);
        let formatted = format!("{}　{}　{}　{}", &iban[0..4], &iban[4..8], &iban[8..12], &iban[12..]);
        let mut host = self.host.borrow_mut();
        self.scratch.clear();
        self.scratch.push_str("iban = ");
        self.scratch.push_str(&formatted);
        host.log(&self.scratch);
        host.put("iban", &formatted);
    }

    fn glue(&mut self) {
        let body = self.host.borrow().body_arc();
        let data: serde_json::Value = serde_json::from_str(&body).unwrap();
        let items = data["items"].as_array().unwrap();
        let item = &items[self.rng.usize(0..items.len())];
        let mut total = 0.0;
        for it in items {
            if it["stock"].as_i64().unwrap() > 0 {
                total += it["price"].as_f64().unwrap();
            }
        }
        let reference = format!("order-{}-{}-{:.2}", item["id"], &data["token"].as_str().unwrap()[..8], total);
        self.host.borrow_mut().put("orderRef", &reference);
    }
}

impl Worker for Native {
    const ENGINE: &'static str = "rust";

    fn new(cfg: &Config, _users: usize, host: SharedHost) -> Self {
        Native { script: cfg.script, host, rng: fastrand::Rng::new(), scratch: String::new() }
    }

    fn exec(&mut self, _user: usize) {
        match self.script {
            Script::Glue => self.glue(),
            _ => self.iban(),
        }
    }
}

fn main() {
    bench_common::run::<Native>();
}
