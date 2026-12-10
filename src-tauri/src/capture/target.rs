//! Turning the picker's Source and fractions into the one rectangle a capture
//! uses. Preview and recording both call this, so the crop cannot drift.

use screencapturekit::cg::CGRect;
use screencapturekit::prelude::*;

use crate::capture::sources::{find_display, find_window, shareable_content};
use crate::model::Region;
use crate::util::even;

pub(crate) struct CaptureTarget {
    pub(crate) filter: SCContentFilter,
    pub(crate) record_width: u32,
    pub(crate) record_height: u32,
    pub(crate) source_rect: Option<CGRect>,
}

pub(crate) fn resolve(
    source_id: &str,
    source_name: &str,
    region: Option<Region>,
) -> Result<CaptureTarget, String> {
    let content = shareable_content()?;
    let (kind, id_text) = source_id
        .split_once(':')
        .ok_or_else(|| "That Source is not recognised.".to_string())?;
    let id: u32 = id_text
        .parse()
        .map_err(|_| "That Source is not recognised.".to_string())?;

    let filter;
    let base_width_points;
    let base_height_points;
    let scale;

    if kind == "display" {
        let display = find_display(&content, id).ok_or("That Display is gone.")?;
        filter = SCContentFilter::create()
            .with_display(&display)
            .build()
            .map_err(|error| format!("Could not target that Display: {error}"))?;
        base_width_points = display.frame().size.width;
        base_height_points = display.frame().size.height;
        scale = f64::from(filter.point_pixel_scale()).max(1.0);
    } else if kind == "window" {
        let window = find_window(&content, id, source_name).ok_or("That Window is gone.")?;
        filter = SCContentFilter::create()
            .with_window(&window)
            .build()
            .map_err(|error| format!("Could not target that Window: {error}"))?;
        base_width_points = window.frame().size.width;
        base_height_points = window.frame().size.height;
        scale = f64::from(filter.point_pixel_scale()).max(1.0);
    } else {
        return Err("That Source is not recognised.".to_string());
    }

    let region = read_region(region);
    let (source_width, source_height, source_rect) = match region {
        Some(region) => (
            base_width_points * region.width,
            base_height_points * region.height,
            Some(CGRect::new(
                base_width_points * region.x,
                base_height_points * region.y,
                base_width_points * region.width,
                base_height_points * region.height,
            )),
        ),
        None => (base_width_points, base_height_points, None),
    };

    // A scaled display mode reports more backing pixels than the panel has:
    // 1680x1050 points at 2x is 3360x2100 on a 2560x1600 screen. The extra
    // pixels cost the encoder 42% more work for detail the panel cannot show.
    const MAX_WIDTH: f64 = 2560.0;
    let mut width = source_width * scale;
    let mut height = source_height * scale;
    if width > MAX_WIDTH {
        height *= MAX_WIDTH / width;
        width = MAX_WIDTH;
    }

    Ok(CaptureTarget {
        filter,
        record_width: even(width),
        record_height: even(height),
        source_rect,
    })
}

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
