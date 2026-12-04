use egui::Color32;

// Distinct background colors that maintain enough contrast for white text.
// Keep neighbouring entries in different color families because active outputs
// are assigned this palette in order.
const COLOR_PALETTE: [Color32; 16] = [
    Color32::from_rgb(33, 113, 181), // blue
    Color32::from_rgb(46, 125, 50),  // green
    Color32::from_rgb(198, 91, 25),  // orange
    Color32::from_rgb(123, 75, 160), // purple
    Color32::from_rgb(198, 40, 40),  // red
    Color32::from_rgb(0, 121, 107),  // teal
    Color32::from_rgb(121, 85, 72),  // brown
    Color32::from_rgb(173, 20, 87),  // magenta
    Color32::from_rgb(53, 91, 153),  // indigo
    Color32::from_rgb(85, 107, 47),  // olive
    Color32::from_rgb(0, 105, 125),  // cyan
    Color32::from_rgb(166, 65, 0),   // dark amber
    Color32::from_rgb(100, 50, 130), // violet
    Color32::from_rgb(0, 105, 92),   // dark teal
    Color32::from_rgb(150, 45, 45),  // dark red
    Color32::from_rgb(75, 75, 75),   // gray
];

pub(crate) fn color_for_id(id: &str) -> Color32 {
    COLOR_PALETTE[stable_hash(id) as usize % COLOR_PALETTE.len()]
}

pub(crate) fn color_for_id_among(id: &str, active_ids: &[String]) -> Color32 {
    let mut unique_ids = active_ids.to_vec();
    unique_ids.sort();
    unique_ids.dedup();

    for (index, active_id) in unique_ids.iter().enumerate() {
        if active_id == id {
            return COLOR_PALETTE[index % COLOR_PALETTE.len()];
        }
    }

    color_for_id(id)
}

fn stable_hash(value: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in value.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn assigns_unique_colors_for_active_ids_within_palette_size() {
        let ids = (0..COLOR_PALETTE.len())
            .map(|idx| format!("Device {idx}"))
            .collect::<Vec<_>>();

        let colors = ids
            .iter()
            .map(|id| color_for_id_among(id, &ids))
            .map(|color| (color.r(), color.g(), color.b()))
            .collect::<HashSet<_>>();

        assert_eq!(colors.len(), ids.len());
    }

    #[test]
    fn returns_same_color_for_same_active_id_set() {
        let ids = vec![
            "Dell Inc. DELL P2723D 284T1L3".to_string(),
            "Sharp Corporation 0x1515 Unknown".to_string(),
        ];

        assert_eq!(
            color_for_id_among(&ids[0], &ids),
            color_for_id_among(&ids[0], &ids)
        );
    }

    #[test]
    fn uses_distinct_color_families_before_repeating() {
        let ids = (0..5)
            .map(|idx| format!("Device {idx}"))
            .collect::<Vec<_>>();
        let colors = ids
            .iter()
            .map(|id| color_for_id_among(id, &ids))
            .collect::<Vec<_>>();

        assert_eq!(colors, COLOR_PALETTE[..5]);
    }
}
