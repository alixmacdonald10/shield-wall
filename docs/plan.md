# Plan

This is a throwaway tech demo. It answers one question: is it fun to hold a shield wall against giants?

The demo works if:

- A well-placed wall at the river crossing wins.
- A loose group that charges straight in loses.
- A player can also win with a different approach: bait a giant into the bog and hit it from behind.

## The battle

- One battle on one hand-made tiled map.
- About 30 soldiers against 3 giants.
- Real time. The player cannot pause to plan. Control is close and direct, like Commandos 3.
- All models are boxes in 3D, made with Bevy shapes. The camera looks down at an angle.
- Units move freely. The tiles set the terrain and the routes.
- Units are solid. They cannot walk through each other. Two soldiers of a wall who change places are the one exception.
- Units find a path around the river through the crossing.
- The battle ends when one side is dead.

## Terrain

| Tile       | Effect                                      |
| ---------- | ------------------------------------------- |
| Grass      | None.                                       |
| Bog        | Slows units. Tires soldiers who walk in it. |
| Crossing   | Shallow ford. Slows units. Tires soldiers who walk in it. |
| Deep water | Units cannot walk in. A soldier knocked in dies. |

## Soldiers

- All soldiers start with the same health and stamina. Each soldier tracks their own values.
- The player orders one soldier or a group.
- A soldier hits any enemy in reach, and a short line shows each hit. A soldier does not chase without an order.
- Right-click a giant to attack it. A loose soldier follows it until one of the two is dead. Soldiers taken from only some of a wall leave the wall and do the same.
- A move order, a new wall or X ends an attack.
- A bar shows the health of anyone who is hurt. The dead leave the map. A splash shows where a soldier drowned.

## Shield wall

- Select soldiers and right-drag a line. An arrow shows which way the wall faces.
- A wall needs at least two soldiers. A right-drag with one selected moves them instead. A wall that is down to one soldier breaks up.
- X takes the selected soldiers out of their wall and stops them where they are, on the move too. Select all of a wall to cancel it.
- The wall leaves a gap where a soldier stands who has left it, and no one closes up through them. It closes up when they walk off. A soldier who stops on another's place, while the wall is still forming or two change places, can still be pushed aside.
- The drag direction sets the facing. A line drawn from left to right faces up the screen.
- A soldier who has reached their wall walks slowly. A soldier who is still on the way to join runs.
- The number of soldiers and the length of the line set the depth.
- If the line is too long for the soldiers, the wall stops where the soldiers run out.
- Right-click a giant with all of a wall selected, and the wall follows it as one block. It turns to face the giant, and holds still while one of its soldiers, on their place, can reach it, unless the giant is behind the wall. Walls that attack the same giant stand side by side in one line, in the order that they stood, so a wall behind another comes up beside it.
- A wall without an order holds its ground. It does not turn, step up or chase. Those beside a giant stab it.
- A soldier is in the ranks when they have joined a wall and have a comrade of their wall beside them, in front or behind, where their places put them. This holds while the wall stands and while it marches. One who has not reached a wall yet, is out of step or is alone is not in the ranks. Soldiers who walk to a new line in step keep their ranks, as on a march.
- Shields lock the ranks: a giant cannot push them. A wall on the march shoves a giant along. Your own soldiers can still push past.
- Shields do not throw a giant. One with deep water or the map edge behind it stops the soldiers who walk into it. One that is already well inside the ranks when they close comes out a little at a time.
- A wall is disciplined: it keeps its ranks. Later, when soldiers have morale or fear, low morale or high fear could break it up.
- From the front, a soldier in the ranks takes much less damage. Each soldier more in their column cuts it again. The front is within 60 degrees of the way the wall faces, as seen from the soldier.
- A column of two or more is braced: a swing knocks no one in it back, from any side. A soldier with no one in front or behind is not braced, even in a wall that is deep elsewhere.
- A wall is weak from the sides and the rear: shields do nothing there.
- A line at the front of a soldier in the ranks shows their shield: blue, or white when braced.
- A wall moves slowly. Select all of it and right-click to move it. It keeps its width and facing. Where water or another wall is in the way it squeezes in, and those who do not fit stand in rows behind. Draw a new line to turn or reshape it.
- A knocked-back soldier returns to their place. A soldier from behind fills the place of a dead soldier.
- The rear row starts in the middle and works out to the ends. A wall with too few soldiers is open at the ends of that row.
- Soldiers stay in a wall until the player takes them out. A move order to only some of a wall takes those soldiers out, and they push past the ones who stay.
- Soldiers sent along with a moving wall walk at its pace and gather behind it.
- Walls that move together keep their arrangement. When one of them cannot fit, none moves.
- A new wall leaves alone the ground that another wall stands on or steps up through. Its soldiers go further back.
- A soldier who cannot get to their place stops after 10 seconds.

## Giants

- Giants wait across the river until a soldier comes within 10 tiles. Then all of them attack, until the restart.
- A giant walks to the soldier who is the shortest walk away. It walks up until it all but touches them, then swings. Giants use no formation.
- A giant shows a wind-up, a red fan on the ground, then swings. The fan does not turn after the wind-up starts, so a soldier can step out of it.
- The swing hurts every soldier in the fan. It also knocks back each one who is not braced. A soldier of a wall walks back, one with an order carries on with it, and any other stays where they land. One knocked into deep water dies. One whom others stop on dry ground, short of the water, lives. Soldiers and giants in the way push a thrown soldier, as they push anyone. A soldier in the air is not in the ranks.
- A giant has much more health and strength than a soldier.
- A giant faces the way that it walks, and does not turn while it swings or rests. A face on its box shows the way.
- A hit from behind, within 60 degrees of straight behind, does extra damage to a giant. Its thrust shows in red.

## Stamina and rotation

- Each hit uses stamina. So does walking in bog or the crossing.
- A soldier gets stamina back with no giant in reach, out of the bog and the crossing. Standing in them uses none and gives none back.
- A tired soldier is exhausted and takes much more damage until much of the stamina is back.
- Wounds do not heal.
- While a wall is in the fight, a tired or badly hurt soldier changes places with the fit one directly behind. This is automatic. Each change takes them one rank back, so they end at the rear.
- A wall is in the fight while a giant in front of it can reach one of its soldiers.
- No soldier goes back to where a giant at the side or the rear of the wall can reach them.
- The two who change places keep their shields, and pass each other. Only soldiers who stand still start a change.
- A wall that attacks does not move until those who change places are through.
- With no fit soldier behind, as in a wall of one rank, a soldier stays where they are.
- Exhaustion does not change move speed or attack speed.
- Giants do not tire.
- A bar under the health bar shows stamina that is not full. It is orange when the soldier is tired.

## Controls

| Input                 | Action              |
| --------------------- | ------------------- |
| Left-click or drag    | Select              |
| Right-click           | Move or attack      |
| Right-drag            | Draw a wall         |
| X                     | Leave the wall, stop |
| W, A, S, D            | Move the camera     |
| Q, E                  | Turn the camera     |
| Mouse wheel           | Zoom                |
| R                     | Restart             |

## Settings

One settings file holds all the numbers, such as unit counts, health, damage and stamina. R restarts the battle and reads the file again. A larger battle is possible by changing the counts, but speed at that size is not a goal.

## Not in this demo

- Blender models and animation
- A physics engine
- Procedural maps and weather
- Archers
- Heroes, stealth missions and the campaign
- A brace order and morale
- Other formation moves, such as a gap to let an enemy through, or a split wall
- Different soldier types
- Large battles as a goal

## Later

- TODO: a command in the UI to rotate the ranks by hand.

## Stages

Each stage is one pull request. Review and play-test a stage before the next one starts. Game rules have tests. Drawing code does not.

### Stage 1

Outcome: a window opens and shows the map.
Details: tiled map, camera controls and the settings file.

### Stage 2

Outcome: the player controls the warband.
Details: spawn soldiers, select, move, and find a path through the crossing. Units are solid. Bog and the crossing slow units.

### Stage 3

Outcome: the player forms a shield wall.
Details: draw a wall, hold it, and fill places.

### Stage 4

Outcome: a simple battle.
Details: giants wake, chase and swing. Health, death, the end of the battle and restart.

### Stage 5

Outcome: position and formation matter.
Details: wall protection, knockback (none in a braced wall), hits from behind and deaths in the river.

Protection is a large defence buff, which is the whole point of a shield wall, and depth counts for more than width. The giants are set so that a deep wall that stands at the crossing wins, a loose charge loses, and the same soldiers in one thin line fare far worse.

### Stage 6

Outcome: the wall manages its tired and hurt soldiers.
Details: stamina, rotation in the wall and exhaustion.

## Review

Pause and review before doing more.
