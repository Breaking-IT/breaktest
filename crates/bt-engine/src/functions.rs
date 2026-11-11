//! Implementations of the built-in template functions, `${function(...)}`.
//!
//! Names and argument counts live in `bt_plan::functions`, so `bt check` and the editor know
//! them; the test below keeps the two lists equal. A function appends its result to `out`
//! and cannot fail: it must give a defined result for any text (argument counts are checked
//! when the plan is compiled). It runs on the request path, so it must not allocate more
//! than its result needs.

/// What a function may use besides its arguments.
pub struct Context<'a> {
    /// The user's own random source; a run with the same seed repeats.
    pub rng: &'a mut fastrand::Rng,
    /// Number of the virtual user.
    pub user: u64,
    /// The user's iteration, counted from 0.
    pub iteration: u64,
}

pub type Function = fn(&mut Context<'_>, &[String], &mut String);

const FUNCTIONS: &[(&str, Function)] = &[("lower", lower), ("upper", upper)];

pub fn lookup(name: &str) -> Option<Function> {
    FUNCTIONS.iter().find(|(known, _)| *known == name).map(|(_, function)| *function)
}

fn lower(_: &mut Context<'_>, arguments: &[String], out: &mut String) {
    out.extend(arguments[0].chars().flat_map(char::to_lowercase));
}

fn upper(_: &mut Context<'_>, arguments: &[String], out: &mut String) {
    out.extend(arguments[0].chars().flat_map(char::to_uppercase));
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn call(name: &str, arguments: &[&str]) -> String {
        let mut rng = fastrand::Rng::with_seed(1);
        let mut out = String::new();
        let arguments: Vec<String> = arguments.iter().map(|a| (*a).to_owned()).collect();
        lookup(name).expect(name)(&mut Context { rng: &mut rng, user: 1, iteration: 0 }, &arguments, &mut out);
        out
    }

    #[test]
    fn every_declared_function_is_implemented_and_the_other_way_round() {
        let declared: Vec<&str> = bt_plan::functions::SIGNATURES.iter().map(|s| s.name).collect();
        let implemented: Vec<&str> = FUNCTIONS.iter().map(|(name, _)| *name).collect();
        assert_eq!(declared, implemented, "bt_plan::functions::SIGNATURES and FUNCTIONS must list the same names in the same order");
    }

    #[test]
    fn case_functions() {
        assert_eq!(call("upper", &["Añb"]), "AÑB");
        assert_eq!(call("lower", &["AÑB"]), "añb");
    }
}
