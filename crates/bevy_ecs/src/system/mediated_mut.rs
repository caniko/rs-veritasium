use alloc::vec::Vec;

use bevy_ptr::Ptr;

use crate::{
    change_detection::Tick,
    component::{ComponentId, MediatedAccess, MediatedCapture, MediatedEncoder, MediatedRecord},
    entity::Entity,
    query::{FilteredAccessSet, MediatedWrite, QueryEntityError, QueryState},
    system::{Query, SystemMeta, SystemParam, SystemParamValidationError},
    world::{unsafe_world_cell::UnsafeWorldCell, World},
};

type MediatedQuery<'w, 's, T> = Query<'w, 's, (Entity, MediatedWrite<T>)>;

/// A [`SystemParam`] that provides the sole safe in-place mutable access to
/// components marked with [`MediatedAccess`].
///
/// Use this instead of `Query<&mut T>` for mediated components.
///
/// # Closure-only by design
///
/// `MediatedMut` never hands out a bare `&mut T` or [`Mut<T>`](crate::change_detection::Mut).
/// In-place mutation is only possible inside the closure passed to
/// [`modify`](Self::modify) / [`for_each_mut`](Self::for_each_mut). On the
/// closure's return, the engine captures the component's post-mutation value (via
/// the encoder registered in [`MediatedCapture`], if any) and deposits it for a
/// downstream consumer to drain. This makes capture **complete**: there is no
/// nameable mutable handle to peel open (`bypass_change_detection`, `into_inner`,
/// `map_unchanged`) or leak past with `mem::forget`.
///
/// This confers no caller authorization and fires no per-mutation hook; it only
/// guarantees that every safe in-place mutation is captured.
pub struct MediatedMut<'w, 's, T: MediatedAccess> {
    query: MediatedQuery<'w, 's, T>,
    buffer: &'s mut Vec<MediatedRecord>,
    encoder: Option<MediatedEncoder>,
    component_id: ComponentId,
}

impl<T: MediatedAccess> MediatedMut<'_, '_, T> {
    /// Reads the mediated component on `entity` without mutating it.
    ///
    /// This is the read path for clone-and-record callers; it deposits nothing.
    pub fn get(&mut self, entity: Entity) -> Result<&T, QueryEntityError> {
        self.query.get(entity).map(|(_, value)| value)
    }

    /// Mutates the mediated component on `entity` through `f`, then captures its
    /// post-mutation value.
    pub fn modify<R>(
        &mut self,
        entity: Entity,
        f: impl FnOnce(&mut T) -> R,
    ) -> Result<R, QueryEntityError> {
        let encoder = self.encoder;
        let component_id = self.component_id;
        // `component` is `Mut<T>`; `&mut *component` derefs to `&mut T` for the closure.
        let (_, mut component) = self.query.get_mut(entity)?;
        let result = f(&mut *component);
        let record = encoder.map(|encode| MediatedRecord {
            entity,
            component_id,
            // SAFETY: `encode` was registered for `component_id`, which is `T`'s id,
            // and `&*component` is a live reference to that component.
            post_image: unsafe { encode(Ptr::from(&*component)) },
        });
        drop(component);
        if let Some(record) = record {
            self.buffer.push(record);
        }
        Ok(result)
    }

    /// Mutates every matching mediated component through `f`, capturing each
    /// post-mutation value.
    pub fn for_each_mut(&mut self, mut f: impl FnMut(Entity, &mut T)) {
        let encoder = self.encoder;
        let component_id = self.component_id;
        let mut records = Vec::new();
        for (entity, mut component) in self.query.iter_mut() {
            f(entity, &mut *component);
            if let Some(encode) = encoder {
                records.push(MediatedRecord {
                    entity,
                    component_id,
                    // SAFETY: see `modify`.
                    post_image: unsafe { encode(Ptr::from(&*component)) },
                });
            }
        }
        self.buffer.append(&mut records);
    }
}

/// Opaque [`SystemParam::State`] for [`MediatedMut`].
///
/// Holds the underlying [`QueryState`] (so the crate-private [`MediatedWrite`]
/// query data does not appear in `MediatedMut`'s public `SystemParam` interface;
/// without this wrapper, sealing `MediatedWrite` to `pub(crate)` would leak it
/// through the public `State` associated type, E0446), the per-system capture
/// buffer, and the cached post-image encoder.
#[doc(hidden)]
pub struct MediatedMutState<T: MediatedAccess> {
    query: QueryState<(Entity, MediatedWrite<T>)>,
    buffer: Vec<MediatedRecord>,
    encoder: Option<MediatedEncoder>,
    component_id: ComponentId,
}

// SAFETY: `MediatedMut` delegates all access registration, validation, and fetching to
// `Query<(Entity, MediatedWrite<T>)>`, which registers authorized write access for `T`.
// The capture buffer is a system-local deferred buffer applied under `&mut World`.
unsafe impl<T: MediatedAccess> SystemParam for MediatedMut<'_, '_, T> {
    type State = MediatedMutState<T>;
    type Item<'w, 's> = MediatedMut<'w, 's, T>;

    fn init_state(world: &mut World) -> Self::State {
        let component_id = world.register_component::<T>();
        let encoder = world
            .get_resource::<MediatedCapture>()
            .and_then(|capture| capture.encoder(component_id));
        MediatedMutState {
            query: QueryState::new(world),
            buffer: Vec::new(),
            encoder,
            component_id,
        }
    }

    fn init_access(
        state: &Self::State,
        system_meta: &mut SystemMeta,
        component_access_set: &mut FilteredAccessSet,
        world: &mut World,
    ) {
        <MediatedQuery<'_, '_, T> as SystemParam>::init_access(
            &state.query,
            system_meta,
            component_access_set,
            world,
        );
        // The capture buffer is flushed in `apply`, so this param is deferred.
        system_meta.set_has_deferred();
    }

    #[inline]
    unsafe fn get_param<'w, 's>(
        state: &'s mut Self::State,
        system_meta: &SystemMeta,
        world: UnsafeWorldCell<'w>,
        change_tick: Tick,
    ) -> Result<Self::Item<'w, 's>, SystemParamValidationError> {
        let MediatedMutState {
            query,
            buffer,
            encoder,
            component_id,
        } = state;
        let query = unsafe {
            // SAFETY: Access registration is delegated to `Query<(Entity, MediatedWrite<T>)>`.
            <MediatedQuery<'w, 's, T> as SystemParam>::get_param(
                query,
                system_meta,
                world,
                change_tick,
            )?
        };
        Ok(MediatedMut {
            query,
            buffer,
            encoder: *encoder,
            component_id: *component_id,
        })
    }

    fn apply(state: &mut Self::State, _system_meta: &SystemMeta, world: &mut World) {
        if state.buffer.is_empty() {
            return;
        }
        if let Some(mut capture) = world.get_resource_mut::<MediatedCapture>() {
            capture.extend_captured(state.buffer.drain(..));
        } else {
            state.buffer.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        component::MediatedAccess,
        entity::Entity,
        resource::Resource,
        schedule::Schedule,
        system::{MediatedMut, Res, SystemParam},
        world::World,
    };

    #[derive(MediatedAccess)]
    struct MediatedCounter(u32);

    #[derive(Resource)]
    struct Target(Entity);

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn mediated_mut_systemparam_works() {
        assert_send_sync::<<MediatedMut<'static, 'static, MediatedCounter> as SystemParam>::State>(
        );

        fn increment(mut counters: MediatedMut<MediatedCounter>, target: Res<Target>) {
            counters
                .modify(target.0, |counter| counter.0 += 1)
                .expect("target should have MediatedCounter");

            counters.for_each_mut(|_, counter| counter.0 += 1);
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
