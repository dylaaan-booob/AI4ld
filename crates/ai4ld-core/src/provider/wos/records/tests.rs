use super::*;

const ROW: &str = "PT J\nUT WOS:001\nSN 0006-341X\nER\n";
const HEADER: &str = "\u{feff}FN Clarivate Analytics Web of Science\nVR 1.0\n";

#[test]
fn a_broken_export_delivers_only_the_closed_record_count() {
    for (input, first, last, closed) in [
        (format!("{ROW}EF"), 1, 1, 1),
        (format!("{HEADER}{ROW}PT J\nEF"), 1, 2, 1),
        (format!("{HEADER}{ROW}"), 1, 1, 1),
        (format!("{HEADER}{ROW}EF\n{ROW}"), 1, 2, 2),
        (format!("{HEADER}{ROW}EF"), 1, 2, 1),
        (format!("{HEADER}{ROW}EF"), 0, 0, 1),
        (format!("{HEADER}{ROW}EF"), 3, 2, 1),
        (format!("{HEADER}ER\nEF"), 1, 1, 0),
    ] {
        let failed = parse_batch(input.as_bytes(), first, last).unwrap_err();
        assert_eq!(failed.closed, closed, "{input}");
    }
}

#[test]
fn a_batch_preserves_positions_native_fields_and_only_reliable_identities() {
    let text = format!(
        "{HEADER}PT J
UT wos:0001
DI 10.1234/Ab
PM 72
SN 0006-341X
EI 1541-0420
TI Measures of
   dependence
AU Lee A
   Wang B
AF Lee, Ada
   Wang, Ben
SO Journal
DT Article; Early Access
AB First line
   next line
DE one; two
ID index term
VL 8
IS 2
BP 10
EP 19
AR e123
CR private
ER
PT J
EI 1541-0420
UT invalid
PM 73
DI bad
AU Yang W
   Xu R
AF Yang, Wei
ER
PT J
UT WOS:3
ER
PT J
UT WOS:4
SN 0028-0836
ER
PT J
SN 1541-0420
AB WOS:5
ER
EF"
    );
    let rows = parse_batch(text.replace('\n', "\r\n").as_bytes(), 11, 15)
        .unwrap()
        .rows(&["1541-0420".into()], 42);
    let e = rows[0].evidence.as_ref().unwrap();
    assert_eq!(e.title.as_deref(), Some("Measures of dependence"));
    assert_eq!(
        e.authors,
        [Some("Lee, Ada".into()), Some("Wang, Ben".into())]
    );
    assert_eq!(e.abstract_text.as_deref(), Some("First line next line"));
    assert_eq!(e.keywords, ["one", "two"]);
    assert_eq!(e.pages.as_deref(), Some("10-19"));
    assert_eq!(e.issns, ["0006-341X", "1541-0420"]);
    assert_eq!(e.doi.as_deref(), Some("10.1234/ab"));
    assert!(e.discovery.pmid.is_none());
    let fact = e.discovery.wos.as_ref().unwrap();
    assert_eq!(fact.position, 11);
    assert_eq!(fact.accession.as_deref(), Some("WOS:0001"));
    assert_eq!(fact.fields["PM"].values, ["72"]);
    assert_eq!(fact.fields["GA"].status, Status::Unselected);
    assert!(!fact.fields.contains_key("CR"));
    let fallback = rows[1].evidence.as_ref().unwrap();
    assert_eq!(fallback.discovery.pmid.as_deref(), Some("73"));
    assert_eq!(
        fallback.authors,
        [Some("Yang W".into()), Some("Xu R".into())]
    );
    let fields = &fallback.discovery.wos.as_ref().unwrap().fields;
    assert_eq!(fields["AF"].values, ["Yang, Wei"]);
    assert_eq!(fields["UT"].status, Status::ParseInvalid);
    assert_eq!(fields["TI"].status, Status::Absent);
    assert_eq!(rows[2].problem, Some(pages::Problem::MissingIssn));
    assert_eq!(rows[3].problem, Some(pages::Problem::OutOfScope));
    assert_eq!(rows[4].problem, Some(pages::Problem::MissingIdentity));
}

#[test]
fn formal_and_early_access_dates_keep_separate_precision_and_basis() {
    use crate::library::{EventDate::*, EventKind::*};
    for (fields, expected) in [
        (
            "PD FEB 29\nPY 2024\nEA SEP\nEY 2023",
            vec![
                (Published, Day(2024, 2, 29), "PD/PY"),
                (PublishedOnline, Month(2023, 9), "EA/EY"),
            ],
        ),
        (
            "PD OCT\nPY 2024\nEA JUN 2023",
            vec![
                (Published, Month(2024, 10), "PD/PY"),
                (PublishedOnline, Month(2023, 6), "EA"),
            ],
        ),
        (
            "PD FEB 29\nPY 2023\nEA SEP",
            vec![(Published, Year(2023), "PY")],
        ),
        ("EA JUN 2023", vec![(PublishedOnline, Month(2023, 6), "EA")]),
    ] {
        let input = format!("{HEADER}PT J\nUT WOS:1\nSN 0006-341X\n{fields}\nER\nEF");
        let rows = parse_batch(input.as_bytes(), 1, 1)
            .unwrap()
            .rows(&["0006-341X".into()], 42);
        let e = rows[0].evidence.as_ref().unwrap();
        assert_eq!(
            e.dates
                .iter()
                .map(|d| (d.kind, d.date, d.label.as_str()))
                .collect::<Vec<_>>(),
            expected
        );
        if fields.ends_with("EA SEP") {
            assert_eq!(
                e.discovery.wos.as_ref().unwrap().fields["EA"].status,
                Status::ParseInvalid
            );
        }
    }
}
