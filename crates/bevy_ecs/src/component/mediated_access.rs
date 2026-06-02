use crate::component::{Component, MediatedMutable};

/// Marks a component whose mutable access must be mediated by
/// [`MediatedMut`](crate::system::MediatedMut).
///
/// Use cases include audit trails, save systems, undo/redo, time travel,
/// debugging, and multi-process replication.
///
/// `#[derive(MediatedAccess)]` also implements [`Component`] with mediated
/// mutability. Do not combine it with `#[derive(Component)]` on the same type.
pub trait MediatedAccess: Component<Mutability = MediatedMutable> {}

#[cfg(test)]
mod tests {
    use crate::{component::MediatedAccess, world::World};

    #[test]
    fn mediated_access_derive_compiles() {
        #[derive(MediatedAccess)]
        struct Audited;

        fn assert_mediated<T: MediatedAccess>() {}
        assert_mediated::<Audited>();

        let mut world = World::new();
        let component_id = world.register_component::<Audited>();
        let component_info = world
            .components()
            .get_info(component_id)
            .expect("registered component info should exist");

        assert!(component_info.mediated_access());
        assert!(component_info.mutable());
    }
}
