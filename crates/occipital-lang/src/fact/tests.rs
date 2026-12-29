use serde_json::json;

use super::{format_fact, format_page_fact, FactError, FormattedFact, PageFact, Tone};

fn words(fact: serde_json::Value) -> (String, Tone) {
    let FormattedFact { text, tone, .. } = format_fact(&fact).unwrap();
    (text, tone)
}

#[test]
fn percentage_endpoints() {
    for (share, expected) in [
        (-0.001, "<0%"),
        (1.001, ">100%"),
        (1.005, "101%"),
        (1.2, "120%"),
    ] {
        assert_eq!(
            words(json!({"label":"Usage","unit":"ratio","value":share})).0,
            expected,
            "{share}"
        );
    }
    for (share, expected) in [
        (0.0, "0%"),
        (1e-18, "<1%"),
        (0.00101010101010101, "<1%"),
        (0.004999, "<1%"),
        (0.005, "1%"),
        (0.615, "62%"),
        (0.994999, "99%"),
        (0.995, ">99%"),
        (0.999999, ">99%"),
        (1.0, "100%"),
    ] {
        assert_eq!(
            words(json!({"label":"Context after","unit":"ratio","value":share})).0,
            expected,
            "{share}"
        );
        assert_eq!(
            words(json!({"label":"Index","state":"building","progress":share})).0,
            format!("Building, {expected}"),
            "{share}"
        );
    }
}

fn code(fact: serde_json::Value) -> &'static str {
    format_fact(&fact).unwrap_err().code()
}

/// An estimate shows no more digits than it means: thousands and millions
/// from 1,000 up, one decimal while under ten, each step chosen after
/// rounding; an estimate of zero is "none". Exact counts keep every digit.
#[test]
fn estimates_are_shortened_and_zero_is_none() {
    let approx = |value: serde_json::Value, unit: &str| {
        words(json!({"label": "L", "value": value, "unit": unit, "approx": true})).0
    };
    for (value, text) in [
        (json!(840), "about 840 tokens"),
        (json!(999), "about 999 tokens"),
        (json!(1000), "about 1k tokens"),
        (json!(6708), "about 6.7k tokens"),
        (json!(6750), "about 6.8k tokens"),
        (json!(9960), "about 10k tokens"),
        (json!(114_730), "about 115k tokens"),
        (json!(999_400), "about 999k tokens"),
        (json!(999_600), "about 1M tokens"),
        (json!(1_240_000), "about 1.2M tokens"),
        (json!(15_400_000), "about 15M tokens"),
        (json!(2_500_000_000_i64), "about 2,500M tokens"),
        (json!(-6708), "about -6.7k tokens"),
        (json!(0), "none"),
        (json!(0.0), "none"),
    ] {
        assert_eq!(approx(value.clone(), "tokens"), text, "{value}");
    }
    assert_eq!(
        words(json!({"label": "L", "value": 12_345, "noun": "parts", "approx": true})).0,
        "about 12k parts"
    );
    assert_eq!(approx(json!(12_345), "count"), "about 12k");
    assert_eq!(approx(json!(0), "bytes"), "none");
    assert_eq!(approx(json!(8_000_000), "bytes"), "about 7.6 MiB");
    assert_eq!(approx(json!(0.42), "ratio"), "about 42%");
    assert_eq!(
        words(json!({"label": "L", "value": 114_730, "unit": "tokens"})).0,
        "114,730 tokens"
    );
    assert_eq!(
        words(json!({"label": "L", "value": 0, "unit": "tokens"})).0,
        "0 tokens"
    );
}

#[test]
fn numbers_are_worded_by_their_unit() {
    let cases = [
        (
            json!({"label": "Queued drops", "value": 41, "noun": "parts"}),
            "41 parts",
        ),
        (
            json!({"label": "Files", "value": 7400, "unit": "count"}),
            "7,400",
        ),
        (
            json!({"label": "Removes", "value": 18200, "unit": "tokens", "approx": true}),
            "about 18k tokens",
        ),
        (
            json!({"label": "Left", "value": 1, "unit": "tokens"}),
            "1 token",
        ),
        (
            json!({"label": "Rounded", "value": 1240.6, "unit": "tokens"}),
            "1,241 tokens",
        ),
        (
            json!({"label": "Size", "value": 8_000_000, "unit": "bytes"}),
            "7.6 MiB",
        ),
        (
            json!({"label": "Took", "value": 125_000, "unit": "duration"}),
            "2m 5s",
        ),
        (
            json!({"label": "Took", "value": 920, "unit": "duration"}),
            "920 ms",
        ),
        (
            json!({"label": "Context after", "value": 0.61, "unit": "ratio"}),
            "61%",
        ),
        (
            json!({"label": "Half up", "value": 0.615, "unit": "ratio"}),
            "62%",
        ),
        (
            json!({"label": "Over", "value": 1.2, "unit": "ratio"}),
            "120%",
        ),
    ];
    for (fact, expected) in cases {
        assert_eq!(
            words(fact.clone()),
            (expected.to_owned(), Tone::Neutral),
            "{fact}"
        );
    }
}

#[test]
fn a_number_may_name_its_tone() {
    assert_eq!(
        words(json!({"label": "Errors", "value": 3, "tone": "danger"})),
        ("3".to_owned(), Tone::Danger)
    );
}

#[test]
fn states_have_one_wording_and_one_tone() {
    let cases = [
        ("ready", "Ready", Tone::Success),
        ("building", "Building", Tone::Info),
        ("paused", "Paused", Tone::Warning),
        ("stale", "Out of date", Tone::Warning),
        ("unavailable", "Unavailable", Tone::Neutral),
        ("off", "Off", Tone::Neutral),
        ("failed", "Failed", Tone::Danger),
    ];
    for (state, text, tone) in cases {
        assert_eq!(
            words(json!({"label": "Code map", "state": state})),
            (text.to_owned(), tone),
            "{state}"
        );
    }
    assert_eq!(
        words(json!({"label": "Code map", "state": "building", "progress": 0.4})),
        ("Building, 40%".to_owned(), Tone::Info)
    );
}

#[test]
fn the_label_is_kept_as_given() {
    let fact = format_fact(&json!({"label": "Shells running", "value": 2})).unwrap();
    assert_eq!(fact.label, "Shells running");
}

#[test]
fn members_that_dont_go_together_are_refused() {
    let conflicts = [
        json!({"label": "x"}),
        json!({"label": "x", "value": 1, "state": "ready"}),
        json!({"label": "x", "state": "ready", "unit": "count"}),
        json!({"label": "x", "state": "ready", "approx": true}),
        // Even `false`: the contract refuses `approx` on a state outright.
        json!({"label": "x", "state": "ready", "approx": false}),
        json!({"label": "x", "state": "ready", "tone": "danger"}),
        json!({"label": "x", "state": "ready", "noun": "parts"}),
        json!({"label": "x", "state": "ready", "progress": 0.5}),
        json!({"label": "x", "value": 1, "progress": 0.5}),
        json!({"label": "x", "value": 1, "unit": "tokens", "noun": "parts"}),
    ];
    for fact in conflicts {
        assert_eq!(code(fact.clone()), "fact_conflict", "{fact}");
    }
}

#[test]
fn out_of_range_values_are_refused() {
    let ranges = [
        json!({"label": "", "value": 1}),
        json!({"label": "x".repeat(65), "value": 1}),
        json!({"label": "x", "value": 1, "noun": ""}),
        json!({"label": "x", "value": 1, "noun": "n".repeat(25)}),
        json!({"label": "x", "state": "building", "progress": 1.5}),
        json!({"label": "x", "state": "building", "progress": -0.1}),
        json!({"label": "x", "value": 1e30}),
    ];
    for fact in ranges {
        assert_eq!(code(fact.clone()), "fact_range", "{fact}");
    }
}

#[test]
fn text_values_and_unknown_members_are_malformed() {
    let malformed = [
        json!({"label": "x", "value": "ready"}),
        json!({"label": "x", "value": 1, "unit": "minutes"}),
        json!({"label": "x", "state": "warming"}),
        json!({"label": "x", "value": 1, "colour": "red"}),
        json!({"value": 1}),
        json!([1]),
    ];
    for fact in malformed {
        assert!(
            matches!(format_fact(&fact), Err(FactError::Malformed(_))),
            "{fact}"
        );
    }
}

#[test]
fn approximate_zero_still_requires_a_valid_noun() {
    for noun in [String::new(), "n".repeat(25)] {
        let fact = json!({"label": "Parts", "value": 0, "approx": true, "noun": noun});
        assert_eq!(code(fact), "fact_range");
    }
}

fn page(value: serde_json::Value, unit: Option<&str>, detail: Option<&str>) -> PageFact {
    PageFact {
        value,
        unit: unit.map(str::to_owned),
        detail: detail.map(str::to_owned),
    }
}

/// A page's fact reads its value by kind, and a value with nothing to say is
/// left out.
#[test]
fn a_page_fact_words_each_kind_of_value() {
    let shown = |value, unit| format_page_fact(&page(value, unit, None), None);
    assert_eq!(shown(json!("main"), None).as_deref(), Some("main"));
    assert_eq!(shown(json!(2048), None).as_deref(), Some("2,048"));
    assert_eq!(shown(json!(2048), Some("count")).as_deref(), Some("2,048"));
    assert_eq!(shown(json!(2048), Some("bytes")).as_deref(), Some("2 KiB"));
    // A number as an evaluated tree writes it.
    assert_eq!(
        shown(json!({"number": "2048"}), Some("bytes")).as_deref(),
        Some("2 KiB")
    );
    assert_eq!(
        shown(json!({"number": "1234567"}), None).as_deref(),
        Some("1,234,567")
    );
    assert_eq!(shown(json!(true), None).as_deref(), Some("Yes"));
    assert_eq!(shown(json!(false), None).as_deref(), Some("No"));
    assert_eq!(
        shown(json!(["read", "outline"]), None).as_deref(),
        Some("read, outline")
    );
    for nothing in [
        json!(null),
        json!(""),
        json!("  "),
        json!([]),
        json!({"a": 1}),
        json!({"number": 2048}),
        json!({"number": "two"}),
    ] {
        assert_eq!(shown(nothing.clone(), None), None, "{nothing}");
    }
}

/// A fact that only repeats the page's title is left out, unless it carries
/// a detail; its label never decides.
#[test]
fn a_page_fact_that_repeats_the_title_is_left_out() {
    let title = Some("Build the app");
    assert_eq!(
        format_page_fact(&page(json!(" Build the app "), None, None), title),
        None
    );
    assert_eq!(
        format_page_fact(&page(json!("Build the app"), None, Some("wi_1")), title).as_deref(),
        Some("Build the app")
    );
    assert_eq!(
        format_page_fact(&page(json!(false), None, None), title).as_deref(),
        Some("No")
    );
}
