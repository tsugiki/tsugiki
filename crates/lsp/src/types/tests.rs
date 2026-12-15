use std::path::Path;

use serde_json::{Value, json};

use super::{
    Definitions, Diagnostic, Diagnostics, DocumentHighlight, HighlightKind, Language, Location,
    LocationLink, MessageKind, Position, Progress, ProgressToken, Range, Severity, ShowMessage,
    Uri, WorkDone, hears_folder_changes, supports_document_highlight,
};

use crate::testing::{range, uri};

fn definitions(reply: Value) -> Definitions {
    serde_json::from_value(reply).unwrap()
}

#[cfg(windows)]
const ABSOLUTE: &str = r"X:\Work\cpython\Lib\os.py";
#[cfg(not(windows))]
const ABSOLUTE: &str = "/work/cpython/Lib/os.py";

#[test]
fn a_path_and_its_uri_turn_into_each_other() {
    let path = Path::new(ABSOLUTE);
    let made = Uri::from_path(path).unwrap();
    assert!(made.as_str().starts_with("file:///"));
    assert_eq!(made.to_string(), made.as_str());
    assert_eq!(made.to_path().unwrap(), path);
    assert_eq!(Uri::from_path(Path::new("Lib/os.py")), None);
    assert_eq!(uri("https://example.com/os.py").to_path(), None);
}

#[cfg(windows)]
#[test]
fn a_drive_in_either_case_or_with_its_colon_encoded_is_the_same_uri() {
    let made = Uri::from_path(Path::new(r"x:\Work\os.py")).unwrap();
    for written in [
        "file:///X%3A/Work/os.py",
        "file:///x:/Work/os.py",
        "file:///X:/Work/os.py",
    ] {
        let read = uri(written);
        assert_eq!(read, made, "{written}");
        assert_eq!(read.as_str(), "file:///X:/Work/os.py");
        assert_eq!(read.to_path().unwrap(), Path::new(r"X:\Work\os.py"));
    }
}

#[test]
fn a_uri_is_written_and_read_as_text() {
    let read: Uri = serde_json::from_value(json!("file:///a/b.py")).unwrap();
    assert_eq!(
        serde_json::to_value(&read).unwrap(),
        json!("file:///a/b.py")
    );
    assert!(serde_json::from_value::<Uri>(json!("not a uri")).is_err());
}

#[test]
fn no_definition_is_null_or_an_empty_list() {
    for reply in [Value::Null, json!([])] {
        let found = definitions(reply);
        assert_eq!(found, Definitions::Locations(Vec::new()));
        assert!(found.is_empty());
    }
    assert!(Definitions::Links(Vec::new()).is_empty());
}

#[test]
fn one_location_or_several_are_locations() {
    let one = json!({"uri": "file:///a.py", "range": {"start": {"line": 1, "character": 4}, "end": {"line": 1, "character": 7}}});
    let location = Location {
        uri: uri("file:///a.py"),
        range: range(1, 4, 7),
    };
    assert_eq!(
        definitions(one.clone()),
        Definitions::Locations(vec![location.clone()])
    );
    let found = definitions(json!([one, one]));
    assert_eq!(
        found,
        Definitions::Locations(vec![location.clone(), location])
    );
    assert!(!found.is_empty());
}

#[test]
fn links_keep_both_ranges_and_where_the_name_was() {
    let link = json!({
        "originSelectionRange": {"start": {"line": 9, "character": 0}, "end": {"line": 9, "character": 3}},
        "targetUri": "file:///b.c",
        "targetRange": {"start": {"line": 2, "character": 0}, "end": {"line": 5, "character": 1}},
        "targetSelectionRange": {"start": {"line": 2, "character": 4}, "end": {"line": 2, "character": 7}},
    });
    let found = definitions(json!([link]));
    let expected = LocationLink {
        origin_selection_range: Some(range(9, 0, 3)),
        target_uri: uri("file:///b.c"),
        target_range: Range {
            start: Position {
                line: 2,
                character: 0,
            },
            end: Position {
                line: 5,
                character: 1,
            },
        },
        target_selection_range: range(2, 4, 7),
    };
    assert_eq!(found, Definitions::Links(vec![expected]));
    assert!(!found.is_empty());
}

#[test]
fn a_link_is_the_location_of_its_name_and_a_location_stays_as_it_is() {
    let link = json!({
        "targetUri": "file:///b.c",
        "targetRange": {"start": {"line": 2, "character": 0}, "end": {"line": 5, "character": 1}},
        "targetSelectionRange": {"start": {"line": 2, "character": 4}, "end": {"line": 2, "character": 7}},
    });
    let named = Location {
        uri: uri("file:///b.c"),
        range: range(2, 4, 7),
    };
    assert_eq!(definitions(json!([link])).into_locations(), [named]);
    let location = json!({"uri": "file:///a.py", "range": {"start": {"line": 1, "character": 4}, "end": {"line": 1, "character": 7}}});
    let kept = Location {
        uri: uri("file:///a.py"),
        range: range(1, 4, 7),
    };
    assert_eq!(definitions(location).into_locations(), [kept]);
}

#[test]
fn a_reply_of_another_shape_isn_t_a_definition() {
    assert!(serde_json::from_value::<Definitions>(json!(42)).is_err());
    assert!(serde_json::from_value::<Definitions>(json!([{"uri": "file:///a"}])).is_err());
}

#[test]
fn each_language_has_its_lsp_identifier() {
    assert_eq!(
        [Language::C, Language::Python, Language::Rust].map(Language::id),
        ["c", "python", "rust"]
    );
}

#[test]
fn diagnostics_read_with_their_severity() {
    let read: Diagnostics = serde_json::from_value(json!({
        "uri": "file:///a.c",
        "version": 3,
        "diagnostics": [
            {"range": {"start": {"line": 0, "character": 9}, "end": {"line": 0, "character": 19}},
             "severity": 1, "source": "clang", "message": "'Python.h' file not found", "code": "pp_file_not_found"},
            {"range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 1}}, "message": "m"},
        ],
    }))
    .unwrap();
    assert_eq!(
        read,
        Diagnostics {
            uri: uri("file:///a.c"),
            version: Some(3),
            diagnostics: vec![
                Diagnostic {
                    range: range(0, 9, 19),
                    severity: Some(Severity::Error),
                    source: Some("clang".into()),
                    message: "'Python.h' file not found".into(),
                },
                Diagnostic {
                    range: range(1, 0, 1),
                    severity: None,
                    source: None,
                    message: "m".into()
                },
            ],
        }
    );
}

#[test]
fn each_severity_reads_from_its_number_and_no_other_does() {
    assert_eq!(
        [1_u8, 2, 3, 4].map(|n| Severity::try_from(n).unwrap()),
        [
            Severity::Error,
            Severity::Warning,
            Severity::Information,
            Severity::Hint
        ]
    );
    assert_eq!(
        Severity::try_from(5).unwrap_err(),
        "5 isn't a diagnostic's severity"
    );
}

#[test]
fn a_server_hears_folder_changes_only_when_it_says_true() {
    let hears = |folders: Value| {
        hears_folder_changes(&json!({"capabilities": {"workspace": {"workspaceFolders": folders}}}))
    };

    assert!(hears(
        json!({"supported": true, "changeNotifications": true})
    ));
    assert!(!hears(json!({"changeNotifications": "folders"})));
    assert!(!hears(json!({"changeNotifications": false})));
    assert!(!hears(json!({"changeNotifications": 1})));
    assert!(!hears(json!({"supported": true})));
    assert!(!hears(json!(null)));
    assert!(!hears_folder_changes(
        &json!({"capabilities": {"workspace": null}})
    ));
}

#[test]
fn a_message_to_show_reads_its_kind_from_its_number_and_no_other_does() {
    let shown: ShowMessage =
        serde_json::from_value(json!({"type": 1, "message": "Invalid options"})).unwrap();
    assert_eq!(
        shown,
        ShowMessage {
            kind: MessageKind::Error,
            message: "Invalid options".into()
        }
    );
    assert_eq!(
        [1_u8, 2, 3, 4, 5].map(|n| MessageKind::try_from(n).unwrap()),
        [
            MessageKind::Error,
            MessageKind::Warning,
            MessageKind::Info,
            MessageKind::Log,
            MessageKind::Debug
        ]
    );
    assert_eq!(
        MessageKind::try_from(6).unwrap_err(),
        "6 isn't a message's type"
    );
}

#[test]
fn progress_reads_each_kind_and_either_token() {
    let read = |value: Value| serde_json::from_value::<Progress>(value).unwrap();
    assert_eq!(
        read(
            json!({"token": "backgroundIndexProgress", "value": {"kind": "begin", "title": "indexing", "percentage": 0}})
        ),
        Progress {
            token: ProgressToken::Text("backgroundIndexProgress".into()),
            value: WorkDone::Begin {
                title: "indexing".into(),
                message: None,
                percentage: Some(0)
            },
        }
    );
    assert_eq!(
        read(json!({"token": 7, "value": {"kind": "report", "message": "3/452"}})).value,
        WorkDone::Report {
            message: Some("3/452".into()),
            percentage: None
        }
    );
    assert_eq!(
        read(json!({"token": 7, "value": {"kind": "end"}})),
        Progress {
            token: ProgressToken::Number(7),
            value: WorkDone::End { message: None }
        }
    );
}

#[test]
fn document_highlights_read_with_their_kind_and_reject_unknown_kinds() {
    let read: Vec<DocumentHighlight> = serde_json::from_value(json!([
        {"range": {"start": {"line": 1, "character": 2}, "end": {"line": 1, "character": 5}}, "kind": 2},
        {"range": {"start": {"line": 3, "character": 0}, "end": {"line": 3, "character": 3}}},
    ]))
    .unwrap();
    assert_eq!(
        read,
        vec![
            DocumentHighlight {
                range: range(1, 2, 5),
                kind: Some(HighlightKind::Read),
            },
            DocumentHighlight {
                range: range(3, 0, 3),
                kind: None,
            },
        ]
    );
    assert_eq!(
        [1_u8, 2, 3].map(|n| HighlightKind::try_from(n).unwrap()),
        [
            HighlightKind::Text,
            HighlightKind::Read,
            HighlightKind::Write,
        ]
    );
    assert_eq!(
        HighlightKind::try_from(4).unwrap_err(),
        "4 isn't a document highlight's kind"
    );
}

#[test]
fn document_highlight_support_reads_true_or_an_options_object() {
    assert!(supports_document_highlight(
        &json!({"documentHighlightProvider": true})
    ));
    assert!(supports_document_highlight(
        &json!({"documentHighlightProvider": {"workDoneProgress": false}})
    ));
    assert!(!supports_document_highlight(
        &json!({"documentHighlightProvider": false})
    ));
    assert!(!supports_document_highlight(
        &json!({"documentHighlightProvider": null})
    ));
    assert!(!supports_document_highlight(
        &json!({"documentHighlightProvider": 1})
    ));
    assert!(!supports_document_highlight(&json!({})));
}
