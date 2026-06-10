use bevy_ecs::prelude::*;

#[derive(MediatedAccess)]
struct Mediated;

fn unauthorized_query(mut query: Query<&mut Mediated>) {
    //~^ E0271
    for mut mediated in query.iter_mut() {
        //~^ E0599
        let _ = &mut *mediated;
    }
}

fn main() {}
