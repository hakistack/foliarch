//! Pictures as documents.

use foliarch_core::scan::{PagePicture, Scan, ScanPage};
use foliarch_core::{Error, Limits, Result, Twips};
use foliarch_image::{Orientation, PageImage, Raster};
use foliarch_ocr::Reader;

use crate::{read_pages, too_many_pages};

/// Longest side of a page. A picture that would be longer is a photo that does
/// not say how big it is, or a wrong number.
const MAX_SIDE: f32 = 22.0 * 1440.0;
/// Longest side of a photo of a page, that of A4.
const PAGE_SIDE: f32 = 16838.0;

/// Reads a PNG, JPEG, GIF, BMP or TIFF file, which can have several pages, and
/// its text if something reads.
///
/// # Errors
///
/// Fails if the picture is damaged or exceeds one of the limits, or its text cannot be read.
pub fn import_picture(bytes: &[u8], reader: Option<&Reader>, limits: &Limits) -> Result<Scan> {
    let invalid = |message| Error::invalid("picture", message);
    let mut scan = Scan::default();
    while let Some(PageImage {
        file,
        size,
        orientation,
    }) =
        foliarch_image::page(bytes, scan.pages.len(), limits.max_image_pixels).map_err(invalid)?
    {
        if scan.pages.len() == limits.max_pages {
            return Err(too_many_pages(limits));
        }
        let longest = size[0].max(size[1]);
        let factor = if longest > MAX_SIDE {
            PAGE_SIDE / longest
        } else {
            1.0
        };
        scan.pages.push(ScanPage {
            size: size.map(|v| Twips((v * factor).round().max(20.0) as i32)),
            picture: PagePicture::File(file.into(), orientation),
            lines: Vec::new(),
            header: 0,
            footer: 0,
            tables: Vec::new(),
            is_unread: reader.is_none(),
        });
    }
    if let Some(reader) = reader {
        let pages: Vec<_> = (0..scan.pages.len()).collect();
        read_pages(&mut scan, &pages, reader, limits, |scan, index| {
            let page = &scan.pages[index];
            let PagePicture::File(file, orientation) = &page.picture else {
                return Err(invalid("a page has no picture".into()));
            };
            let raster = pixels(file, *orientation, limits).map_err(invalid)?;
            let twips = page.size[0].0 as f32 / raster.width as f32;
            Ok((raster, twips))
        })?;
    }
    Ok(scan)
}

fn pixels(file: &[u8], orientation: Orientation, limits: &Limits) -> Result<Raster, String> {
    let raster = foliarch_image::pixels(file, limits.max_image_pixels)?;
    Ok(raster.turned(orientation))
}
