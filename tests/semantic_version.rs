//! Verify semantic-version targeting through the public `OpenFeature` client.

use featbit_openfeature_provider::FeatBitProvider;
use featbit_server_sdk::FbOptions;
use open_feature::{EvaluationContext, EvaluationReason, OpenFeature};
use serde_json::{json, Value};

fn flag(key: &str, condition: &Value) -> Value {
    json!({"id":key,"key":key,"updatedAt":1,"isEnabled":true,"variationType":"boolean",
        "variations":[{"id":"yes","value":"true"},{"id":"no","value":"false"}],
        "rules":[{"name":key,"conditions":[condition],"variations":[{"id":"yes","rollout":[0,1]}]}],
        "fallthrough":{"variations":[{"id":"no","rollout":[0,1]}]}})
}

#[tokio::test]
async fn semantic_version_rules_preserve_openfeature_values_variants_and_reasons() {
    let operators = [
        "SemVerIsOneOf",
        "SemVerNotOneOf",
        "SemVerLessThan",
        "SemVerLessEqualThan",
        "SemVerBiggerThan",
        "SemVerBiggerEqualThan",
    ];
    let mut flags: Vec<_> = operators
        .iter()
        .map(|op| {
            let value = if op.ends_with("OneOf") {
                r#"["4.2.0"]"#
            } else {
                "4.2.0"
            };
            flag(op, &json!({"property":"appVersion","op":op,"value":value}))
        })
        .collect();
    flags.push(flag(
        "segment",
        &json!({"property":"User is in segment","op":"IsOneOf","value":"[\"versions\"]"}),
    ));
    flags.push(flag(
        "segment-null-op",
        &json!({"property":"User is in segment","op":null,"value":"[\"versions\"]"}),
    ));
    let bootstrap = json!({"messageType":"data-sync","data":{"eventType":"full","featureFlags":flags,
        "segments":[{"id":"versions","updatedAt":1,"included":[],"excluded":[],"rules":[{"conditions":[
            {"property":"appVersion","op":"SemVerBiggerEqualThan","value":"4"},
            {"property":"appVersion","op":"SemVerLessThan","value":"5"}]}]}]}});
    let options = FbOptions::builder("test-secret")
        .offline(true)
        .bootstrap_json(bootstrap.to_string())
        .build()
        .unwrap();
    let provider = FeatBitProvider::new(options);
    let mut api = OpenFeature::default();
    api.set_provider(provider.clone()).await;
    let client = api.create_client();
    for (version, comparison, segment) in [
        (Some("3.9.9"), Some(-1), false),
        (Some("4"), Some(-1), true),
        (Some("4.2"), Some(0), true),
        (Some("4.2.0+build.1"), Some(0), true),
        (Some("4.2-beta.1"), Some(-1), true),
        (Some("5"), Some(1), false),
        (Some("v4"), None, false),
        (Some(""), None, false),
        (None, None, false),
    ] {
        let mut context = EvaluationContext::default().with_targeting_key("semver-user");
        if let Some(version) = version {
            context = context.with_custom_field("appVersion", version);
        }
        for key in operators.into_iter().chain(["segment", "segment-null-op"]) {
            let expected = if key.starts_with("segment") {
                segment
            } else {
                comparison.is_some_and(|c| match key {
                    "SemVerIsOneOf" => c == 0,
                    "SemVerNotOneOf" => c != 0,
                    "SemVerLessThan" => c < 0,
                    "SemVerLessEqualThan" => c <= 0,
                    "SemVerBiggerThan" => c > 0,
                    "SemVerBiggerEqualThan" => c >= 0,
                    _ => unreachable!(),
                })
            };
            let detail = client
                .get_bool_details(key, Some(&context), None)
                .await
                .unwrap();
            assert_eq!(detail.value, expected, "{key} {version:?}");
            assert_eq!(
                detail.variant.as_deref(),
                Some(if expected { "yes" } else { "no" })
            );
            assert_eq!(
                detail.reason,
                Some(if expected {
                    EvaluationReason::TargetingMatch
                } else {
                    EvaluationReason::Default
                })
            );
        }
    }
    drop(client);
    api.shutdown().await;
    provider.client().close();
}
