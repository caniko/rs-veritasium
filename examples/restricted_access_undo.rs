//! Builds an undo/redo stack on top of restricted writes.
//!
//! The undo stack stores whole pre-states for readability. Real applications can
//! choose smaller deltas, command objects, or any other log shape they need.

use bevy::{app::AppExit, prelude::*};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stroke(usize);

#[derive(Clone, Debug, PartialEq, Eq, RestrictedAccess)]
struct DrawingState {
    strokes: Vec<Stroke>,
}

#[derive(Resource)]
struct Drawing(Entity);

#[derive(Resource, Default)]
struct History {
    undo: Vec<DrawingState>,
    redo: Vec<DrawingState>,
}

#[derive(Resource, Default)]
struct Step(usize);

#[derive(Clone, Copy)]
enum Action {
    Draw(Stroke),
    Undo,
    Redo,
}

#[derive(Clone, Copy)]
enum EditKind {
    Draw,
    Undo,
    Redo,
}

#[derive(Event)]
struct DrawingEdited {
    kind: EditKind,
    before: DrawingState,
    after: DrawingState,
}

const SCRIPT: [Action; 10] = [
    Action::Draw(Stroke(0)),
    Action::Draw(Stroke(1)),
    Action::Draw(Stroke(2)),
    Action::Draw(Stroke(3)),
    Action::Draw(Stroke(4)),
    Action::Undo,
    Action::Undo,
    Action::Undo,
    Action::Redo,
    Action::Redo,
];

fn main() -> AppExit {
    App::new()
        .init_resource::<History>()
        .init_resource::<Step>()
        .set_runner(run_script)
        .add_systems(Startup, setup)
        .add_systems(Update, apply_next_action)
        .add_observer(update_history)
        .run()
}

fn run_script(mut app: App) -> AppExit {
    app.finish();
    app.cleanup();

    for _ in 0..=SCRIPT.len() {
        app.update();
    }

    let world = app.world_mut();
    let drawing = world.resource::<Drawing>().0;
    let state = world
        .query::<&DrawingState>()
        .get(world, drawing)
        .expect("drawing should exist");
    let ids = state
        .strokes
        .iter()
        .map(|stroke| stroke.0)
        .collect::<Vec<_>>();
    assert_eq!(ids, vec![0, 1, 2, 3]);
    assert_eq!(world.resource::<History>().redo.len(), 1);

    println!("final strokes: {ids:?}");
    AppExit::Success
}

fn setup(mut commands: Commands) {
    let drawing = commands
        .spawn(DrawingState {
            strokes: Vec::new(),
        })
        .id();
    commands.insert_resource(Drawing(drawing));
}

fn apply_next_action(
    drawing: Res<Drawing>,
    mut step: ResMut<Step>,
    mut history: ResMut<History>,
    mut states: RestrictedMut<DrawingState>,
    mut commands: Commands,
) {
    let Some(action) = SCRIPT.get(step.0).copied() else {
        return;
    };

    let edit = match action {
        Action::Draw(stroke) => states.modify(drawing.0, |state| {
            let before = state.clone();
            state.strokes.push(stroke);
            DrawingEdited {
                kind: EditKind::Draw,
                before,
                after: state.clone(),
            }
        }),
        Action::Undo => {
            let Some(previous) = history.undo.pop() else {
                return;
            };
            states.modify(drawing.0, |state| {
                let before = state.clone();
                *state = previous;
                DrawingEdited {
                    kind: EditKind::Undo,
                    before,
                    after: state.clone(),
                }
            })
        }
        Action::Redo => {
            let Some(next) = history.redo.pop() else {
                return;
            };
            states.modify(drawing.0, |state| {
                let before = state.clone();
                *state = next;
                DrawingEdited {
                    kind: EditKind::Redo,
                    before,
                    after: state.clone(),
                }
            })
        }
    }
    .expect("drawing should exist");

    step.0 += 1;
    commands.trigger(edit);
}

fn update_history(edit: On<DrawingEdited>, mut history: ResMut<History>) {
    match edit.kind {
        EditKind::Draw => {
            history.undo.push(edit.before.clone());
            history.redo.clear();
        }
        EditKind::Undo => history.redo.push(edit.before.clone()),
        EditKind::Redo => history.undo.push(edit.before.clone()),
    }

    println!(
        "{:>4}: {:?} -> {:?}",
        edit.kind.label(),
        stroke_ids(&edit.before),
        stroke_ids(&edit.after)
    );
}

impl EditKind {
    fn label(self) -> &'static str {
        match self {
            EditKind::Draw => "draw",
            EditKind::Undo => "undo",
            EditKind::Redo => "redo",
        }
    }
}

fn stroke_ids(state: &DrawingState) -> Vec<usize> {
    state.strokes.iter().map(|stroke| stroke.0).collect()
}
