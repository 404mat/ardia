use std::io::Cursor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub side: u32,
    pub alloc: u64,
}

pub const ICON_BUDGET: Budget = Budget {
    side: crate::favicons::MAX_ICON_SIDE,
    alloc: 32 * 1024 * 1024,
};

pub const NOTIFICATION_ICON_BUDGET: Budget = Budget {
    side: 2048,
    alloc: 32 * 1024 * 1024,
};

pub const OVER_BUDGET: &str = "image_decode_over_budget";

pub fn decode(bytes: &[u8], budget: Budget) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(budget.side);
    limits.max_image_height = Some(budget.side);
    limits.max_alloc = Some(budget.alloc);
    reader.limits(limits);
    match reader.decode() {
        Ok(image) => Some(image),
        Err(image::ImageError::Limits(_)) => {
            ardia_telemetry::counts::count(OVER_BUDGET);
            None
        }
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(width, height, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn an_image_within_its_budget_decodes_and_one_past_it_does_not() {
        let budget = Budget {
            side: 64,
            alloc: 1024 * 1024,
        };
        assert_eq!(
            decode(&png(64, 8), budget).map(|image| (image.width(), image.height())),
            Some((64, 8))
        );
        assert!(decode(&png(65, 1), budget).is_none(), "too wide");
        assert!(decode(&png(1, 65), budget).is_none(), "too tall");
        let small_alloc = Budget {
            side: 64,
            alloc: 1024,
        };
        assert!(
            decode(&png(64, 64), small_alloc).is_none(),
            "over the memory budget"
        );
        assert!(decode(b"not an image", budget).is_none());
    }
}
