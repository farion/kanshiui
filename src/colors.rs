use std::collections::HashSet;

use egui::Color32;

// Deterministic palette of background colors that work with white text.
// Palette chosen for perceptual distinctness while keeping white text readable.
const COLOR_PALETTE: [Color32; 16] = [
    Color32::from_rgb(31, 119, 180),  // blue
    Color32::from_rgb(255, 65, 54),   // vivid red-orange
    Color32::from_rgb(44, 160, 44),   // green
    Color32::from_rgb(214, 39, 40),   // red
    Color32::from_rgb(148, 103, 189), // purple
    Color32::from_rgb(0, 150, 136),   // teal
    Color32::from_rgb(227, 119, 194), // pink
    Color32::from_rgb(127, 127, 127), // gray
    Color32::from_rgb(255, 193, 7),   // amber
    Color32::from_rgb(23, 190, 207),  // cyan
    Color32::from_rgb(82, 84, 163),   // indigo
    Color32::from_rgb(255, 102, 0),   // strong orange
    Color32::from_rgb(0, 102, 204),   // royal blue
    Color32::from_rgb(102, 51, 153),  // deep violet
    Color32::from_rgb(46, 125, 50),   // forest green
    Color32::from_rgb(198, 40, 40),   // deep red
];

pub(crate) fn color_for_id(id: &str) -> Color32 {
    COLOR_PALETTE[stable_hash(id) as usize % COLOR_PALETTE.len()]
}

pub(crate) fn color_for_id_among(id: &str, active_ids: &[String]) -> Color32 {
    let mut unique_ids = active_ids.to_vec();
    unique_ids.sort();
    unique_ids.dedup();

    let mut used = HashSet::new();
    for active_id in unique_ids {
        let base = stable_hash(&active_id) as usize % COLOR_PALETTE.len();
        let mut chosen = base;
        for offset in 0..COLOR_PALETTE.len() {
            let candidate = (base + offset) % COLOR_PALETTE.len();
            if !used.contains(&candidate) {
                chosen = candidate;
                break;
            }
        }

        if active_id == id {
            return COLOR_PALETTE[chosen];
        }

        used.insert(chosen);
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

        assert_eq!(color_for_id_among(&ids[0], &ids), color_for_id_among(&ids[0], &ids));
    }
}
