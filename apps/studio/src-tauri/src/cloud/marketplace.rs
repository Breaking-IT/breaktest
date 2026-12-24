use super::{Credentials, Result, Value};
use chrono::{DateTime, Utc};
use serde::Serialize;

// Track the product across releases. None is only for private development builds.
pub(super) const LISTING: Option<Listing> = Some(Listing {
    url: "https://aws.amazon.com/marketplace/pp/prodview-a3enwt46x4gtk",
    product_id: "prod-fdgzaf5dyrzm2",
    product_code: "dlxoh1sukqlblj7d37pav0g4e",
});

pub(super) struct Listing {
    pub url: &'static str,
    product_id: &'static str,
    product_code: &'static str,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(tag = "status", content = "message", rename_all = "lowercase")]
pub(super) enum Subscription {
    Private,
    Active,
    Required,
    Pending,
    Denied,
    Error(String),
}

impl Listing {
    pub fn resolve(&self, credentials: &Credentials) -> Result<String> {
        let data = credentials.ec2(&[
            "describe-images",
            "--owners",
            "aws-marketplace",
            "--filters",
            &format!("Name=product-code,Values={}", self.product_code),
            "Name=architecture,Values=arm64",
            "Name=state,Values=available",
        ])?;
        self.latest(&data, Utc::now())
            .map_err(|e| format!("{} · {e}", credentials.region))
    }

    // DescribeImages is unordered. AWS normally omits deprecated images for buyers.
    fn latest(&self, data: &Value, now: DateTime<Utc>) -> Result<String> {
        let images = data["Images"].as_array().ok_or("Missing EC2 image list")?;
        images.iter().filter_map(|image| {
            let id = image["ImageId"].as_str()?;
            super::id(id, "ami-").ok()?;
            if image["ImageOwnerAlias"] != "aws-marketplace"
                || image["State"] != "available"
                || image["Architecture"] != "arm64"
                || image["ImageAllowed"] == false
                || !image["ProductCodes"].as_array()?.iter().any(|c| {
                    c["ProductCodeType"] == "marketplace" && c["ProductCodeId"] == self.product_code
                }) {
                return None;
            }
            if !image["DeprecationTime"].is_null()
                && DateTime::parse_from_rfc3339(image["DeprecationTime"].as_str()?).ok()? <= now {
                return None;
            }
            let created = DateTime::parse_from_rfc3339(image["CreationDate"].as_str()?).ok()?;
            Some((created, id))
        }).max().map(|(_, id)| id.to_owned())
          .ok_or_else(|| "No available BreakTest Marketplace ARM64 AMI. Check access or choose another region.".into())
    }

    pub fn check(&self, credentials: &Credentials, account: &str) -> Subscription {
        let response = credentials.request(
            "marketplace-agreement",
            &[
                "search-agreements",
                "--catalog",
                "AWSMarketplace",
                "--filters",
                "name=PartyType,values=Acceptor",
                "name=AgreementType,values=PurchaseAgreement",
                &format!("name=ResourceIdentifier,values={}", self.product_id),
                "name=Status,values=ACTIVE",
            ],
        );
        match response {
            Ok(data) => self
                .access(&data, account, Utc::now())
                .unwrap_or_else(Subscription::Error),
            Err(e) if e.contains("AccessDenied") || e.contains("not authorized") => {
                Subscription::Denied
            }
            Err(e) => Subscription::Error(e),
        }
    }

    fn access(&self, data: &Value, account: &str, now: DateTime<Utc>) -> Result<Subscription> {
        let agreements = data["agreementViewSummaries"]
            .as_array()
            .ok_or("Missing Marketplace agreement list")?;
        let mut result = Subscription::Required;
        for agreement in agreements {
            if agreement["status"] != "ACTIVE"
                || agreement["acceptor"]["accountId"] != account
                || !agreement["proposalSummary"]["resources"]
                    .as_array()
                    .is_some_and(|rs| {
                        rs.iter()
                            .any(|r| r["id"] == self.product_id && r["type"] == "AmiProduct")
                    })
            {
                continue;
            }
            let timestamp = |key: &str| {
                agreement[key]
                    .as_str()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .ok_or_else(|| format!("Invalid Marketplace agreement {key}"))
            };
            if !agreement["endTime"].is_null() && timestamp("endTime")? <= now {
                continue;
            }
            if timestamp("startTime")? <= now {
                return Ok(Subscription::Active);
            }
            result = Subscription::Pending;
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const OFFER: Listing = Listing {
        url: "https://example.invalid",
        product_id: "prod-test",
        product_code: "code",
    };

    #[test]
    fn checks_account_product_and_validity() {
        let now = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .to_utc();
        let check = |items: Value| {
            OFFER
                .access(&json!({"agreementViewSummaries":items}), "123", now)
                .unwrap()
        };
        let mut a = json!({"status":"ACTIVE","acceptor":{"accountId":"123"},"proposalSummary":{"resources":[{"id":"prod-test","type":"AmiProduct"}]},"startTime":"2025-01-01T00:00:00+00:00"});
        assert_eq!(check(json!([])), Subscription::Required);
        assert_eq!(check(json!([a])), Subscription::Active);
        for (path, value) in [
            ("/acceptor/accountId", "456"),
            ("/proposalSummary/resources/0/id", "prod-other"),
            ("/status", "CANCELLED"),
        ] {
            let mut other = a.clone();
            *other.pointer_mut(path).unwrap() = json!(value);
            assert_eq!(check(json!([other])), Subscription::Required);
        }
        a["endTime"] = json!("2026-01-01T00:00:00Z");
        assert_eq!(check(json!([a])), Subscription::Required);
        a["endTime"] = Value::Null;
        a["startTime"] = json!("2027-01-01T00:00:00Z");
        assert_eq!(check(json!([a])), Subscription::Pending);
        assert!(OFFER.access(&Value::Null, "123", now).is_err());
    }

    #[test]
    fn selects_latest_eligible_marketplace_image() {
        let now = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .to_utc();
        let old = json!({"ImageId":"ami-00000001","ImageOwnerAlias":"aws-marketplace",
            "Architecture":"arm64","State":"available","DeprecationTime":null,"CreationDate":"2025-01-01T00:00:00Z",
            "ProductCodes":[{"ProductCodeType":"marketplace","ProductCodeId":"code"}]});
        let mut new = old.clone();
        new["ImageId"] = json!("ami-00000002");
        new["CreationDate"] = json!("2025-12-01T00:00:00.000Z");
        let pick = |images: Value| OFFER.latest(&json!({"Images":images}), now);
        assert_eq!(pick(json!([new, old])).unwrap(), "ami-00000002");
        assert_eq!(pick(json!([old, new])).unwrap(), "ami-00000002");
        // The old AMI can disappear entirely after a Marketplace version is retired.
        assert_eq!(pick(json!([old])).unwrap(), "ami-00000001");
        assert_eq!(pick(json!([new])).unwrap(), "ami-00000002");
        new["ImageAllowed"] = json!(false);
        assert!(pick(json!([new])).is_err());
        new["ImageAllowed"] = json!(true);
        assert!(pick(json!([])).is_err());
        for (field, value) in [
            ("/ProductCodes/0/ProductCodeId", "other"),
            ("/ProductCodes/0/ProductCodeType", "devpay"),
            ("/ImageOwnerAlias", "amazon"),
            ("/Architecture", "x86_64"),
            ("/State", "pending"),
            ("/CreationDate", "bad"),
            ("/ImageId", "bad"),
            ("/DeprecationTime", "2025-12-31T00:00:00Z"),
        ] {
            let mut invalid = new.clone();
            *invalid.pointer_mut(field).unwrap() = json!(value);
            assert_eq!(
                pick(json!([old, invalid])).unwrap(),
                "ami-00000001",
                "{field}"
            );
            assert!(pick(json!([invalid])).is_err());
        }
    }

    #[test]
    #[ignore = "Read-only AWS Marketplace AMI discovery"]
    fn live_discovery() {
        let credentials = Credentials {
            region: std::env::var("BT_TEST_REGION").unwrap_or_else(|_| "us-east-1".into()),
            profile: std::env::var("BT_TEST_AWS_PROFILE").unwrap(),
        };
        println!("{}", LISTING.unwrap().resolve(&credentials).unwrap());
    }
}
