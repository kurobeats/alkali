use alkali_midi::notes_to_musicxml;

fn note_block(step: &str, alter: Option<i32>, octave: i32, duration: i32) -> String {
    let alter = alter
        .map(|a| format!("<alter>{a}</alter>"))
        .unwrap_or_default();
    format!(
        "<note><pitch><step>{step}</step>{alter}<octave>{octave}</octave></pitch><duration>{duration}</duration></note>"
    )
}

#[test]
fn musicxml_has_expected_header_and_score_structure() {
    let xml = notes_to_musicxml(&[("Lead".into(), vec![(0.0, 1.0, 60)])], 120.0);

    assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
    assert!(xml.contains("<score-partwise version=\"3.1\">"));
    assert!(xml.contains("<part-list>"));
    assert!(xml.contains("</part-list>"));
    assert!(xml.contains("<score-part id=\"P1\"><part-name>Lead</part-name></score-part>"));
    assert!(xml.contains("<part id=\"P1\">"));
    assert!(xml.contains("<divisions>4</divisions>"));
    assert!(xml.contains("</measure></part>"));
    assert!(xml.trim_end().ends_with("</score-partwise>"));
}

#[test]
fn musicxml_assigns_multiple_track_ids() {
    let xml = notes_to_musicxml(
        &[
            ("Lead".into(), vec![(0.0, 1.0, 60)]),
            ("Bass".into(), vec![(0.0, 1.0, 36)]),
        ],
        120.0,
    );

    assert!(xml.contains("<score-part id=\"P1\"><part-name>Lead</part-name></score-part>"));
    assert!(xml.contains("<score-part id=\"P2\"><part-name>Bass</part-name></score-part>"));
    assert!(xml.contains("<part id=\"P1\">"));
    assert!(xml.contains("<part id=\"P2\">"));
    assert_eq!(xml.matches("<part id=\"").count(), 2);
}

#[test]
fn musicxml_maps_pitch_to_step_alter_and_octave() {
    let xml = notes_to_musicxml(
        &[(
            "Pitch".into(),
            vec![(0.0, 1.0, 60), (1.0, 1.0, 61), (2.0, 1.0, 69)],
        )],
        120.0,
    );

    // C natural: MIDI 60 => C4, no alter element.
    assert!(xml.contains(&note_block("C", None, 4, 4)));
    // C sharp: MIDI 61 => C#4.
    assert!(xml.contains(&note_block("C", Some(1), 4, 4)));
    // A440: MIDI 69 => A4.
    assert!(xml.contains(&note_block("A", None, 4, 4)));
}

#[test]
fn musicxml_scales_duration_with_minimum_of_one() {
    let xml = notes_to_musicxml(
        &[(
            "Dur".into(),
            vec![
                (0.0, 0.0, 60),
                (0.25, 0.1, 62),
                (0.5, 0.5, 64),
                (0.75, 1.0, 67),
            ],
        )],
        120.0,
    );

    assert!(xml.contains(&note_block("C", None, 4, 1)));
    assert!(xml.contains(&note_block("D", None, 4, 1)));
    assert!(xml.contains(&note_block("E", None, 4, 2)));
    assert!(xml.contains(&note_block("G", None, 4, 4)));
}

#[test]
fn musicxml_sorts_notes_by_start_time() {
    let xml = notes_to_musicxml(
        &[(
            "Sorted".into(),
            vec![(1.0, 1.0, 64), (0.0, 1.0, 60), (0.5, 0.5, 62)],
        )],
        120.0,
    );

    let c = xml.find("<step>C</step>").expect("C note");
    let d = xml.find("<step>D</step>").expect("D note");
    let e = xml.find("<step>E</step>").expect("E note");
    assert!(
        c < d && d < e,
        "notes should follow start order: {c}, {d}, {e}"
    );
}

#[test]
fn musicxml_writes_tempo() {
    let xml = notes_to_musicxml(&[("Lead".into(), vec![(0.0, 1.0, 60)])], 90.0);
    assert!(xml.contains("<sound tempo=\"90\"/>"));
}

#[test]
fn musicxml_escapes_track_names() {
    let xml = notes_to_musicxml(&[("R&D <Lead> \"Live\"".into(), vec![])], 120.0);
    assert!(
        xml.contains("<part-name>R&amp;D &lt;Lead&gt; &quot;Live&quot;</part-name>"),
        "{xml}"
    );
}

#[test]
fn musicxml_emits_forward_and_backup_for_note_timing() {
    let xml = notes_to_musicxml(
        &[("Timing".into(), vec![(2.0, 1.0, 60), (0.5, 2.0, 64)])],
        120.0,
    );
    let initial_gap = xml
        .find("<forward><duration>2</duration></forward>")
        .expect("initial gap");
    let note_e = xml.find("<step>E</step>").expect("E note");
    let backup = xml
        .find("<backup><duration>2</duration></backup>")
        .expect("overlap backup");
    let note_c = xml.find("<step>C</step>").expect("C note");
    assert!(
        initial_gap < note_e && note_e < backup && backup < note_c,
        "{xml}"
    );
}
