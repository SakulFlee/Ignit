//! Round-trip coverage for every supported document format.

use serde::{Serialize, de::DeserializeOwned};

use ignit_serialization::DocumentFormat;
use ignit_ui::{
    UiAction, UiDockAxis, UiDockLayout, UiDockNode, UiDocument, UiDocumentNode, UiLayout, UiTheme,
    UiThemeScope, UiTrack, UiWidgetSpec,
};

fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned,
{
    let baseline = serde_json::to_value(value).expect("baseline value");
    for format in DocumentFormat::ALL {
        let source = format
            .serialize(value)
            .unwrap_or_else(|error| panic!("{}: {error}", format.name()));
        let parsed: T = format
            .parse(&source)
            .unwrap_or_else(|error| panic!("{}: {error}\n{source}", format.name()));
        assert_eq!(
            serde_json::to_value(&parsed).expect("parsed value"),
            baseline,
            "{}",
            format.name()
        );
    }
}

#[test]
fn showcase_document_round_trips_through_every_format() {
    let source = include_str!("../../../Examples/ui/Assets/Scenes/ui_demo.ron");
    let document = UiDocument::from_ron(source).expect("showcase parses");
    round_trip(&document);
}

#[test]
fn empty_document_round_trips_through_every_format() {
    round_trip(&UiDocument::default());
}

#[test]
fn theme_round_trips_through_every_format() {
    round_trip(&UiTheme::dark());
}

#[test]
fn dock_layout_round_trips_through_every_format() {
    let layout = UiDockLayout::new(UiDockNode::split_with(
        UiDockAxis::Horizontal,
        0.3,
        UiDockNode::tabs(["a", "b"]),
        UiDockNode::split_with(
            UiDockAxis::Vertical,
            0.7,
            UiDockNode::viewport(),
            UiDockNode::leaf("c"),
        ),
    ));
    round_trip(&layout);
}

#[test]
fn variant_shapes_and_ambiguous_strings_round_trip() {
    let mut root = UiDocumentNode::new("root")
        .layout(UiLayout::default())
        .action(UiAction::new("go"))
        .widget(UiWidgetSpec::None);
    root.theme_scope = Some(UiThemeScope::theme("dark"));
    root.layout.grid_template_columns = vec![
        UiTrack::MinMax(Box::new(UiTrack::Length(1.0)), Box::new(UiTrack::Auto)),
        UiTrack::Fr(1.0),
        UiTrack::Percent(50.0),
    ];
    root.children.push(
        UiDocumentNode::new("collapsible").widget(UiWidgetSpec::Collapsible {
            open: true,
            content: None,
        }),
    );
    root.children
        .push(UiDocumentNode::new("divider").widget(UiWidgetSpec::Divider));
    root.children.push(
        UiDocumentNode::new("waveform").widget(UiWidgetSpec::Waveform {
            minimums: vec![-0.5, 0.0],
            maximums: vec![0.5, 0.25],
            range: 1.0,
        }),
    );
    root.children.push(
        UiDocumentNode::new("heatmap").widget(UiWidgetSpec::Heatmap {
            columns: 2,
            rows: 1,
            values: vec![0.0, 1.0],
        }),
    );

    for (index, text) in [
        "on",
        "off",
        "yes",
        "no",
        "true",
        "false",
        "null",
        "~",
        "1.0",
        "0x10",
        "#hash",
        "!tag",
        ": colon",
        "",
        "multi\nline",
    ]
    .iter()
    .enumerate()
    {
        root.children.push(
            UiDocumentNode::new(format!("scalar_{index}"))
                .layout(UiLayout::default())
                .text(*text),
        );
    }

    let mut document = UiDocument::default();
    document.roots.push(root);
    round_trip(&document);
}
