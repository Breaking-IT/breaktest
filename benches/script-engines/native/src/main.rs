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

const ISSUERS: [&str; 9] = ["FAKA", "FAKB", "FAKC", "FAKD", "FAKE", "FAKF", "FAKG", "FAKH", "FAKI"];

impl Native {
    fn account_digits(&mut self) -> String {
        loop {
            let mut digits = String::with_capacity(10);
            digits.push('0');
            let mut weighted_sum = 0;
            for weight in (2..=9).rev() {
                let digit = self.rng.u32(u32::from(weight == 9)..=9);
                write!(digits, "{digit}").unwrap();
                weighted_sum += digit * weight;
            }
            let check = (11 - weighted_sum % 11) % 11;
            if check < 10 {
                write!(digits, "{check}").unwrap();
                return digits;
            }
        }
    }

    fn iban(&mut self) {
        let issuer = ISSUERS[self.rng.usize(0..ISSUERS.len())];
        let account = self.account_digits();
        let mut digits = String::with_capacity(24);
        for letter in issuer.bytes() {
            write!(digits, "{}", letter - 55).unwrap();
        }
        digits.push_str(&account);
        digits.push_str("353500");
        let remainder = digits.bytes().fold(0u32, |rest, b| (rest * 10 + u32::from(b - b'0')) % 97);
        let fixture = format!("ZZ{:02}　{issuer}　{}　{}", 98 - remainder, &account[..4], &account[4..]);
        let mut host = self.host.borrow_mut();
        self.scratch.clear();
        self.scratch.push_str("iban = ");
        self.scratch.push_str(&fixture);
        host.log(&self.scratch);
        host.put("iban", &fixture);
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
