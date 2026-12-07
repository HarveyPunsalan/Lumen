//! Turning the picker's fractions into the rectangle a capture uses.

use crate::model::Region;

pub(crate) fn read_region(region: Option<Region>) -> Option<Region> {
    let region = region?;
    let x = region.x.clamp(0.0, 1.0);
    let y = region.y.clamp(0.0, 1.0);
    let width = region.width.clamp(0.0, 1.0 - x);
    let height = region.height.clamp(0.0, 1.0 - y);
    if width < 0.01 || height < 0.01 {
        return None;
    }
    Some(Region {
        x,
        y,
        width,
        height,
    })
}
