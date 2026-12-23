use super::{Builder, Operation};

pub(super) fn add(_: &mut Builder, _: &Operation<'_>) -> Result<(), String> {
    Err("Fill and image engraving are unavailable in this build.".into())
}
