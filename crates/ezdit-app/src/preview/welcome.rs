use crate::ui::{self, ElExt, Size, Variant, hrow};
use crate::{app::App, theme::palette};
use rune::{El, el};
pub(crate) fn welcome() -> El {
    let p = palette();
    el().key("welcome")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(p.canvas.alpha(0.94))
        .centered()
        .child(
            hrow(10.0)
                .child(
                    ui::button("Record", Variant::Primary, Size::Lg, |s: &mut App| {
                        s.open_recorder_setup()
                    })
                    .key("welcome/record"),
                )
                .child(
                    ui::button("Import", Variant::Secondary, Size::Lg, |s: &mut App| {
                        s.import_media()
                    })
                    .key("welcome/import"),
                ),
        )
}
