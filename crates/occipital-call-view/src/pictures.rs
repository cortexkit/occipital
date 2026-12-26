//! The pictures a call returned.

use crate::{
    Call, Media,
    view::{HintStyle, PICTURE_READ_LIMIT, Part, StoredFile, View},
    words::count,
};

/// A picture a call returned, named by its kind and size where it has no name.
/// The transcript carries a reference to the picture, not its bytes; a file
/// that isn't a picture has none.
pub(crate) fn returned_picture(file: &Media) -> Option<StoredFile> {
    let kind = file.mime.as_deref()?.strip_prefix("image/")?;
    let dimensions = file.width.zip(file.height);
    let detail = dimensions.map_or_else(
        || kind.to_ascii_uppercase(),
        |(width, height)| format!("{} · {width} × {height}", kind.to_ascii_uppercase()),
    );
    Some(StoredFile {
        name: file.name.clone().unwrap_or_else(|| "Picture".into()),
        detail: Some(detail),
        mime: file.mime.clone(),
        sha256: file.sha256.clone(),
        width: file.width,
        height: file.height,
    })
}

/// Every picture a call returned shows on its page. Those that its builder has
/// not placed go above the first card of output, or at the end of a page
/// without one, whichever tool it was: a tool of a server that the person
/// added can return a picture too. A page gets no more than it may read
/// thumbnails for, its builder's first, and says how many it left out.
pub(crate) fn add_missing(call: &Call<'_>, view: &mut View) {
    let mut placed = Vec::new();
    let mut left_out = 0;
    view.parts.retain(|part| {
        let Part::Picture(file) = part else {
            return true;
        };
        placed.push((file.mime.clone(), file.sha256.clone()));
        let kept = placed.len() <= PICTURE_READ_LIMIT;
        left_out += u64::from(!kept);
        kept
    });
    let mut room = PICTURE_READ_LIMIT.saturating_sub(placed.len());
    let mut added = Vec::new();
    for file in call.media.iter().filter_map(returned_picture) {
        let is_it = |(mime, sha256): &_| *mime == file.mime && *sha256 == file.sha256;
        // One that is placed stands for one file: two pictures without a
        // digest can look the same here.
        if let Some(at) = placed.iter().position(is_it) {
            placed.swap_remove(at);
        } else if room > 0 {
            room -= 1;
            added.push(Part::Picture(file));
        } else {
            left_out += 1;
        }
    }
    let output = view
        .parts
        .iter()
        .position(|part| matches!(part, Part::Output { .. }));
    // The caption above a card belongs to it.
    let at = output.map_or(view.parts.len(), |at| {
        at.checked_sub(1)
            .filter(|above| matches!(view.parts.get(*above), Some(Part::Caption { .. })))
            .unwrap_or(at)
    });
    view.parts.splice(at..at, added);
    if left_out > 0 {
        let is_picture = |part: &Part| matches!(part, Part::Picture(_));
        let last = view.parts.iter().rposition(is_picture);
        let below = last.map_or(view.parts.len(), |at| at + 1);
        let hint = Part::Hint {
            text: format!("{} not shown.", count(left_out, "picture", "pictures")).into(),
            style: HintStyle::Quiet,
        };
        view.parts.insert(below, hint);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{RawValue, Shown, choose};

    fn picture(name: usize) -> Media {
        Media {
            mime: Some("image/png".into()),
            sha256: Some(format!("{name:064}")),
            ..Media::default()
        }
    }

    fn parts(tool: &str, input: &str, output: Option<&str>, media: &[Media]) -> Vec<Part> {
        let held = |text: Option<&str>| RawValue {
            text: text.map(Into::into),
            ..RawValue::default()
        };
        let (input, output) = (held(Some(input)), held(output));
        let Shown::Built { view } = choose(&Call {
            media,
            status: Some("completed"),
            ..Call::new(tool, &input, &output)
        }) else {
            panic!("{tool} has no page");
        };
        view.parts
    }

    fn pictures(parts: &[Part]) -> usize {
        parts
            .iter()
            .filter(|part| matches!(part, Part::Picture(_)))
            .count()
    }

    #[test]
    fn a_picture_goes_above_the_first_card_and_its_caption() {
        let read = parts(
            "station_chart",
            r#"{"site":"coast"}"#,
            Some("A chart."),
            &[
                picture(1),
                Media {
                    mime: Some("text/csv".into()),
                    ..Media::default()
                },
            ],
        );
        assert!(
            matches!(
                &read[..],
                [
                    Part::Facts(_),
                    Part::Picture(_),
                    Part::Caption { .. },
                    Part::Output { .. }
                ]
            ),
            "{read:?}"
        );
        // Without a card it is the last part, and a call that holds nothing
        // else still shows it.
        let grep = parts(
            "aft_move",
            r#"{"path":"a","destination":"b"}"#,
            None,
            &[picture(1)],
        );
        assert!(matches!(grep.last(), Some(Part::Picture(_))), "{grep:?}");
        let nothing = RawValue::default();
        let media = [picture(1)];
        let alone = choose(&Call {
            media: &media,
            ..Call::new("station_chart", &nothing, &nothing)
        });
        assert!(
            matches!(alone, Shown::Built { view } if matches!(view.parts[..], [Part::Picture(_)]))
        );
    }

    #[test]
    fn a_picture_its_builder_placed_is_not_repeated() {
        for (tool, input) in [
            ("read", json!({"path":"station.png"})),
            ("computer_use", json!({"action":"screenshot"})),
        ] {
            for media in [
                picture(1),
                Media {
                    sha256: None,
                    ..picture(1)
                },
            ] {
                let parts = parts(tool, &input.to_string(), Some("Taken."), &[media]);
                assert_eq!(pictures(&parts), 1, "{tool}: {parts:?}");
            }
        }
    }

    /// A page's own builder can name more than eight too.
    #[test]
    fn a_page_shows_eight_and_counts_the_others() {
        for (tool, input) in [
            ("station_chart", "{}"),
            ("computer_use", r#"{"action":"screenshot"}"#),
        ] {
            let hint = |many: usize| {
                let media: Vec<_> = (0..many).map(picture).collect();
                let parts = parts(tool, input, Some("Charts."), &media);
                assert_eq!(pictures(&parts), many.min(8), "{tool}");
                let last = parts
                    .iter()
                    .rposition(|part| matches!(part, Part::Picture(_)));
                match parts.get(last? + 1) {
                    Some(Part::Hint { text, .. }) => Some(text.to_string()),
                    _ => None,
                }
            };
            assert_eq!(hint(8), None, "{tool}");
            assert_eq!(hint(9).as_deref(), Some("1 picture not shown."), "{tool}");
            assert_eq!(hint(11).as_deref(), Some("3 pictures not shown."), "{tool}");
        }
    }
}
