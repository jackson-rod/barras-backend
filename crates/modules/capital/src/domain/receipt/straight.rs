//! The pieces of a receipt measured along and across the direction its text runs in, so that a photo
//! tilted or turned on its side reads as a straight one.

use super::line::{Corners, ReceiptLine};

/// The length of the direction's vector. Coordinates of 100,000 pixels, summed and multiplied by it,
/// stay far within an `i64`, and so does the sum of 300 of them.
const UNIT: i64 = 1 << 20;

type Vector = (i64, i64);

/// Where a piece is on the straightened receipt, in quarters of a pixel.
#[derive(Clone, Copy)]
pub(super) struct Place {
    left: i64,
    right: i64,
    middle: i64,
    height: i64,
}

impl Place {
    pub(super) fn left(self) -> i64 {
        self.left
    }

    /// The height of its middle, from top to bottom.
    pub(super) fn middle(self) -> i64 {
        self.middle
    }

    pub(super) fn height(self) -> i64 {
        self.height
    }

    /// How far apart the middles of the two are from top to bottom.
    pub(super) fn drop_to(self, other: Self) -> i64 {
        (self.middle - other.middle).abs()
    }

    /// How much height the two share.
    pub(super) fn shared_height(self, other: Self) -> i64 {
        let reach = (self.height + other.height) / 2 - self.drop_to(other);
        reach.clamp(0, self.height.min(other.height))
    }

    /// Whether they share over half the width of the narrower: one lies over the other.
    pub(super) fn covers(self, other: Self) -> bool {
        let shared = self.right.min(other.right) - self.left.max(other.left);
        2 * shared > (self.right - self.left).min(other.right - other.left)
    }

    /// How much lies between the two from side to side: under none when one is partly over the other.
    pub(super) fn gap(self, other: Self) -> i64 {
        self.left.max(other.left) - self.right.min(other.right)
    }
}

/// The pieces that run as the receipt does, each with its place. One of no area has no place, and
/// one that runs another way, as a text in the margin does, belongs to no row: both are left out.
pub(super) fn straightened(lines: &[ReceiptLine]) -> Vec<(&ReceiptLine, Place)> {
    let pieces: Vec<(&ReceiptLine, Corners, Vector)> = lines
        .iter()
        .filter(|line| !line.text().trim().is_empty())
        .map(|line| (line, line.corners(), run_of(line.corners())))
        .filter(|(_, corners, _)| has_area(*corners))
        .collect();
    let runs: Vec<Vector> = pieces.iter().map(|(_, _, run)| *run).collect();
    let Some(direction) = direction_of(&runs) else {
        return Vec::new();
    };
    pieces
        .into_iter()
        // Within 45 degrees: the corners of a short piece are coarse.
        .filter(|(_, _, run)| dot(direction, *run) > cross(direction, *run).abs())
        .filter_map(|(line, corners, _)| Some((line, place_of(corners, direction)?)))
        .collect()
}

/// The one of `runs` from which all the others turn the least, each weighed by its length: a few bad
/// ones do not move it, as they would a mean. It is made as long as `UNIT`.
fn direction_of(runs: &[Vector]) -> Option<Vector> {
    let units = runs.iter().filter_map(|run| unit_of(*run));
    units.min_by_key(|unit| runs.iter().map(|run| turn(*unit, *run)).sum::<i64>())
}

/// How much `run` turns from `unit`, either way, times its length: it grows up to the opposite way.
fn turn(unit: Vector, run: Vector) -> i64 {
    let aside = cross(unit, run).abs() / UNIT;
    if dot(unit, run) > 0 {
        aside
    } else {
        2 * length(run) - aside
    }
}

fn unit_of(run: Vector) -> Option<Vector> {
    let length = length(run);
    let share = |side: i64| (side * UNIT).checked_div(length);
    share(run.0).zip(share(run.1))
}

fn length((x, y): Vector) -> i64 {
    (x * x + y * y).isqrt()
}

/// The way a text runs, by its top and bottom edges together.
fn run_of(corners: Corners) -> Vector {
    let [top_left, top_right, bottom_right, bottom_left] = corners.points();
    sum(
        between(top_left, top_right),
        between(bottom_left, bottom_right),
    )
}

/// Whether the corners hold an area, clockwise.
fn has_area(corners: Corners) -> bool {
    let [top_left, top_right, bottom_right, bottom_left] = corners.points();
    cross(
        between(top_left, bottom_right),
        between(top_right, bottom_left),
    )
    .is_positive()
}

/// The place of a text along `direction`. Its height is that of its sides, not of all it reaches,
/// which a coarse slope would stretch. None when it has none that way.
fn place_of(corners: Corners, direction: Vector) -> Option<Place> {
    let points = corners.points();
    let [top_left, top_right, bottom_right, bottom_left] = points;
    let along = points.map(|point| 4 * dot(direction, point) / UNIT);
    let sides = sum(
        between(top_left, bottom_left),
        between(top_right, bottom_right),
    );
    let height = 2 * cross(direction, sides) / UNIT;
    let place = Place {
        left: along.into_iter().min()?,
        right: along.into_iter().max()?,
        middle: cross(
            direction,
            sum(sum(top_left, top_right), sum(bottom_right, bottom_left)),
        ) / UNIT,
        height,
    };
    height.is_positive().then_some(place)
}

fn between(from: Vector, to: Vector) -> Vector {
    (to.0 - from.0, to.1 - from.1)
}

fn sum(one: Vector, other: Vector) -> Vector {
    (one.0 + other.0, one.1 + other.1)
}

fn dot(one: Vector, other: Vector) -> i64 {
    one.0 * other.0 + one.1 * other.1
}

/// Over 0 when `other` turns clockwise from `one`, since `y` grows downwards.
fn cross(one: Vector, other: Vector) -> i64 {
    one.0 * other.1 - one.1 * other.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::receipt::LineText;

    fn line(corners: [(i32, i32); 4]) -> ReceiptLine {
        let text = LineText::new("a".to_owned()).ok().unwrap();
        ReceiptLine::new(text, Corners::new(corners).unwrap())
    }

    /// Left, right, middle and height, in pixels.
    fn places(lines: &[ReceiptLine]) -> Vec<[i64; 4]> {
        let places = straightened(lines).into_iter();
        places
            .map(|(_, place)| {
                [place.left, place.right, place.middle, place.height].map(|at| at / 4)
            })
            .collect()
    }

    #[test]
    fn a_text_is_measured_the_way_it_runs() {
        for (corners, place) in [
            (
                [(10, 20), (110, 20), (110, 40), (10, 40)],
                [10, 110, 30, 20],
            ),
            // A quarter turn, then a half: the text runs down, then to the left.
            (
                [(40, 10), (40, 110), (20, 110), (20, 10)],
                [10, 110, -30, 20],
            ),
            (
                [(110, 40), (10, 40), (10, 20), (110, 20)],
                [-110, -10, -30, 20],
            ),
        ] {
            assert_eq!(places(&[line(corners)]), [place]);
        }
    }

    #[test]
    fn a_text_that_runs_another_way_moves_nothing_and_has_no_place() {
        let straight = |y| line([(0, y), (300, y), (300, y + 20), (0, y + 20)]);
        let sideways = line([(420, 0), (420, 500), (400, 500), (400, 0)]);
        let lines = [straight(0), sideways, straight(40), straight(80)];
        let expected = [[0, 300, 10, 20], [0, 300, 50, 20], [0, 300, 90, 20]];
        assert_eq!(places(&lines), expected);
    }

    #[test]
    fn a_text_of_no_area_has_no_place() {
        for corners in [
            [(5, 5); 4],
            [(0, 0), (100, 0), (100, 0), (0, 0)],
            [(0, 0), (0, 0), (0, 20), (0, 20)],
            // Its corners go the other way round.
            [(0, 20), (100, 20), (100, 0), (0, 0)],
        ] {
            assert!(places(&[line(corners)]).is_empty());
        }
    }

    #[test]
    fn the_furthest_corners_are_measured() {
        let far = 100_000;
        let corners = [(-far, -far), (far, -far), (far, far), (-far, far)];
        let side = i64::from(far);
        assert_eq!(places(&[line(corners)]), [[-side, side, 0, 2 * side]]);
    }

    #[test]
    fn a_text_at_45_degrees_or_more_from_the_others_has_no_place() {
        let straight = |y| line([(0, y), (300, y), (300, y + 20), (0, y + 20)]);
        let slanted = |down| line([(0, 100), (100, 100 + down), (90, 120 + down), (-10, 120)]);
        assert_eq!(places(&[straight(0), straight(40), slanted(99)]).len(), 3);
        assert_eq!(places(&[straight(0), straight(40), slanted(100)]).len(), 2);
    }

    #[test]
    fn a_text_of_no_area_says_nothing_of_the_direction() {
        let flat = line([(0, 0), (900, 900), (900, 900), (0, 0)]);
        let straight = line([(0, 0), (300, 0), (300, 20), (0, 20)]);
        assert_eq!(places(&[flat, straight]), [[0, 300, 10, 20]]);
    }

    #[test]
    fn a_text_whose_sides_lie_along_the_direction_has_no_place() {
        let straight = |y| line([(0, y), (300, y), (300, y + 20), (0, y + 20)]);
        let leaning = line([(0, 50), (100, 0), (200, 0), (100, 50)]);
        assert_eq!(places(&[straight(0), straight(40), leaning]).len(), 2);
    }
}
