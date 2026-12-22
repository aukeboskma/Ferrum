//! Numbering of the monitors.

use serde::Serialize;

/// A monitor in physical pixels, as `/api/station/{name}/report` wants it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Monitor {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Display scale of Windows: 1.5 is 150%.
    pub scale: f64,
    pub primary: bool,
}

/// The order of the numbers: from left to right, and from top to bottom for monitors above
/// each other. Windows' own numbers change with the cable or the driver; the place on the
/// desk does not.
pub fn order(m: &[Monitor]) -> Vec<usize> {
    let mut left: Vec<usize> = (0..m.len()).collect();
    left.sort_by_key(|&i| (m[i].x, m[i].y));
    let mut out = Vec::new();
    while !left.is_empty() {
        let first = left[0];
        // A column: monitors whose middle lies above or below the leftmost one.
        let end = m[first].x + m[first].width as i32;
        let (mut column, rest): (Vec<_>, Vec<_>) = left
            .into_iter()
            .partition(|&i| i == first || m[i].x + (m[i].width / 2) as i32 <= end);
        column.sort_by_key(|&i| (m[i].y, m[i].x));
        out.extend(column);
        left = rest;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, y: i32, width: u32, height: u32) -> Monitor {
        Monitor {
            x,
            y,
            width,
            height,
            scale: 1.0,
            primary: x == 0 && y == 0,
        }
    }

    #[test]
    fn left_to_right() {
        // Primary in the middle, an upright one on the left, 4K on the right, not aligned.
        let m = [
            at(0, 0, 1920, 1080),
            at(1920, -600, 3840, 2160),
            at(-1080, -300, 1080, 1920),
        ];
        assert_eq!(order(&m), [2, 0, 1]);
    }

    #[test]
    fn two_rows() {
        let m = [
            at(0, 0, 1920, 1080),
            at(1920, 0, 1920, 1080),
            at(0, -1080, 1920, 1080),
            at(1915, -1080, 1920, 1080),
        ];
        assert_eq!(order(&m), [2, 0, 3, 1]);
        assert_eq!(order(&[]), Vec::<usize>::new());
    }
}
