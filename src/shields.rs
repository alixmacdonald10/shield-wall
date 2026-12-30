//! What the shields of a wall give a soldier: who stands in its ranks, and how deep each column is.

use bevy::prelude::*;

use crate::wall::{InWall, Place, Wall};

/// A comrade this far from where the two places put them still stands with a soldier.
const SLACK: f32 = 0.45;
/// The cosine of the widest angle from the facing that still counts as the front: 60 degrees.
const FRONT_COS: f32 = 0.5;

/// A soldier who has reached their wall.
#[derive(Debug, Clone, Copy)]
pub struct Member {
    pub wall: Entity,
    pub place: Place,
    /// The way the wall faces.
    pub facing: Vec2,
    /// True while they change places with a comrade.
    pub changing: bool,
}

/// The shields of a soldier who stands in the ranks of their wall, on the spot or on the march.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shields {
    pub facing: Vec2,
    /// The soldiers in their column, this one included.
    pub depth: u16,
}

impl Shields {
    /// A column of two or more is braced: a swing knocks no one in it back.
    #[must_use]
    pub fn braced(self) -> bool {
        self.depth >= 2
    }

    /// True when `from` is in front of the shields of the soldier at `soldier`.
    #[must_use]
    pub fn face(self, soldier: Vec2, from: Vec2) -> bool {
        (from - soldier).normalize_or_zero().dot(self.facing) >= FRONT_COS
    }
}

/// `shields` of soldiers who each come as their position, their place in a wall and whether a swing
/// has them in the air. One in the air is not in the ranks.
#[must_use]
pub fn shields_of<'a>(
    soldiers: impl IntoIterator<Item = (Vec2, Option<&'a InWall>, bool)>,
    walls: &Query<&Wall>,
    spacing: f32,
) -> Vec<Option<Shields>> {
    let ranks: Vec<_> = soldiers
        .into_iter()
        .map(|(position, in_wall, in_air)| {
            let in_wall = in_wall.filter(|_| !in_air);
            (position, member(in_wall, walls))
        })
        .collect();
    shields(&ranks, spacing)
}

/// What `shields` needs to know of a soldier, or `None` before they have reached a wall.
fn member(in_wall: Option<&InWall>, walls: &Query<&Wall>) -> Option<Member> {
    let in_wall = in_wall.filter(|in_wall| in_wall.formed)?;
    let wall = walls.get(in_wall.wall).ok()?;
    Some(Member {
        wall: in_wall.wall,
        place: *wall.places.get(in_wall.place)?,
        facing: wall.front.facing(),
        changing: in_wall.changing > 0.0,
    })
}

/// The shields of each soldier, in the order given, or `None` for one with no comrade beside them.
/// A comrade counts when they are where the two places put them. So a wall keeps its shields on the
/// march, and loses them where it breaks up.
fn shields(soldiers: &[(Vec2, Option<Member>)], spacing: f32) -> Vec<Option<Shields>> {
    soldiers
        .iter()
        .enumerate()
        .map(|(index, &(position, member))| {
            let member = member?;
            let mut depth = 1;
            let mut beside = false;
            for (other, &(at, comrade)) in soldiers.iter().enumerate() {
                let Some(comrade) = comrade.filter(|comrade| comrade.wall == member.wall) else {
                    continue;
                };
                let apart = comrade.place.position - member.place.position;
                // Two who change places are out of step by up to two places, and keep their
                // shields.
                let passing = member.changing || comrade.changing;
                let slack = SLACK + if passing { 2.0 * spacing } else { 0.0 };
                if other == index || (at - position).distance(apart) > slack {
                    continue;
                }
                // The next place along, across or at a slant.
                beside |= apart.length() <= spacing * 1.5;
                depth += u16::from(comrade.place.file == member.place.file);
            }
            beside.then_some(Shields {
                facing: member.facing,
                depth,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use rstest::rstest;

    use super::*;
    use crate::wall::Front;

    const SPACING: f32 = 0.65;

    fn wall_id(index: u32) -> Entity {
        Entity::from_raw_u32(index).unwrap()
    }

    /// A soldier who stands on their place in a wall that faces up the screen.
    fn placed(wall: u32, rank: u16, file: u16) -> (Vec2, Option<Member>) {
        let position = Vec2::new(f32::from(file), f32::from(rank)) * SPACING;
        let member = Member {
            wall: wall_id(wall),
            place: Place {
                rank,
                file,
                position,
            },
            facing: Vec2::NEG_Y,
            changing: false,
        };
        (position, Some(member))
    }

    fn depths(soldiers: &[(Vec2, Option<Member>)]) -> Vec<Option<u16>> {
        shields(soldiers, SPACING)
            .into_iter()
            .map(|shields| shields.map(|shields| shields.depth))
            .collect()
    }

    #[test]
    fn a_soldier_with_no_one_beside_them_has_no_shields() {
        assert_eq!(depths(&[placed(1, 0, 0)]), [None]);
    }

    #[rstest]
    #[case::side_by_side(&[(0, 0), (0, 1)], &[Some(1), Some(1)])]
    #[case::one_behind_the_other(&[(0, 0), (1, 0)], &[Some(2), Some(2)])]
    #[case::at_a_slant(&[(0, 0), (1, 1)], &[Some(1), Some(1)])]
    #[case::too_far_along(&[(0, 0), (0, 2)], &[None, None])]
    // The rear rank stands in the middle, so only the middle column is deep.
    #[case::a_rear_rank_in_the_middle(
        &[(0, 0), (0, 1), (0, 2), (1, 1)],
        &[Some(1), Some(2), Some(1), Some(2)]
    )]
    #[case::three_ranks(&[(0, 0), (1, 0), (2, 0)], &[Some(3), Some(3), Some(3)])]
    fn each_column_counts_its_own_soldiers(
        #[case] places: &[(u16, u16)],
        #[case] expected: &[Option<u16>],
    ) {
        let soldiers: Vec<_> = places
            .iter()
            .map(|&(rank, file)| placed(1, rank, file))
            .collect();

        assert_eq!(depths(&soldiers), expected);
    }

    #[test]
    fn a_wall_on_the_march_keeps_its_shields() {
        let mut soldiers = [placed(1, 0, 0), placed(1, 0, 1), placed(1, 1, 0)];
        // All of them as far from their places, and to the same side.
        for (position, _) in &mut soldiers {
            *position += Vec2::new(3.0, 7.0);
        }

        assert_eq!(depths(&soldiers), [Some(2), Some(1), Some(2)]);
    }

    #[rstest]
    #[case::a_little(0.44, Some(2))]
    #[case::too_far(0.46, None)]
    fn a_soldier_out_of_step_with_the_others_stands_alone(
        #[case] out: f32,
        #[case] depth: Option<u16>,
    ) {
        let mut soldiers = [placed(1, 0, 0), placed(1, 1, 0)];
        soldiers[1].0.x += out;

        assert_eq!(depths(&soldiers), [depth, depth]);
    }

    #[test]
    fn soldiers_who_are_not_yet_in_their_new_ranks_have_no_shields() {
        // The places run across the screen, and the soldiers still stand one behind the other.
        let mut soldiers = [placed(1, 0, 0), placed(1, 0, 1), placed(1, 0, 2)];
        for (index, (position, _)) in soldiers.iter_mut().enumerate() {
            *position = Vec2::new(0.0, f32::from(u16::try_from(index).unwrap()) * SPACING);
        }

        assert_eq!(depths(&soldiers), [None, None, None]);
    }

    /// Marks a soldier as one who changes places, and moves them to `at`.
    fn changing(soldier: &mut (Vec2, Option<Member>), at: Vec2) {
        soldier.0 = at;
        soldier.1.as_mut().unwrap().changing = true;
    }

    // The front two of a column pass each other. Each starts on the new place of the other one.
    #[rstest]
    #[case::at_the_start(0.0)]
    #[case::half_way(0.5)]
    fn soldiers_who_change_places_keep_their_shields(#[case] gone: f32) {
        let mut soldiers = [
            placed(1, 0, 0),
            placed(1, 1, 0),
            placed(1, 2, 0),
            placed(1, 0, 1),
        ];
        let (first, second) = (soldiers[0].0, soldiers[1].0);
        changing(&mut soldiers[0], second.lerp(first, gone));
        changing(&mut soldiers[1], first.lerp(second, gone));

        assert_eq!(depths(&soldiers), [Some(3), Some(3), Some(3), Some(1)]);
    }

    #[test]
    fn a_deep_column_keeps_its_count_while_two_of_it_change_places() {
        let mut soldiers = [0, 1, 2, 3, 4, 5].map(|rank| placed(1, rank, 0));
        let (first, second) = (soldiers[0].0, soldiers[1].0);
        changing(&mut soldiers[0], first);
        changing(&mut soldiers[1], second);
        // Their places are each other's, at the start of the change.
        let places = [soldiers[0].1, soldiers[1].1].map(|member| member.unwrap().place);
        soldiers[0].1.as_mut().unwrap().place = places[1];
        soldiers[1].1.as_mut().unwrap().place = places[0];

        assert_eq!(depths(&soldiers), [Some(6); 6]);
    }

    #[test]
    fn changing_places_does_not_join_a_soldier_to_one_who_is_far_off() {
        let mut soldiers = [placed(1, 0, 0), placed(1, 1, 0)];
        changing(
            &mut soldiers[0],
            Vec2::new(0.0, -2.0 * SPACING - SLACK - 0.01),
        );

        assert_eq!(depths(&soldiers), [None, None]);
    }

    #[test]
    fn soldiers_of_another_wall_or_of_none_do_not_count() {
        let stranger = (placed(1, 1, 0).0, None);
        let other = placed(2, 1, 0);

        assert_eq!(depths(&[placed(1, 0, 0), other]), [None, None]);
        assert_eq!(depths(&[placed(1, 0, 0), stranger]), [None, None]);
    }

    #[rstest]
    #[case::straight_ahead(Vec2::new(0.0, -1.0), true)]
    #[case::just_inside_the_front(Vec2::new(0.85, -0.5), true)]
    #[case::just_outside_it(Vec2::new(0.9, -0.5), false)]
    #[case::beside(Vec2::new(1.0, 0.0), false)]
    #[case::behind(Vec2::new(0.0, 1.0), false)]
    #[case::on_the_same_point(Vec2::ZERO, false)]
    fn shields_face_what_is_in_front(#[case] from: Vec2, #[case] faced: bool) {
        let shields = Shields {
            facing: Vec2::NEG_Y,
            depth: 1,
        };

        assert_eq!(shields.face(Vec2::ZERO, from), faced);
    }

    #[rstest]
    #[case::alone_in_the_column(1, false)]
    #[case::two_deep(2, true)]
    fn a_column_of_two_is_braced(#[case] depth: u16, #[case] braced: bool) {
        let shields = Shields {
            facing: Vec2::NEG_Y,
            depth,
        };

        assert_eq!(shields.braced(), braced);
    }

    #[rstest]
    #[case::who_has_reached_their_wall(true, true)]
    #[case::still_on_the_way_to_it(false, false)]
    fn only_a_soldier_who_has_joined_is_a_member(#[case] formed: bool, #[case] joined: bool) {
        let mut world = World::new();
        let front = Front::new(Vec2::ZERO, Vec2::X, 2, 1.0).unwrap();
        let place = Place {
            rank: 0,
            file: 1,
            position: Vec2::X,
        };
        let wall = world
            .spawn(Wall {
                front,
                places: vec![place],
            })
            .id();
        let in_wall = InWall::new(wall, 0, formed);

        let found = world
            .run_system_once(move |walls: Query<&Wall>| member(Some(&in_wall), &walls))
            .unwrap();

        assert_eq!(found.is_some(), joined);
        if let Some(found) = found {
            assert_eq!(
                (found.wall, found.place, found.facing),
                (wall, place, Vec2::NEG_Y)
            );
        }
    }
}
