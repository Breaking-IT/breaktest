//! Folders organize a project's tests, profiles and flows. They never change how a test runs.
//!
//! A test or profile names its folder (`folder: "Checkout benchmark"`, `/` nests); a flow is in
//! the folder its module is in below `flows/`. Names that differ only in case, spaces or
//! punctuation are one folder, so `flows/checkout-benchmark/` holds the flows of
//! "Checkout benchmark". Studio applies the same rules (`folders.ts`).

/// What a folder is compared by: each part in lower case, its words joined by `-`.
pub fn key(folder: &str) -> String {
    folder
        .split('/')
        .map(|part| {
            part.split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether `folder` can be the name of a folder: every part needs a letter or digit.
pub fn is_valid(folder: &str) -> bool {
    key(folder).split('/').all(|part| !part.is_empty())
}

/// The folder of a flow, from its id: `flows/checkout/guest.ts#default` is in `checkout`.
pub fn of_flow(id: &str) -> Option<&str> {
    let module = id.split_once('#').map_or(id, |(module, _)| module);
    let (folder, _) = module.strip_prefix("flows/")?.rsplit_once('/')?;
    is_valid(folder).then_some(folder)
}

/// Whether `folder` is `wanted` or lies inside it.
pub fn within(folder: &str, wanted: &str) -> bool {
    let (folder, wanted) = (key(folder), key(wanted));
    folder
        .strip_prefix(&wanted)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_differ_in_case_and_punctuation_are_one_folder() {
        assert_eq!(
            key("Checkout benchmark/Jan. 2027"),
            "checkout-benchmark/jan-2027"
        );
        assert_eq!(
            key("checkout_benchmark/jan-2027"),
            "checkout-benchmark/jan-2027"
        );
        assert_eq!(key("Prüfung"), "prüfung");
        assert!(is_valid("a/b"));
        for wrong in ["", " ", "/", "a/", "/a", "a//b", "a/../b"] {
            assert!(!is_valid(wrong), "{wrong:?}");
        }
    }

    #[test]
    fn a_flow_is_in_the_folder_of_its_module() {
        assert_eq!(
            of_flow("flows/checkout/eu/guest.ts#default"),
            Some("checkout/eu")
        );
        assert_eq!(of_flow("flows/login.ts#default"), None);
        assert_eq!(of_flow("typescript/shop/login.ts#default"), None);
        assert_eq!(of_flow("browse"), None);
    }

    #[test]
    fn a_folder_holds_the_folders_inside_it() {
        assert!(within("Checkout/EU", "checkout"));
        assert!(within("checkout", "Checkout"));
        assert!(!within("checkout-old", "checkout"));
        assert!(!within("checkout", "checkout/eu"));
    }
}
