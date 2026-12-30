//! The keys of a tenkeyless keyboard: where they are, and the numbers Logitech gives
//! their lights. Those are the usual USB key codes, less 3.

/// One key, or a gap when the label is empty.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cap {
    pub light: u8,
    pub label: &'static str,
    /// In widths of a letter key.
    pub width: f32,
}

const fn key(light: u8, label: &'static str) -> Cap {
    wide(light, label, 1.0)
}

const fn wide(light: u8, label: &'static str, width: f32) -> Cap {
    Cap {
        light,
        label,
        width,
    }
}

const fn gap(width: f32) -> Cap {
    wide(0, "", width)
}

/// Where the groups on offer in the window are, in the order of its buttons.
pub const GROUPS: [&[u8]; 4] = [
    &[23, 1, 19, 4],                                   // WASD
    &[79, 77, 78, 76],                                 // Arrows
    &[27, 28, 29, 30, 31, 32, 33, 34, 35, 36],         // Numbers
    &[55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66], // F keys
];

/// Each row from left to right. `iso` keyboards have a tall Enter and one more key by
/// the left Shift, as in most of Europe.
pub fn rows(iso: bool) -> [Vec<Cap>; 6] {
    let letters = |lights: &[(u8, &'static str)]| -> Vec<Cap> {
        lights
            .iter()
            .map(|(light, label)| key(*light, label))
            .collect()
    };
    let join = |parts: &[&[Cap]]| parts.concat();
    let functions = letters(&[
        (55, "F1"),
        (56, "F2"),
        (57, "F3"),
        (58, "F4"),
        (59, "F5"),
        (60, "F6"),
        (61, "F7"),
        (62, "F8"),
        (63, "F9"),
        (64, "F10"),
        (65, "F11"),
        (66, "F12"),
    ]);
    let numbers = letters(&[
        (50, "`"),
        (27, "1"),
        (28, "2"),
        (29, "3"),
        (30, "4"),
        (31, "5"),
        (32, "6"),
        (33, "7"),
        (34, "8"),
        (35, "9"),
        (36, "0"),
        (42, "-"),
        (43, "="),
    ]);
    let top = letters(&[
        (17, "Q"),
        (23, "W"),
        (5, "E"),
        (18, "R"),
        (20, "T"),
        (25, "Y"),
        (21, "U"),
        (9, "I"),
        (15, "O"),
        (16, "P"),
        (44, "["),
        (45, "]"),
    ]);
    let home = letters(&[
        (1, "A"),
        (19, "S"),
        (4, "D"),
        (6, "F"),
        (7, "G"),
        (8, "H"),
        (10, "J"),
        (11, "K"),
        (12, "L"),
        (48, ";"),
        (49, "'"),
    ]);
    let bottom = letters(&[
        (26, "Z"),
        (24, "X"),
        (3, "C"),
        (22, "V"),
        (2, "B"),
        (14, "N"),
        (13, "M"),
        (51, ","),
        (52, "."),
        (53, "/"),
    ]);
    let end_of_top = if iso {
        wide(37, "Enter", 1.5)
    } else {
        wide(46, "\\", 1.5)
    };
    let enter: &[Cap] = if iso {
        &[key(47, "#"), wide(37, "Enter", 1.25)]
    } else {
        &[wide(37, "Enter", 2.25)]
    };
    let shift: &[Cap] = if iso {
        &[wide(105, "Shift", 1.25), key(97, "\\")]
    } else {
        &[wide(105, "Shift", 2.25)]
    };
    [
        join(&[
            &[key(38, "Esc"), gap(1.0)],
            &functions[..4],
            &[gap(0.5)],
            &functions[4..8],
            &[gap(0.5)],
            &functions[8..],
            &[gap(0.25), key(67, "Prt"), key(68, "Scr"), key(69, "Pau")],
        ]),
        join(&[
            &numbers,
            &[wide(39, "Back", 2.0), gap(0.25)],
            &[key(70, "Ins"), key(71, "Home"), key(72, "PgUp")],
        ]),
        join(&[
            &[wide(40, "Tab", 1.5)],
            &top,
            &[end_of_top, gap(0.25)],
            &[key(73, "Del"), key(74, "End"), key(75, "PgDn")],
        ]),
        join(&[&[wide(54, "Caps", 1.75)], &home, enter, &[gap(3.25)]]),
        join(&[
            shift,
            &bottom,
            &[wide(109, "Shift", 2.75), gap(1.25), key(79, "↑"), gap(1.0)],
        ]),
        vec![
            wide(104, "Ctrl", 1.25),
            wide(107, "Super", 1.25),
            wide(106, "Alt", 1.25),
            wide(41, "Space", 6.25),
            wide(110, "Alt", 1.25),
            wide(111, "Fn", 1.25),
            wide(98, "Menu", 1.25),
            wide(108, "Ctrl", 1.25),
            gap(0.25),
            key(77, "←"),
            key(78, "↓"),
            key(76, "→"),
        ],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_row_is_as_wide_and_every_light_is_there_once() {
        for iso in [false, true] {
            let mut lights = BTreeSet::new();
            for row in rows(iso) {
                let width: f32 = row.iter().map(|k| k.width).sum();
                assert!((width - 18.25).abs() < 0.001, "{width} {row:?}");
                for key in row.iter().filter(|k| !k.label.is_empty()) {
                    let new = lights.insert(key.light);
                    // A tall Enter is drawn as two.
                    assert!(new || iso && key.label == "Enter", "{key:?}");
                }
            }
            assert_eq!(lights.len(), if iso { 88 } else { 87 });
            assert!(GROUPS.iter().flat_map(|g| *g).all(|l| lights.contains(l)));
        }
    }
}
