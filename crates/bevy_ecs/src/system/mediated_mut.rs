use crate::{
    change_detection::{Mut, Tick},
    component::MediatedAccess,
    entity::Entity,
    query::{FilteredAccessSet, QueryEntityError, QueryState, MediatedWrite},
    system::{Query, SystemMeta, SystemParam, SystemParamValidationError},
    world::{unsafe_world_cell::UnsafeWorldCell, World},
};

type MediatedQuery<'w, 's, T> = Query<'w, 's, MediatedWrite<T>>;

/// A [`SystemParam`] that provides authorized mutable access to components
/// marked with [`MediatedAccess`].
///
/// Use this instead of `Query<&mut T>` for mediated components.
pub struct MediatedMut<'w, 's, T: MediatedAccess> {
    query: MediatedQuery<'w, 's, T>,
}

impl<T: MediatedAccess> MediatedMut<'_, '_, T> {
    /// Gets authorized mutable access to the mediated component on `entity`.
    pub fn get_mut(&mut self, entity: Entity) -> Result<Mut<'_, T>, QueryEntityError> {
        self.query.get_mut(entity)
    }

    /// Mutates the mediated component on `entity` through `f`.
    pub fn modify<R>(
        &mut self,
        entity: Entity,
        f: impl FnOnce(&mut T) -> R,
    ) -> Result<R, QueryEntityError> {
        let mut component = self.get_mut(entity)?;
        Ok(f(&mut component))
    }

    /// Iterates over all matching mediated components with authorized mutable access.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = Mut<'_, T>> + '_ {
        self.query.iter_mut()
    }
}

/// Opaque [`SystemParam::State`] for [`MediatedMut`].
///
/// Wraps the underlying [`QueryState`] so the crate-private [`MediatedWrite`]
/// query data does not appear in `MediatedMut`'s public `SystemParam` interface.
/// Without this wrapper, sealing `MediatedWrite` to `pub(crate)` would leak it
/// through the public `State` associated type (E0446).
#[doc(hidden)]
pub struct MediatedMutState<T: MediatedAccess>(QueryState<MediatedWrite<T>>);

// SAFETY: `MediatedMut` delegates all access registration, validation, and fetching to
// `Query<MediatedWrite<T>>`, which registers authorized write access for `T`.
unsafe impl<T: MediatedAccess> SystemParam for MediatedMut<'_, '_, T> {
    type State = MediatedMutState<T>;
    type Item<'w, 's> = MediatedMut<'w, 's, T>;

    fn init_state(world: &mut World) -> Self::State {
        MediatedMutState(QueryState::new(world))
    }

    fn init_access(
        state: &Self::State,
        system_meta: &mut SystemMeta,
        component_access_set: &mut FilteredAccessSet,
        world: &mut World,
    ) {
        <MediatedQuery<'_, '_, T> as SystemParam>::init_access(
            &state.0,
            system_meta,
            component_access_set,
            world,
        );
    }

    #[inline]
    unsafe fn get_param<'w, 's>(
        state: &'s mut Self::State,
        system_meta: &SystemMeta,
        world: UnsafeWorldCell<'w>,
        change_tick: Tick,
    ) -> Result<Self::Item<'w, 's>, SystemParamValidationError> {
        Ok(MediatedMut {
            // SAFETY: Access registration is delegated to `Query<MediatedWrite<T>>`.
            query: unsafe {
                <MediatedQuery<'w, 's, T> as SystemParam>::get_param(
                    &mut state.0,
                    system_meta,
                    world,
                    change_tick,
                )?
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        component::MediatedAccess,
        entity::Entity,
        resource::Resource,
        schedule::Schedule,
        system::{Res, MediatedMut, SystemParam},
        world::World,
    };

    #[derive(MediatedAccess)]
    struct MediatedCounter(u32);

    #[derive(Resource)]
    struct Target(Entity);

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn mediated_mut_systemparam_works() {
        assert_send_sync::<
            <MediatedMut<'static, 'static, MediatedCounter> as SystemParam>::State,
        >();

        fn increment(mut counters: MediatedMut<MediatedCounter>, target: Res<Target>) {
            counters
                .modify(target.0, |counter| counter.0 += 1)
                .expect("target should have MediatedCounter");

            for mut counter in counters.iter_mut() {
                counter.0 += 1;
            }
        }

        let mut world = World::new();
        let entity = world.spawn(MediatedCounter(1)).id();
        world.insert_resource(Target(entity));

        let mut schedule = Schedule::default();
        schedule.add_systems(increment);
        schedule.run(&mut world);

        let value = world
            .query::<&MediatedCounter>()
            .single(&world)
            .expect("one counter should exist")
            .0;
        assert_eq!(value, 3);
    }
}
